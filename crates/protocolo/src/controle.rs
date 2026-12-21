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
//! - [`Mensagem::Pose`] (óculos → PC): onde os dois olhos estão e o campo de visão
//!   de cada um, uma vez por quadro do óculos. O PC desenha a próxima imagem dessa
//!   posição.
//! - [`Mensagem::VisaoQuadro`] (PC → óculos): de que posição um quadro de vídeo foi
//!   desenhado, mandada logo antes das fatias dele. O óculos mostra o quadro com
//!   essa posição e o compositor corrige o que a cabeça andou desde então.
//!
//! Formato (big-endian, tamanho exato por tipo; qualquer outro tamanho é recusado):
//!
//! | Bytes | Campo    | Observação                                       |
//! |-------|----------|--------------------------------------------------|
//! | 0..2  | mágico   | `"BV"`, o mesmo do vídeo                         |
//! | 2     | versão   | [`VERSAO`]                                       |
//! | 3     | tipo     | 2 = ping, 3 = pong, 4 = tempos, 5 = pedir chave, |
//! |       |          | 6 = pose, 7 = visão do quadro                    |
//! | 4..   | campos   | ping/pong: 4 B sequência + 8 B hora do PC (µs)   |
//! |       |          | tempos: veja [`TemposQuadro`] (4 + 8 + 5 × 4 B)  |
//! |       |          | pedir chave: 4 B id do último quadro recebido    |
//! |       |          | pose: 4 B sequência + [`Visoes`] (88 B)          |
//! |       |          | visão do quadro: 4 B id do quadro + [`Visoes`]   |
//!
//! [`Visoes`] são dois olhos, cada um com 11 números `f32` (IEEE 754, big-endian):
//! orientação (x, y, z, w), posição (x, y, z, em metros) e os ângulos do campo de
//! visão (esquerda, direita, cima, baixo, em radianos, como no OpenXR). Número
//! não finito, quaternion longe de unitário, posição a mais de [`ALCANCE_M`] ou
//! campo de visão impossível são recusados.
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
/// Código do tipo pose no byte 3.
const TIPO_POSE: u8 = 6;
/// Código do tipo visão do quadro no byte 3.
const TIPO_VISAO_QUADRO: u8 = 7;

/// Bytes do começo comum (mágico, versão, tipo).
const INICIO: usize = 4;

/// Tamanho exato de um ping ou pong, em bytes.
pub const TAMANHO_PING: usize = INICIO + 4 + 8;

/// Tamanho exato de uma mensagem de tempos, em bytes.
pub const TAMANHO_TEMPOS: usize = INICIO + 4 + 8 + 5 * 4;

/// Tamanho exato de um pedido de quadro-chave, em bytes.
pub const TAMANHO_PEDIR_CHAVE: usize = INICIO + 4;

/// Bytes de um olho: 11 números `f32`.
const TAMANHO_OLHO: usize = 11 * 4;

/// Tamanho exato de uma pose ou de uma visão do quadro, em bytes.
pub const TAMANHO_VISOES: usize = INICIO + 4 + 2 * TAMANHO_OLHO;

/// Maior mensagem de controle, em bytes (para dimensionar o buffer de leitura).
pub const TAMANHO_MAXIMO: usize = TAMANHO_VISOES;

/// Distância máxima aceita da origem do espaço do óculos, em metros. O espaço é o
/// "LOCAL" do OpenXR (origem onde a cabeça estava ao abrir); ninguém anda 100 m.
pub const ALCANCE_M: f32 = 100.0;

/// Maior ângulo aceito de cada borda do campo de visão, em radianos (89°). A
/// tangente de 90° é infinita.
pub const ANGULO_MAXIMO: f32 = 1.553_343;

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

/// Posição e campo de visão de um olho, no espaço do óculos (convenções do
/// OpenXR: +X direita, +Y cima, -Z frente).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Olho {
    /// Orientação como quaternion (x, y, z, w), unitário.
    pub orientacao: [f32; 4],
    /// Posição em metros.
    pub posicao: [f32; 3],
    /// Ângulos das bordas em radianos: esquerda, direita, cima, baixo (esquerda e
    /// baixo negativos quando a borda fica para a esquerda ou para baixo).
    pub fov: [f32; 4],
}

impl Olho {
    /// `true` se os números fazem sentido (veja o começo do módulo).
    #[must_use]
    pub fn valido(&self) -> bool {
        let numeros = self.orientacao.iter().chain(&self.posicao).chain(&self.fov);
        if !numeros.clone().all(|n| n.is_finite()) {
            return false;
        }
        let norma2: f32 = self.orientacao.iter().map(|n| n * n).sum();
        let distancia2: f32 = self.posicao.iter().map(|n| n * n).sum();
        let [esquerda, direita, cima, baixo] = self.fov;
        (0.9..=1.1).contains(&norma2)
            && distancia2 <= ALCANCE_M * ALCANCE_M
            && self.fov.iter().all(|a| a.abs() <= ANGULO_MAXIMO)
            && esquerda < direita
            && baixo < cima
    }
}

/// Os dois olhos: 0 = esquerdo, 1 = direito.
pub type Visoes = [Olho; 2];

/// Uma mensagem de medição já conferida.
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// Óculos → PC: posição atual dos olhos. A sequência só cresce; o PC ignora
    /// pose mais velha que a última que usou.
    Pose {
        /// Contador do óculos.
        sequencia: u32,
        /// Os dois olhos.
        visoes: Visoes,
    },
    /// PC → óculos: de que posição o quadro `id_quadro` foi desenhado.
    VisaoQuadro {
        /// Identificador do quadro (o mesmo do vídeo).
        id_quadro: u32,
        /// Os dois olhos.
        visoes: Visoes,
    },
}

