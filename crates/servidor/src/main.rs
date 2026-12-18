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
    use std::net::UdpSocket;
    use std::time::{Duration, Instant};

    use bestafera_protocolo::fatiar;
    use encoder::{Configuracao, EncoderNvenc};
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

    let periodo = Duration::from_secs(1)
        .checked_div(opcoes.fps)
        .ok_or("fps inválido")?;
    let limite = opcoes
        .segundos
        .map(|s| u64::from(s).saturating_mul(u64::from(opcoes.fps)));
    let inicio = Instant::now();
    let mut proximo_quadro = inicio;
    let mut relatorio = Relatorio::new(inicio);

    for numero in 0u64.. {
        if limite.is_some_and(|l| numero >= l) {
            break;
        }
        // Ritmo fixo: espera a hora do quadro; se atrasou, segue sem esperar.
        let agora = Instant::now();
        if proximo_quadro > agora {
            std::thread::sleep(proximo_quadro.saturating_duration_since(agora));
        }
        proximo_quadro = proximo_quadro
            .checked_add(periodo)
            .unwrap_or(proximo_quadro);

        let quadro = gerador.quadro(numero);
        let carimbo_us = u64::try_from(inicio.elapsed().as_micros()).unwrap_or(u64::MAX);
        let antes = Instant::now();
        let codificado = encoder
            .codificar(&quadro, carimbo_us, numero == 0)
            .map_err(|e| e.to_string())?;
        let tempo_codificar = antes.elapsed();
        let Some(codificado) = codificado else {
            continue;
        };

        // O id do quadro dá a volta em u32 de propósito (o remontador entende).
        let id = u32::try_from(numero & u64::from(u32::MAX)).unwrap_or(0);
        let datagramas = fatiar(id, carimbo_us, codificado.quadro_chave, &codificado.dados)
            .map_err(|e| e.to_string())?;
        for datagrama in &datagramas {
            // Erro de envio (rede caiu, receptor fechou) não derruba o servidor:
            // conta e segue; o vídeo é tempo real.
            if socket.send(datagrama).is_err() {
                relatorio.falhas_envio = relatorio.falhas_envio.saturating_add(1);
            }
        }
        relatorio.somar(codificado.dados.len(), tempo_codificar);
        relatorio.mostrar_se_passou_um_segundo();
    }
    Ok(())
}

/// Contadores mostrados a cada segundo.
#[cfg(windows)]
struct Relatorio {
    desde: std::time::Instant,
    quadros: u32,
    bytes: usize,
    codificacao: std::time::Duration,
    falhas_envio: u32,
}

#[cfg(windows)]
impl Relatorio {
    fn new(desde: std::time::Instant) -> Self {
        Self {
            desde,
            quadros: 0,
            bytes: 0,
            codificacao: std::time::Duration::ZERO,
            falhas_envio: 0,
        }
    }

    fn somar(&mut self, bytes: usize, codificacao: std::time::Duration) {
        self.quadros = self.quadros.saturating_add(1);
        self.bytes = self.bytes.saturating_add(bytes);
        self.codificacao = self.codificacao.saturating_add(codificacao);
    }

    fn mostrar_se_passou_um_segundo(&mut self) {
        let passou = self.desde.elapsed();
        if passou.as_secs() < 1 || self.quadros == 0 {
            return;
        }
        let segundos = passou.as_secs_f64();
        let mbps = (self.bytes as f64) * 8.0 / segundos / 1_000_000.0;
        let media_ms = self.codificacao.as_secs_f64() * 1000.0 / f64::from(self.quadros);
        println!(
            "{:.1} qps | {mbps:.1} Mbps | codificação {media_ms:.2} ms/quadro | falhas de envio {}",
            f64::from(self.quadros) / segundos,
            self.falhas_envio
        );
        *self = Self::new(std::time::Instant::now());
    }
}
