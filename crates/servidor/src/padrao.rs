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

    /// Quadro vazio (preto) do tamanho certo, para reaproveitar com [`Self::preencher`].
    #[must_use]
    pub fn quadro_vazio(&self) -> QuadroNv12 {
        let tamanho = self
            .largura
            .saturating_mul(self.altura)
            .saturating_mul(3)
            .saturating_div(2);
        QuadroNv12 {
            largura: self.largura,
            altura: self.altura,
            dados: vec![0u8; tamanho],
        }
    }

    /// Gera o quadro número `n` num vetor novo.
    #[cfg(test)]
    #[must_use]
    pub fn quadro(&self, n: u64) -> QuadroNv12 {
        let mut quadro = self.quadro_vazio();
        self.preencher(n, &mut quadro, false);
        quadro
    }

    /// Desenha o quadro número `n` em `destino`, sem alocar memória
    /// (as barras andam 4 pixels por quadro).
    ///
    /// Com `detalhe`, o quarto de baixo vira ruído que muda a cada quadro: imagem
    /// que não comprime, para a taxa de bits chegar ao valor pedido e testar a rede
    /// com carga de verdade (a imagem lisa comprime quase a zero).
    ///
    /// `destino` precisa ter vindo de [`Self::quadro_vazio`] deste gerador; se não
    /// tiver o tamanho certo, nada é desenhado.
    // Os índices e contas abaixo ficam dentro dos limites conferidos em `new`
    // (lados pares entre 64 e 8192) e do tamanho conferido logo no início.
    #[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
    pub fn preencher(&self, n: u64, destino: &mut QuadroNv12, detalhe: bool) {
        let (w, h) = (self.largura, self.altura);
        if destino.largura != w || destino.altura != h || destino.dados.len() != w * h * 3 / 2 {
            return;
        }
        let (plano_y, plano_uv) = destino.dados.split_at_mut(w * h);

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

        if detalhe {
            // xorshift64: rápido e sem dependência; não precisa ser criptográfico.
            let mut estado = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            for linha in plano_y.chunks_exact_mut(w).skip(h - h / 4) {
                for bloco in linha.chunks_mut(8) {
                    estado ^= estado << 13;
                    estado ^= estado >> 7;
                    estado ^= estado << 17;
                    for (byte, aleatorio) in bloco.iter_mut().zip(estado.to_le_bytes()) {
                        // Faixa limitada (16 a 235), como o resto da imagem.
                        *byte = 16 + aleatorio % 220;
                    }
                }
            }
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
        // Reaproveitar o buffer dá o mesmo resultado que um quadro novo.
        let mut reaproveitado = g.quadro_vazio();
        g.preencher(7, &mut reaproveitado, false);
        assert_eq!(reaproveitado.dados, g.quadro(7).dados);
        // Detalhe: ruído só no quarto de baixo do Y, dentro da faixa limitada.
        g.preencher(7, &mut reaproveitado, true);
        let y = reaproveitado.plano_y();
        assert_eq!(&y[..64 * 48], &g.quadro(7).plano_y()[..64 * 48]);
        assert!(y[64 * 48..].iter().all(|b| (16..=235).contains(b)));
        assert_ne!(&y[64 * 48..], &g.quadro(7).plano_y()[64 * 48..]);
        // Buffer de outro tamanho: não desenha nem entra em pânico.
        let mut errado = GeradorPadrao::new(128, 64).unwrap().quadro_vazio();
        g.preencher(1, &mut errado, true);
        assert!(errado.dados.iter().all(|b| *b == 0));
        // Primeira barra é branca, última é preta.
        assert_eq!(primeiro.plano_y()[0], 180);
        assert_eq!(primeiro.plano_y()[63], 16);
    }
}
