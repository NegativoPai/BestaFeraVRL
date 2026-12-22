//! Servidor do BestaFeraVRL no PC.
//!
//! Fase 1 (prova de conceito): gera uma imagem de teste animada, codifica no NVENC,
//! fatia com o protocolo e manda por UDP para o óculos (ou para o `bestafera-receptor-teste`).
//! A imagem padrão é uma sala 3D desenhada na placa (módulo [`cena`]) e entregue ao
//! NVENC sem passar pela CPU; `--cena padrao` volta às barras feitas na CPU.
//! Com o app do óculos aberto, a sala é desenhada da posição da cabeça que o óculos
//! manda (módulo [`pose`]), e cada quadro sai junto com a posição de onde foi
//! desenhado, para o óculos corrigir o que a cabeça andou até a exibição.
//! Mostra a cada segundo quantos quadros saíram, a taxa real e o tempo de codificação.
//! Com o app do óculos, mostra também a latência de ponta a ponta separada por etapa
//! (módulo [`latencia`]): o óculos devolve os tempos de cada quadro e responde a pings.
//! Ainda sem criptografia (fase 2): usar só na rede de casa.

mod argumentos;
#[cfg_attr(not(windows), allow(dead_code))]
mod cena;
// Fora do Windows o encoder não existe; os módulos continuam compilando e testados.
#[cfg_attr(not(windows), allow(dead_code))]
mod chave;
#[cfg_attr(not(windows), allow(dead_code))]
mod encoder;
#[cfg_attr(not(windows), allow(dead_code))]
mod latencia;
#[cfg_attr(not(windows), allow(dead_code))]
mod padrao;
#[cfg_attr(not(windows), allow(dead_code))]
mod pose;

use std::process::ExitCode;

fn main() -> ExitCode {
    let pedido = match argumentos::ler(std::env::args().skip(1)) {
        Ok(p) => p,
        Err(erro) => {
            eprintln!("erro: {erro}");
            return ExitCode::FAILURE;
        }
    };
    match pedido {
        argumentos::Pedido::Ajuda => {
            print!("{}", argumentos::AJUDA);
            ExitCode::SUCCESS
        }
        argumentos::Pedido::Rodar(opcoes) => match rodar(&opcoes) {
            Ok(()) => ExitCode::SUCCESS,
            Err(erro) => {
                eprintln!("erro: {erro}");
                ExitCode::FAILURE
            }
        },
    }
}

#[cfg(not(windows))]
fn rodar(_opcoes: &argumentos::Opcoes) -> Result<(), String> {
    Err("o encoder NVENC desta fase só existe no Windows".into())
}

