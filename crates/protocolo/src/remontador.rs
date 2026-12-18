//! Lado do óculos: junta as fatias de volta em quadros completos.
//!
//! O vídeo vai por UDP, então fatias podem chegar fora de ordem, repetidas ou
//! nunca chegar. A regra é simples e pensada para baixa latência: **nunca esperar
//! por um quadro velho**. Assim que um quadro fica completo, ele é entregue e
//! qualquer quadro mais antigo ainda incompleto é descartado (contado como perdido).
//! O decodificador então pede um quadro de recuperação ao PC (fase 5).

use crate::TAMANHO_MAX_CARGA;
use crate::cabecalho::{Cabecalho, ErroPacote};

/// Quantos quadros incompletos o [`Remontador`] guarda ao mesmo tempo por padrão.
///
/// Com 72 a 120 quadros por segundo, 4 quadros são 33 a 55 ms: mais do que isso
/// atrasado já não serve para nada em VR.
pub const LIMITE_PADRAO: usize = 4;

/// Um quadro de vídeo remontado, pronto para o decodificador.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuadroCompleto {
    /// Identificador do quadro.
    pub id_quadro: u32,
    /// Momento da captura no PC, em microssegundos.
    pub carimbo_us: u64,
    /// `true` se pode ser decodificado sem os quadros anteriores.
    pub quadro_chave: bool,
    /// Bytes H.264/HEVC do quadro.
    pub dados: Vec<u8>,
}

/// Contadores para o diagnóstico de rede do app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Estatisticas {
    /// Quadros entregues completos.
    pub quadros_entregues: u64,
    /// Quadros descartados incompletos.
    pub quadros_perdidos: u64,
    /// Fatias que chegaram repetidas.
    pub fatias_duplicadas: u64,
    /// Fatias de quadros que já tinham sido entregues ou descartados.
    pub fatias_atrasadas: u64,
    /// Datagramas fora do formato.
    pub datagramas_recusados: u64,
}

struct QuadroParcial {
    id_quadro: u32,
    carimbo_us: u64,
    flags: u8,
    total: u16,
    recebidas: u16,
    tamanho: usize,
    fatias: Vec<Option<Vec<u8>>>,
}

/// Junta fatias em quadros, com memória limitada.
///
/// Memória máxima: `limite` quadros de até [`TAMANHO_MAX_QUADRO`](crate::TAMANHO_MAX_QUADRO).
pub struct Remontador {
    parciais: Vec<QuadroParcial>,
    limite: usize,
    ultimo_entregue: Option<u32>,
    estatisticas: Estatisticas,
}

impl Default for Remontador {
    fn default() -> Self {
        Self::new(LIMITE_PADRAO)
    }
}

/// `true` se o quadro `a` é mais novo que `b`, considerando que o contador dá a volta.
const fn mais_novo(a: u32, b: u32) -> bool {
    let distancia = a.wrapping_sub(b);
    distancia != 0 && distancia < 0x8000_0000
}

impl Remontador {
    /// Cria um remontador que guarda no máximo `limite` quadros incompletos (mínimo 1).
    #[must_use]
    pub fn new(limite: usize) -> Self {
        Self {
            parciais: Vec::new(),
            limite: limite.max(1),
            ultimo_entregue: None,
            estatisticas: Estatisticas::default(),
        }
    }

    /// Contadores desde a criação ou desde o último [`reiniciar`](Self::reiniciar).
    #[must_use]
    pub const fn estatisticas(&self) -> Estatisticas {
        self.estatisticas
    }

    /// Esquece tudo. Usar quando a sessão com o PC recomeçar (o contador de quadros
    /// do PC volta do zero, e sem isso os quadros novos pareceriam velhos).
    pub fn reiniciar(&mut self) {
        *self = Self::new(self.limite);
    }

    /// Processa um datagrama. Devolve o quadro se este datagrama o completou.
    ///
    /// # Errors
    ///
    /// [`ErroPacote`] se o datagrama estiver fora do formato ou contradizer as fatias
    /// já recebidas. O datagrama é descartado e nada mais muda.
    pub fn receber(&mut self, datagrama: &[u8]) -> Result<Option<QuadroCompleto>, ErroPacote> {
        let resultado = self.receber_conferido(datagrama);
        if resultado.is_err() {
            somar(&mut self.estatisticas.datagramas_recusados, 1);
        }
        resultado
    }

