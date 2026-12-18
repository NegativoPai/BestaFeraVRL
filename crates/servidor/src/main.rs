//! Servidor do BestaFeraVRL no PC.
//!
//! Fase 1 (prova de conceito): gera uma imagem de teste animada, codifica no NVENC,
//! fatia com o protocolo e manda por UDP para o óculos (ou para o `bestafera-receptor-teste`).
//! Mostra a cada segundo quantos quadros saíram, a taxa real e o tempo de codificação.
//! Ainda sem criptografia (fase 2): usar só na rede de casa.

mod argumentos;
// Fora do Windows o encoder não existe; os módulos continuam compilando e testados.
#[cfg_attr(not(windows), allow(dead_code))]
mod encoder;
#[cfg_attr(not(windows), allow(dead_code))]
mod padrao;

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

    use encoder::{Configuracao, EncoderNvenc, VAGAS};
    use padrao::GeradorPadrao;

    let gerador = GeradorPadrao::new(opcoes.largura, opcoes.altura).map_err(|e| e.to_string())?;
    let mut encoder = EncoderNvenc::new(Configuracao {
        codec: opcoes.codec,
        largura: opcoes.largura,
        altura: opcoes.altura,
        fps: opcoes.fps,
        bits_por_segundo: opcoes.bits_por_segundo,
    })
    .map_err(|e| e.to_string())?;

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

    println!(
        "Mandando {} {}x{} a {} qps, {} Mbps para {} (Ctrl+C para parar)",
        opcoes.codec,
        opcoes.largura,
        opcoes.altura,
        opcoes.fps,
        opcoes.bits_por_segundo / 1_000_000,
        opcoes.destino
    );
    if encoder.assincrono() {
        println!("Encoder: assíncrono, até {VAGAS} quadros na GPU ao mesmo tempo");
    } else {
        println!("Encoder: síncrono (o driver não tem o modo assíncrono)");
    }

    let periodo = Duration::from_secs(1)
        .checked_div(opcoes.fps)
        .ok_or("fps inválido")?;
    let inicio = Instant::now();
    // Prazo pelo relógio (não por número de quadros): se o PC não der conta do
    // fps pedido, o teste ainda dura o tempo pedido.
    let fim = opcoes
        .segundos
        .and_then(|s| inicio.checked_add(Duration::from_secs(u64::from(s))));
    let mut proximo_quadro = inicio;
    let mut relatorio = Relatorio::new(inicio);
    // Um buffer só, reaproveitado: nada de alocar 6 MB por quadro. Pode ser reescrito
    // logo depois do `enviar`, que já copiou a imagem para a GPU.
    let mut quadro = gerador.quadro_vazio();
    // Quando cada quadro na GPU começou a ser gerado e quanto levou (para o relatório).
    let mut na_gpu: VecDeque<(u64, Instant, Duration)> = VecDeque::with_capacity(VAGAS);
    let mut saida = Saida {
        socket: &socket,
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
        gerador.preencher(numero, &mut quadro, opcoes.detalhe);
        let tempo_gerar = antes.elapsed();
        let carimbo_us = u64::try_from(inicio.elapsed().as_micros()).unwrap_or(u64::MAX);
        encoder
            .enviar(&quadro, numero, carimbo_us, numero == 0)
            .map_err(|e| e.to_string())?;
        saida.na_gpu.push_back((numero, antes, tempo_gerar));
    }
    // Fim: manda o que ainda estava na GPU.
    while let Some(codificado) = encoder.receber().map_err(|e| e.to_string())? {
        saida.entregar(&codificado)?;
    }
    Ok(())
}

/// Fatia e manda os quadros que saem do encoder, e soma no relatório.
#[cfg(windows)]
struct Saida<'a> {
    socket: &'a std::net::UdpSocket,
    na_gpu: &'a mut std::collections::VecDeque<(u64, std::time::Instant, std::time::Duration)>,
    relatorio: &'a mut Relatorio,
}

#[cfg(windows)]
impl Saida<'_> {
    fn entregar(&mut self, codificado: &encoder::QuadroCodificado) -> Result<(), String> {
        // Os quadros saem do encoder na ordem em que entraram; confere mesmo assim.
        let (numero, comecou, tempo_gerar) = self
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
        for datagrama in &datagramas {
            // Erro de envio (rede caiu, receptor fechou) não derruba o servidor:
            // conta e segue; o vídeo é tempo real.
            if self.socket.send(datagrama).is_err() {
                self.relatorio.falhas_envio = self.relatorio.falhas_envio.saturating_add(1);
            }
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
            "{:.1} qps | {mbps:.1} Mbps | ms/quadro: gerar {:.2}, copiar {:.2}, GPU {:.2}, total {:.2} | falhas de envio {} | fila cheia {}",
            f64::from(self.quadros) / segundos,
            ms(self.gerar),
            ms(self.copia),
            ms(self.gpu),
            ms(self.total),
            self.falhas_envio,
            self.fila_cheia
        );
        *self = Self::new(std::time::Instant::now());
    }
}