#[cfg(windows)]
fn rodar(opcoes: &argumentos::Opcoes) -> Result<(), String> {
    use std::collections::VecDeque;
    use std::net::UdpSocket;
    use std::time::{Duration, Instant};

    use argumentos::Imagem;
    use encoder::{Configuracao, EncoderNvenc, Entrada, VAGAS};
    use padrao::GeradorPadrao;

    let mut encoder = EncoderNvenc::new(Configuracao {
        codec: opcoes.codec,
        largura: opcoes.largura,
        altura: opcoes.altura,
        fps: opcoes.fps,
        bits_por_segundo: opcoes.bits_por_segundo,
        entrada: match opcoes.imagem {
            Imagem::Sala => Entrada::TexturaGpu,
            Imagem::Padrao => Entrada::Nv12Cpu,
        },
    })
    .map_err(|e| e.to_string())?;
    let mut fonte = match opcoes.imagem {
        Imagem::Sala => {
            // A sala é desenhada na mesma placa do encoder: a textura nunca sai da GPU.
            let largura_olho = opcoes.largura / 2;
            Fonte::Sala {
                cena: cena::d3d::Cena::new(encoder.dispositivo()).map_err(|e| e.to_string())?,
                visoes_fixas: cena::visoes_fixas(largura_olho, opcoes.altura),
                largura_olho,
            }
        }
        Imagem::Padrao => {
            let gerador =
                GeradorPadrao::new(opcoes.largura, opcoes.altura).map_err(|e| e.to_string())?;
            // Um buffer só, reaproveitado: nada de alocar 6 MB por quadro. Pode ser
            // reescrito logo depois do `enviar`, que já copiou a imagem para a GPU.
            let quadro = gerador.quadro_vazio();
            Fonte::Padrao { gerador, quadro }
        }
    };

    // Porta de saída qualquer; `connect` faz o sistema descartar pacotes que cheguem
    // de outro endereço e evita mandar para lugar errado por engano.
    let local = if opcoes.destino.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(local).map_err(|e| format!("não abri a porta UDP: {e}"))?;
    socket
        .connect(opcoes.destino)
        .map_err(|e| format!("não consegui usar o destino {}: {e}", opcoes.destino))?;

    let inicio = Instant::now();
    // A medição de latência usa a mesma porta (o óculos responde para ela) numa
    // thread própria, para nunca atrasar o envio do vídeo.
    let medidor = std::sync::Arc::new(std::sync::Mutex::new(latencia::Medidor::new()));
    // O óculos pede quadro-chave quando um quadro some; a thread da medição recebe
    // o pedido e o laço do vídeo atende, com limite de frequência.
    let pedido_chave = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    // A mesma thread recebe a pose da cabeça; o laço do vídeo desenha da mais nova.
    let pose = std::sync::Arc::new(std::sync::Mutex::new(pose::UltimaPose::new()));
    let _medicao = Medicao::iniciar(
        &socket,
        inicio,
        Recebidos {
            medidor: std::sync::Arc::clone(&medidor),
            pedido_chave: std::sync::Arc::clone(&pedido_chave),
            pose: std::sync::Arc::clone(&pose),
        },
    )?;
    let mut limite_chave = chave::LimiteChave::new();

    println!(
        "Mandando {} {}x{} a {} qps, {} Mbps para {} (Ctrl+C para parar)",
        opcoes.codec,
        opcoes.largura,
        opcoes.altura,
        opcoes.fps,
        opcoes.bits_por_segundo / 1_000_000,
        opcoes.destino
    );
    println!(
        "bestafera-servidor {} (commit {})",
        env!("CARGO_PKG_VERSION"),
        commit()
    );
    println!(
        "Latência: medindo (10 pings por segundo; o resultado aparece quando o óculos responder)"
    );
    match opcoes.imagem {
        Imagem::Sala => println!("Imagem: sala 3D desenhada na placa (direto para o NVENC)"),
        Imagem::Padrao => println!("Imagem: barras de teste feitas na CPU"),
    }
    if encoder.assincrono() {
        println!("Encoder: assíncrono, até {VAGAS} quadros na GPU ao mesmo tempo");
    } else {
        println!("Encoder: síncrono (o driver não tem o modo assíncrono)");
    }

    let periodo = Duration::from_secs(1)
        .checked_div(opcoes.fps)
        .ok_or("fps inválido")?;
    // Prazo pelo relógio (não por número de quadros): se o PC não der conta do
    // fps pedido, o teste ainda dura o tempo pedido.
    let fim = opcoes
        .segundos
        .and_then(|s| inicio.checked_add(Duration::from_secs(u64::from(s))));
    let mut proximo_quadro = inicio;
    let mut relatorio = Relatorio::new(inicio);
    // Quadros na GPU, na ordem em que entraram.
    let mut na_gpu: VecDeque<NaGpu> = VecDeque::with_capacity(VAGAS);
    let mut saida = Saida {
        socket: &socket,
        inicio,
        medidor: &medidor,
        na_gpu: &mut na_gpu,
        relatorio: &mut relatorio,
    };

    for numero in 0u64.. {
        if fim.is_some_and(|f| Instant::now() >= f) {
            break;
        }
        // Até a hora do próximo quadro, manda cada quadro assim que a GPU termina.
        while let Some(codificado) = encoder
            .receber_ate(proximo_quadro)
            .map_err(|e| e.to_string())?
        {
            saida.entregar(&codificado)?;
        }
        // Ritmo fixo: espera a hora do quadro; se atrasou, segue sem esperar.
        let agora = Instant::now();
        if proximo_quadro > agora {
            std::thread::sleep(proximo_quadro.saturating_duration_since(agora));
        }
        proximo_quadro = proximo_quadro
            .checked_add(periodo)
            .unwrap_or(proximo_quadro);

        // GPU atrasada com todas as vagas ocupadas: espera a mais antiga liberar.
        if encoder.em_andamento() >= VAGAS {
            saida.relatorio.fila_cheia = saida.relatorio.fila_cheia.saturating_add(1);
            if let Some(codificado) = encoder.receber().map_err(|e| e.to_string())? {
                saida.entregar(&codificado)?;
            }
        }

        let antes = Instant::now();
        // Sala: "gerar" é o tempo de pedir o desenho à placa (a GPU desenha depois,
        // e esse tempo entra no "GPU" do relatório). Padrão: montar a imagem na CPU.
        if let Fonte::Padrao { gerador, quadro } = &mut fonte {
            gerador.preencher(numero, quadro, opcoes.detalhe);
        }
        let carimbo_us = u64::try_from(inicio.elapsed().as_micros()).unwrap_or(u64::MAX);
        if pedido_chave.swap(false, std::sync::atomic::Ordering::Relaxed) {
            limite_chave.pedido();
        }
        let pedido_atendido = limite_chave.forcar(Instant::now());
        if pedido_atendido {
            saida.relatorio.chaves_pedidas = saida.relatorio.chaves_pedidas.saturating_add(1);
        }
        let forcar_chave = numero == 0 || pedido_atendido;
        let (tempo_gerar, visoes_quadro) = match &fonte {
            Fonte::Padrao { quadro, .. } => {
                let tempo_gerar = antes.elapsed();
                encoder
                    .enviar(quadro, numero, carimbo_us, forcar_chave)
                    .map_err(|e| e.to_string())?;
                (tempo_gerar, None)
            }
            Fonte::Sala {
                cena,
                visoes_fixas,
                largura_olho,
            } => {
                // Pose mais nova do óculos; sem ela (óculos fechado), a visão fixa.
                let recebida = pose.lock().ok().and_then(|p| p.atual(Instant::now()));
                let visoes = recebida
                    .as_ref()
                    .map_or(*visoes_fixas, cena::visoes_da_pose);
                let segundos = inicio.elapsed().as_secs_f32();
                let constantes = cena::constantes(&visoes, segundos, *largura_olho, opcoes.altura);
                let alvo = encoder.alvo_livre().map_err(|e| e.to_string())?.clone();
                cena.desenhar(&alvo, opcoes.largura, opcoes.altura, &constantes)
                    .map_err(|e| e.to_string())?;
                let tempo_gerar = antes.elapsed();
                encoder
                    .enviar_textura(numero, carimbo_us, forcar_chave)
                    .map_err(|e| e.to_string())?;
                (tempo_gerar, recebida)
            }
        };
        saida.na_gpu.push_back(NaGpu {
            numero,
            comecou: antes,
            tempo_gerar,
            visoes: visoes_quadro,
        });
    }
    // Fim: manda o que ainda estava na GPU.
    while let Some(codificado) = encoder.receber().map_err(|e| e.to_string())? {
        saida.entregar(&codificado)?;
    }
    Ok(())
}