    fn receber_conferido(
        &mut self,
        datagrama: &[u8],
    ) -> Result<Option<QuadroCompleto>, ErroPacote> {
        let (cabecalho, carga) = Cabecalho::ler(datagrama)?;

        // Só a última fatia pode ser menor; as outras têm o tamanho cheio.
        let ultima = cabecalho.indice.checked_add(1) == Some(cabecalho.total);
        if !ultima && carga.len() != TAMANHO_MAX_CARGA {
            return Err(ErroPacote::Inconsistente);
        }

        if let Some(ultimo) = self.ultimo_entregue {
            if !mais_novo(cabecalho.id_quadro, ultimo) {
                somar(&mut self.estatisticas.fatias_atrasadas, 1);
                return Ok(None);
            }
        }

        let posicao = self.posicao_do_quadro(&cabecalho)?;
        let Some(parcial) = self.parciais.get_mut(posicao) else {
            return Err(ErroPacote::Inconsistente);
        };
        let Some(vaga) = parcial.fatias.get_mut(usize::from(cabecalho.indice)) else {
            return Err(ErroPacote::FatiaInvalida);
        };
        if vaga.is_some() {
            somar(&mut self.estatisticas.fatias_duplicadas, 1);
            return Ok(None);
        }
        *vaga = Some(carga.to_vec());
        parcial.recebidas = parcial.recebidas.saturating_add(1);
        parcial.tamanho = parcial.tamanho.saturating_add(carga.len());

        if parcial.recebidas < parcial.total {
            return Ok(None);
        }
        Ok(Some(self.entregar(posicao)))
    }

    /// Acha o quadro desta fatia ou abre um novo (descartando o mais velho se lotado).
    fn posicao_do_quadro(&mut self, cabecalho: &Cabecalho) -> Result<usize, ErroPacote> {
        let existente = self
            .parciais
            .iter()
            .position(|p| p.id_quadro == cabecalho.id_quadro);
        if let Some(posicao) = existente {
            let ok = self.parciais.get(posicao).is_some_and(|p| {
                p.total == cabecalho.total
                    && p.flags == cabecalho.flags
                    && p.carimbo_us == cabecalho.carimbo_us
            });
            return if ok {
                Ok(posicao)
            } else {
                Err(ErroPacote::Inconsistente)
            };
        }

        if self.parciais.len() >= self.limite {
            if let Some(mais_velho) = self.posicao_do_mais_velho() {
                self.parciais.swap_remove(mais_velho);
                somar(&mut self.estatisticas.quadros_perdidos, 1);
            }
        }
        self.parciais.push(QuadroParcial {
            id_quadro: cabecalho.id_quadro,
            carimbo_us: cabecalho.carimbo_us,
            flags: cabecalho.flags,
            total: cabecalho.total,
            recebidas: 0,
            tamanho: 0,
            fatias: vec![None; usize::from(cabecalho.total)],
        });
        Ok(self.parciais.len().saturating_sub(1))
    }

    fn posicao_do_mais_velho(&self) -> Option<usize> {
        let mut resultado: Option<(usize, u32)> = None;
        for (posicao, parcial) in self.parciais.iter().enumerate() {
            match resultado {
                Some((_, id)) if !mais_novo(id, parcial.id_quadro) => {}
                _ => resultado = Some((posicao, parcial.id_quadro)),
            }
        }
        resultado.map(|(posicao, _)| posicao)
    }

    /// Tira o quadro completo da lista, junta as fatias e descarta os mais velhos.
    fn entregar(&mut self, posicao: usize) -> QuadroCompleto {
        let parcial = self.parciais.swap_remove(posicao);
        let mut dados = Vec::with_capacity(parcial.tamanho);
        for fatia in parcial.fatias.into_iter().flatten() {
            dados.extend_from_slice(&fatia);
        }

        let id = parcial.id_quadro;
        self.ultimo_entregue = Some(id);
        let antes = self.parciais.len();
        self.parciais.retain(|p| mais_novo(p.id_quadro, id));
        let descartados = antes.saturating_sub(self.parciais.len());
        somar(
            &mut self.estatisticas.quadros_perdidos,
            u64::try_from(descartados).unwrap_or(u64::MAX),
        );
        somar(&mut self.estatisticas.quadros_entregues, 1);

        QuadroCompleto {
            id_quadro: id,
            carimbo_us: parcial.carimbo_us,
            quadro_chave: parcial.flags & crate::flags::QUADRO_CHAVE != 0,
            dados,
        }
    }
}

fn somar(contador: &mut u64, valor: u64) {
    *contador = contador.saturating_add(valor);
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]
mod testes {
    use super::*;
    use crate::{TAMANHO_CABECALHO, fatiar};

    fn quadro(id: u32, tamanho: usize) -> (Vec<u8>, Vec<Vec<u8>>) {
        let dados: Vec<u8> = (0..tamanho).map(|i| (i % 251) as u8).collect();
        let fatias = fatiar(id, u64::from(id) * 1000, id % 2 == 0, &dados).unwrap();
        (dados, fatias)
    }

