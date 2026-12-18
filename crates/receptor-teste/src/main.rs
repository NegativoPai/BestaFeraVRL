//! Receptor de teste do BestaFeraVRL.
//!
//! Faz o papel do óculos para testar o servidor sem ele: recebe os datagramas,
//! remonta os quadros com o mesmo `Remontador` do app e grava o vídeo puro
//! (H.264 ou HEVC em Annex B) num arquivo que abre no VLC ou no ffplay.
//! Mostra a cada segundo quadros recebidos, perdidos e a taxa.
//!
//! No fim, confere a estrutura do vídeo (parâmetros e quadros-chave) e, no Windows,
//! decodifica o último quadro-chave com o decodificador do próprio Windows e salva
//! como PNG ao lado do vídeo, para abrir no visualizador de fotos.
//!
//! Segurança: só aceita pacotes da rede local (e, se pedido, de um IP só), nunca
//! sobrescreve um arquivo que já existe e tem teto de memória e de tamanho do arquivo.

use bestafera_protocolo::annexb;
#[cfg(windows)]
mod decodificar;
#[cfg_attr(not(windows), allow(dead_code))]
mod png;

use std::fs::OpenOptions;
use std::io::Write;
use std::net::{IpAddr, UdpSocket};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use bestafera_protocolo::{PORTA_VIDEO_PADRAO, Remontador, TAMANHO_MAX_DATAGRAMA, endereco_local};

const AJUDA: &str = "\
bestafera-receptor-teste: recebe o vídeo do bestafera-servidor e grava num arquivo.

Uso:
  bestafera-receptor-teste --saida ARQUIVO [opções]

Opções:
  --saida ARQUIVO   arquivo novo para o vídeo (ex.: teste.hevc). Nunca sobrescreve.
  --porta N         porta UDP. Padrão: 9944
  --origem IP       só aceita pacotes deste IP (o PC do servidor)
  --segundos N      para depois de N segundos. Padrão: 30
  --ajuda           mostra este texto
";

/// Maior arquivo gravado: 4 GiB.
const TAMANHO_MAX_ARQUIVO: u64 = 4 * 1024 * 1024 * 1024;

struct Opcoes {
    saida: PathBuf,
    porta: u16,
    origem: Option<IpAddr>,
    segundos: u64,
}

fn ler_opcoes(argumentos: impl IntoIterator<Item = String>) -> Result<Option<Opcoes>, String> {
    let mut saida = None;
    let mut porta = PORTA_VIDEO_PADRAO;
    let mut origem = None;
    let mut segundos = 30;
    let mut lista = argumentos.into_iter();
    while let Some(opcao) = lista.next() {
        if opcao == "--ajuda" || opcao == "-h" || opcao == "--help" {
            return Ok(None);
        }
        let valor = lista
            .next()
            .ok_or_else(|| format!("falta o valor de {opcao}"))?;
        match opcao.as_str() {
            "--saida" => saida = Some(PathBuf::from(valor)),
            "--porta" => {
                porta = valor
                    .parse()
                    .ok()
                    .filter(|p| *p != 0)
                    .ok_or("--porta precisa ser um número de 1 a 65535")?;
            }
            "--origem" => {
                let ip: IpAddr = valor
                    .parse()
                    .map_err(|_| format!("--origem inválida: {valor}"))?;
                if !endereco_local(&ip) {
                    return Err(format!("--origem {valor} não é da rede local"));
                }
                origem = Some(ip);
            }
            "--segundos" => {
                segundos = valor
                    .parse()
                    .ok()
                    .filter(|s| (1..=86_400).contains(s))
                    .ok_or("--segundos precisa ser um número de 1 a 86400")?;
            }
            _ => return Err(format!("opção desconhecida: {opcao} (veja --ajuda)")),
        }
    }
    let saida = saida.ok_or("falta --saida (veja --ajuda)")?;
    Ok(Some(Opcoes {
        saida,
        porta,
        origem,
        segundos,
    }))
}

fn main() -> ExitCode {
    match ler_opcoes(std::env::args().skip(1)) {
        Ok(None) => {
            print!("{AJUDA}");
            ExitCode::SUCCESS
        }
        Ok(Some(opcoes)) => match receber(&opcoes) {
            Ok(()) => ExitCode::SUCCESS,
            Err(erro) => {
                eprintln!("erro: {erro}");
                ExitCode::FAILURE
            }
        },
        Err(erro) => {
            eprintln!("erro: {erro}");
            ExitCode::FAILURE
        }
    }
}