/// De onde vem cada quadro.
#[cfg(windows)]
enum Fonte {
    /// Sala 3D desenhada na textura da vaga do encoder.
    Sala {
        cena: cena::d3d::Cena,
        /// Usadas enquanto o óculos não manda a pose.
        visoes_fixas: [cena::Visao; 2],
        largura_olho: u32,
    },
    /// Barras de teste em NV12 na CPU, copiadas para o encoder.
    Padrao {
        gerador: padrao::GeradorPadrao,
        quadro: padrao::QuadroNv12,
    },
}

/// Um quadro entregue ao encoder e ainda não mandado.
#[cfg(windows)]
struct NaGpu {
    numero: u64,
    /// Quando começou a ser gerado.
    comecou: std::time::Instant,
    tempo_gerar: std::time::Duration,
    /// Pose do óculos de onde o quadro foi desenhado (`None` na visão fixa).
    visoes: Option<bestafera_protocolo::controle::Visoes>,
}

/// Fatia e manda os quadros que saem do encoder, e soma no relatório.
#[cfg(windows)]
struct Saida<'a> {
    socket: &'a std::net::UdpSocket,
    inicio: std::time::Instant,
    medidor: &'a std::sync::Mutex<latencia::Medidor>,
    na_gpu: &'a mut std::collections::VecDeque<NaGpu>,
    relatorio: &'a mut Relatorio,
}