    #[test]
    fn em_ordem() {
        let mut r = Remontador::default();
        let (dados, fatias) = quadro(10, TAMANHO_MAX_CARGA * 3 + 5);
        for f in &fatias[..3] {
            assert_eq!(r.receber(f).unwrap(), None);
        }
        let q = r.receber(&fatias[3]).unwrap().unwrap();
        assert_eq!(q.id_quadro, 10);
        assert_eq!(q.carimbo_us, 10_000);
        assert!(q.quadro_chave);
        assert_eq!(q.dados, dados);
        assert_eq!(r.estatisticas().quadros_entregues, 1);
    }

    #[test]
    fn fora_de_ordem_e_duplicado() {
        let mut r = Remontador::default();
        let (dados, fatias) = quadro(1, TAMANHO_MAX_CARGA * 2 + 1);
        assert_eq!(r.receber(&fatias[2]).unwrap(), None);
        assert_eq!(r.receber(&fatias[2]).unwrap(), None);
        assert_eq!(r.receber(&fatias[0]).unwrap(), None);
        let q = r.receber(&fatias[1]).unwrap().unwrap();
        assert_eq!(q.dados, dados);
        assert_eq!(r.estatisticas().fatias_duplicadas, 1);
    }

    #[test]
    fn quadro_novo_completo_descarta_o_velho() {
        let mut r = Remontador::default();
        let (_, velho) = quadro(1, TAMANHO_MAX_CARGA * 2);
        let (_, novo) = quadro(2, 10);
        r.receber(&velho[0]).unwrap();
        assert!(r.receber(&novo[0]).unwrap().is_some());
        // A fatia que faltava do velho chega tarde: é ignorada.
        assert_eq!(r.receber(&velho[1]).unwrap(), None);
        let e = r.estatisticas();
        assert_eq!((e.quadros_perdidos, e.fatias_atrasadas), (1, 1));
    }

    #[test]
    fn limite_de_memoria() {
        let mut r = Remontador::new(2);
        for id in 1..=5 {
            let (_, fatias) = quadro(id, TAMANHO_MAX_CARGA * 2);
            r.receber(&fatias[0]).unwrap();
        }
        assert_eq!(r.parciais.len(), 2);
        assert_eq!(r.estatisticas().quadros_perdidos, 3);
        // Ficaram os dois mais novos.
        let mut ids: Vec<u32> = r.parciais.iter().map(|p| p.id_quadro).collect();
        ids.sort_unstable();
        assert_eq!(ids, [4, 5]);
    }

    #[test]
    fn contador_que_da_a_volta() {
        let mut r = Remontador::default();
        let (_, a) = quadro(u32::MAX, 10);
        let (_, b) = quadro(0, 10);
        assert!(r.receber(&a[0]).unwrap().is_some());
        assert!(r.receber(&b[0]).unwrap().is_some());
        assert!(mais_novo(0, u32::MAX));
        assert!(!mais_novo(u32::MAX, 0));
        assert!(!mais_novo(5, 5));
    }

    #[test]
    fn recusa_fatias_que_nao_batem() {
        let mut r = Remontador::default();
        let (_, fatias) = quadro(3, TAMANHO_MAX_CARGA * 2 + 1);
        r.receber(&fatias[0]).unwrap();

        // Mesmo quadro anunciando outro total.
        let mut outro_total = fatias[1].clone();
        outro_total[9] = 9;
        assert_eq!(r.receber(&outro_total), Err(ErroPacote::Inconsistente));

        // Fatia do meio com tamanho errado.
        let curta = fatias[1][..TAMANHO_CABECALHO + 3].to_vec();
        assert_eq!(r.receber(&curta), Err(ErroPacote::Inconsistente));

        assert_eq!(r.estatisticas().datagramas_recusados, 2);
    }

    #[test]
    fn reiniciar_aceita_contador_do_zero() {
        let mut r = Remontador::default();
        let (_, a) = quadro(100, 10);
        let (_, b) = quadro(1, 10);
        r.receber(&a[0]).unwrap();
        assert_eq!(r.receber(&b[0]).unwrap(), None);
        r.reiniciar();
        assert!(r.receber(&b[0]).unwrap().is_some());
    }

    /// Lixo aleatório e datagramas válidos corrompidos nunca derrubam o programa.
    #[test]
    fn nunca_entra_em_panico() {
        let mut semente: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut proximo = move || {
            semente ^= semente << 13;
            semente ^= semente >> 7;
            semente ^= semente << 17;
            semente
        };
        let mut r = Remontador::new(3);
        let (_, validas) = quadro(7, TAMANHO_MAX_CARGA * 4);
        for _ in 0..20_000 {
            let mut d = if proximo() % 2 == 0 {
                validas[(proximo() % validas.len() as u64) as usize].clone()
            } else {
                let n = (proximo() % 1300) as usize;
                (0..n).map(|_| proximo() as u8).collect()
            };
            if !d.is_empty() {
                let i = (proximo() % d.len() as u64) as usize;
                d[i] ^= proximo() as u8;
            }
            let _ = r.receber(&d);
        }
        assert!(r.parciais.len() <= 3);
    }
}
