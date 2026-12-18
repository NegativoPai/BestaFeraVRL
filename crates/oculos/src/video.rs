//! Recebe o vídeo pela rede e decodifica direto na superfície da tela.
//!
//! Roda numa thread própria: lê datagramas UDP, remonta os quadros, passa pelo
//! [`Portao`] e entrega ao decodificador de hardware
//! (MediaCodec), que desenha na superfície do OpenXR. Uma vez por segundo escreve
//! os números no log.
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
use bestafera_protocolo::{
    LIMITE_PADRAO, PORTA_VIDEO_PADRAO, QuadroCompleto, Remontador, TAMANHO_MAX_DATAGRAMA,
    endereco_local,
};
use ndk::media::media_codec::{
    DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection,
};
use ndk::media::media_format::MediaFormat;
use ndk::native_window::NativeWindow;

use crate::portao::Portao;
use crate::registro;
use crate::tela::{ALTURA_VIDEO, LARGURA_VIDEO};

/// Sem pacotes do PC atual por este tempo, aceita outro PC (ou o mesmo reiniciado).
pub const SILENCIO_TROCA: Duration = Duration::from_secs(3);

/// Quanto o `recv` espera antes de ir ver se o decodificador tem imagem pronta.
const ESPERA_REDE: Duration = Duration::from_millis(2);

/// Quanto esperar por um buffer livre do decodificador antes de desistir do quadro.
const ESPERA_ENTRADA: Duration = Duration::from_millis(4);

/// Maior quadro aceito pelo decodificador (2 MiB). Um quadro-chave de 30 Mbps a
/// 72 qps tem por volta de 200 KB; o resto é folga.
const TAMANHO_MAX_ENTRADA: usize = 2 * 1024 * 1024;

/// Começa a thread do vídeo. Ela para quando `parar` virar `true`.
pub fn iniciar(janela: NativeWindow, parar: Arc<AtomicBool>) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("video".into())
        .spawn(move || {
            if let Err(erro) = laco(&janela, &parar) {
                registro::erro(&format!("vídeo parou: {erro}"));
            }
        })
}

fn laco(janela: &NativeWindow, parar: &AtomicBool) -> Result<(), String> {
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
    // Um a mais que o máximo: datagrama grande demais chega cortado e é recusado.
    let mut buffer = vec![0u8; TAMANHO_MAX_DATAGRAMA.saturating_add(1)];

    while !parar.load(Ordering::Relaxed) {
        match socket.recv_from(&mut buffer) {
            Ok((tamanho, de)) => {
                let ip = de.ip();
                let agora = Instant::now();
                let livre = origem.is_none_or(|(atual, visto)| {
                    atual == ip || agora.saturating_duration_since(visto) >= SILENCIO_TROCA
                });
                if !endereco_local(&ip) || !livre {
                    contadores.de_fora = contadores.de_fora.saturating_add(1);
                } else {
                    if origem.is_none_or(|(atual, _)| atual != ip) {
                        registro::info(&format!("recebendo vídeo de {ip}"));
                        remontador.reiniciar();
                        portao.reiniciar();
                    }
                    origem = Some((ip, agora));
                    contadores.bytes = contadores.bytes.saturating_add(tamanho);
                    let datagrama = buffer.get(..tamanho).unwrap_or_default();
                    if let Ok(Some(quadro)) = remontador.receber(datagrama) {
                        tratar_quadro(
                            &quadro,
                            janela,
                            &mut portao,
                            &mut decodificador,
                            &mut contadores,
                        )?;
                    }
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(format!("erro na rede: {e}")),
        }
        if let Some(d) = decodificador.as_mut() {
            d.mostrar_prontos(&mut contadores)?;
        }
        contadores.mostrar_se_passou_um_segundo(&remontador);
    }
    Ok(())
}

fn tratar_quadro(
    quadro: &QuadroCompleto,
    janela: &NativeWindow,
    portao: &mut Portao,
    decodificador: &mut Option<Decodificador>,
    contadores: &mut Contadores,
) -> Result<(), String> {
    contadores.recebidos = contadores.recebidos.saturating_add(1);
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
    if !d.enviar(quadro)? {
        portao.descartado();
        contadores.descartados = contadores.descartados.saturating_add(1);
    }
    Ok(())
}

/// Decodificador de hardware (MediaCodec) desenhando na superfície da tela.
struct Decodificador {
    codec: Codec,
    mediacodec: MediaCodec,
    /// Quando cada quadro (pelo carimbo) entrou, para medir o tempo de decodificar.
    entradas: VecDeque<(u64, Instant)>,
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
    fn enviar(&mut self, quadro: &QuadroCompleto) -> Result<bool, String> {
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
            self.entradas.push_back((quadro.carimbo_us, Instant::now()));
        }
        Ok(cabe)
    }

    /// Manda para a tela tudo que já foi decodificado.
    fn mostrar_prontos(&mut self, contadores: &mut Contadores) -> Result<(), String> {
        loop {
            let resultado = self
                .mediacodec
                .dequeue_output_buffer(Duration::ZERO)
                .map_err(|e| format!("decodificador: {e}"))?;
            match resultado {
                DequeuedOutputBufferInfoResult::Buffer(saida) => {
                    let carimbo = u64::try_from(saida.info().presentation_time_us()).unwrap_or(0);
                    while let Some((c, entrou)) = self.entradas.pop_front() {
                        if c == carimbo {
                            contadores.decodificar =
                                contadores.decodificar.saturating_add(entrou.elapsed());
                            break;
                        }
                    }
                    self.mediacodec
                        .release_output_buffer(saida, true)
                        .map_err(|e| format!("decodificador: {e}"))?;
                    contadores.mostrados = contadores.mostrados.saturating_add(1);
                }
                DequeuedOutputBufferInfoResult::TryAgainLater => return Ok(()),
                DequeuedOutputBufferInfoResult::OutputFormatChanged
                | DequeuedOutputBufferInfoResult::OutputBuffersChanged => {}
            }
        }
    }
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
            let ms = if self.mostrados > 0 {
                self.decodificar.as_secs_f64() * 1000.0 / f64::from(self.mostrados)
            } else {
                0.0
            };
            registro::info(&format!(
                "recebidos {:.1} qps | mostrados {:.1} qps | {mbps:.1} Mbps | decodificar {ms:.2} ms | perdidos {perdidos} | pulados {} | descartados {} | de fora {}",
                f64::from(self.recebidos) / segundos,
                f64::from(self.mostrados) / segundos,
                self.pulados,
                self.descartados,
                self.de_fora
            ));
        }
        *self = Self::new();
        self.perdidos_antes = perdidos_total;
    }
}
