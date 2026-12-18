//! Decide quais quadros vão para o decodificador.
//!
//! Um quadro comum (P) só sai certo se todos os anteriores, desde o último
//! quadro-chave, também entraram no decodificador. Se um quadro se perdeu na rede
//! (pulo no número) ou foi descartado no óculos, os seguintes sairiam com borrões e
//! blocos, o que em VR incomoda e enjoa. Então o portão fecha até o próximo
//! quadro-chave e a tela fica com a última imagem boa. Na fase 1 o PC manda um
//! quadro-chave por segundo; o pedido de quadro-chave na hora vem depois.

/// Estado do portão.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Portao {
    ultimo: Option<u32>,
    esperando_chave: bool,
}

impl Default for Portao {
    fn default() -> Self {
        Self::new()
    }
}

impl Portao {
    /// Começa fechado: nada passa antes do primeiro quadro-chave.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            ultimo: None,
            esperando_chave: true,
        }
    }

    /// `true` se o quadro `id` pode ir para o decodificador.
    ///
    /// O número dá a volta em `u32` (o PC faz assim), então `u32::MAX` seguido de
    /// `0` é sequência normal.
    pub fn deixar_passar(&mut self, id: u32, quadro_chave: bool) -> bool {
        let em_sequencia = self.ultimo.is_some_and(|u| u.wrapping_add(1) == id);
        self.ultimo = Some(id);
        if quadro_chave {
            self.esperando_chave = false;
        } else if !em_sequencia {
            self.esperando_chave = true;
        }
        !self.esperando_chave
    }

    /// O último quadro liberado não chegou ao decodificador (sem buffer livre ou
    /// grande demais): fecha até o próximo quadro-chave.
    pub fn descartado(&mut self) {
        self.esperando_chave = true;
    }

    /// Volta ao começo (outro PC, ou o mesmo PC reiniciou o servidor).
    pub fn reiniciar(&mut self) {
        *self = Self::new();
    }

    /// `true` enquanto espera um quadro-chave.
    #[must_use]
    pub const fn esperando_chave(&self) -> bool {
        self.esperando_chave
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn nada_passa_antes_do_primeiro_quadro_chave() {
        let mut p = Portao::new();
        assert!(!p.deixar_passar(5, false));
        assert!(!p.deixar_passar(6, false));
        assert!(p.deixar_passar(7, true));
        assert!(p.deixar_passar(8, false));
        assert!(!p.esperando_chave());
    }

    #[test]
    fn quadro_perdido_fecha_ate_o_proximo_chave() {
        let mut p = Portao::new();
        assert!(p.deixar_passar(0, true));
        assert!(p.deixar_passar(1, false));
        // O 2 se perdeu na rede.
        assert!(!p.deixar_passar(3, false));
        // Mesmo voltando à sequência, continua fechado.
        assert!(!p.deixar_passar(4, false));
        assert!(p.deixar_passar(5, true));
        assert!(p.deixar_passar(6, false));
    }

    #[test]
    fn descartado_no_oculos_fecha_tambem() {
        let mut p = Portao::new();
        assert!(p.deixar_passar(10, true));
        p.descartado();
        assert!(!p.deixar_passar(11, false));
        assert!(p.deixar_passar(12, true));
    }

    #[test]
    fn numero_da_a_volta() {
        let mut p = Portao::new();
        assert!(p.deixar_passar(u32::MAX, true));
        assert!(p.deixar_passar(0, false));
        assert!(p.deixar_passar(1, false));
    }

    #[test]
    fn reiniciar_fecha() {
        let mut p = Portao::new();
        assert!(p.deixar_passar(1, true));
        p.reiniciar();
        assert!(!p.deixar_passar(2, false));
    }
}
