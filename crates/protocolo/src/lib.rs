//! Formato dos pacotes trocados entre o servidor do PC e o app do óculos.
//!
//! O pacote de **vídeo** leva cada quadro codificado (H.264 ou HEVC), fatiado em
//! datagramas UDP pequenos pelo [`fatiar`] no PC e remontado pelo [`Remontador`] no
//! óculos. As mensagens de [`controle`] (ping e tempos de cada quadro) medem a
//! latência de ponta a ponta sem precisar acertar os relógios dos dois aparelhos.
//!
//! Regras deste módulo, porque ele lê dados vindos da rede:
//! - nunca entra em pânico, seja qual for o datagrama recebido;
//! - todo tamanho e contador é conferido antes de usar;
//! - a memória usada tem teto fixo ([`TAMANHO_MAX_QUADRO`] vezes o limite de
//!   quadros em andamento do [`Remontador`]).
//!
//! O módulo [`annexb`] lê o vídeo já remontado (unidades NAL, codec, quadro-chave):
//! é usado pelo app do óculos e pelo receptor de teste.
//!
//! A criptografia (fase 2) vai envolver estes datagramas; o espaço dela já está
//! descontado em [`TAMANHO_MAX_DATAGRAMA`].

pub mod annexb;
mod cabecalho;
pub mod controle;
mod fatiador;
mod rede;
mod remontador;

pub use cabecalho::{Cabecalho, ErroPacote, MAGICO, TipoPacote, VERSAO, flags};
pub use fatiador::{ErroFatiar, fatiar};
pub use rede::{PORTA_VIDEO_PADRAO, endereco_local};
pub use remontador::{Estatisticas, LIMITE_PADRAO, QuadroCompleto, Remontador};

/// Tamanho máximo de um datagrama do protocolo, em bytes, antes da criptografia.
///
/// 1200 bytes cabem no MTU de praticamente qualquer rede local (1500) com folga para
/// os cabeçalhos IP/UDP e para o nonce e a etiqueta de autenticação que a fase 2 vai
/// acrescentar. Assim nenhum pacote é fragmentado pelo IP, o que causaria perda em dobro.
pub const TAMANHO_MAX_DATAGRAMA: usize = 1200;

/// Tamanho fixo do cabeçalho de cada datagrama, em bytes.
pub const TAMANHO_CABECALHO: usize = 22;

/// Quantos bytes de vídeo cabem em cada datagrama.
pub const TAMANHO_MAX_CARGA: usize = TAMANHO_MAX_DATAGRAMA - TAMANHO_CABECALHO;

/// Maior quadro de vídeo aceito, em bytes (8 MiB).
///
/// Um quadro-chave em 4K com bitrate alto fica bem abaixo disso. O limite existe para
/// que um pacote malicioso não faça o óculos reservar memória sem fim.
pub const TAMANHO_MAX_QUADRO: usize = 8 * 1024 * 1024;

/// Maior número de fatias que um quadro pode ter (arredondado para cima).
pub const MAX_FATIAS: usize = TAMANHO_MAX_QUADRO.div_ceil(TAMANHO_MAX_CARGA);

// Garantias conferidas pelo compilador: se alguém mudar as constantes acima
// para valores incoerentes, o build quebra em vez de o programa falhar em uso.
const _: () = assert!(TAMANHO_CABECALHO < TAMANHO_MAX_DATAGRAMA);
const _: () = assert!(MAX_FATIAS <= u16::MAX as usize);
