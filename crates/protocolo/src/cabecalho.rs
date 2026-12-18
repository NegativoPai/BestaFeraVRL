//! Cabeçalho fixo de 22 bytes que abre cada datagrama.
//!
//! Formato (todos os números em big-endian, a "ordem de rede"):
//!
//! | Bytes  | Campo        | Observação                                   |
//! |--------|--------------|----------------------------------------------|
//! | 0..2   | mágico       | sempre `"BV"`                                |
//! | 2      | versão       | [`VERSAO`]                                   |
//! | 3      | tipo         | [`TipoPacote`]                               |
//! | 4      | flags        | só bits de [`flags`]; o resto tem que ser 0  |
//! | 5      | reservado    | tem que ser 0                                |
//! | 6..8   | índice       | posição desta fatia no quadro, a partir de 0 |
//! | 8..10  | total        | número de fatias do quadro (1 a MAX_FATIAS)  |
//! | 10..14 | id do quadro | contador que dá a volta em `u32::MAX`        |
//! | 14..22 | carimbo      | tempo de captura em microssegundos           |

use crate::{MAX_FATIAS, TAMANHO_CABECALHO, TAMANHO_MAX_DATAGRAMA};

/// Bytes mágicos que identificam um datagrama do BestaFeraVRL.
pub const MAGICO: [u8; 2] = *b"BV";

/// Versão do formato. Muda sempre que o formato deixar de ser compatível.
pub const VERSAO: u8 = 1;

/// Bits do campo `flags`.
pub mod flags {
    /// O quadro é um quadro-chave (pode ser decodificado sem os anteriores).
    pub const QUADRO_CHAVE: u8 = 0b0000_0001;

    /// Todos os bits conhecidos. Qualquer outro bit ligado é recusado.
    pub const CONHECIDAS: u8 = QUADRO_CHAVE;
}

/// Tipo de conteúdo do datagrama.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipoPacote {
    /// Fatia de um quadro de vídeo codificado.
    Video,
}

impl TipoPacote {
    const fn codigo(self) -> u8 {
        match self {
            Self::Video => 1,
        }
    }

    const fn de_codigo(codigo: u8) -> Option<Self> {
        match codigo {
            1 => Some(Self::Video),
            _ => None,
        }
    }
}

/// Motivo de um datagrama ter sido recusado.
///
/// Datagrama recusado é só descartado; nenhum destes erros deve derrubar o programa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErroPacote {
    /// Menor que o cabeçalho, ou sem nenhum byte de carga.
    Curto,
    /// Maior que [`TAMANHO_MAX_DATAGRAMA`].
    Grande,
    /// Não começa com [`MAGICO`].
    MagicoInvalido,
    /// Versão diferente de [`VERSAO`].
    VersaoNaoSuportada(u8),
    /// Tipo de pacote desconhecido.
    TipoDesconhecido(u8),
    /// Flags desconhecidas ou byte reservado diferente de zero.
    CampoReservado,
    /// `total` zero, maior que [`MAX_FATIAS`] ou `indice >= total`.
    FatiaInvalida,
    /// Fatia que contradiz outras fatias do mesmo quadro já recebidas
    /// (total, flags ou carimbo diferentes, ou tamanho de fatia errado).
    Inconsistente,
}

impl core::fmt::Display for ErroPacote {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Curto => write!(f, "datagrama curto demais"),
            Self::Grande => write!(f, "datagrama maior que o permitido"),
            Self::MagicoInvalido => write!(f, "não é um datagrama do BestaFeraVRL"),
            Self::VersaoNaoSuportada(v) => write!(f, "versão do protocolo não suportada: {v}"),
            Self::TipoDesconhecido(t) => write!(f, "tipo de pacote desconhecido: {t}"),
            Self::CampoReservado => write!(f, "flags ou campo reservado com valor inválido"),
            Self::FatiaInvalida => write!(f, "índice ou total de fatias inválido"),
            Self::Inconsistente => write!(f, "fatia não bate com as outras do mesmo quadro"),
        }
    }
}

impl std::error::Error for ErroPacote {}

/// Cabeçalho já conferido de um datagrama.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cabecalho {
    /// Tipo de conteúdo.
    pub tipo: TipoPacote,
    /// Bits de [`flags`].
    pub flags: u8,
    /// Posição desta fatia no quadro, a partir de 0.
    pub indice: u16,
    /// Número de fatias do quadro.
    pub total: u16,
    /// Identificador do quadro (contador que dá a volta).
    pub id_quadro: u32,
    /// Momento da captura do quadro, em microssegundos no relógio do PC.
    pub carimbo_us: u64,
}