/// `true` se o datagrama tem o começo de uma mensagem de medição (e não de vídeo).
///
/// Serve para separar os dois sem passar o datagrama pelo remontador do vídeo. Não
/// confere o resto: quem decide se é válido é [`Mensagem::ler`].
#[must_use]
pub fn e_controle(datagrama: &[u8]) -> bool {
    matches!(
        datagrama,
        [
            m0,
            m1,
            VERSAO,
            TIPO_PING
                | TIPO_PONG
                | TIPO_TEMPOS
                | TIPO_PEDIR_CHAVE
                | TIPO_POSE
                | TIPO_VISAO_QUADRO,
            ..
        ] if [*m0, *m1] == MAGICO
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
            TIPO_POSE => {
                let (sequencia, visoes) = ler_visoes(resto)?;
                Some(Self::Pose { sequencia, visoes })
            }
            TIPO_VISAO_QUADRO => {
                let (id_quadro, visoes) = ler_visoes(resto)?;
                Some(Self::VisaoQuadro { id_quadro, visoes })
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
            Self::Pose { sequencia, visoes } => {
                saida.extend_from_slice(&[VERSAO, TIPO_POSE]);
                escrever_visoes(*sequencia, visoes, saida);
            }
            Self::VisaoQuadro { id_quadro, visoes } => {
                saida.extend_from_slice(&[VERSAO, TIPO_VISAO_QUADRO]);
                escrever_visoes(*id_quadro, visoes, saida);
            }
        }
    }
}

fn escrever_visoes(numero: u32, visoes: &Visoes, saida: &mut Vec<u8>) {
    saida.extend_from_slice(&numero.to_be_bytes());
    for olho in visoes {
        for valor in olho.orientacao.iter().chain(&olho.posicao).chain(&olho.fov) {
            saida.extend_from_slice(&valor.to_be_bytes());
        }
    }
}

fn ler_visoes(resto: &[u8]) -> Option<(u32, Visoes)> {
    let campos: &[u8; TAMANHO_VISOES - INICIO] = resto.try_into().ok()?;
    let (numero, resto) = campos.split_first_chunk::<4>()?;
    let mut valores = [0f32; 22];
    for (valor, bytes) in valores.iter_mut().zip(resto.chunks_exact(4)) {
        let bytes: [u8; 4] = bytes.try_into().ok()?;
        *valor = f32::from_be_bytes(bytes);
    }
    let olho = |v: &[f32; 11]| {
        let [qx, qy, qz, qw, px, py, pz, fe, fd, fc, fb] = *v;
        Olho {
            orientacao: [qx, qy, qz, qw],
            posicao: [px, py, pz],
            fov: [fe, fd, fc, fb],
        }
    };
    let (esquerdo, direito) = valores.split_first_chunk::<11>()?;
    let direito: &[f32; 11] = direito.try_into().ok()?;
    let visoes = [olho(esquerdo), olho(direito)];
    visoes
        .iter()
        .all(Olho::valido)
        .then_some((u32::from_be_bytes(*numero), visoes))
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

    fn visoes() -> Visoes {
        let olho = |x: f32| Olho {
            orientacao: [0.0, 0.258_819, 0.0, 0.965_926],
            posicao: [x, 0.1, -0.02],
            fov: [-0.94, 0.80, 0.84, -0.91],
        };
        [olho(-0.0315), olho(0.0315)]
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
            Mensagem::Pose {
                sequencia: 41,
                visoes: visoes(),
            },
            Mensagem::VisaoQuadro {
                id_quadro: 0xFFFF_FFFF,
                visoes: visoes(),
            },
        ] {
            let b = bytes(&m);
            let esperado = match m {
                Mensagem::Tempos(_) => TAMANHO_TEMPOS,
                Mensagem::PedirChave(_) => TAMANHO_PEDIR_CHAVE,
                Mensagem::Ping(_) | Mensagem::Pong(_) => TAMANHO_PING,
                Mensagem::Pose { .. } | Mensagem::VisaoQuadro { .. } => TAMANHO_VISOES,
            };
            assert!(b.len() <= TAMANHO_MAXIMO);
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
            Mensagem::Pose {
                sequencia: 1,
                visoes: visoes(),
            },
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
        for (posicao, valor) in [(0, b'X'), (2, 9), (3, 1), (3, 8)] {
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
    fn recusa_visao_impossivel() {
        type Estragar = fn(&mut Olho);
        let estragos: [Estragar; 8] = [
            |o| o.orientacao[0] = f32::NAN,
            |o| o.posicao[2] = f32::INFINITY,
            |o| o.orientacao = [0.0, 0.0, 0.0, 0.0],
            |o| o.orientacao = [0.0, 0.0, 0.0, 2.0],
            |o| o.posicao = [0.0, 0.0, -101.0],
            |o| o.fov[0] = -1.6,
            |o| o.fov = [0.5, -0.5, 0.8, -0.8],
            |o| o.fov = [-0.5, 0.5, -0.8, 0.8],
        ];
        for (n, estragar) in estragos.iter().enumerate() {
            for olho in 0..2 {
                let mut v = visoes();
                estragar(&mut v[olho]);
                let b = bytes(&Mensagem::VisaoQuadro {
                    id_quadro: 1,
                    visoes: v,
                });
                assert_eq!(Mensagem::ler(&b), None, "estrago {n}, olho {olho}");
            }
        }
    }

    #[test]
    fn micros_limitados() {
        assert_eq!(micros_u32(0), 0);
        assert_eq!(micros_u32(1_000), 1_000);
        assert_eq!(micros_u32(u128::MAX), DESCONHECIDO - 1);
        assert_eq!(micros_u32(u128::from(DESCONHECIDO)), DESCONHECIDO - 1);
    }
}
