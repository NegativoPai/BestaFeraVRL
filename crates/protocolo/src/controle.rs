//! Mensagens curtas de medição trocadas entre o PC e o óculos.
//!
//! Servem para medir a latência de ponta a ponta **sem acertar os relógios** dos
//! dois aparelhos: cada lado só mede intervalos no próprio relógio, e o PC junta.
//!
//! - [`Mensagem::Ping`] (PC → óculos): leva a hora do PC; o óculos devolve na hora
//!   um [`Mensagem::Pong`] com o mesmo conteúdo. O PC tira daí o tempo de ida e
//!   volta de um pacote pequeno.
//! - [`Mensagem::Tempos`] (óculos → PC): mandado logo depois de cada quadro ir para
//!   a tela, com quanto tempo o quadro passou em cada etapa dentro do óculos.
//! - [`Mensagem::PedirChave`] (óculos → PC): um quadro sumiu e a tela está parada
//!   esperando um quadro-chave; o PC manda um na hora em vez de esperar o próximo
//!   da sequência normal (até 1 s).
//!
//! Formato (big-endian, tamanho exato por tipo; qualquer outro tamanho é recusado):
//!
//! | Bytes | Campo    | Observação                                       |
//! |-------|----------|--------------------------------------------------|
//! | 0..2  | mágico   | `"BV"`, o mesmo do vídeo                         |
//! | 2     | versão   | [`VERSAO`]                                       |
//! | 3     | tipo     | 2 = ping, 3 = pong, 4 = tempos, 5 = pedir chave  |
//! | 4..   | campos   | ping/pong: 4 B sequência + 8 B hora do PC (µs)   |
//! |       |          | tempos: veja [`TemposQuadro`] (4 + 8 + 5 × 4 B)  |
//! |       |          | pedir chave: 4 B id do último quadro recebido    |
//!
//! Como no vídeo, ler nunca entra em pânico e não aloca memória.

use crate::cabecalho::{MAGICO, VERSAO};

/// Código do tipo ping no byte 3.
const TIPO_PING: u8 = 2;
/// Código do tipo pong no byte 3.
const TIPO_PONG: u8 = 3;
/// Código do tipo tempos no byte 3.
const TIPO_TEMPOS: u8 = 4;
/// Código do tipo pedir quadro-chave no byte 3.
const TIPO_PEDIR_CHAVE: u8 = 5;

/// Bytes do começo comum (mágico, versão, tipo).
const INICIO: usize = 4;

/// Tamanho exato de um ping ou pong, em bytes.
pub const TAMANHO_PING: usize = INICIO + 4 + 8;

/// Tamanho exato de uma mensagem de tempos, em bytes.
pub const TAMANHO_TEMPOS: usize = INICIO + 4 + 8 + 5 * 4;

/// Tamanho exato de um pedido de quadro-chave, em bytes.
pub const TAMANHO_PEDIR_CHAVE: usize = INICIO + 4;

/// Valor de [`TemposQuadro::exibir_us`] quando o óculos não sabe estimar a exibição.
pub const DESCONHECIDO: u32 = u32::MAX;

/// Ping ou pong: o pong devolve exatamente o que veio no ping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ping {
    /// Contador do PC, só para conferência.
    pub sequencia: u32,
    /// Hora do PC quando o ping saiu, em microssegundos.
    pub enviado_us: u64,
}

/// Tempos de um quadro dentro do óculos, todos medidos no relógio do óculos.
///
/// Cada intervalo é limitado a `u32::MAX - 1` microssegundos (mais de uma hora):
/// valor maior que isso não faz sentido para um quadro de vídeo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TemposQuadro {
    /// Identificador do quadro (o mesmo do vídeo).
    pub id_quadro: u32,
    /// Carimbo do quadro (o mesmo do vídeo), para o PC conferir que é o quadro certo.
    pub carimbo_us: u64,
    /// Da primeira fatia recebida até a última (quanto a rede levou para trazer o quadro inteiro).
    pub chegada_us: u32,
    /// Do quadro completo até ir para a tela (fila + decodificar).
    pub ate_mostrar_us: u32,
    /// Só a decodificação (entrou no decodificador até sair).
    pub decodificar_us: u32,
    /// De ir para a tela até a exibição prevista pelo OpenXR (estimativa), ou
    /// [`DESCONHECIDO`].
    pub exibir_us: u32,
    /// Do quadro completo até esta mensagem sair. O PC desconta isso do tempo de
    /// ida e volta para achar o tempo de rede.
    pub retido_us: u32,
}

