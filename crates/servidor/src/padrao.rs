//! Imagem de teste animada em NV12, gerada no PC sem precisar de jogo nem de SteamVR.
//!
//! Oito barras de cor que andam para o lado e um quadrado branco que desce: dá para
//! ver no óculos se a imagem trava, pula quadro ou atrasa. As linhas das barras são
//! calculadas uma vez; cada quadro só copia faixas de memória (rápido o bastante
//! para 120 quadros por segundo em resolução de VR).

/// Maior lado aceito, em pixels (limite do NVENC para H.264/HEVC).
pub const LADO_MAXIMO: u32 = 8192;

/// Barras de cor (Y, U, V) em faixa limitada BT.709, 75%: branco, amarelo, ciano,
/// verde, magenta, vermelho, azul e preto.
const BARRAS: [(u8, u8, u8); 8] = [
    (180, 128, 128),
    (168, 44, 136),
    (145, 147, 44),
    (133, 63, 52),
    (63, 193, 204),
    (51, 109, 212),
    (28, 212, 120),
    (16, 128, 128),
];

/// Luma do quadrado (branco de faixa limitada).
const Y_QUADRADO: u8 = 235;

/// Um quadro NV12: plano Y (`largura * altura`) seguido do plano UV intercalado
/// (`largura * altura / 2`), sem espaço extra no fim das linhas.
pub struct QuadroNv12 {
    /// Largura em pixels (par).
    pub largura: usize,
    /// Altura em pixels (par).
    pub altura: usize,
    /// Bytes Y e depois UV.
    pub dados: Vec<u8>,
}

impl QuadroNv12 {
    /// Plano Y.
    #[must_use]
    pub fn plano_y(&self) -> &[u8] {
        self.dados.get(..self.tamanho_y()).unwrap_or_default()
    }

    /// Plano UV intercalado.
    #[must_use]
    pub fn plano_uv(&self) -> &[u8] {
        self.dados.get(self.tamanho_y()..).unwrap_or_default()
    }

    fn tamanho_y(&self) -> usize {
        self.largura.saturating_mul(self.altura)
    }
}

/// Erro de tamanho da imagem.
#[derive(Debug, PartialEq, Eq)]
pub struct TamanhoInvalido;

impl core::fmt::Display for TamanhoInvalido {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "largura e altura precisam ser pares, entre 64 e {LADO_MAXIMO}"
        )
    }
}

impl std::error::Error for TamanhoInvalido {}

/// Gera os quadros da imagem de teste.
pub struct GeradorPadrao {
    largura: usize,
    altura: usize,
    /// Uma linha Y das barras, repetida duas vezes para copiar com deslocamento.
    linha_y: Vec<u8>,
    /// Uma linha UV das barras, também repetida.
    linha_uv: Vec<u8>,
}

impl GeradorPadrao {
    /// Prepara o gerador para `largura` x `altura`.
    ///
    /// # Errors
    ///
    /// [`TamanhoInvalido`] se algum lado for ímpar, menor que 64 ou maior que [`LADO_MAXIMO`].
    pub fn new(largura: u32, altura: u32) -> Result<Self, TamanhoInvalido> {
        let valido = |lado: u32| (64..=LADO_MAXIMO).contains(&lado) && lado % 2 == 0;
        if !valido(largura) || !valido(altura) {
            return Err(TamanhoInvalido);
        }
        let largura = usize::try_from(largura).map_err(|_| TamanhoInvalido)?;
        let altura = usize::try_from(altura).map_err(|_| TamanhoInvalido)?;
        let (linha_y, linha_uv) = linhas_das_barras(largura);
        Ok(Self {
            largura,
            altura,
            linha_y,
            linha_uv,
        })
    }

    /// Gera o quadro número `n` (as barras andam 4 pixels por quadro).
    #[must_use]
    // Os índices e contas abaixo ficam dentro dos limites conferidos em `new`
    // (lados pares entre 64 e 8192), então não estouram nem saem do vetor.
    #[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
    pub fn quadro(&self, n: u64) -> QuadroNv12 {
        let (w, h) = (self.largura, self.altura);
        let mut dados = vec![0u8; w * h * 3 / 2];
        let (plano_y, plano_uv) = dados.split_at_mut(w * h);

        // Deslocamento par, para o Y e o UV andarem juntos.
        let passo = usize::try_from(n.wrapping_mul(4) % (w as u64)).unwrap_or(0) & !1;
        let fonte_y = &self.linha_y[passo..passo + w];
        let fonte_uv = &self.linha_uv[passo..passo + w];
        for linha in plano_y.chunks_exact_mut(w) {
            linha.copy_from_slice(fonte_y);
        }
        for linha in plano_uv.chunks_exact_mut(w) {
            linha.copy_from_slice(fonte_uv);
        }

        // Quadrado branco descendo na coluna da esquerda.
        let lado = (h / 8) & !1;
        let topo = usize::try_from(n.wrapping_mul(6) % ((h - lado) as u64)).unwrap_or(0);
        let esquerda = w / 16;
        for linha in plano_y.chunks_exact_mut(w).skip(topo).take(lado) {
            linha[esquerda..esquerda + lado].fill(Y_QUADRADO);
        }
        for linha in plano_uv.chunks_exact_mut(w).skip(topo / 2).take(lado / 2) {
            linha[esquerda..esquerda + lado].fill(128);
        }

        QuadroNv12 {
            largura: w,
            altura: h,
            dados,
        }
    }
}

/// Monta uma linha Y e uma UV das barras, cada uma com o dobro da largura.
// `largura` vem de `GeradorPadrao::new`, já conferida (par, 64..=8192).
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
fn linhas_das_barras(largura: usize) -> (Vec<u8>, Vec<u8>) {
    let barra = |x: usize| BARRAS[(x % largura) * BARRAS.len() / largura];
    let linha_y: Vec<u8> = (0..largura * 2).map(|x| barra(x).0).collect();
    let linha_uv: Vec<u8> = (0..largura * 2)
        .map(|x| {
            let (_, u, v) = barra(x & !1);
            if x % 2 == 0 { u } else { v }
        })
        .collect();
    (linha_y, linha_uv)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod testes {
    use super::*;

    #[test]
    fn tamanhos() {
        assert_eq!(GeradorPadrao::new(63, 64).err(), Some(TamanhoInvalido));
        assert_eq!(GeradorPadrao::new(65, 64).err(), Some(TamanhoInvalido));
        assert_eq!(GeradorPadrao::new(64, 8194).err(), Some(TamanhoInvalido));
        let g = GeradorPadrao::new(2880, 1504).unwrap();
        let q = g.quadro(0);
        assert_eq!(q.dados.len(), 2880 * 1504 * 3 / 2);
        assert_eq!(q.plano_y().len(), 2880 * 1504);
        assert_eq!(q.plano_uv().len(), 2880 * 1504 / 2);
    }

    #[test]
    fn anima_e_nunca_sai_do_vetor() {
        let g = GeradorPadrao::new(64, 64).unwrap();
        let primeiro = g.quadro(0);
        assert_ne!(primeiro.dados, g.quadro(1).dados);
        // Muitos quadros, inclusive perto de u64::MAX: nada de pânico.
        for n in (0..2000).chain(u64::MAX - 10..=u64::MAX) {
            let _ = g.quadro(n);
        }
        // Primeira barra é branca, última é preta.
        assert_eq!(primeiro.plano_y()[0], 180);
        assert_eq!(primeiro.plano_y()[63], 16);
    }
}
