//! Opções de linha de comando do servidor (sem dependências; poucas opções).

use bestafera_protocolo::endereco_local;
use core::net::SocketAddr;

use crate::encoder::Codec;

/// Texto de ajuda (`--ajuda`).
pub const AJUDA: &str = "\
bestafera-servidor: manda uma imagem de teste animada, codificada pelo NVENC, para o óculos.

Uso:
  bestafera-servidor --destino IP[:PORTA] [opções]

Opções:
  --destino IP[:PORTA]  endereço do óculos (ou do receptor de teste) na rede local.
                        Porta padrão: 9944. Endereço da internet é recusado.
  --codec h264|hevc     padrão: hevc
  --largura N           largura total, os dois olhos lado a lado (par). Padrão: 2880
  --altura N            altura (par). Padrão: 1504
  --fps N               quadros por segundo, 30 a 144. Padrão: 72
  --mbps N              taxa de bits em megabits por segundo, 1 a 200. Padrão: 30
  --segundos N          para depois de N segundos. Padrão: roda até fechar (Ctrl+C)
  --detalhe             põe ruído no quarto de baixo da imagem, para a taxa de bits
                        chegar ao --mbps e testar a rede com carga de verdade
  --ajuda               mostra este texto
";

/// Opções já conferidas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opcoes {
    /// Para onde mandar o vídeo (sempre rede local).
    pub destino: SocketAddr,
    /// Codec de vídeo.
    pub codec: Codec,
    /// Largura total em pixels.
    pub largura: u32,
    /// Altura em pixels.
    pub altura: u32,
    /// Quadros por segundo.
    pub fps: u32,
    /// Taxa de bits em bits por segundo.
    pub bits_por_segundo: u32,
    /// Duração, se pedida.
    pub segundos: Option<u32>,
    /// Imagem com ruído (taxa de bits real).
    pub detalhe: bool,
}

/// O que fazer depois de ler os argumentos.
#[derive(Debug, PartialEq, Eq)]
pub enum Pedido {
    /// Rodar com estas opções.
    Rodar(Opcoes),
    /// Só mostrar a ajuda.
    Ajuda,
}

/// Lê os argumentos (sem o nome do programa).
///
/// # Errors
///
/// Mensagem em português dizendo qual opção está errada.
pub fn ler(argumentos: impl IntoIterator<Item = String>) -> Result<Pedido, String> {
    let mut destino = None;
    let mut codec = Codec::Hevc;
    let mut largura = 2880;
    let mut altura = 1504;
    let mut fps = 72;
    let mut mbps = 30;
    let mut segundos = None;
    let mut detalhe = false;

    let mut lista = argumentos.into_iter();
    while let Some(opcao) = lista.next() {
        if opcao == "--ajuda" || opcao == "-h" || opcao == "--help" {
            return Ok(Pedido::Ajuda);
        }
        if opcao == "--detalhe" {
            detalhe = true;
            continue;
        }
        let valor = lista
            .next()
            .ok_or_else(|| format!("falta o valor de {opcao}"))?;
        match opcao.as_str() {
            "--destino" => destino = Some(ler_destino(&valor)?),
            "--codec" => {
                codec = match valor.as_str() {
                    "h264" => Codec::H264,
                    "hevc" => Codec::Hevc,
                    _ => return Err(format!("codec desconhecido: {valor} (use h264 ou hevc)")),
                }
            }
            "--largura" => largura = numero(&opcao, &valor, 64, 8192)?,
            "--altura" => altura = numero(&opcao, &valor, 64, 8192)?,
            "--fps" => fps = numero(&opcao, &valor, 30, 144)?,
            "--mbps" => mbps = numero(&opcao, &valor, 1, 200)?,
            "--segundos" => segundos = Some(numero(&opcao, &valor, 1, 86_400)?),
            _ => return Err(format!("opção desconhecida: {opcao} (veja --ajuda)")),
        }
    }

    let destino = destino.ok_or("falta --destino (veja --ajuda)")?;
    if largura % 2 != 0 || altura % 2 != 0 {
        return Err("--largura e --altura precisam ser pares".into());
    }
    Ok(Pedido::Rodar(Opcoes {
        destino,
        codec,
        largura,
        altura,
        fps,
        bits_por_segundo: mbps.saturating_mul(1_000_000),
        segundos,
        detalhe,
    }))
}

fn numero(opcao: &str, valor: &str, minimo: u32, maximo: u32) -> Result<u32, String> {
    valor
        .parse::<u32>()
        .ok()
        .filter(|n| (minimo..=maximo).contains(n))
        .ok_or_else(|| format!("{opcao} precisa ser um número de {minimo} a {maximo}"))
}

fn ler_destino(valor: &str) -> Result<SocketAddr, String> {
    // Só IP literal: nada de resolver nome (DNS poderia apontar para fora da rede local).
    let endereco: SocketAddr = match valor.parse::<SocketAddr>() {
        Ok(e) => e,
        Err(_) => match valor.parse::<core::net::IpAddr>() {
            Ok(ip) => SocketAddr::new(ip, bestafera_protocolo::PORTA_VIDEO_PADRAO),
            Err(_) => return Err(format!("--destino inválido: {valor} (use IP ou IP:PORTA)")),
        },
    };
    if !endereco_local(&endereco.ip()) {
        return Err(format!(
            "--destino {valor} não é da rede local; o BestaFeraVRL só manda vídeo dentro de casa"
        ));
    }
    if endereco.port() == 0 {
        return Err("--destino precisa de uma porta diferente de 0".into());
    }
    Ok(endereco)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod testes {
    use super::*;

    fn args(texto: &str) -> Vec<String> {
        texto.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn padroes() {
        let Pedido::Rodar(o) = ler(args("--destino 192.168.0.20")).unwrap() else {
            unreachable!()
        };
        assert_eq!(o.destino, "192.168.0.20:9944".parse().unwrap());
        assert_eq!(o.codec, Codec::Hevc);
        assert_eq!((o.largura, o.altura, o.fps), (2880, 1504, 72));
        assert_eq!(o.bits_por_segundo, 30_000_000);
        assert_eq!(o.segundos, None);
        assert!(!o.detalhe);
    }

    #[test]
    fn todas_as_opcoes() {
        let Pedido::Rodar(o) = ler(args(
            "--destino 127.0.0.1:5000 --codec h264 --largura 1920 --altura 1080 --fps 90 --mbps 50 --detalhe --segundos 10",
        ))
        .unwrap() else {
            unreachable!()
        };
        assert_eq!(o.destino.port(), 5000);
        assert_eq!(o.codec, Codec::H264);
        assert_eq!(
            (o.largura, o.altura, o.fps, o.segundos),
            (1920, 1080, 90, Some(10))
        );
        assert!(o.detalhe);
    }

    #[test]
    fn recusas() {
        for errado in [
            "",
            "--destino 8.8.8.8",
            "--destino exemplo.com:9944",
            "--destino 192.168.0.2:0",
            "--destino 192.168.0.2 --codec av1",
            "--destino 192.168.0.2 --largura 1001",
            "--destino 192.168.0.2 --fps 500",
            "--destino 192.168.0.2 --mbps",
            "--destino 192.168.0.2 --qualquer 1",
        ] {
            assert!(ler(args(errado)).is_err(), "{errado}");
        }
        assert_eq!(ler(args("--ajuda")).unwrap(), Pedido::Ajuda);
    }
}
