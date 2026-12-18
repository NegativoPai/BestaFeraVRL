//! Estimativa de quando um quadro decodificado aparece na tela do óculos.
//!
//! O decodificador entrega a imagem à superfície da tela; quem decide quando ela
//! aparece é o compositor do óculos, na próxima exibição dele. A thread do OpenXR
//! sabe a hora prevista da próxima exibição (`predicted_display_time`) e o
//! intervalo entre exibições; ela grava os dois aqui e a thread do vídeo usa para
//! estimar quanto falta, para cada quadro, entre ir para a tela e aparecer.
//!
//! É uma estimativa: se o compositor já tiver pego a imagem da exibição seguinte
//! quando o quadro chega, ele aparece uma exibição depois (cerca de 14 ms a 72 Hz).
//!
//! Todas as horas são em nanossegundos desde um mesmo [`Instant`] de referência,
//! para as duas threads falarem do mesmo relógio sem trocar `Instant` entre si.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Maior intervalo aceito entre agora e a exibição prevista (1 s). Mais que isso
/// indica relógio errado ou sessão parada: a estimativa vira "desconhecida".
const MAXIMO_NS: u64 = 1_000_000_000;

/// Próxima exibição prevista, escrita pela thread do OpenXR e lida pela do vídeo.
#[derive(Debug)]
pub struct ProximaExibicao {
    referencia: Instant,
    /// Hora da próxima exibição (ns desde `referencia`); 0 = ainda não se sabe.
    proxima_ns: AtomicU64,
    /// Intervalo entre exibições, em ns; 0 = ainda não se sabe.
    periodo_ns: AtomicU64,
}

impl ProximaExibicao {
    /// Começa sem saber nada; a referência é este instante.
    #[must_use]
    pub fn new() -> Self {
        Self {
            referencia: Instant::now(),
            proxima_ns: AtomicU64::new(0),
            periodo_ns: AtomicU64::new(0),
        }
    }

    /// Agora, em ns desde a referência.
    #[must_use]
    pub fn agora_ns(&self) -> u64 {
        u64::try_from(self.referencia.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    /// Grava a próxima exibição: `falta_ns` a partir de agora, a cada `periodo_ns`.
    pub fn gravar(&self, falta_ns: u64, periodo_ns: u64) {
        let proxima = self.agora_ns().saturating_add(falta_ns).max(1);
        self.proxima_ns.store(proxima, Ordering::Relaxed);
        self.periodo_ns.store(periodo_ns, Ordering::Relaxed);
    }

    /// Esquece a previsão (sessão parou de mostrar).
    pub fn esquecer(&self) {
        self.proxima_ns.store(0, Ordering::Relaxed);
    }

    /// Quanto falta, em ns, a partir de agora até a exibição que deve mostrar um
    /// quadro entregue agora. `None` se não há previsão confiável.
    #[must_use]
    pub fn falta_ns(&self) -> Option<u64> {
        estimar(
            self.agora_ns(),
            self.proxima_ns.load(Ordering::Relaxed),
            self.periodo_ns.load(Ordering::Relaxed),
        )
    }
}

impl Default for ProximaExibicao {
    fn default() -> Self {
        Self::new()
    }
}

/// Primeira exibição em `agora` ou depois, a partir da prevista em `proxima`
/// repetindo a cada `periodo`. Devolve quanto falta até ela.
///
/// `None` se não há previsão (`proxima` ou `periodo` zero) ou se a previsão está a
/// mais de 1 s de distância (velha demais ou no futuro distante).
#[must_use]
pub fn estimar(agora: u64, proxima: u64, periodo: u64) -> Option<u64> {
    if proxima == 0 || periodo == 0 || periodo > MAXIMO_NS {
        return None;
    }
    if let Some(falta) = proxima.checked_sub(agora) {
        return (falta <= MAXIMO_NS).then_some(falta);
    }
    // A previsão já passou: avança de período em período até depois de agora.
    let atraso = agora.checked_sub(proxima)?;
    if atraso > MAXIMO_NS {
        return None;
    }
    let resto = atraso.checked_rem(periodo)?;
    if resto == 0 {
        Some(0)
    } else {
        periodo.checked_sub(resto)
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod testes {
    use super::*;

    const P: u64 = 13_888_889; // 72 Hz

    #[test]
    fn sem_previsao() {
        assert_eq!(estimar(100, 0, P), None);
        assert_eq!(estimar(100, 50, 0), None);
        assert_eq!(estimar(100, 50, MAXIMO_NS + 1), None);
    }

    #[test]
    fn exibicao_ainda_vai_acontecer() {
        assert_eq!(estimar(1_000, 5_000, P), Some(4_000));
        assert_eq!(estimar(5_000, 5_000, P), Some(0));
        assert_eq!(estimar(0, MAXIMO_NS + 1, P), None);
    }

    #[test]
    fn previsao_velha_avanca_periodos() {
        let proxima = 1_000_000_000;
        // 1 ns depois da prevista: falta quase um período inteiro.
        assert_eq!(estimar(proxima + 1, proxima, P), Some(P - 1));
        // Exatamente três períodos depois: é agora.
        assert_eq!(estimar(proxima + 3 * P, proxima, P), Some(0));
        // Dois períodos e meio depois: falta meio período.
        assert_eq!(
            estimar(proxima + 2 * P + P / 2, proxima, P),
            Some(P - P / 2)
        );
        // Velha demais.
        assert_eq!(estimar(proxima + MAXIMO_NS + 1, proxima, P), None);
    }

    #[test]
    fn gravar_e_ler() {
        let e = ProximaExibicao::new();
        assert_eq!(e.falta_ns(), None);
        e.gravar(5_000_000, P);
        let falta = e.falta_ns().unwrap_or(u64::MAX);
        assert!(falta <= 5_000_000, "{falta}");
        e.esquecer();
        assert_eq!(e.falta_ns(), None);
    }
}
