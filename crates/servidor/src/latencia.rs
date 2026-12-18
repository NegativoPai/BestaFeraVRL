//! Junta as medições do PC e do óculos e calcula a latência de ponta a ponta.
//!
//! Os relógios do PC e do óculos não estão acertados entre si, então nenhum
//! horário de um lado é comparado com o do outro. Cada lado só mede intervalos:
//!
//! - **PC**: do carimbo do quadro (imagem pronta) até a última fatia sair pela rede.
//! - **Rede**: da última fatia sair do PC até o quadro ficar completo no óculos.
//!   Sai do tempo de ida e volta: o PC sabe quando mandou a última fatia e quando
//!   chegou a resposta do óculos; descontando o tempo que o óculos segurou o quadro
//!   (`retido`), sobra ida + volta. A volta (mensagem pequena) é estimada como metade
//!   do ping, que também é feito com mensagens pequenas nos dois sentidos.
//! - **Óculos**: do quadro completo até ir para a tela (fila + decodificar).
//! - **Até a tela**: de ir para a tela até a exibição prevista pelo OpenXR (estimativa
//!   do óculos; pode faltar se o óculos não souber estimar).
//!
//! Total = PC + rede + óculos + até a tela. Não inclui o tempo de gerar a imagem de
//! teste (num jogo, o tempo de renderizar), que vem antes do carimbo.
//!
//! Tudo aqui é aritmética saturada sobre números que vêm da rede: valor absurdo
//! (resposta antes da pergunta, quadro desconhecido, tempos maiores que o tempo de
//! ida e volta) descarta a amostra em vez de virar número errado na tela.

use std::collections::VecDeque;

use bestafera_protocolo::controle::{DESCONHECIDO, Ping, TemposQuadro};

/// Quantos quadros enviados ficam guardados esperando os tempos do óculos.
/// A 144 qps são mais de 3 segundos; resposta mais velha que isso é descartada.
pub const QUADROS_GUARDADOS: usize = 512;

/// Maior tempo de ida e volta aceito, em microssegundos (2 s). Mais que isso é
/// resposta perdida no caminho ou de outra sessão.
pub const MAXIMO_US: u64 = 2_000_000;

/// Peso da média móvel do ping: cada ping novo conta 1/8.
const PESO_PING: u64 = 8;

/// Um quadro já enviado ao óculos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Enviado {
    id_quadro: u32,
    carimbo_us: u64,
    /// Quando a última fatia saiu, no relógio do PC.
    ultima_fatia_us: u64,
}

/// Latência de um quadro, em microssegundos, já separada por etapa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Amostra {
    /// Do carimbo até a última fatia sair.
    pub pc_us: u64,
    /// Da última fatia sair até o quadro ficar completo no óculos.
    pub rede_us: u64,
    /// Da primeira à última fatia chegar ao óculos.
    pub chegada_us: u64,
    /// Do quadro completo até ir para a tela.
    pub oculos_us: u64,
    /// Só a decodificação (parte de `oculos_us`).
    pub decodificar_us: u64,
    /// De ir para a tela até aparecer (estimativa), se o óculos souber.
    pub tela_us: Option<u64>,
}

impl Amostra {
    /// Soma das etapas (sem "até a tela" quando ela é desconhecida).
    #[must_use]
    pub fn total_us(&self) -> u64 {
        self.pc_us
            .saturating_add(self.rede_us)
            .saturating_add(self.oculos_us)
            .saturating_add(self.tela_us.unwrap_or(0))
    }
}

/// Somas de um intervalo de tempo (o relatório de cada segundo).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resumo {
    /// Quadros com tempos recebidos do óculos.
    pub quadros: u32,
    /// Desses, quantos tinham a estimativa de "até a tela".
    pub com_tela: u32,
    /// Somas de cada etapa, em µs.
    pub pc_us: u64,
    /// Rede.
    pub rede_us: u64,
    /// Chegada.
    pub chegada_us: u64,
    /// Óculos.
    pub oculos_us: u64,
    /// Decodificar.
    pub decodificar_us: u64,
    /// Até a tela (só dos quadros `com_tela`).
    pub tela_us: u64,
    /// Soma dos totais.
    pub total_us: u64,
    /// Maior total.
    pub total_max_us: u64,
    /// Pongs recebidos.
    pub pongs: u32,
    /// Soma dos pings, em µs.
    pub ping_us: u64,
    /// Respostas descartadas (quadro desconhecido ou tempos sem sentido).
    pub descartadas: u32,
}