#[cfg(windows)]
impl Saida<'_> {
    fn entregar(&mut self, codificado: &encoder::QuadroCodificado) -> Result<(), String> {
        // Os quadros saem do encoder na ordem em que entraram; confere mesmo assim.
        let NaGpu {
            numero,
            comecou,
            tempo_gerar,
            visoes,
        } = self
            .na_gpu
            .pop_front()
            .ok_or("o encoder devolveu um quadro que não foi enviado")?;
        if numero != codificado.numero {
            return Err(format!(
                "o encoder devolveu o quadro {} fora de ordem (esperava {numero})",
                codificado.numero
            ));
        }
        // O id do quadro dá a volta em u32 de propósito (o remontador entende).
        let id = u32::try_from(numero & u64::from(u32::MAX)).unwrap_or(0);
        let datagramas = bestafera_protocolo::fatiar(
            id,
            codificado.carimbo_us,
            codificado.quadro_chave,
            &codificado.dados,
        )
        .map_err(|e| e.to_string())?;
        // A pose vai antes das fatias: quando o quadro fica completo no óculos, ela
        // já chegou (se não se perdeu; aí o óculos usa a do quadro anterior).
        if let Some(visoes) = visoes {
            let mut mensagem = Vec::with_capacity(bestafera_protocolo::controle::TAMANHO_VISOES);
            bestafera_protocolo::controle::Mensagem::VisaoQuadro {
                id_quadro: id,
                visoes,
            }
            .escrever(&mut mensagem);
            if self.socket.send(&mensagem).is_err() {
                self.relatorio.falhas_envio = self.relatorio.falhas_envio.saturating_add(1);
            }
            self.relatorio.com_pose = self.relatorio.com_pose.saturating_add(1);
        }
        for datagrama in &datagramas {
            // Erro de envio (rede caiu, receptor fechou) não derruba o servidor:
            // conta e segue; o vídeo é tempo real.
            if self.socket.send(datagrama).is_err() {
                self.relatorio.falhas_envio = self.relatorio.falhas_envio.saturating_add(1);
            }
        }
        // Hora em que a última fatia saiu: começo da etapa "rede" da latência.
        if let Ok(mut medidor) = self.medidor.lock() {
            medidor.quadro_enviado(id, codificado.carimbo_us, micros_desde(self.inicio));
        }
        self.relatorio
            .somar(codificado, tempo_gerar, comecou.elapsed());
        self.relatorio.mostrar_se_passou_um_segundo();
        Ok(())
    }
}

/// Contadores mostrados a cada segundo.
#[cfg(windows)]
struct Relatorio {
    desde: std::time::Instant,
    quadros: u32,
    bytes: usize,
    gerar: std::time::Duration,
    copia: std::time::Duration,
    gpu: std::time::Duration,
    total: std::time::Duration,
    falhas_envio: u32,
    /// Vezes em que as vagas do encoder estavam todas ocupadas (GPU atrasada).
    fila_cheia: u32,
    /// Quadros-chave forçados a pedido do óculos.
    chaves_pedidas: u32,
    /// Quadros desenhados da pose do óculos (o resto saiu da visão fixa).
    com_pose: u32,
}

#[cfg(windows)]
impl Relatorio {
    fn new(desde: std::time::Instant) -> Self {
        Self {
            desde,
            quadros: 0,
            bytes: 0,
            gerar: std::time::Duration::ZERO,
            copia: std::time::Duration::ZERO,
            gpu: std::time::Duration::ZERO,
            total: std::time::Duration::ZERO,
            falhas_envio: 0,
            fila_cheia: 0,
            chaves_pedidas: 0,
            com_pose: 0,
        }
    }

