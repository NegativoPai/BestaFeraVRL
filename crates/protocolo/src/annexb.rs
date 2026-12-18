//! Conferência do vídeo puro (Annex B) sem decodificar: acha as unidades NAL,
//! descobre o codec e conta parâmetros e quadros-chave. Roda em qualquer sistema.

/// Codec descoberto pelo conteúdo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// H.264 / AVC.
    H264,
    /// HEVC / H.265.
    Hevc,
}

impl core::fmt::Display for Codec {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::H264 => "H.264",
            Self::Hevc => "HEVC",
        })
    }
}

/// Divide um trecho Annex B nas unidades NAL (sem o código de início `00 00 01`).
pub fn unidades_nal(dados: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut resto = dados;
    core::iter::from_fn(move || {
        loop {
            let inicio = achar_codigo_inicio(resto)?;
            let depois = resto.get(inicio.saturating_add(3)..)?;
            let fim = achar_codigo_inicio(depois).unwrap_or(depois.len());
            let nal = depois.get(..fim)?;
            resto = depois.get(fim..).unwrap_or_default();
            // Tira o zero que sobra do código de 4 bytes (00 00 00 01) do próximo.
            let nal = nal.strip_suffix(&[0]).unwrap_or(nal);
            if !nal.is_empty() {
                return Some(nal);
            }
        }
    })
}

fn achar_codigo_inicio(dados: &[u8]) -> Option<usize> {
    dados.windows(3).position(|j| j == [0, 0, 1])
}

/// Tipo da NAL HEVC (bits 1..6 do primeiro byte).
fn tipo_hevc(nal: &[u8]) -> Option<u8> {
    nal.first().map(|b| (b >> 1) & 0x3F)
}

/// Tipo da NAL H.264 (5 bits de baixo do primeiro byte).
fn tipo_h264(nal: &[u8]) -> Option<u8> {
    nal.first().map(|b| b & 0x1F)
}

/// Descobre o codec por um quadro-chave: HEVC começa com VPS (tipo 32),
/// H.264 com SPS (tipo 7).
#[must_use]
pub fn detectar_codec(quadro_chave: &[u8]) -> Option<Codec> {
    let primeira = unidades_nal(quadro_chave).next()?;
    // Byte 0x40 = VPS do HEVC; no H.264 seria o tipo 0, que não existe.
    if tipo_hevc(primeira) == Some(32) && primeira.get(1) == Some(&1) {
        Some(Codec::Hevc)
    } else if tipo_h264(primeira) == Some(7) {
        Some(Codec::H264)
    } else {
        None
    }
}

/// Resumo da conferência de um quadro.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Conferencia {
    /// Tem os parâmetros (VPS/SPS/PPS no HEVC, SPS/PPS no H.264).
    pub tem_parametros: bool,
    /// Tem fatia de quadro-chave (IDR).
    pub tem_idr: bool,
    /// Número de unidades NAL.
    pub nals: usize,
}

/// Confere um quadro já remontado.
#[must_use]
pub fn conferir(codec: Codec, quadro: &[u8]) -> Conferencia {
    let mut c = Conferencia::default();
    let (mut vps, mut sps, mut pps) = (codec == Codec::H264, false, false);
    for nal in unidades_nal(quadro) {
        c.nals = c.nals.saturating_add(1);
        match codec {
            Codec::Hevc => match tipo_hevc(nal) {
                Some(32) => vps = true,
                Some(33) => sps = true,
                Some(34) => pps = true,
                Some(19 | 20) => c.tem_idr = true,
                _ => {}
            },
            Codec::H264 => match tipo_h264(nal) {
                Some(7) => sps = true,
                Some(8) => pps = true,
                Some(5) => c.tem_idr = true,
                _ => {}
            },
        }
    }
    c.tem_parametros = vps && sps && pps;
    c
}

#[cfg(test)]
mod testes {
    use super::*;

    const HEVC_CHAVE: &[u8] = &[
        0, 0, 0, 1, 0x40, 0x01, 0xAA, // VPS
        0, 0, 0, 1, 0x42, 0x01, 0xBB, // SPS
        0, 0, 0, 1, 0x44, 0x01, 0xCC, // PPS
        0, 0, 1, 0x26, 0x01, 0xDD, 0xEE, // IDR_W_RADL (19)
    ];
    const H264_CHAVE: &[u8] = &[
        0, 0, 0, 1, 0x67, 0x64, 0x00, // SPS
        0, 0, 0, 1, 0x68, 0xEE, // PPS
        0, 0, 0, 1, 0x65, 0x88, 0x84, // IDR
    ];

    #[test]
    fn divide_nals() {
        let nals: Vec<&[u8]> = unidades_nal(HEVC_CHAVE).collect();
        assert_eq!(nals.len(), 4);
        assert_eq!(nals.first().copied(), Some(&[0x40, 0x01, 0xAA][..]));
        assert_eq!(nals.last().copied(), Some(&[0x26, 0x01, 0xDD, 0xEE][..]));
        assert_eq!(unidades_nal(&[]).count(), 0);
        assert_eq!(unidades_nal(&[1, 2, 3]).count(), 0);
        assert_eq!(unidades_nal(&[0, 0, 1]).count(), 0);
    }

    #[test]
    fn detecta_e_confere() {
        assert_eq!(detectar_codec(HEVC_CHAVE), Some(Codec::Hevc));
        assert_eq!(detectar_codec(H264_CHAVE), Some(Codec::H264));
        assert_eq!(detectar_codec(&[0, 0, 1, 0x41, 0]), None);
        let c = conferir(Codec::Hevc, HEVC_CHAVE);
        assert!(c.tem_parametros && c.tem_idr);
        assert_eq!(c.nals, 4);
        let c = conferir(Codec::H264, H264_CHAVE);
        assert!(c.tem_parametros && c.tem_idr);
        // Quadro P do H.264: sem parâmetros e sem IDR.
        let c = conferir(Codec::H264, &[0, 0, 1, 0x41, 0x9A]);
        assert!(!c.tem_parametros && !c.tem_idr);
    }

    #[test]
    fn lixo_nao_derruba() {
        let mut estado: u32 = 12345;
        for _ in 0..2000 {
            let dados: Vec<u8> = (0..64)
                .map(|_| {
                    estado ^= estado << 13;
                    estado ^= estado >> 17;
                    estado ^= estado << 5;
                    (estado % 3) as u8
                })
                .collect();
            let _ = detectar_codec(&dados);
            let _ = conferir(Codec::Hevc, &dados);
        }
    }
}
