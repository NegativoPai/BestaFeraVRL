//! Codificação de vídeo na GPU.
//!
//! Fase 1: só NVENC (NVIDIA), e só no Windows. AMD (AMF) e Intel (QSV) entram depois,
//! cada um com o seu módulo, atrás do mesmo jeito de usar.

#[cfg(windows)]
mod nvenc;

#[cfg(windows)]
pub use nvenc::{EncoderNvenc, VAGAS};

/// Codec de vídeo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// H.264 / AVC: funciona em tudo.
    H264,
    /// HEVC / H.265: melhor imagem com a mesma taxa de bits.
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

/// De onde vem a imagem de cada quadro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entrada {
    /// Imagem NV12 gerada na CPU e copiada para o encoder (imagem de teste antiga).
    Nv12Cpu,
    /// Textura RGBA desenhada na própria placa (sala 3D; na fase 3, o jogo). O
    /// NVENC lê direto da GPU, sem cópia pela CPU.
    TexturaGpu,
}

/// Configuração do encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Configuracao {
    /// Codec.
    pub codec: Codec,
    /// Largura em pixels (par).
    pub largura: u32,
    /// Altura em pixels (par).
    pub altura: u32,
    /// Quadros por segundo.
    pub fps: u32,
    /// Taxa de bits constante, em bits por segundo.
    pub bits_por_segundo: u32,
    /// De onde vem a imagem.
    pub entrada: Entrada,
}

/// Um quadro já codificado (H.264 ou HEVC em Annex B).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuadroCodificado {
    /// Bytes do quadro.
    pub dados: Vec<u8>,
    /// `true` se é quadro-chave (IDR).
    pub quadro_chave: bool,
    /// Número que o quadro recebeu ao ser enviado (os quadros saem em ordem).
    pub numero: u64,
    /// Carimbo de tempo do quadro, em microssegundos (o mesmo do envio).
    pub carimbo_us: u64,
    /// Tempo para copiar a imagem para o buffer de entrada do encoder.
    pub tempo_copia: core::time::Duration,
    /// Tempo da GPU: de entregar o quadro até os bytes ficarem prontos (inclui a
    /// espera atrás de outros quadros, se a GPU estiver atrasada).
    pub tempo_gpu: core::time::Duration,
}
