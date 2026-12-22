//! Tamanho do vídeo e posição da tela plana, usada quando o PC não manda a pose
//! de cada quadro (imagem de teste antiga).
//!
//! Fase 1: a tela fica parada no espaço, na frente de onde a cabeça estava quando o
//! app abriu (espaço "LOCAL" do OpenXR). Se ela ficar torta ou atrás, segurar o
//! botão do menu do controle direito recentraliza a visão.

/// Largura do vídeo que o servidor manda por padrão (pixels).
///
/// Fase 1: o servidor ainda não avisa o tamanho; o decodificador lê o tamanho real
/// do próprio vídeo, e este valor só reserva a memória. Na fase 2 vem no aperto de mão.
pub const LARGURA_VIDEO: u32 = 2880;

/// Altura do vídeo que o servidor manda por padrão (pixels).
pub const ALTURA_VIDEO: u32 = 1504;

/// Distância da tela até os olhos, em metros.
pub const DISTANCIA_M: f32 = 1.6;

/// Largura da tela, em metros (a 1,6 m, parece uma TV de uns 75 polegadas a 2 m).
pub const LARGURA_M: f32 = 1.6;

/// Altura da tela em metros, mantendo a proporção do vídeo.
///
/// `None` se o tamanho do vídeo for zero.
#[must_use]
pub fn altura_m(largura_px: u32, altura_px: u32, largura_m: f32) -> Option<f32> {
    if largura_px == 0 || altura_px == 0 {
        return None;
    }
    // u32 -> f64 é exato; o resultado volta para f32, que é o que o OpenXR usa.
    let proporcao = f64::from(altura_px) / f64::from(largura_px);
    #[allow(clippy::cast_possible_truncation)] // f64 -> f32 só perde precisão, nunca estoura aqui
    let altura = (f64::from(largura_m) * proporcao) as f32;
    Some(altura)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn mantem_a_proporcao() {
        let h = altura_m(2880, 1504, 1.6);
        assert!(h.is_some_and(|h| (h - 0.835_555_6).abs() < 1e-4), "{h:?}");
        assert!(altura_m(1920, 1080, 1.6).is_some_and(|h| (h - 0.9).abs() < 1e-6));
    }

    #[test]
    fn tamanho_zero_nao_vale() {
        assert_eq!(altura_m(0, 1504, 1.6), None);
        assert_eq!(altura_m(2880, 0, 1.6), None);
    }
}