impl Resumo {
    /// Média de uma soma pelos quadros, em milissegundos.
    #[must_use]
    pub fn media_ms(soma_us: u64, n: u32) -> f64 {
        if n == 0 {
            return 0.0;
        }
        // f64 representa exatamente inteiros até 2^53 µs (285 anos).
        (soma_us as f64) / 1000.0 / f64::from(n)
    }

    /// Linha do relatório, ou `None` se não houve nada no intervalo.
    #[must_use]
    pub fn linha(&self) -> Option<String> {
        let ping = if self.pongs > 0 {
            format!("ping {:.2}", Self::media_ms(self.ping_us, self.pongs))
        } else {
            "ping sem resposta".into()
        };
        if self.quadros == 0 {
            return (self.pongs > 0 || self.descartadas > 0).then(|| {
                format!(
                    "latência: óculos sem mandar tempos de quadro | {ping} ms | descartadas {}",
                    self.descartadas
                )
            });
        }
        let n = self.quadros;
        let tela = if self.com_tela > 0 {
            format!("{:.2}", Self::media_ms(self.tela_us, self.com_tela))
        } else {
            "?".into()
        };
        let aviso = if self.com_tela < n {
            " (sem a parte até a tela em alguns quadros)"
        } else {
            ""
        };
        Some(format!(
            "latência ms: total {:.2} (máx {:.2}){aviso} = PC {:.2} + rede {:.2} + óculos {:.2} (decodificar {:.2}) + até a tela {tela} | chegada do quadro {:.2} | {ping} | {n} quadros medidos | descartadas {}",
            Self::media_ms(self.total_us, n),
            Self::media_ms(self.total_max_us, 1),
            Self::media_ms(self.pc_us, n),
            Self::media_ms(self.rede_us, n),
            Self::media_ms(self.oculos_us, n),
            Self::media_ms(self.decodificar_us, n),
            Self::media_ms(self.chegada_us, n),
            self.descartadas
        ))
    }
}

/// Estado da medição: quadros enviados, ping médio e somas do intervalo atual.
#[derive(Debug)]
pub struct Medidor {
    enviados: VecDeque<Enviado>,
    /// Média móvel do ping (ida e volta de mensagem pequena), em µs.
    ping_medio_us: Option<u64>,
    resumo: Resumo,
    proximo_ping: u32,
}

impl Default for Medidor {
    fn default() -> Self {
        Self::new()
    }
}

impl Medidor {
    /// Sem nada medido ainda.
    #[must_use]
    pub fn new() -> Self {
        Self {
            enviados: VecDeque::with_capacity(QUADROS_GUARDADOS),
            ping_medio_us: None,
            resumo: Resumo::default(),
            proximo_ping: 0,
        }
    }

    /// Anota um quadro cuja última fatia saiu em `ultima_fatia_us`.
    pub fn quadro_enviado(&mut self, id_quadro: u32, carimbo_us: u64, ultima_fatia_us: u64) {
        if self.enviados.len() >= QUADROS_GUARDADOS {
            self.enviados.pop_front();
        }
        self.enviados.push_back(Enviado {
            id_quadro,
            carimbo_us,
            ultima_fatia_us,
        });
    }

    /// Ping a mandar agora (`agora_us` no relógio do PC).
    pub fn novo_ping(&mut self, agora_us: u64) -> Ping {
        let sequencia = self.proximo_ping;
        self.proximo_ping = self.proximo_ping.wrapping_add(1);
        Ping {
            sequencia,
            enviado_us: agora_us,
        }
    }

    /// Pong recebido em `agora_us`. Devolve o tempo de ida e volta, se fizer sentido.
    pub fn pong(&mut self, pong: Ping, agora_us: u64) -> Option<u64> {
        let Some(ida_e_volta) = agora_us
            .checked_sub(pong.enviado_us)
            .filter(|v| *v <= MAXIMO_US)
        else {
            self.resumo.descartadas = self.resumo.descartadas.saturating_add(1);
            return None;
        };
        let media = match self.ping_medio_us {
            None => ida_e_volta,
            // media + (novo - media) / PESO, sem sair de u64.
            Some(m) => m
                .saturating_mul(PESO_PING.saturating_sub(1))
                .saturating_add(ida_e_volta)
                .checked_div(PESO_PING)
                .unwrap_or(m),
        };
        self.ping_medio_us = Some(media);
        self.resumo.pongs = self.resumo.pongs.saturating_add(1);
        self.resumo.ping_us = self.resumo.ping_us.saturating_add(ida_e_volta);
        Some(ida_e_volta)
    }