    /// Soma um quadro: tempos de gerar a imagem, copiar, GPU e o total do quadro
    /// (do começo de gerar até o último datagrama sair).
    fn somar(
        &mut self,
        codificado: &encoder::QuadroCodificado,
        gerar: std::time::Duration,
        total: std::time::Duration,
    ) {
        self.quadros = self.quadros.saturating_add(1);
        self.bytes = self.bytes.saturating_add(codificado.dados.len());
        self.gerar = self.gerar.saturating_add(gerar);
        self.copia = self.copia.saturating_add(codificado.tempo_copia);
        self.gpu = self.gpu.saturating_add(codificado.tempo_gpu);
        self.total = self.total.saturating_add(total);
    }

    fn mostrar_se_passou_um_segundo(&mut self) {
        let passou = self.desde.elapsed();
        if passou.as_secs() < 1 || self.quadros == 0 {
            return;
        }
        let segundos = passou.as_secs_f64();
        let mbps = (self.bytes as f64) * 8.0 / segundos / 1_000_000.0;
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0 / f64::from(self.quadros);
        println!(
            "{:.1} qps | {mbps:.1} Mbps | ms/quadro: gerar {:.2}, copiar {:.2}, GPU {:.2}, total {:.2} | falhas de envio {} | fila cheia {} | chaves pedidas {} | com pose {}",
            f64::from(self.quadros) / segundos,
            ms(self.gerar),
            ms(self.copia),
            ms(self.gpu),
            ms(self.total),
            self.falhas_envio,
            self.fila_cheia,
            self.chaves_pedidas,
            self.com_pose
        );
        *self = Self::new(std::time::Instant::now());
    }
}

/// Microssegundos desde `inicio` (o relógio de todos os carimbos do PC).
#[cfg(windows)]
fn micros_desde(inicio: std::time::Instant) -> u64 {
    u64::try_from(inicio.elapsed().as_micros()).unwrap_or(u64::MAX)
}

/// Thread da medição de latência: manda pings, recebe pongs e os tempos de cada
/// quadro vindos do óculos e mostra a latência a cada segundo.
///
/// Só lê o que vem do óculos: o socket está "conectado" ao destino, então o
/// sistema descarta pacotes de qualquer outro endereço antes de chegarem aqui. Para
/// sozinha quando esta estrutura cai (fim do teste ou erro).
#[cfg(windows)]
struct Medicao {
    parar: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl Medicao {
    /// Pings por segundo: dez, o bastante para acompanhar o Wi-Fi sem pesar.
    const INTERVALO_PING: std::time::Duration = std::time::Duration::from_millis(100);

    fn iniciar(
        socket: &std::net::UdpSocket,
        inicio: std::time::Instant,
        recebidos: Recebidos,
    ) -> Result<Self, String> {
        let socket = socket
            .try_clone()
            .map_err(|e| format!("não abri a medição de latência: {e}"))?;
        // Espera curta: a thread acorda a tempo de mandar os pings e o relatório.
        socket
            .set_read_timeout(Some(std::time::Duration::from_millis(10)))
            .map_err(|e| format!("não abri a medição de latência: {e}"))?;
        let parar = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let parar_thread = std::sync::Arc::clone(&parar);
        let thread = std::thread::Builder::new()
            .name("latencia".into())
            .spawn(move || medir(&socket, inicio, &recebidos, &parar_thread))
            .map_err(|e| format!("não abri a medição de latência: {e}"))?;
        Ok(Self {
            parar,
            thread: Some(thread),
        })
    }
}

#[cfg(windows)]
impl Drop for Medicao {
    fn drop(&mut self) {
        self.parar.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // Thread que caiu só perde a medição; o vídeo já terminou.
            let _ = thread.join();
        }
    }
}

/// O que a thread da medição recebe do óculos e passa ao laço do vídeo.
#[cfg(windows)]
struct Recebidos {
    medidor: std::sync::Arc<std::sync::Mutex<latencia::Medidor>>,
    /// O óculos pediu um quadro-chave.
    pedido_chave: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Pose mais nova da cabeça.
    pose: std::sync::Arc<std::sync::Mutex<pose::UltimaPose>>,
}

