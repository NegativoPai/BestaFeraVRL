//! Lado do PC: corta um quadro codificado em datagramas prontos para enviar.

use crate::cabecalho::{Cabecalho, TipoPacote, flags};
use crate::{TAMANHO_MAX_CARGA, TAMANHO_MAX_DATAGRAMA, TAMANHO_MAX_QUADRO};

/// Motivo de um quadro não poder ser fatiado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErroFatiar {
    /// Quadro sem nenhum byte.
    Vazio,
    /// Quadro maior que [`TAMANHO_MAX_QUADRO`].
    Grande,
}

impl core::fmt::Display for ErroFatiar {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Vazio => write!(f, "quadro vazio"),
            Self::Grande => write!(f, "quadro maior que o permitido"),
        }
    }
}

impl std::error::Error for ErroFatiar {}

/// Corta `dados` (um quadro H.264/HEVC já codificado) em datagramas.
///
/// Todas as fatias têm exatamente [`TAMANHO_MAX_CARGA`] bytes de carga, menos a
/// última, que leva o resto. O [`Remontador`](crate::Remontador) confere isso.
///
/// # Errors
///
/// [`ErroFatiar::Vazio`] ou [`ErroFatiar::Grande`].
pub fn fatiar(
    id_quadro: u32,
    carimbo_us: u64,
    quadro_chave: bool,
    dados: &[u8],
) -> Result<Vec<Vec<u8>>, ErroFatiar> {
    if dados.is_empty() {
        return Err(ErroFatiar::Vazio);
    }
    if dados.len() > TAMANHO_MAX_QUADRO {
        return Err(ErroFatiar::Grande);
    }
    // Não falha: TAMANHO_MAX_QUADRO garante (assert em lib.rs) que cabe em u16.
    let total =
        u16::try_from(dados.len().div_ceil(TAMANHO_MAX_CARGA)).map_err(|_| ErroFatiar::Grande)?;

    let mut cabecalho = Cabecalho {
        tipo: TipoPacote::Video,
        flags: if quadro_chave { flags::QUADRO_CHAVE } else { 0 },
        indice: 0,
        total,
        id_quadro,
        carimbo_us,
    };

    let mut datagramas = Vec::with_capacity(usize::from(total));
    for (indice, carga) in dados.chunks(TAMANHO_MAX_CARGA).enumerate() {
        cabecalho.indice = u16::try_from(indice).map_err(|_| ErroFatiar::Grande)?;
        let mut datagrama = Vec::with_capacity(TAMANHO_MAX_DATAGRAMA);
        cabecalho.escrever(&mut datagrama);
        datagrama.extend_from_slice(carga);
        datagramas.push(datagrama);
    }
    Ok(datagramas)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod testes {
    use super::*;
    use crate::TAMANHO_CABECALHO;

    #[test]
    fn quadro_pequeno_vira_um_datagrama() {
        let d = fatiar(1, 2, true, b"abc").unwrap();
        assert_eq!(d.len(), 1);
        let (c, carga) = Cabecalho::ler(&d[0]).unwrap();
        assert_eq!((c.indice, c.total, c.id_quadro, c.carimbo_us), (0, 1, 1, 2));
        assert!(c.quadro_chave());
        assert_eq!(carga, b"abc");
    }

    #[test]
    fn tamanhos_das_fatias() {
        let dados = vec![7u8; TAMANHO_MAX_CARGA * 3 + 10];
        let d = fatiar(9, 0, false, &dados).unwrap();
        assert_eq!(d.len(), 4);
        for datagrama in &d[..3] {
            assert_eq!(datagrama.len(), TAMANHO_MAX_DATAGRAMA);
        }
        assert_eq!(d[3].len(), TAMANHO_CABECALHO + 10);
    }

    #[test]
    fn divisao_exata_nao_cria_fatia_vazia() {
        let d = fatiar(0, 0, false, &vec![1u8; TAMANHO_MAX_CARGA * 2]).unwrap();
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn limites() {
        assert_eq!(fatiar(0, 0, false, &[]), Err(ErroFatiar::Vazio));
        let grande = vec![0u8; TAMANHO_MAX_QUADRO + 1];
        assert_eq!(fatiar(0, 0, false, &grande), Err(ErroFatiar::Grande));
        let maximo = vec![0u8; TAMANHO_MAX_QUADRO];
        assert!(fatiar(0, 0, false, &maximo).is_ok());
    }
}