fn receber(opcoes: &Opcoes) -> Result<(), String> {
    // create_new: se o arquivo já existe, para aqui em vez de apagar o que havia.
    let mut arquivo = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&opcoes.saida)
        .map_err(|e| format!("não criei {}: {e}", opcoes.saida.display()))?;

    let socket = UdpSocket::bind(("0.0.0.0", opcoes.porta))
        .map_err(|e| format!("não abri a porta UDP {}: {e}", opcoes.porta))?;
    socket
        .set_read_timeout(Some(Duration::from_millis(500)))
        .map_err(|e| e.to_string())?;
    println!(
        "[receptor] Esperando vídeo na porta {} por {} s, gravando em {}",
        opcoes.porta,
        opcoes.segundos,
        opcoes.saida.display()
    );

    let mut remontador = Remontador::default();
    // Um byte a mais que o máximo: datagrama maior chega truncado e é recusado.
    let mut buffer = vec![0u8; TAMANHO_MAX_DATAGRAMA.saturating_add(1)];
    let fim = Instant::now()
        .checked_add(Duration::from_secs(opcoes.segundos))
        .ok_or("--segundos grande demais")?;
    let mut gravado: u64 = 0;
    let mut ignorados: u64 = 0;
    let mut ultimo_relatorio = Instant::now();
    let mut bytes_no_segundo: usize = 0;
    let mut conferencia = Conferencia::default();

    while Instant::now() < fim {
        let (tamanho, de) = match socket.recv_from(&mut buffer) {
            Ok(r) => r,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            // No Windows, um "porta inalcançável" de antes vira erro aqui: ignora.
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
            Err(e) => return Err(format!("erro ao receber: {e}")),
        };
        let permitido = endereco_local(&de.ip()) && opcoes.origem.is_none_or(|o| o == de.ip());
        if !permitido {
            ignorados = ignorados.saturating_add(1);
            continue;
        }
        let Some(datagrama) = buffer.get(..tamanho) else {
            continue;
        };
        // Pings da medição de latência: só o app do óculos responde; aqui são
        // ignorados (e não contam como datagrama recusado).
        if bestafera_protocolo::controle::e_controle(datagrama) {
            continue;
        }
        bytes_no_segundo = bytes_no_segundo.saturating_add(tamanho);
        if let Ok(Some(quadro)) = remontador.receber(datagrama) {
            let novo_total =
                gravado.saturating_add(u64::try_from(quadro.dados.len()).unwrap_or(u64::MAX));
            if novo_total > TAMANHO_MAX_ARQUIVO {
                println!("[receptor] Arquivo chegou a 4 GiB; parando.");
                break;
            }
            arquivo
                .write_all(&quadro.dados)
                .map_err(|e| format!("erro ao gravar: {e}"))?;
            gravado = novo_total;
            conferencia.anotar(&quadro.dados, quadro.quadro_chave);
        }

        if ultimo_relatorio.elapsed() >= Duration::from_secs(1) {
            let e = remontador.estatisticas();
            let segundos = ultimo_relatorio.elapsed().as_secs_f64();
            println!(
                "[receptor] quadros {} | perdidos {} | duplicados {} | atrasados {} | recusados {} | de fora {} | {:.1} Mbps",
                e.quadros_entregues,
                e.quadros_perdidos,
                e.fatias_duplicadas,
                e.fatias_atrasadas,
                e.datagramas_recusados,
                ignorados,
                (bytes_no_segundo as f64) * 8.0 / segundos / 1_000_000.0
            );
            bytes_no_segundo = 0;
            ultimo_relatorio = Instant::now();
        }
    }
    arquivo.flush().map_err(|e| e.to_string())?;
    conferencia.mostrar();
    conferencia.salvar_png(&opcoes.saida);
    let e = remontador.estatisticas();
    println!(
        "[receptor] Fim: {} quadros recebidos, {} perdidos, {} fatias duplicadas, {} atrasadas, {} datagramas recusados, {} de fora. {} bytes gravados em {}",
        e.quadros_entregues,
        e.quadros_perdidos,
        e.fatias_duplicadas,
        e.fatias_atrasadas,
        e.datagramas_recusados,
        ignorados,
        gravado,
        opcoes.saida.display()
    );
    Ok(())
}

