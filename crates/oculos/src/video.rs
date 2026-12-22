//! Recebe o vídeo pela rede e decodifica direto na superfície da tela.
//!
//! Roda numa thread própria: lê datagramas UDP, remonta os quadros, passa pelo
//! [`Portao`] e entrega ao decodificador de hardware
//! (MediaCodec), que desenha na superfície do OpenXR. Uma vez por segundo escreve
//! os números no log.
//!
//! Medição de latência: responde aos pings do PC e, para cada quadro que vai para a
//! tela, devolve ao PC os tempos dele dentro do óculos
//! ([`bestafera_protocolo::controle`]). Só responde ao PC de onde vem o vídeo, com
//! mensagens do mesmo tamanho ou menores que as recebidas, e limita os pongs a
//! um a cada [`INTERVALO_PONG`] (o óculos não vira refletor de tráfego).
//!
//! Pose da cabeça ([`Poses`]): manda ao PC a posição dos olhos gravada pela
//! thread do OpenXR, uma vez por quadro do óculos, só enquanto o PC atual manda
//! vídeo. Guarda a posição de onde cada quadro foi desenhada (vinda do PC) e, quando
//! o quadro vai para a tela, passa essa posição para a thread do OpenXR.
//!
//! Segurança (fase 1, ainda sem criptografia):
//! - só aceita pacotes de endereços da rede local;
//! - fica preso ao primeiro PC que mandar vídeo e só troca depois de
//!   [`SILENCIO_TROCA`] sem pacotes dele (dois PCs ao mesmo tempo não misturam quadros);
//! - todo datagrama passa pelo [`Remontador`], que nunca entra em pânico e tem
//!   teto de memória; quadro maior que o buffer do decodificador é descartado.

use std::collections::VecDeque;
use std::io::ErrorKind;
use std::mem::MaybeUninit;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bestafera_protocolo::annexb::{self, Codec};
use bestafera_protocolo::controle::{self, DESCONHECIDO, Mensagem, TemposQuadro, micros_u32};
use bestafera_protocolo::{
    Cabecalho, LIMITE_PADRAO, PORTA_VIDEO_PADRAO, QuadroCompleto, Remontador,
    TAMANHO_MAX_DATAGRAMA, endereco_local,
};
use ndk::media::media_codec::{
    DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection,
};
use ndk::media::media_format::MediaFormat;
use ndk::native_window::NativeWindow;

use crate::chegada::Chegada;
use crate::exibicao::ProximaExibicao;
use crate::pedido::Pedido;
use crate::portao::Portao;
use crate::poses::{Poses, VisoesDosQuadros};
use crate::registro;
use crate::tela::{ALTURA_VIDEO, LARGURA_VIDEO};

/// Sem pacotes do PC atual por este tempo, aceita outro PC (ou o mesmo reiniciado).
pub const SILENCIO_TROCA: Duration = Duration::from_secs(3);

/// Quanto o `recv` espera antes de ir ver se o decodificador tem imagem pronta.
const ESPERA_REDE: Duration = Duration::from_millis(2);

/// Quanto esperar por um buffer livre do decodificador antes de desistir do quadro.
const ESPERA_ENTRADA: Duration = Duration::from_millis(4);

/// Menor intervalo entre dois pongs. O PC manda 10 pings por segundo; isto deixa
/// folga e corta qualquer enxurrada.
const INTERVALO_PONG: Duration = Duration::from_millis(5);

/// Maior quadro aceito pelo decodificador (2 MiB). Um quadro-chave de 30 Mbps a
/// 72 qps tem por volta de 200 KB; o resto é folga.
const TAMANHO_MAX_ENTRADA: usize = 2 * 1024 * 1024;

/// Começa a thread do vídeo. Ela para quando `parar` virar `true`.
///
/// `exibicao` é a próxima exibição prevista pela thread do OpenXR, usada para
/// estimar quando cada quadro aparece.
pub fn iniciar(
    janela: NativeWindow,
    parar: Arc<AtomicBool>,
    exibicao: Arc<ProximaExibicao>,
    poses: Arc<Poses>,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("video".into())
        .spawn(move || {
            if let Err(erro) = laco(&janela, &parar, &exibicao, &poses) {
                registro::erro(&format!("vídeo parou: {erro}"));
            }
        })
}