    /// Tempos de um quadro recebidos em `agora_us`. Devolve a amostra calculada, ou
    /// `None` (e conta como descartada) se o quadro não for conhecido ou os números
    /// não fecharem.
    pub fn tempos(&mut self, t: &TemposQuadro, agora_us: u64) -> Option<Amostra> {
        let amostra = self.calcular(t, agora_us);
        match amostra {
            Some(a) => self.somar(&a),
            None => self.resumo.descartadas = self.resumo.descartadas.saturating_add(1),
        }
        amostra
    }

    fn calcular(&mut self, t: &TemposQuadro, agora_us: u64) -> Option<Amostra> {
        let posicao = self
            .enviados
            .iter()
            .position(|e| e.id_quadro == t.id_quadro && e.carimbo_us == t.carimbo_us)?;
        let enviado = self.enviados.remove(posicao)?;

        let pc_us = enviado.ultima_fatia_us.checked_sub(enviado.carimbo_us)?;
        // Ida (da última fatia) + volta (da mensagem de tempos), sem o tempo retido.
        let ida_e_volta = agora_us
            .checked_sub(enviado.ultima_fatia_us)
            .filter(|v| *v <= MAXIMO_US)?
            .checked_sub(u64::from(t.retido_us))?;
        let volta = self
            .ping_medio_us
            .unwrap_or(ida_e_volta)
            .checked_div(2)
            .unwrap_or(0);
        let rede_us = ida_e_volta.saturating_sub(volta);
        let tela_us = (t.exibir_us != DESCONHECIDO).then_some(u64::from(t.exibir_us));
        Some(Amostra {
            pc_us,
            rede_us,
            chegada_us: u64::from(t.chegada_us),
            oculos_us: u64::from(t.ate_mostrar_us),
            decodificar_us: u64::from(t.decodificar_us),
            tela_us,
        })
    }

    fn somar(&mut self, a: &Amostra) {
        let r = &mut self.resumo;
        r.quadros = r.quadros.saturating_add(1);
        r.pc_us = r.pc_us.saturating_add(a.pc_us);
        r.rede_us = r.rede_us.saturating_add(a.rede_us);
        r.chegada_us = r.chegada_us.saturating_add(a.chegada_us);
        r.oculos_us = r.oculos_us.saturating_add(a.oculos_us);
        r.decodificar_us = r.decodificar_us.saturating_add(a.decodificar_us);
        if let Some(tela) = a.tela_us {
            r.com_tela = r.com_tela.saturating_add(1);
            r.tela_us = r.tela_us.saturating_add(tela);
        }
        let total = a.total_us();
        r.total_us = r.total_us.saturating_add(total);
        r.total_max_us = r.total_max_us.max(total);
    }

    /// Devolve as somas do intervalo e começa outro.
    pub fn fechar_intervalo(&mut self) -> Resumo {
        core::mem::take(&mut self.resumo)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]
mod testes {
    use super::*;

    fn tempos(id: u32, carimbo: u64, retido: u32) -> TemposQuadro {
        TemposQuadro {
            id_quadro: id,
            carimbo_us: carimbo,
            chegada_us: 3_000,
            ate_mostrar_us: 8_000,
            decodificar_us: 6_000,
            exibir_us: 5_000,
            retido_us: retido,
        }
    }

