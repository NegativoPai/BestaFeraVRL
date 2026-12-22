//! Troca de poses entre a thread do OpenXR e a do vídeo.
//!
//! - **Pose da cabeça** (OpenXR → vídeo → PC): a cada quadro do óculos, a thread do
//!   OpenXR grava onde os dois olhos estarão na próxima exibição; a do vídeo manda
//!   ao PC, que desenha a próxima imagem dessa posição.
//! - **Visões dos quadros** (PC → vídeo → OpenXR): o PC diz de que posição cada
//!   quadro foi desenhado ([`Mensagem::VisaoQuadro`]). Quando um quadro vai para a
//!   tela, a thread do vídeo grava a posição dele, e a do OpenXR entrega a imagem
//!   ao compositor com essa posição. O compositor corrige (reprojeta) o que a
//!   cabeça girou entre o PC desenhar e a imagem aparecer.
//!
//! Sem visão recente ([`VALIDADE_TELA`]), por exemplo com o PC mandando a imagem de
//! teste antiga, o óculos volta para a tela plana.
//!
//! [`Mensagem::VisaoQuadro`]: bestafera_protocolo::controle::Mensagem::VisaoQuadro

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bestafera_protocolo::controle::Visoes;

/// Quanto tempo a visão do último quadro mostrado vale sem chegar outra.
pub const VALIDADE_TELA: Duration = Duration::from_millis(500);

/// Quantas visões de quadros guardar à espera do quadro (os quadros dentro do
/// decodificador e um pouco de folga).
pub const VISOES_GUARDADAS: usize = 16;

/// As duas caixas de correio entre as threads.
#[derive(Debug, Default)]
pub struct Poses {
    cabeca: Mutex<Option<(u32, Visoes)>>,
    na_tela: Mutex<Option<(Visoes, Instant)>>,
}

impl Poses {
    /// Começa vazio.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Thread do OpenXR: grava a pose da cabeça para a próxima exibição.
    pub fn gravar_cabeca(&self, visoes: Visoes) {
        if let Ok(mut cabeca) = self.cabeca.lock() {
            let sequencia = cabeca.map_or(0, |(s, _)| s.wrapping_add(1));
            *cabeca = Some((sequencia, visoes));
        }
    }

    /// Thread do vídeo: a pose da cabeça, se for diferente da última que pegou
    /// (`ultima` = sequência da anterior).
    pub fn cabeca_nova(&self, ultima: Option<u32>) -> Option<(u32, Visoes)> {
        let atual = *self.cabeca.lock().ok()?;
        atual.filter(|(s, _)| Some(*s) != ultima)
    }

    /// Thread do vídeo: o quadro que acabou de ir para a tela foi desenhado destas
    /// visões.
    pub fn gravar_na_tela(&self, visoes: Visoes, agora: Instant) {
        if let Ok(mut na_tela) = self.na_tela.lock() {
            *na_tela = Some((visoes, agora));
        }
    }

    /// Thread do OpenXR: visões do quadro na tela, se ainda valem.
    pub fn na_tela(&self, agora: Instant) -> Option<Visoes> {
        let (visoes, quando) = (*self.na_tela.lock().ok()?)?;
        (agora.saturating_duration_since(quando) < VALIDADE_TELA).then_some(visoes)
    }

    /// Sessão parada ou PC trocado: esquece tudo.
    pub fn esquecer(&self) {
        if let Ok(mut cabeca) = self.cabeca.lock() {
            *cabeca = None;
        }
        if let Ok(mut na_tela) = self.na_tela.lock() {
            *na_tela = None;
        }
    }
}

/// Visões que chegaram do PC esperando o quadro delas sair do decodificador.
#[derive(Debug, Default)]
pub struct VisoesDosQuadros {
    lista: VecDeque<(u32, Visoes)>,
}

impl VisoesDosQuadros {
    /// Começa vazia.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Guarda a visão de um quadro; a mais velha sai quando passa do limite.
    pub fn guardar(&mut self, id_quadro: u32, visoes: Visoes) {
        if self.lista.len() >= VISOES_GUARDADAS {
            self.lista.pop_front();
        }
        self.lista.push_back((id_quadro, visoes));
    }

    /// Tira a visão do quadro `id_quadro`. As de quadros anteriores saem junto
    /// (esses quadros já passaram ou nunca vão aparecer).
    pub fn tirar(&mut self, id_quadro: u32) -> Option<Visoes> {
        let posicao = self.lista.iter().position(|(id, _)| *id == id_quadro)?;
        // O Drain tira o intervalo todo ao cair, mesmo lendo só o último.
        let encontrada = self.lista.drain(..=posicao).next_back();
        encontrada.map(|(_, visoes)| visoes)
    }

    /// PC trocado: esquece tudo.
    pub fn limpar(&mut self) {
        self.lista.clear();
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
    fn cabeca_so_sai_quando_muda() {
        let p = Poses::new();
        assert_eq!(p.cabeca_nova(None), None);
        p.gravar_cabeca(visoes(1.0));
        let (s, v) = p.cabeca_nova(None).unwrap();
        assert_eq!(v, visoes(1.0));
        assert_eq!(p.cabeca_nova(Some(s)), None);
        p.gravar_cabeca(visoes(2.0));
        assert_eq!(p.cabeca_nova(Some(s)), Some((s + 1, visoes(2.0))));
    }

    #[test]
    fn na_tela_vence() {
        let p = Poses::new();
        let t = Instant::now();
        assert_eq!(p.na_tela(t), None);
        p.gravar_na_tela(visoes(1.0), t);
        assert_eq!(p.na_tela(t), Some(visoes(1.0)));
        assert_eq!(p.na_tela(t + VALIDADE_TELA), None);
        p.gravar_na_tela(visoes(1.0), t);
        p.esquecer();
        assert_eq!(p.na_tela(t), None);
    }

    #[test]
    fn visoes_dos_quadros() {
        let mut v = VisoesDosQuadros::new();
        for id in 0..20 {
            v.guardar(id, visoes(id as f32));
        }
        // Só as 16 últimas ficaram.
        assert_eq!(v.tirar(3), None);
        assert_eq!(v.tirar(10), Some(visoes(10.0)));
        // As anteriores saíram junto.
        assert_eq!(v.tirar(9), None);
        assert_eq!(v.tirar(19), Some(visoes(19.0)));
        assert_eq!(v.tirar(19), None);
    }
}