/// Para onde e como devolver as medições ao PC.
struct Retorno<'a> {
    socket: &'a UdpSocket,
    /// Endereço (IP e porta) de onde vem o vídeo do PC atual.
    destino: Option<SocketAddr>,
    exibicao: &'a ProximaExibicao,
    /// Caixas de correio com a thread do OpenXR.
    poses: &'a Poses,
    /// Visões vindas do PC esperando o quadro delas aparecer.
    visoes: VisoesDosQuadros,
    ultimo_pong: Option<Instant>,
    buffer: Vec<u8>,
}

impl Retorno<'_> {
    /// Manda uma mensagem ao PC atual. Erro de envio não para o vídeo: só conta.
    fn mandar(&mut self, mensagem: &Mensagem, contadores: &mut Contadores) {
        let Some(destino) = self.destino else {
            return;
        };
        mensagem.escrever(&mut self.buffer);
        if self.socket.send_to(&self.buffer, destino).is_err() {
            contadores.falhas_retorno = contadores.falhas_retorno.saturating_add(1);
        }
    }

    /// Trata uma mensagem de controle do PC atual: responde ao ping (respeitando o
    /// [`INTERVALO_PONG`]) e guarda a visão de um quadro. O resto é ignorado.
    fn controle(&mut self, datagrama: &[u8], agora: Instant, contadores: &mut Contadores) {
        let ping = match Mensagem::ler(datagrama) {
            Some(Mensagem::Ping(ping)) => ping,
            Some(Mensagem::VisaoQuadro { id_quadro, visoes }) => {
                self.visoes.guardar(id_quadro, visoes);
                return;
            }
            _ => return,
        };
        contadores.pings = contadores.pings.saturating_add(1);
        if self
            .ultimo_pong
            .is_some_and(|antes| agora.saturating_duration_since(antes) < INTERVALO_PONG)
        {
            return;
        }
        self.ultimo_pong = Some(agora);
        self.mandar(&Mensagem::Pong(ping), contadores);
        contadores.pongs = contadores.pongs.saturating_add(1);
    }
}