impl Cabecalho {
    /// Lê e confere o cabeçalho; devolve também a carga (os bytes de vídeo).
    ///
    /// # Errors
    ///
    /// Devolve [`ErroPacote`] para qualquer datagrama fora do formato.
    pub fn ler(datagrama: &[u8]) -> Result<(Self, &[u8]), ErroPacote> {
        if datagrama.len() > TAMANHO_MAX_DATAGRAMA {
            return Err(ErroPacote::Grande);
        }
        let (bytes, carga) = datagrama
            .split_first_chunk::<TAMANHO_CABECALHO>()
            .ok_or(ErroPacote::Curto)?;
        if carga.is_empty() {
            return Err(ErroPacote::Curto);
        }

        let [
            m0,
            m1,
            versao,
            tipo,
            flags,
            reservado, //
            i0,
            i1,
            t0,
            t1, //
            q0,
            q1,
            q2,
            q3, //
            c0,
            c1,
            c2,
            c3,
            c4,
            c5,
            c6,
            c7,
        ] = *bytes;

        if [m0, m1] != MAGICO {
            return Err(ErroPacote::MagicoInvalido);
        }
        if versao != VERSAO {
            return Err(ErroPacote::VersaoNaoSuportada(versao));
        }
        let tipo = TipoPacote::de_codigo(tipo).ok_or(ErroPacote::TipoDesconhecido(tipo))?;
        if flags & !flags::CONHECIDAS != 0 || reservado != 0 {
            return Err(ErroPacote::CampoReservado);
        }

        let indice = u16::from_be_bytes([i0, i1]);
        let total = u16::from_be_bytes([t0, t1]);
        if total == 0 || usize::from(total) > MAX_FATIAS || indice >= total {
            return Err(ErroPacote::FatiaInvalida);
        }

        let cabecalho = Self {
            tipo,
            flags,
            indice,
            total,
            id_quadro: u32::from_be_bytes([q0, q1, q2, q3]),
            carimbo_us: u64::from_be_bytes([c0, c1, c2, c3, c4, c5, c6, c7]),
        };
        Ok((cabecalho, carga))
    }

    /// Escreve os 22 bytes do cabeçalho no fim de `saida`.
    pub fn escrever(&self, saida: &mut Vec<u8>) {
        saida.extend_from_slice(&MAGICO);
        saida.extend_from_slice(&[VERSAO, self.tipo.codigo(), self.flags, 0]);
        saida.extend_from_slice(&self.indice.to_be_bytes());
        saida.extend_from_slice(&self.total.to_be_bytes());
        saida.extend_from_slice(&self.id_quadro.to_be_bytes());
        saida.extend_from_slice(&self.carimbo_us.to_be_bytes());
    }

    /// `true` se o quadro desta fatia é um quadro-chave.
    #[must_use]
    pub const fn quadro_chave(&self) -> bool {
        self.flags & flags::QUADRO_CHAVE != 0
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod testes {
    use super::*;

    fn exemplo() -> Cabecalho {
        Cabecalho {
            tipo: TipoPacote::Video,
            flags: flags::QUADRO_CHAVE,
            indice: 2,
            total: 5,
            id_quadro: 0xDEAD_BEEF,
            carimbo_us: 123_456_789,
        }
    }

    fn datagrama(cabecalho: &Cabecalho, carga: &[u8]) -> Vec<u8> {
        let mut saida = Vec::new();
        cabecalho.escrever(&mut saida);
        saida.extend_from_slice(carga);
        saida
    }

    #[test]
    fn ida_e_volta() {
        let d = datagrama(&exemplo(), b"video");
        assert_eq!(d.len(), TAMANHO_CABECALHO + 5);
        let (lido, carga) = Cabecalho::ler(&d).unwrap();
        assert_eq!(lido, exemplo());
        assert_eq!(carga, b"video");
        assert!(lido.quadro_chave());
    }

    #[test]
    fn recusa_curto_e_sem_carga() {
        let d = datagrama(&exemplo(), b"");
        assert_eq!(Cabecalho::ler(&d), Err(ErroPacote::Curto));
        assert_eq!(Cabecalho::ler(&d[..10]), Err(ErroPacote::Curto));
        assert_eq!(Cabecalho::ler(&[]), Err(ErroPacote::Curto));
    }

    #[test]
    fn recusa_grande() {
        let d = datagrama(&exemplo(), &[0; TAMANHO_MAX_DATAGRAMA]);
        assert_eq!(Cabecalho::ler(&d), Err(ErroPacote::Grande));
    }

    #[test]
    fn recusa_campos_errados() {
        let base = datagrama(&exemplo(), b"x");
        let casos: [(usize, u8, ErroPacote); 5] = [
            (0, b'X', ErroPacote::MagicoInvalido),
            (2, 9, ErroPacote::VersaoNaoSuportada(9)),
            (3, 7, ErroPacote::TipoDesconhecido(7)),
            (4, 0b1000_0000, ErroPacote::CampoReservado),
            (5, 1, ErroPacote::CampoReservado),
        ];
        for (posicao, valor, erro) in casos {
            let mut d = base.clone();
            d[posicao] = valor;
            assert_eq!(Cabecalho::ler(&d), Err(erro), "byte {posicao}");
        }
    }

    #[test]
    fn recusa_fatias_invalidas() {
        for (indice, total) in [(0, 0), (5, 5), (9, 5), (0, u16::MAX)] {
            let c = Cabecalho {
                indice,
                total,
                ..exemplo()
            };
            assert_eq!(
                Cabecalho::ler(&datagrama(&c, b"x")),
                Err(ErroPacote::FatiaInvalida),
                "indice {indice} total {total}"
            );
        }
    }
}
