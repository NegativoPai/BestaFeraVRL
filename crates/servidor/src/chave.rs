//! Atende os pedidos de quadro-chave do óculos com limite de frequência.
//!
//! O óculos pede um quadro-chave quando um quadro some e repete o pedido até ele
//! chegar. Quadro-chave é bem maior que um quadro comum; atender todo pedido na
//! hora podia encher o Wi-Fi e piorar a perda. Então o PC força no máximo um a
//! cada [`INTERVALO`]; um pedido que chega antes fica guardado e é atendido assim
//! que o intervalo passa.

use std::time::{Duration, Instant};

/// Menor intervalo entre dois quadros-chave forçados (100 ms).
pub const INTERVALO: Duration = Duration::from_millis(100);

/// Estado do limite.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LimiteChave {
    ultimo: Option<Instant>,
    pendente: bool,
}

impl LimiteChave {
    /// Sem pedidos.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            ultimo: None,
            pendente: false,
        }
    }

    /// Anota um pedido vindo do óculos.
    pub fn pedido(&mut self) {
        self.pendente = true;
    }

    /// `true` se o próximo quadro deve ser forçado a quadro-chave agora.
    pub fn forcar(&mut self, agora: Instant) -> bool {
        if !self.pendente {
            return false;
        }
        let pode = self
            .ultimo
            .is_none_or(|antes| agora.saturating_duration_since(antes) >= INTERVALO);
        if pode {
            self.pendente = false;
            self.ultimo = Some(agora);
        }
        pode
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod testes {
    use super::*;

    fn depois(base: Instant, ms: u64) -> Instant {
        base.checked_add(Duration::from_millis(ms)).unwrap()
    }

    #[test]
    fn sem_pedido_nao_forca() {
        let mut l = LimiteChave::new();
        assert!(!l.forcar(Instant::now()));
    }

    #[test]
    fn atende_e_respeita_o_intervalo() {
        let base = Instant::now();
        let mut l = LimiteChave::new();
        l.pedido();
        assert!(l.forcar(base));
        assert!(!l.forcar(depois(base, 1)), "pedido já atendido");
        // Pedido repetido logo depois: fica guardado até passar o intervalo.
        l.pedido();
        assert!(!l.forcar(depois(base, 50)));
        assert!(!l.forcar(depois(base, 99)));
        assert!(l.forcar(depois(base, 100)));
        assert!(!l.forcar(depois(base, 300)));
    }

    #[test]
    fn varios_pedidos_viram_um() {
        let base = Instant::now();
        let mut l = LimiteChave::new();
        for _ in 0..10 {
            l.pedido();
        }
        assert!(l.forcar(base));
        assert!(!l.forcar(depois(base, 500)));
    }
}