fn laco(
    janela: &NativeWindow,
    parar: &AtomicBool,
    exibicao: &ProximaExibicao,
    poses: &Poses,
) -> Result<(), String> {
    let socket = UdpSocket::bind(SocketAddr::from((
        Ipv4Addr::UNSPECIFIED,
        PORTA_VIDEO_PADRAO,
    )))
    .map_err(|e| format!("não abri a porta UDP {PORTA_VIDEO_PADRAO}: {e}"))?;
    socket
        .set_read_timeout(Some(ESPERA_REDE))
        .map_err(|e| e.to_string())?;
    registro::info(&format!(
        "esperando vídeo na porta UDP {PORTA_VIDEO_PADRAO}"
    ));

    let mut remontador = Remontador::new(LIMITE_PADRAO);
    let mut portao = Portao::new();
    let mut decodificador: Option<Decodificador> = None;
    let mut origem: Option<(IpAddr, Instant)> = None;
    let mut contadores = Contadores::new();
    let mut chegada = Chegada::new();
    let mut pedido = Pedido::new();
    let mut retorno = Retorno {
        socket: &socket,
        destino: None,
        exibicao,
        poses,
        visoes: VisoesDosQuadros::new(),
        ultimo_pong: None,
        buffer: Vec::with_capacity(controle::TAMANHO_MAXIMO),
    };
    // Sequência da última pose da cabeça mandada ao PC.
    let mut ultima_cabeca = None;
    // Um a mais que o máximo: datagrama grande demais chega cortado e é recusado.
    let mut buffer = vec![0u8; TAMANHO_MAX_DATAGRAMA.saturating_add(1)];

    while !parar.load(Ordering::Relaxed) {
        match socket.recv_from(&mut buffer) {
            Ok((tamanho, de)) => {
                let ip = de.ip();
                let agora = Instant::now();
                let datagrama = buffer.get(..tamanho).unwrap_or_default();
                let livre = origem.is_none_or(|(atual, visto)| {
                    atual == ip || agora.saturating_duration_since(visto) >= SILENCIO_TROCA
                });
                // Controle do PC atual: ping (responde na hora) ou visão de um
                // quadro. Mensagem de controle de outro endereço é ignorada.
                if controle::e_controle(datagrama) {
                    if origem.is_some_and(|(atual, _)| atual == ip) {
                        retorno.controle(datagrama, agora, &mut contadores);
                    }
                } else if !endereco_local(&ip) || !livre {
                    contadores.de_fora = contadores.de_fora.saturating_add(1);
                } else {
                    if origem.is_none_or(|(atual, _)| atual != ip) {
                        registro::info(&format!("recebendo vídeo de {ip}"));
                        remontador.reiniciar();
                        portao.reiniciar();
                        chegada.reiniciar();
                        contadores.ultimo_id = None;
                        pedido = Pedido::new();
                        retorno.visoes.limpar();
                    }
                    origem = Some((ip, agora));
                    retorno.destino = Some(de);
                    contadores.bytes = contadores.bytes.saturating_add(tamanho);
                    let agora_ns = exibicao.agora_ns();
                    if let Ok((cabecalho, _)) = Cabecalho::ler(datagrama) {
                        chegada.fatia(cabecalho.id_quadro, agora_ns);
                    }
                    if let Ok(Some(quadro)) = remontador.receber(datagrama) {
                        let marca = Marca {
                            completo: agora,
                            chegada_ns: chegada.completo(quadro.id_quadro, agora_ns),
                        };
                        tratar_quadro(
                            &quadro,
                            marca,
                            janela,
                            &mut portao,
                            &mut decodificador,
                            &mut contadores,
                        )?;
                        // Tela parada esperando quadro-chave: pede um ao PC agora.
                        if pedido.pedir_agora(portao.esperando_chave(), agora_ns) {
                            retorno
                                .mandar(&Mensagem::PedirChave(quadro.id_quadro), &mut contadores);
                            contadores.pedidos = contadores.pedidos.saturating_add(1);
                        }
                    }
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(format!("erro na rede: {e}")),
        }
        // Pose nova da cabeça: vai para o PC, só enquanto ele manda vídeo.
        if let Some((sequencia, visoes)) = poses.cabeca_nova(ultima_cabeca) {
            ultima_cabeca = Some(sequencia);
            if origem.is_some_and(|(_, visto)| visto.elapsed() < SILENCIO_TROCA) {
                retorno.mandar(&Mensagem::Pose { sequencia, visoes }, &mut contadores);
                contadores.poses = contadores.poses.saturating_add(1);
            }
        }
        if let Some(d) = decodificador.as_mut() {
            d.mostrar_prontos(&mut contadores, &mut retorno)?;
        }
        contadores.mostrar_se_passou_um_segundo(&remontador);
    }
    Ok(())
}

/// Quando um quadro ficou completo e quanto a rede levou para trazê-lo inteiro.
#[derive(Clone, Copy)]
struct Marca {
    completo: Instant,
    /// Da primeira à última fatia, em ns (`None` se a primeira não foi vista).
    chegada_ns: Option<u64>,
}

fn tratar_quadro(
    quadro: &QuadroCompleto,
    marca: Marca,
    janela: &NativeWindow,
    portao: &mut Portao,
    decodificador: &mut Option<Decodificador>,
    contadores: &mut Contadores,
) -> Result<(), String> {
    contadores.recebidos = contadores.recebidos.saturating_add(1);
    // Quadros que nunca chegaram (nenhuma fatia): o remontador não os vê, então
    // conta pelo pulo no número. Pulo enorme é troca de PC ou reinício, não perda.
    if let Some(anterior) = contadores.ultimo_id {
        let pulo = quadro.id_quadro.wrapping_sub(anterior).wrapping_sub(1);
        if pulo < 1_000 {
            contadores.sumidos = contadores.sumidos.saturating_add(pulo);
        }
    }
    contadores.ultimo_id = Some(quadro.id_quadro);
    if !portao.deixar_passar(quadro.id_quadro, quadro.quadro_chave) {
        contadores.pulados = contadores.pulados.saturating_add(1);
        return Ok(());
    }
    // O codec vem do próprio vídeo; se o PC trocar (h264 <-> hevc), recria.
    if quadro.quadro_chave {
        if let Some(codec) = annexb::detectar_codec(&quadro.dados) {
            if decodificador.as_ref().is_none_or(|d| d.codec != codec) {
                *decodificador = None;
                *decodificador = Some(Decodificador::new(codec, janela)?);
                registro::info(&format!("decodificador {codec} pronto"));
            }
        }
    }
    let Some(d) = decodificador.as_mut() else {
        portao.descartado();
        contadores.pulados = contadores.pulados.saturating_add(1);
        return Ok(());
    };
    if !d.enviar(quadro, marca)? {
        portao.descartado();
        contadores.descartados = contadores.descartados.saturating_add(1);
    }
    Ok(())
}

/// Decodificador de hardware (MediaCodec) desenhando na superfície da tela.
struct Decodificador {
    codec: Codec,
    mediacodec: MediaCodec,
    /// Quadros dentro do decodificador, para medir os tempos de cada um.
    entradas: VecDeque<Entrada>,
}

/// Um quadro que entrou no decodificador.
struct Entrada {
    id_quadro: u32,
    carimbo_us: u64,
    marca: Marca,
    entrou: Instant,
}

impl Decodificador {
    fn new(codec: Codec, janela: &NativeWindow) -> Result<Self, String> {
        let mime = match codec {
            Codec::H264 => "video/avc",
            Codec::Hevc => "video/hevc",
        };
        let mediacodec = MediaCodec::from_decoder_type(mime)
            .ok_or_else(|| format!("o óculos não tem decodificador {codec}"))?;
        let mut formato = MediaFormat::new();
        formato.set_str("mime", mime);
        formato.set_i32("width", i32::try_from(LARGURA_VIDEO).unwrap_or(i32::MAX));
        formato.set_i32("height", i32::try_from(ALTURA_VIDEO).unwrap_or(i32::MAX));
        formato.set_i32(
            "max-input-size",
            i32::try_from(TAMANHO_MAX_ENTRADA).unwrap_or(i32::MAX),
        );
        // Pedidos de baixa latência: o padrão do Android (KEY_LOW_LATENCY, API 30) e o
        // da Qualcomm (chip do óculos). Quem não conhece a chave a ignora.
        formato.set_i32("low-latency", 1);
        formato.set_i32("vendor.qti-ext-dec-low-latency.enable", 1);
        // Prioridade de tempo real.
        formato.set_i32("priority", 0);
        mediacodec
            .configure(&formato, Some(janela), MediaCodecDirection::Decoder)
            .map_err(|e| format!("decodificador {codec} recusou a configuração: {e}"))?;
        mediacodec
            .start()
            .map_err(|e| format!("decodificador {codec} não começou: {e}"))?;
        Ok(Self {
            codec,
            mediacodec,
            entradas: VecDeque::with_capacity(16),
        })
    }

    /// Entrega um quadro. `false` se não havia buffer livre ou o quadro não cabia.
    fn enviar(&mut self, quadro: &QuadroCompleto, marca: Marca) -> Result<bool, String> {
        let resultado = self
            .mediacodec
            .dequeue_input_buffer(ESPERA_ENTRADA)
            .map_err(|e| format!("decodificador: {e}"))?;
        let DequeuedInputBufferResult::Buffer(mut buffer) = resultado else {
            return Ok(false);
        };
        let destino = buffer.buffer_mut();
        let tamanho = quadro.dados.len();
        let cabe = tamanho <= destino.len();
        if cabe {
            for (d, s) in destino.iter_mut().zip(&quadro.dados) {
                *d = MaybeUninit::new(*s);
            }
        }
        // Buffer pego tem de voltar: se não coube, volta vazio.
        let usado = if cabe { tamanho } else { 0 };
        self.mediacodec
            .queue_input_buffer(buffer, 0, usado, quadro.carimbo_us, 0)
            .map_err(|e| format!("decodificador: {e}"))?;
        if cabe {
            if self.entradas.len() >= 16 {
                self.entradas.pop_front();
            }
            self.entradas.push_back(Entrada {
                id_quadro: quadro.id_quadro,
                carimbo_us: quadro.carimbo_us,
                marca,
                entrou: Instant::now(),
            });
        }
        Ok(cabe)
    }

    /// Manda para a tela tudo que já foi decodificado e devolve os tempos ao PC.
    fn mostrar_prontos(
        &mut self,
        contadores: &mut Contadores,
        retorno: &mut Retorno<'_>,
    ) -> Result<(), String> {
        loop {
            let resultado = self
                .mediacodec
                .dequeue_output_buffer(Duration::ZERO)
                .map_err(|e| format!("decodificador: {e}"))?;
            match resultado {
                DequeuedOutputBufferInfoResult::Buffer(saida) => {
                    let carimbo = u64::try_from(saida.info().presentation_time_us()).unwrap_or(0);
                    // Quadros mais velhos sem saída (o decodificador pode juntar ou
                    // pular) saem da lista; o que bate com o carimbo é medido.
                    let mut entrada = None;
                    while let Some(e) = self.entradas.pop_front() {
                        if e.carimbo_us == carimbo {
                            let decodificar = e.entrou.elapsed();
                            entrada = Some((e, decodificar));
                            break;
                        }
                    }
                    self.mediacodec
                        .release_output_buffer(saida, true)
                        .map_err(|e| format!("decodificador: {e}"))?;
                    contadores.mostrados = contadores.mostrados.saturating_add(1);
                    if let Some((e, decodificar)) = entrada {
                        // Posição de onde o PC desenhou este quadro: o OpenXR mostra
                        // a imagem com ela. Sem ela (perdida), fica a do anterior.
                        if let Some(visoes) = retorno.visoes.tirar(e.id_quadro) {
                            retorno.poses.gravar_na_tela(visoes, Instant::now());
                            contadores.com_pose = contadores.com_pose.saturating_add(1);
                        }
                        devolver_tempos(&e, decodificar, contadores, retorno);
                    }
                }
                DequeuedOutputBufferInfoResult::TryAgainLater => return Ok(()),
                DequeuedOutputBufferInfoResult::OutputFormatChanged
                | DequeuedOutputBufferInfoResult::OutputBuffersChanged => {}
            }
        }
    }
}

/// Mede o quadro que acabou de ir para a tela e manda os tempos ao PC.
fn devolver_tempos(
    entrada: &Entrada,
    decodificar: Duration,
    contadores: &mut Contadores,
    retorno: &mut Retorno<'_>,
) {
    let ate_mostrar = entrada.marca.completo.elapsed();
    let exibir = retorno.exibicao.falta_ns();
    let chegada_ns = entrada.marca.chegada_ns.unwrap_or(0);

    contadores.medidos = contadores.medidos.saturating_add(1);
    contadores.decodificar = contadores.decodificar.saturating_add(decodificar);
    contadores.ate_mostrar = contadores.ate_mostrar.saturating_add(ate_mostrar);
    contadores.chegada = contadores
        .chegada
        .saturating_add(Duration::from_nanos(chegada_ns));
    if let Some(ns) = exibir {
        contadores.exibir = contadores.exibir.saturating_add(Duration::from_nanos(ns));
        contadores.exibir_medidos = contadores.exibir_medidos.saturating_add(1);
    }

    let tempos = TemposQuadro {
        id_quadro: entrada.id_quadro,
        carimbo_us: entrada.carimbo_us,
        chegada_us: micros_u32(u128::from(chegada_ns / 1_000)),
        ate_mostrar_us: micros_u32(ate_mostrar.as_micros()),
        decodificar_us: micros_u32(decodificar.as_micros()),
        exibir_us: exibir.map_or(DESCONHECIDO, |ns| micros_u32(u128::from(ns / 1_000))),
        // Medido por último, logo antes de sair: o PC desconta isso da ida e volta.
        retido_us: micros_u32(entrada.marca.completo.elapsed().as_micros()),
    };
    retorno.mandar(&Mensagem::Tempos(tempos), contadores);
}

impl Drop for Decodificador {
    fn drop(&mut self) {
        // Erro ao parar não muda nada: o MediaCodec é liberado em seguida.
        let _ = self.mediacodec.stop();
    }
}

/// Números de cada segundo, escritos no log.
struct Contadores {
    desde: Instant,
    bytes: usize,
    recebidos: u32,
    mostrados: u32,
    pulados: u32,
    descartados: u32,
    de_fora: u32,
    decodificar: Duration,
    /// Do quadro completo até ir para a tela.
    ate_mostrar: Duration,
    /// Da primeira à última fatia de cada quadro.
    chegada: Duration,
    /// De ir para a tela até a exibição prevista (só dos quadros com previsão).
    exibir: Duration,
    exibir_medidos: u32,
    /// Quadros mostrados com os tempos medidos (base das médias).
    medidos: u32,
    pongs: u32,
    /// Pings válidos recebidos do PC atual (antes do limite de pongs).
    pings: u32,
    /// Pedidos de quadro-chave mandados ao PC.
    pedidos: u32,
    /// Quadros que não chegaram com nenhuma fatia (pulo no número).
    sumidos: u32,
    /// Último quadro completo, para achar os sumidos (passa de um segundo ao outro).
    ultimo_id: Option<u32>,
    falhas_retorno: u32,
    /// Poses da cabeça mandadas ao PC.
    poses: u32,
    /// Quadros mostrados com a posição de onde foram desenhados.
    com_pose: u32,
    perdidos_antes: u64,
}

impl Contadores {
    fn new() -> Self {
        Self {
            desde: Instant::now(),
            bytes: 0,
            recebidos: 0,
            mostrados: 0,
            pulados: 0,
            descartados: 0,
            de_fora: 0,
            decodificar: Duration::ZERO,
            ate_mostrar: Duration::ZERO,
            chegada: Duration::ZERO,
            exibir: Duration::ZERO,
            exibir_medidos: 0,
            medidos: 0,
            pongs: 0,
            pings: 0,
            pedidos: 0,
            sumidos: 0,
            ultimo_id: None,
            falhas_retorno: 0,
            poses: 0,
            com_pose: 0,
            perdidos_antes: 0,
        }
    }

    fn mostrar_se_passou_um_segundo(&mut self, remontador: &Remontador) {
        let passou = self.desde.elapsed();
        if passou < Duration::from_secs(1) {
            return;
        }
        let perdidos_total = remontador.estatisticas().quadros_perdidos;
        let perdidos = perdidos_total.saturating_sub(self.perdidos_antes);
        if self.recebidos > 0 || self.de_fora > 0 {
            let segundos = passou.as_secs_f64();
            let mbps = (self.bytes as f64) * 8.0 / segundos / 1_000_000.0;
            let media = |soma: Duration, n: u32| {
                if n > 0 {
                    soma.as_secs_f64() * 1000.0 / f64::from(n)
                } else {
                    0.0
                }
            };
            let exibir = if self.exibir_medidos > 0 {
                format!("{:.2} ms", media(self.exibir, self.exibir_medidos))
            } else {
                "sem previsão".into()
            };
            registro::info(&format!(
                "recebidos {:.1} qps | mostrados {:.1} qps | {mbps:.1} Mbps | ms/quadro: chegada {:.2}, decodificar {:.2}, até mostrar {:.2}, até a tela {exibir} | perdidos {perdidos} | sumidos {} | pulados {} | pedidos de chave {} | descartados {} | de fora {} | pings {} | pongs {} | falhas de retorno {} | poses mandadas {} | mostrados com pose {}",
                f64::from(self.recebidos) / segundos,
                f64::from(self.mostrados) / segundos,
                media(self.chegada, self.medidos),
                media(self.decodificar, self.medidos),
                media(self.ate_mostrar, self.medidos),
                self.sumidos,
                self.pulados,
                self.pedidos,
                self.descartados,
                self.de_fora,
                self.pings,
                self.pongs,
                self.falhas_retorno,
                self.poses,
                self.com_pose
            ));
        }
        let ultimo_id = self.ultimo_id;
        *self = Self::new();
        self.perdidos_antes = perdidos_total;
        self.ultimo_id = ultimo_id;
    }
}
