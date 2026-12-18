//! Quando pedir um quadro-chave ao PC.
//!
//! Enquanto o [`crate::portao::Portao`] espera um quadro-chave (um quadro sumiu ou
//! foi descartado), a tela fica parada. Em vez de esperar o próximo quadro-chave
//! da sequência normal (até 1 s), o óculos pede um ao PC. O pedido pode se perder
//! no Wi-Fi, então é repetido a cada [`INTERVALO_NS`] até o quadro-chave chegar.
//! O PC tem o seu próprio limite, então repetir não vira enxurrada de quadros-chave.

/// Intervalo entre dois pedidos enquanto o quadro-chave não chega (50 ms): um
/// pouco mais que ida e volta normal no Wi-Fi mais o tempo de codificar.
pub const INTERVALO_NS: u64 = 50_000_000;

/// Estado dos pedidos de quadro-chave.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Pedido {
    /// Hora do último pedido (ns), enquanto espera.
    ultimo_ns: Option<u64>,
}

impl Pedido {
    /// Nenhum pedido em andamento.
    #[must_use]
    pub const fn new() -> Self {
        Self { ultimo_ns: None }
    }

    /// `true` se deve mandar um pedido agora. `esperando` diz se o portão está
    /// fechado; quando abre, o próximo fechamento pede na hora.
    pub fn pedir_agora(&mut self, esperando: bool, agora_ns: u64) -> bool {
        if !esperando {
            self.ultimo_ns = None;
            return false;
        }
        let pode = self
            .ultimo_ns
            .is_none_or(|antes| agora_ns.saturating_sub(antes) >= INTERVALO_NS);
        if pode {
            self.ultimo_ns = Some(agora_ns);
        }
        pode
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod testes {
    use super::*;

    #[test]
    fn pede_na_hora_e_repete_no_intervalo() {
        let mut p = Pedido::new();
        assert!(p.pedir_agora(true, 1_000));
        assert!(!p.pedir_agora(true, 1_000 + INTERVALO_NS - 1));
        assert!(p.pedir_agora(true, 1_000 + INTERVALO_NS));
        assert!(!p.pedir_agora(true, 1_000 + INTERVALO_NS + 5));
    }

    #[test]
    fn portao_aberto_nao_pede_e_zera() {
        let mut p = Pedido::new();
        assert!(!p.pedir_agora(false, 0));
        assert!(p.pedir_agora(true, 10));
        assert!(!p.pedir_agora(false, 20));
        // Fechou de novo logo depois: pede na hora, sem esperar o intervalo.
        assert!(p.pedir_agora(true, 30));
    }

    #[test]
    fn relogio_para_tras_nao_trava() {
        let mut p = Pedido::new();
        assert!(p.pedir_agora(true, 1_000_000_000));
        assert!(!p.pedir_agora(true, 5));
    }
}
