//! Última pose da cabeça recebida do óculos.
//!
//! O óculos manda a posição dos dois olhos uma vez por quadro dele
//! ([`Mensagem::Pose`](bestafera_protocolo::controle::Mensagem::Pose)). O PC desenha
//! cada quadro da pose mais nova. UDP pode trocar a ordem: pose mais velha que a
//! última aceita é ignorada. Sem pose nova por [`VALIDADE`] (app do óculos fechado
//! ou pausado), volta para a visão fixa.

use std::time::{Duration, Instant};

use bestafera_protocolo::controle::Visoes;

/// Quanto tempo uma pose vale sem chegar outra.
pub const VALIDADE: Duration = Duration::from_secs(1);

/// Guarda a pose mais nova.
#[derive(Debug, Default)]
pub struct UltimaPose {
    atual: Option<(u32, Visoes, Instant)>,
}

impl UltimaPose {
    /// Começa sem pose.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Recebe uma pose. Fica com ela se for mais nova que a atual (contando a volta
    /// do contador) ou se a atual já venceu (óculos reiniciado começa do zero).
    pub fn receber(&mut self, sequencia: u32, visoes: Visoes, agora: Instant) {
        let aceitar = match self.atual {
            None => true,
            Some((anterior, _, chegou)) => {
                let avanco = sequencia.wrapping_sub(anterior);
                (1..=u32::MAX / 2).contains(&avanco)
                    || agora.saturating_duration_since(chegou) >= VALIDADE
            }
        };
        if aceitar {
            self.atual = Some((sequencia, visoes, agora));
        }
    }

    /// A pose para desenhar agora, se ainda valer.
    #[must_use]
    pub fn atual(&self, agora: Instant) -> Option<Visoes> {
        let (_, visoes, chegou) = self.atual?;
        (agora.saturating_duration_since(chegou) < VALIDADE).then_some(visoes)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]
mod testes {
    use super::*;
    use bestafera_protocolo::controle::Olho;

    fn visoes(x: f32) -> Visoes {
        let olho = Olho {
            orientacao: [0.0, 0.0, 0.0, 1.0],
            posicao: [x, 0.0, 0.0],
            fov: [-0.9, 0.9, 0.9, -0.9],
        };
        [olho, olho]
    }

    #[test]
    fn fica_com_a_mais_nova() {
        let t = Instant::now();
        let mut p = UltimaPose::new();
        assert_eq!(p.atual(t), None);
        p.receber(10, visoes(1.0), t);
        p.receber(9, visoes(2.0), t); // atrasada: ignora
        assert_eq!(p.atual(t), Some(visoes(1.0)));
        p.receber(11, visoes(3.0), t);
        assert_eq!(p.atual(t), Some(visoes(3.0)));
        // Contador dando a volta.
        p.receber(u32::MAX, visoes(4.0), t + VALIDADE);
        p.receber(0, visoes(5.0), t + VALIDADE);
        assert_eq!(p.atual(t + VALIDADE), Some(visoes(5.0)));
    }

    #[test]
    fn vence_e_aceita_reinicio() {
        let t = Instant::now();
        let mut p = UltimaPose::new();
        p.receber(500, visoes(1.0), t);
        assert_eq!(p.atual(t + VALIDADE), None);
        // Óculos reabriu: contador voltou para 0, mas a anterior já venceu.
        p.receber(0, visoes(2.0), t + VALIDADE);
        assert_eq!(p.atual(t + VALIDADE), Some(visoes(2.0)));
    }
}