/// Uma mensagem de medição já conferida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mensagem {
    /// PC → óculos.
    Ping(Ping),
    /// Óculos → PC, resposta ao ping.
    Pong(Ping),
    /// Óculos → PC, depois de cada quadro mostrado.
    Tempos(TemposQuadro),
    /// Óculos → PC: mande um quadro-chave agora. Leva o id do último quadro que
    /// chegou ao óculos (só para o registro; o PC não depende dele).
    PedirChave(u32),
}

/// `true` se o datagrama tem o começo de uma mensagem de medição (e não de vídeo).
///
/// Serve para separar os dois sem passar o datagrama pelo remontador do vídeo. Não
/// confere o resto: quem decide se é válido é [`Mensagem::ler`].
#[must_use]
pub fn e_controle(datagrama: &[u8]) -> bool {
    matches!(
        datagrama,
        [m0, m1, VERSAO, TIPO_PING | TIPO_PONG | TIPO_TEMPOS | TIPO_PEDIR_CHAVE, ..] if [*m0, *m1] == MAGICO
    )
}

impl Mensagem {
    /// Lê e confere uma mensagem. `None` para qualquer coisa fora do formato.
    #[must_use]
    pub fn ler(datagrama: &[u8]) -> Option<Self> {
        let (inicio, resto) = datagrama.split_first_chunk::<INICIO>()?;
        let [m0, m1, versao, tipo] = *inicio;
        if [m0, m1] != MAGICO || versao != VERSAO {
            return None;
        }
        match tipo {
            TIPO_PING => ler_ping(resto).map(Self::Ping),
            TIPO_PONG => ler_ping(resto).map(Self::Pong),
            TIPO_TEMPOS => ler_tempos(resto).map(Self::Tempos),
            TIPO_PEDIR_CHAVE => {
                let id: &[u8; 4] = resto.try_into().ok()?;
                Some(Self::PedirChave(u32::from_be_bytes(*id)))
            }
            _ => None,
        }
    }

    /// Escreve a mensagem inteira em `saida` (que é limpo antes).
    pub fn escrever(&self, saida: &mut Vec<u8>) {
        saida.clear();
        saida.extend_from_slice(&MAGICO);
        match self {
            Self::Ping(p) | Self::Pong(p) => {
                let tipo = if matches!(self, Self::Ping(_)) {
                    TIPO_PING
                } else {
                    TIPO_PONG
                };
                saida.extend_from_slice(&[VERSAO, tipo]);
                saida.extend_from_slice(&p.sequencia.to_be_bytes());
                saida.extend_from_slice(&p.enviado_us.to_be_bytes());
            }
            Self::Tempos(t) => {
                saida.extend_from_slice(&[VERSAO, TIPO_TEMPOS]);
                saida.extend_from_slice(&t.id_quadro.to_be_bytes());
                saida.extend_from_slice(&t.carimbo_us.to_be_bytes());
                for valor in [
                    t.chegada_us,
                    t.ate_mostrar_us,
                    t.decodificar_us,
                    t.exibir_us,
                    t.retido_us,
                ] {
                    saida.extend_from_slice(&valor.to_be_bytes());
                }
            }
            Self::PedirChave(id) => {
                saida.extend_from_slice(&[VERSAO, TIPO_PEDIR_CHAVE]);
                saida.extend_from_slice(&id.to_be_bytes());
            }
        }
    }
}

fn ler_ping(resto: &[u8]) -> Option<Ping> {
    let campos: &[u8; TAMANHO_PING - INICIO] = resto.try_into().ok()?;
    let [s0, s1, s2, s3, e0, e1, e2, e3, e4, e5, e6, e7] = *campos;
    Some(Ping {
        sequencia: u32::from_be_bytes([s0, s1, s2, s3]),
        enviado_us: u64::from_be_bytes([e0, e1, e2, e3, e4, e5, e6, e7]),
    })
}

fn ler_tempos(resto: &[u8]) -> Option<TemposQuadro> {
    let campos: &[u8; TAMANHO_TEMPOS - INICIO] = resto.try_into().ok()?;
    let (id, resto) = campos.split_first_chunk::<4>()?;
    let (carimbo, resto) = resto.split_first_chunk::<8>()?;
    let mut intervalos = [0u32; 5];
    for (valor, bytes) in intervalos.iter_mut().zip(resto.chunks_exact(4)) {
        let bytes: [u8; 4] = bytes.try_into().ok()?;
        *valor = u32::from_be_bytes(bytes);
    }
    let [
        chegada_us,
        ate_mostrar_us,
        decodificar_us,
        exibir_us,
        retido_us,
    ] = intervalos;
    // Só a exibição pode ser "desconhecida"; nos outros campos o valor é sempre medido.
    if [chegada_us, ate_mostrar_us, decodificar_us, retido_us].contains(&DESCONHECIDO) {
        return None;
    }
    Some(TemposQuadro {
        id_quadro: u32::from_be_bytes(*id),
        carimbo_us: u64::from_be_bytes(*carimbo),
        chegada_us,
        ate_mostrar_us,
        decodificar_us,
        exibir_us,
        retido_us,
    })
}

