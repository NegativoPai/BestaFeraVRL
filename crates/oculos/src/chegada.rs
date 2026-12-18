//! Mede quanto a rede leva para trazer um quadro inteiro: da primeira fatia
//! recebida até a última.
//!
//! As fatias de quadros diferentes podem chegar misturadas (fora de ordem), então
//! guarda a hora da primeira fatia de cada um dos últimos [`QUADROS`] quadros em
//! andamento. Memória fixa; quadro que nunca completa sai da lista quando chegam
//! quadros mais novos.

/// Quantos quadros em andamento são lembrados ao mesmo tempo.
pub const QUADROS: usize = 8;

/// Hora da primeira fatia de cada quadro em andamento.
#[derive(Debug, Default)]
pub struct Chegada {
    /// (id do quadro, hora da primeira fatia em ns), do mais velho ao mais novo.
    inicio: Vec<(u32, u64)>,
}

impl Chegada {
    /// Lista vazia.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inicio: Vec::with_capacity(QUADROS),
        }
    }

    /// Anota uma fatia do quadro `id` recebida em `agora_ns`. Só a primeira conta.
    pub fn fatia(&mut self, id: u32, agora_ns: u64) {
        if self.inicio.iter().any(|(i, _)| *i == id) {
            return;
        }
        if self.inicio.len() >= QUADROS {
            self.inicio.remove(0);
        }
        self.inicio.push((id, agora_ns));
    }

    /// Quadro `id` completou em `agora_ns`: devolve quanto levou desde a primeira
    /// fatia e esquece o quadro. `None` se a primeira fatia não foi anotada.
    pub fn completo(&mut self, id: u32, agora_ns: u64) -> Option<u64> {
        let posicao = self.inicio.iter().position(|(i, _)| *i == id)?;
        let (_, comeco) = self.inicio.remove(posicao);
        Some(agora_ns.saturating_sub(comeco))
    }

    /// Esquece tudo (troca de PC).
    pub fn reiniciar(&mut self) {
        self.inicio.clear();
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn mede_da_primeira_fatia() {
        let mut c = Chegada::new();
        c.fatia(7, 100);
        c.fatia(7, 150);
        c.fatia(8, 160);
        assert_eq!(c.completo(7, 400), Some(300));
        assert_eq!(c.completo(7, 500), None, "já esquecido");
        assert_eq!(c.completo(8, 200), Some(40));
    }

    #[test]
    fn memoria_fixa() {
        let mut c = Chegada::new();
        for id in 0..100u32 {
            c.fatia(id, u64::from(id));
        }
        assert_eq!(c.inicio.len(), QUADROS);
        assert_eq!(c.completo(0, 1_000), None, "o mais velho saiu");
        assert_eq!(c.completo(99, 1_000), Some(901));
    }

    #[test]
    fn reiniciar_e_relogio_para_tras() {
        let mut c = Chegada::new();
        c.fatia(1, 500);
        assert_eq!(c.completo(1, 100), Some(0));
        c.fatia(2, 0);
        c.reiniciar();
        assert_eq!(c.completo(2, 10), None);
    }
}