    #[test]
    fn calcula_etapas_sem_relogio_comum() {
        let mut m = Medidor::new();
        // Ping de 4 ms: volta estimada em 2 ms.
        let p = m.novo_ping(0);
        assert_eq!(m.pong(p, 4_000), Some(4_000));
        // Quadro carimbado em 10 ms, última fatia saiu em 18 ms (PC = 8 ms).
        m.quadro_enviado(5, 10_000, 18_000);
        // Ida 12 ms + óculos segurou 8,1 ms + volta 2 ms: resposta em 18 + 22,1 ms.
        let a = m
            .tempos(&tempos(5, 10_000, 8_100), 18_000 + 22_100)
            .unwrap();
        assert_eq!(a.pc_us, 8_000);
        assert_eq!(a.rede_us, 12_000);
        assert_eq!(a.oculos_us, 8_000);
        assert_eq!(a.tela_us, Some(5_000));
        assert_eq!(a.total_us(), 8_000 + 12_000 + 8_000 + 5_000);
        let r = m.fechar_intervalo();
        assert_eq!(r.quadros, 1);
        assert_eq!(r.total_max_us, 33_000);
        assert!(r.linha().unwrap().contains("total 33.00"));
        assert_eq!(m.fechar_intervalo(), Resumo::default());
    }

    #[test]
    fn sem_ping_usa_metade_da_ida_e_volta() {
        let mut m = Medidor::new();
        m.quadro_enviado(1, 0, 1_000);
        let a = m.tempos(&tempos(1, 0, 500), 1_000 + 10_500).unwrap();
        assert_eq!(a.rede_us, 5_000);
    }

    #[test]
    fn descarta_o_que_nao_fecha() {
        let mut m = Medidor::new();
        m.quadro_enviado(1, 100, 200);
        // Quadro desconhecido, carimbo diferente.
        assert_eq!(m.tempos(&tempos(2, 100, 0), 500), None);
        assert_eq!(m.tempos(&tempos(1, 999, 0), 500), None);
        // Óculos diz que segurou mais tempo que a ida e volta inteira.
        assert_eq!(m.tempos(&tempos(1, 100, 1_000), 500), None);
        // Já usado (e removido): a mesma resposta repetida não conta duas vezes.
        m.quadro_enviado(3, 100, 200);
        assert!(m.tempos(&tempos(3, 100, 0), 500).is_some());
        assert_eq!(m.tempos(&tempos(3, 100, 0), 500), None);
        // Resposta antes da pergunta ou velha demais.
        m.quadro_enviado(4, 100, 200);
        assert_eq!(m.tempos(&tempos(4, 100, 0), 150), None);
        m.quadro_enviado(5, 100, 200);
        assert_eq!(m.tempos(&tempos(5, 100, 0), 200 + MAXIMO_US + 1), None);
        // Pong do futuro ou velho demais.
        let p = m.novo_ping(1_000);
        assert_eq!(m.pong(p, 999), None);
        assert_eq!(m.pong(p, 1_000 + MAXIMO_US + 1), None);
        let r = m.fechar_intervalo();
        assert_eq!(r.quadros, 1);
        assert_eq!(r.descartadas, 8);
    }

    #[test]
    fn exibicao_desconhecida() {
        let mut m = Medidor::new();
        m.quadro_enviado(1, 0, 1_000);
        let mut t = tempos(1, 0, 0);
        t.exibir_us = DESCONHECIDO;
        let a = m.tempos(&t, 3_000).unwrap();
        assert_eq!(a.tela_us, None);
        let linha = m.fechar_intervalo().linha().unwrap();
        assert!(linha.contains("até a tela ?"), "{linha}");
        assert!(linha.contains("sem a parte até a tela"), "{linha}");
    }

    #[test]
    fn memoria_fixa_e_ping_medio() {
        let mut m = Medidor::new();
        for id in 0..2_000u32 {
            m.quadro_enviado(id, u64::from(id), u64::from(id) + 1);
        }
        assert_eq!(m.enviados.len(), QUADROS_GUARDADOS);
        for _ in 0..50 {
            let p = m.novo_ping(0);
            m.pong(p, 8_000);
        }
        assert_eq!(m.ping_medio_us, Some(8_000));
        let p = m.novo_ping(0);
        m.pong(p, 16_000);
        assert_eq!(m.ping_medio_us, Some(9_000));
    }

    #[test]
    fn linha_vazia_e_so_ping() {
        assert_eq!(Resumo::default().linha(), None);
        let mut m = Medidor::new();
        let p = m.novo_ping(0);
        m.pong(p, 3_000);
        let linha = m.fechar_intervalo().linha().unwrap();
        assert!(linha.contains("sem mandar tempos"), "{linha}");
        assert!(linha.contains("ping 3.00"), "{linha}");
    }
}