/// Converte um intervalo em microssegundos para o campo de 32 bits, limitando em
/// `u32::MAX - 1` (o máximo é reservado para [`DESCONHECIDO`]).
#[must_use]
pub fn micros_u32(micros: u128) -> u32 {
    u32::try_from(micros)
        .unwrap_or(u32::MAX)
        .min(DESCONHECIDO.saturating_sub(1))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod testes {
    use super::*;
    use crate::{Cabecalho, ErroPacote};

    fn tempos() -> TemposQuadro {
        TemposQuadro {
            id_quadro: 0xDEAD_BEEF,
            carimbo_us: 123_456_789,
            chegada_us: 1_500,
            ate_mostrar_us: 7_000,
            decodificar_us: 6_000,
            exibir_us: DESCONHECIDO,
            retido_us: 7_050,
        }
    }

    fn bytes(m: &Mensagem) -> Vec<u8> {
        let mut saida = vec![9, 9, 9];
        m.escrever(&mut saida);
        saida
    }

    #[test]
    fn ida_e_volta() {
        let ping = Ping {
            sequencia: 7,
            enviado_us: u64::MAX,
        };
        for m in [
            Mensagem::Ping(ping),
            Mensagem::Pong(ping),
            Mensagem::Tempos(tempos()),
            Mensagem::PedirChave(u32::MAX),
        ] {
            let b = bytes(&m);
            let esperado = match m {
                Mensagem::Tempos(_) => TAMANHO_TEMPOS,
                Mensagem::PedirChave(_) => TAMANHO_PEDIR_CHAVE,
                Mensagem::Ping(_) | Mensagem::Pong(_) => TAMANHO_PING,
            };
            assert_eq!(b.len(), esperado);
            assert!(e_controle(&b));
            assert_eq!(Mensagem::ler(&b), Some(m));
        }
    }

    #[test]
    fn recusa_tamanho_errado() {
        for m in [
            Mensagem::Ping(Ping {
                sequencia: 1,
                enviado_us: 2,
            }),
            Mensagem::Tempos(tempos()),
            Mensagem::PedirChave(3),
        ] {
            let b = bytes(&m);
            assert_eq!(Mensagem::ler(&b[..b.len() - 1]), None);
            let mut maior = b.clone();
            maior.push(0);
            assert_eq!(Mensagem::ler(&maior), None);
        }
        assert_eq!(Mensagem::ler(&[]), None);
        assert_eq!(Mensagem::ler(b"BV"), None);
    }

    #[test]
    fn recusa_cabecalho_errado() {
        let base = bytes(&Mensagem::Tempos(tempos()));
        for (posicao, valor) in [(0, b'X'), (2, 9), (3, 1), (3, 6)] {
            let mut b = base.clone();
            b[posicao] = valor;
            assert_eq!(Mensagem::ler(&b), None, "byte {posicao}");
        }
    }

    #[test]
    fn recusa_intervalo_desconhecido_fora_da_exibicao() {
        let mut t = tempos();
        t.chegada_us = DESCONHECIDO;
        assert_eq!(Mensagem::ler(&bytes(&Mensagem::Tempos(t))), None);
        t.chegada_us = 0;
        t.exibir_us = 5;
        assert_eq!(
            Mensagem::ler(&bytes(&Mensagem::Tempos(t))),
            Some(Mensagem::Tempos(t))
        );
    }

    #[test]
    fn video_e_controle_nao_se_confundem() {
        // Vídeo não é controle...
        let mut video = Vec::new();
        Cabecalho {
            tipo: crate::TipoPacote::Video,
            flags: 0,
            indice: 0,
            total: 1,
            id_quadro: 1,
            carimbo_us: 1,
        }
        .escrever(&mut video);
        video.push(0);
        assert!(!e_controle(&video));
        assert_eq!(Mensagem::ler(&video), None);
        // ...e controle não passa como vídeo.
        let t = bytes(&Mensagem::Tempos(tempos()));
        assert_eq!(Cabecalho::ler(&t), Err(ErroPacote::TipoDesconhecido(4)));
    }

    #[test]
    fn micros_limitados() {
        assert_eq!(micros_u32(0), 0);
        assert_eq!(micros_u32(1_000), 1_000);
        assert_eq!(micros_u32(u128::MAX), DESCONHECIDO - 1);
        assert_eq!(micros_u32(u128::from(DESCONHECIDO)), DESCONHECIDO - 1);
    }
}
