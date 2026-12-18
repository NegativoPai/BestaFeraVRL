//! PNG sem dependências: converte NV12 para RGB (em metade do tamanho) e grava um
//! PNG com compressão "stored" do zlib (sem compactar). Fica maior, mas é simples,
//! fácil de conferir e abre em qualquer visualizador de imagens.

/// Uma imagem NV12 com o passo (bytes por linha) de cada plano.
pub struct Nv12<'a> {
    /// Largura em pixels.
    pub largura: usize,
    /// Altura em pixels.
    pub altura: usize,
    /// Plano Y (`passo * altura` bytes, no mínimo).
    pub y: &'a [u8],
    /// Plano UV intercalado (`passo * altura / 2` bytes, no mínimo).
    pub uv: &'a [u8],
    /// Bytes por linha nos dois planos.
    pub passo: usize,
}

/// Converte para RGB com metade da largura e da altura (um pixel a cada 2x2),
/// usando BT.709 de faixa limitada. Devolve `(largura, altura, rgb)`, ou `None`
/// se os tamanhos não baterem.
// Contas em i32 com valores de 0 a 255 e coeficientes pequenos: não estouram.
// Índices conferidos pelos `get` (nada de pânico se o buffer for menor).
#[allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]
#[must_use]
pub fn nv12_para_rgb_metade(imagem: &Nv12<'_>) -> Option<(usize, usize, Vec<u8>)> {
    let (w, h) = (imagem.largura / 2, imagem.altura / 2);
    if w == 0 || h == 0 || imagem.passo < imagem.largura {
        return None;
    }
    let mut rgb = Vec::with_capacity(w.checked_mul(h)?.checked_mul(3)?);
    for linha in 0..h {
        let y_linha = imagem.y.get(linha * 2 * imagem.passo..)?;
        let uv_linha = imagem.uv.get(linha * imagem.passo..)?;
        for coluna in 0..w {
            let y = i32::from(*y_linha.get(coluna * 2)?) - 16;
            let u = i32::from(*uv_linha.get(coluna * 2)?) - 128;
            let v = i32::from(*uv_linha.get(coluna * 2 + 1)?) - 128;
            // BT.709 limitada, em ponto fixo (x 1024, arredondado).
            let c = 1192 * y;
            let r = (c + 1836 * v + 512) >> 10;
            let g = (c - 218 * u - 546 * v + 512) >> 10;
            let b = (c + 2163 * u + 512) >> 10;
            rgb.extend([r, g, b].map(|x| x.clamp(0, 255) as u8));
        }
    }
    Some((w, h, rgb))
}

/// Monta um arquivo PNG RGB de 8 bits.
// Tamanhos vêm de uma imagem que já está na memória: cabem em u32 e não estouram.
#[allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]
#[must_use]
pub fn png_rgb(largura: usize, altura: usize, rgb: &[u8]) -> Option<Vec<u8>> {
    let linha = largura.checked_mul(3)?;
    if rgb.len() != linha.checked_mul(altura)? || largura == 0 || altura == 0 {
        return None;
    }
    let (w32, h32) = (u32::try_from(largura).ok()?, u32::try_from(altura).ok()?);

    // Dados crus: cada linha começa com o filtro 0 (nenhum).
    let mut crus = Vec::with_capacity((linha + 1) * altura);
    for l in rgb.chunks_exact(linha) {
        crus.push(0);
        crus.extend_from_slice(l);
    }

    // zlib com blocos "stored" de até 65535 bytes.
    let mut zlib = vec![0x78, 0x01];
    let mut blocos = crus.chunks(65_535).peekable();
    while let Some(bloco) = blocos.next() {
        let ultimo = u8::from(blocos.peek().is_none());
        let n = bloco.len() as u16;
        zlib.push(ultimo);
        zlib.extend_from_slice(&n.to_le_bytes());
        zlib.extend_from_slice(&(!n).to_le_bytes());
        zlib.extend_from_slice(bloco);
    }
    zlib.extend_from_slice(&adler32(&crus).to_be_bytes());

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w32.to_be_bytes());
    ihdr.extend_from_slice(&h32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8 bits, RGB, sem entrelaçamento

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    pedaco(&mut png, *b"IHDR", &ihdr)?;
    pedaco(&mut png, *b"IDAT", &zlib)?;
    pedaco(&mut png, *b"IEND", &[])?;
    Some(png)
}

fn pedaco(saida: &mut Vec<u8>, tipo: [u8; 4], dados: &[u8]) -> Option<()> {
    saida.extend_from_slice(&u32::try_from(dados.len()).ok()?.to_be_bytes());
    let inicio = saida.len();
    saida.extend_from_slice(&tipo);
    saida.extend_from_slice(dados);
    let crc = crc32(saida.get(inicio..)?);
    saida.extend_from_slice(&crc.to_be_bytes());
    Some(())
}

fn crc32(dados: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in dados {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mascara = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mascara);
        }
    }
    !crc
}

fn adler32(dados: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for byte in dados {
        a = a.wrapping_add(u32::from(*byte)) % 65_521;
        b = b.wrapping_add(a) % 65_521;
    }
    (b << 16) | a
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod testes {
    use super::*;

    #[test]
    fn crc_e_adler_conhecidos() {
        // Valores de referência do "123456789".
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn png_valido() {
        let rgb = vec![200u8; 300 * 250 * 3];
        let png = png_rgb(300, 250, &rgb).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
        assert!(png_rgb(0, 1, &[]).is_none());
        assert!(png_rgb(2, 2, &[0; 5]).is_none());
    }

    #[test]
    fn cores_basicas() {
        // 4x2: metade esquerda branca (Y 235), direita preta (Y 16), cinza neutro.
        let y = [235, 235, 16, 16, 235, 235, 16, 16];
        let uv = [128, 128, 128, 128];
        let (w, h, rgb) = nv12_para_rgb_metade(&Nv12 {
            largura: 4,
            altura: 2,
            y: &y,
            uv: &uv,
            passo: 4,
        })
        .unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(rgb, [255, 255, 255, 0, 0, 0]);
        // Buffer menor que o anunciado: None, sem pânico.
        assert!(
            nv12_para_rgb_metade(&Nv12 {
                largura: 4,
                altura: 4,
                y: &y,
                uv: &uv,
                passo: 4
            })
            .is_none()
        );
    }
}
