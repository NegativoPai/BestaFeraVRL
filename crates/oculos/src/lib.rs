//! App do BestaFeraVRL no óculos (Android + OpenXR).
//!
//! Fase 1 (prova de conceito): recebe o vídeo do servidor do PC pela rede local,
//! remonta os quadros com o [`bestafera_protocolo::Remontador`], decodifica no
//! decodificador de hardware do óculos (MediaCodec) e mostra numa tela plana
//! parada na frente de quem usa, a [`tela::DISTANCIA_M`] metros. Ainda sem
//! acompanhar a cabeça, sem controles e sem criptografia (fase 2): usar só na
//! rede de casa.
//!
//! O caminho da imagem não passa pela CPU: o OpenXR cria uma superfície Android
//! (`XR_KHR_android_surface_swapchain`), o MediaCodec escreve nela e o compositor
//! do óculos mostra essa superfície como uma camada plana (quad).
//!
//! Os números de cada segundo saem no log do Android (`adb logcat -s BestaFeraVRL`).
//!
//! O app também devolve ao PC, por quadro, quanto tempo ele passou em cada etapa
//! dentro do óculos ([`bestafera_protocolo::controle`]), e responde aos pings do PC.
//! Com isso o PC calcula a latência de ponta a ponta.
//!
//! Quando um quadro some, pede um quadro-chave ao PC na hora ([`pedido`]).
//!
//! Só [`chegada`], [`exibicao`], [`pedido`], [`portao`] e [`tela`] existem fora do Android, para
//! os testes rodarem no CI.

pub mod chegada;
pub mod exibicao;
pub mod pedido;
pub mod portao;
pub mod tela;

#[cfg(target_os = "android")]
mod app;
#[cfg(target_os = "android")]
mod egl;
#[cfg(target_os = "android")]
mod registro;
#[cfg(target_os = "android")]
mod video;
#[cfg(target_os = "android")]
mod xr;