#[cfg(windows)]
fn medir(
    socket: &std::net::UdpSocket,
    inicio: std::time::Instant,
    recebidos: &Recebidos,
    parar: &std::sync::atomic::AtomicBool,
) {
    use bestafera_protocolo::controle::{Mensagem, TAMANHO_MAXIMO, TAMANHO_TEMPOS};
    use std::io::ErrorKind;
    use std::time::{Duration, Instant};

    let depois = |a: Instant, d: Duration| a.checked_add(d).unwrap_or(a);
    // Um byte a mais que a maior mensagem: maior que isso é recusado.
    let mut buffer = [0u8; TAMANHO_MAXIMO + 1];
    let medidor = &*recebidos.medidor;
    let mut envio = Vec::with_capacity(TAMANHO_TEMPOS);
    let mut proximo_ping = Instant::now();
    let mut proximo_relatorio = depois(Instant::now(), Duration::from_secs(1));
    // Sem nenhuma resposta do óculos neste prazo, avisa uma vez o motivo provável.
    let prazo_resposta = depois(Instant::now(), Duration::from_secs(5));
    let mut respondeu = false;
    let mut avisou = false;
    while !parar.load(std::sync::atomic::Ordering::Relaxed) {
        let agora = Instant::now();
        if agora >= proximo_ping {
            if let Ok(mut m) = medidor.lock() {
                Mensagem::Ping(m.novo_ping(micros_desde(inicio))).escrever(&mut envio);
            }
            // Falha ao mandar o ping (óculos ainda fechado) não importa: tenta de novo.
            let _ = socket.send(&envio);
            proximo_ping = depois(agora, Medicao::INTERVALO_PING);
        }
        if agora >= proximo_relatorio {
            let resumo = medidor.lock().map(|mut m| m.fechar_intervalo()).ok();
            if let Some(linha) = resumo.as_ref().and_then(latencia::Resumo::linha) {
                println!("{linha}");
            }
            proximo_relatorio = depois(agora, Duration::from_secs(1));
        }
        if !respondeu && !avisou && agora >= prazo_resposta {
            avisou = true;
            println!(
                "latência: o óculos não respondeu em 5 s. Confira se o app do óculos é o desta \
                 versão e se o Firewall do Windows deixou o bestafera-servidor.exe receber na \
                 rede privada."
            );
        }
        match socket.recv(&mut buffer) {
            Ok(tamanho) => {
                let agora_us = micros_desde(inicio);
                let mensagem = buffer.get(..tamanho).and_then(Mensagem::ler);
                respondeu |= matches!(mensagem, Some(Mensagem::Pong(_) | Mensagem::Tempos(_)));
                // A pose não passa pelo medidor (nem espera o lock dele).
                if let Some(Mensagem::Pose { sequencia, visoes }) = mensagem {
                    if let Ok(mut pose) = recebidos.pose.lock() {
                        pose.receber(sequencia, visoes, Instant::now());
                    }
                    continue;
                }
                if let Ok(mut m) = medidor.lock() {
                    match mensagem {
                        Some(Mensagem::Pong(pong)) => {
                            m.pong(pong, agora_us);
                        }
                        Some(Mensagem::Tempos(tempos)) => {
                            m.tempos(&tempos, agora_us);
                        }
                        Some(Mensagem::PedirChave(_)) => {
                            recebidos
                                .pedido_chave
                                .store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                        // Mensagens que só o PC manda, ou lixo: ignora.
                        Some(
                            Mensagem::Ping(_)
                            | Mensagem::VisaoQuadro { .. }
                            | Mensagem::Pose { .. },
                        )
                        | None => {}
                    }
                }
            }
            // Sem nada no prazo, ou o Windows avisando que o óculos ainda não abriu a
            // porta (ICMP "porta inalcançável" vira ConnectionReset no UDP).
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::ConnectionReset
                ) => {}
            // Qualquer outro erro: espera um pouco para não girar em falso.
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// Commit em que este exe foi compilado (o CI do GitHub passa `GITHUB_SHA`), para
/// saber qual versão está rodando quando há vários pacotes baixados.
#[cfg(windows)]
fn commit() -> &'static str {
    option_env!("GITHUB_SHA")
        .and_then(|sha| sha.get(..7))
        .unwrap_or("local")
}