/// Conferência do vídeo recebido: codec, parâmetros e o último quadro-chave.
#[derive(Default)]
struct Conferencia {
    codec: Option<annexb::Codec>,
    quadros_chave: u32,
    chaves_sem_parametros: u32,
    ultimo_quadro_chave: Vec<u8>,
}

impl Conferencia {
    fn anotar(&mut self, dados: &[u8], quadro_chave: bool) {
        if !quadro_chave {
            return;
        }
        if self.codec.is_none() {
            self.codec = annexb::detectar_codec(dados);
        }
        let Some(codec) = self.codec else {
            return;
        };
        self.quadros_chave = self.quadros_chave.saturating_add(1);
        let c = annexb::conferir(codec, dados);
        if c.tem_parametros && c.tem_idr {
            self.ultimo_quadro_chave.clear();
            self.ultimo_quadro_chave.extend_from_slice(dados);
        } else {
            self.chaves_sem_parametros = self.chaves_sem_parametros.saturating_add(1);
        }
    }

    fn mostrar(&self) {
        match self.codec {
            None => println!("[receptor] Conferência: nenhum quadro-chave reconhecível chegou."),
            Some(codec) => println!(
                "[receptor] Conferência: {codec}, {} quadros-chave, {} sem parâmetros ou sem IDR{}",
                self.quadros_chave,
                self.chaves_sem_parametros,
                if self.chaves_sem_parametros == 0 {
                    " (ok)"
                } else {
                    " (PROBLEMA)"
                }
            ),
        }
    }

    #[cfg(not(windows))]
    #[allow(clippy::unused_self)]
    fn salvar_png(&self, _video: &std::path::Path) {
        println!("[receptor] O PNG do quadro só é gerado no Windows.");
    }

    #[cfg(windows)]
    fn salvar_png(&self, video: &std::path::Path) {
        let Some(codec) = self.codec else {
            return;
        };
        if self.ultimo_quadro_chave.is_empty() {
            return;
        }
        let caminho = video.with_extension(format!(
            "{}.png",
            video
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("video")
        ));
        match gerar_png(codec, &self.ultimo_quadro_chave).and_then(|bytes| {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&caminho)
                .and_then(|mut f| f.write_all(&bytes))
                .map_err(|e| format!("não gravei {}: {e}", caminho.display()))
        }) {
            Ok(()) => println!(
                "[receptor] Imagem do último quadro-chave: {}",
                caminho.display()
            ),
            Err(erro) => println!("[receptor] Não gerei o PNG: {erro}"),
        }
    }
}

#[cfg(windows)]
fn gerar_png(codec: annexb::Codec, quadro: &[u8]) -> Result<Vec<u8>, String> {
    let imagem = decodificar::decodificar_quadro_chave(codec, quadro)?;
    let inicio_uv = imagem
        .passo
        .checked_mul(imagem.linhas_buffer)
        .ok_or("tamanho inválido")?;
    let (y, uv) = imagem
        .dados
        .split_at_checked(inicio_uv)
        .ok_or("imagem decodificada menor que o esperado")?;
    let (w, h, rgb) = png::nv12_para_rgb_metade(&png::Nv12 {
        largura: imagem.largura,
        altura: imagem.altura,
        y,
        uv,
        passo: imagem.passo,
    })
    .ok_or("não converti a imagem para RGB")?;
    png::png_rgb(w, h, &rgb).ok_or_else(|| "não montei o PNG".to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod testes {
    use super::*;

    fn args(texto: &str) -> Vec<String> {
        texto.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn opcoes() {
        let o = ler_opcoes(args("--saida a.hevc --porta 5000 --origem 192.168.0.2"))
            .unwrap()
            .unwrap();
        assert_eq!(o.porta, 5000);
        assert_eq!(o.segundos, 30);
        assert!(o.origem.is_some());
        for errado in [
            "",
            "--saida a --porta 0",
            "--saida a --origem 8.8.8.8",
            "--saida a --segundos 0",
            "--saida a --x 1",
        ] {
            assert!(ler_opcoes(args(errado)).is_err(), "{errado}");
        }
        assert!(ler_opcoes(args("--ajuda")).unwrap().is_none());
    }
}
