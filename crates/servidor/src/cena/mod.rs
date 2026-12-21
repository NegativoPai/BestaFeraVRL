//! Sala 3D de teste, desenhada na GPU para cada olho.
//!
//! Faz o papel do jogo enquanto não existe o driver do SteamVR (fase 3): uma sala
//! de 6 × 3 × 6 m com grade no chão e nas paredes e uma esfera girando, para dar
//! noção de profundidade e de movimento. Cada olho vê a sala da sua posição, com o
//! seu campo de visão, lado a lado na mesma imagem (esquerdo à esquerda).
//!
//! A imagem é desenhada pela placa de vídeo (D3D11, módulo `d3d`, só no Windows) direto
//! numa textura que o NVENC lê sem passar pela CPU. Este módulo tem só a matemática
//! (poses, campo de visão e o bloco de constantes que vai para o shader), que roda e
//! é testada em qualquer sistema.
//!
//! Convenção de eixos do OpenXR (a mesma do óculos): +X direita, +Y para cima, −Z
//! para a frente; metros; o chão é y = 0.

#[cfg(windows)]
pub mod d3d;

/// Altura dos olhos de uma pessoa em pé, em metros (só para a visão fixa).
pub const ALTURA_OLHOS_M: f32 = 1.6;

/// Distância entre os olhos padrão, em metros (média de adultos).
pub const IPD_PADRAO_M: f32 = 0.063;

/// Meio ângulo horizontal padrão de cada olho, em graus (perto do Quest 2).
pub const MEIO_FOV_HORIZONTAL_GRAUS: f32 = 50.0;

/// Posição e orientação no espaço da sala.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Quaternion de rotação (x, y, z, w), como no OpenXR.
    pub orientacao: [f32; 4],
    /// Posição em metros.
    pub posicao: [f32; 3],
}

impl Pose {
    /// Sem rotação, na origem.
    pub const IDENTIDADE: Self = Self {
        orientacao: [0.0, 0.0, 0.0, 1.0],
        posicao: [0.0, 0.0, 0.0],
    };
}

/// Campo de visão de um olho, em radianos, como o `XrFovf` do OpenXR: esquerda e
/// baixo negativos, direita e cima positivos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fov {
    /// Ângulo da borda esquerda (negativo).
    pub esquerda: f32,
    /// Ângulo da borda direita (positivo).
    pub direita: f32,
    /// Ângulo da borda de cima (positivo).
    pub cima: f32,
    /// Ângulo da borda de baixo (negativo).
    pub baixo: f32,
}

/// O que um olho vê: de onde e com qual campo de visão.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Visao {
    /// Pose do olho na sala.
    pub pose: Pose,
    /// Campo de visão.
    pub fov: Fov,
}

/// Bloco de constantes do shader (`cbuffer Cena` em `sala.hlsl`), já no layout do
/// HLSL: cada linha é um registrador de 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Constantes {
    /// Por olho, as 3 linhas da rotação olho → sala (o `w` não é usado).
    pub linhas: [[[f32; 4]; 3]; 2],
    /// Por olho, a posição na sala (`w` = 1).
    pub posicao: [[f32; 4]; 2],
    /// Por olho, tangentes das bordas: esquerda, direita, cima, baixo.
    pub tangentes: [[f32; 4]; 2],
    /// x = segundos desde o começo, y = largura de um olho em pixels, z = altura em
    /// pixels, w = 0.
    pub tempo: [f32; 4],
}

/// Tamanho do bloco de constantes em bytes (múltiplo de 16, como o D3D11 exige).
pub const TAMANHO_CONSTANTES: usize = core::mem::size_of::<Constantes>();

const _: () = assert!(TAMANHO_CONSTANTES == 176);
const _: () = assert!(TAMANHO_CONSTANTES % 16 == 0);

impl Constantes {
    /// Bytes do bloco, na ordem da memória (little-endian, como a GPU lê).
    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        let mut saida = Vec::with_capacity(TAMANHO_CONSTANTES);
        let linhas = self.linhas.iter().flatten().flatten();
        let resto = self
            .posicao
            .iter()
            .flatten()
            .chain(self.tangentes.iter().flatten())
            .chain(self.tempo.iter());
        for valor in linhas.chain(resto) {
            saida.extend_from_slice(&valor.to_le_bytes());
        }
        saida
    }
}

/// Linhas da matriz de rotação de um quaternion (x, y, z, w). Normaliza antes;
/// quaternion nulo ou inválido vira identidade (não deixa a GPU desenhar lixo).
#[must_use]
pub fn linhas_da_rotacao(q: [f32; 4]) -> [[f32; 4]; 3] {
    let [x, y, z, w] = q;
    let norma = (x * x + y * y + z * z + w * w).sqrt();
    if !norma.is_finite() || norma < 1e-6 {
        return [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
    }
    let (x, y, z, w) = (x / norma, y / norma, z / norma, w / norma);
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
            0.0,
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
            0.0,
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
            0.0,
        ],
    ]
}

/// Visões fixas dos dois olhos (sem tracking): pessoa em pé no meio da sala,
/// olhando para a frente. O campo de visão vertical sai da proporção de cada olho
/// (`largura_olho` × `altura` pixels), para o pixel ficar quadrado.
#[must_use]
pub fn visoes_fixas(largura_olho: u32, altura: u32) -> [Visao; 2] {
    let meio_h = MEIO_FOV_HORIZONTAL_GRAUS.to_radians();
    let proporcao = if largura_olho == 0 {
        1.0
    } else {
        altura as f32 / largura_olho as f32
    };
    let meio_v = (meio_h.tan() * proporcao).atan();
    let fov = Fov {
        esquerda: -meio_h,
        direita: meio_h,
        cima: meio_v,
        baixo: -meio_v,
    };
    let olho = |x: f32| Visao {
        pose: Pose {
            orientacao: Pose::IDENTIDADE.orientacao,
            posicao: [x, ALTURA_OLHOS_M, 0.0],
        },
        fov,
    };
    [olho(-IPD_PADRAO_M / 2.0), olho(IPD_PADRAO_M / 2.0)]
}

/// Visões dos dois olhos a partir da pose mandada pelo óculos.
///
/// O óculos mede no espaço "LOCAL" do OpenXR, com a origem na altura dos olhos de
/// quando o app abriu; a sala tem o chão em y = 0. Por isso a posição sobe
/// [`ALTURA_OLHOS_M`]. Orientação e campo de visão passam como vieram (o protocolo
/// já recusou números impossíveis).
#[must_use]
pub fn visoes_da_pose(visoes: &bestafera_protocolo::controle::Visoes) -> [Visao; 2] {
    visoes.map(|olho| {
        let [x, y, z] = olho.posicao;
        let [esquerda, direita, cima, baixo] = olho.fov;
        Visao {
            pose: Pose {
                orientacao: olho.orientacao,
                posicao: [x, y + ALTURA_OLHOS_M, z],
            },
            fov: Fov {
                esquerda,
                direita,
                cima,
                baixo,
            },
        }
    })
}

/// Monta o bloco de constantes para as duas visões.
#[must_use]
pub fn constantes(
    visoes: &[Visao; 2],
    segundos: f32,
    largura_olho: u32,
    altura: u32,
) -> Constantes {
    let mut c = Constantes::default();
    for (indice, visao) in visoes.iter().enumerate() {
        let [px, py, pz] = visao.pose.posicao;
        let f = visao.fov;
        if let (Some(linhas), Some(posicao), Some(tangentes)) = (
            c.linhas.get_mut(indice),
            c.posicao.get_mut(indice),
            c.tangentes.get_mut(indice),
        ) {
            *linhas = linhas_da_rotacao(visao.pose.orientacao);
            *posicao = [px, py, pz, 1.0];
            *tangentes = [
                f.esquerda.tan(),
                f.direita.tan(),
                f.cima.tan(),
                f.baixo.tan(),
            ];
        }
    }
    c.tempo = [segundos, largura_olho as f32, altura as f32, 0.0];
    c
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod testes {
    use super::*;

    fn perto(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    /// Aplica as linhas a um vetor (o mesmo que o shader faz).
    fn girar(linhas: &[[f32; 4]; 3], v: [f32; 3]) -> [f32; 3] {
        let ponto = |l: &[f32; 4]| l[0] * v[0] + l[1] * v[1] + l[2] * v[2];
        [ponto(&linhas[0]), ponto(&linhas[1]), ponto(&linhas[2])]
    }

    #[test]
    fn identidade_e_quaternion_invalido() {
        let id = linhas_da_rotacao([0.0, 0.0, 0.0, 1.0]);
        assert_eq!(girar(&id, [1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);
        assert_eq!(linhas_da_rotacao([0.0; 4]), id);
        assert_eq!(linhas_da_rotacao([f32::NAN, 0.0, 0.0, 1.0]), id);
        // Não normalizado: mesmo resultado que o normalizado.
        assert_eq!(linhas_da_rotacao([0.0, 0.0, 0.0, 5.0]), id);
    }

    #[test]
    fn virar_a_cabeca_para_a_esquerda() {
        // 90° em torno de +Y (regra da mão direita): a frente (−Z) vira −X (esquerda).
        let meio = (core::f32::consts::FRAC_PI_4).sin();
        let r = linhas_da_rotacao([0.0, meio, 0.0, meio]);
        let frente = girar(&r, [0.0, 0.0, -1.0]);
        assert!(
            perto(frente[0], -1.0) && perto(frente[1], 0.0) && perto(frente[2], 0.0),
            "{frente:?}"
        );
        let cima = girar(&r, [0.0, 1.0, 0.0]);
        assert!(perto(cima[1], 1.0), "{cima:?}");
    }

    #[test]
    fn visoes_fixas_separam_os_olhos() {
        let [e, d] = visoes_fixas(1440, 1504);
        assert!(perto(d.pose.posicao[0] - e.pose.posicao[0], IPD_PADRAO_M));
        assert!(perto(e.pose.posicao[1], ALTURA_OLHOS_M));
        // Pixel quadrado: tan(vertical) / tan(horizontal) = altura / largura.
        let razao = e.fov.cima.tan() / e.fov.direita.tan();
        assert!(perto(razao, 1504.0 / 1440.0), "{razao}");
        assert!(e.fov.esquerda < 0.0 && e.fov.baixo < 0.0);
        // Largura zero não divide por zero.
        let [z, _] = visoes_fixas(0, 100);
        assert!(z.fov.cima.is_finite());
    }

    #[test]
    fn pose_do_oculos_vira_visao_na_sala() {
        use bestafera_protocolo::controle::Olho;
        let olho = |x: f32| Olho {
            orientacao: [0.0, 0.0, 0.0, 1.0],
            posicao: [x, -0.1, 0.2],
            fov: [-0.9, 0.8, 0.85, -0.95],
        };
        let [e, d] = visoes_da_pose(&[olho(-0.03), olho(0.03)]);
        assert!(perto(e.pose.posicao[1], ALTURA_OLHOS_M - 0.1));
        assert!(perto(d.pose.posicao[0], 0.03) && perto(d.pose.posicao[2], 0.2));
        assert_eq!(
            (e.fov.esquerda, e.fov.direita, e.fov.cima, e.fov.baixo),
            (-0.9, 0.8, 0.85, -0.95)
        );
    }

    #[test]
    fn constantes_no_layout_do_hlsl() {
        let visoes = visoes_fixas(1440, 1504);
        let c = constantes(&visoes, 2.5, 1440, 1504);
        let b = c.bytes();
        assert_eq!(b.len(), TAMANHO_CONSTANTES);
        // Primeiro float: linhas[0][0][0] = 1 (identidade).
        assert_eq!(&b[0..4], &1.0f32.to_le_bytes());
        // Registrador 6 = posição do olho esquerdo (depois das 6 linhas).
        let x = f32::from_le_bytes([b[96], b[97], b[98], b[99]]);
        assert!(perto(x, -IPD_PADRAO_M / 2.0));
        // Último registrador = tempo.
        let t = f32::from_le_bytes([b[160], b[161], b[162], b[163]]);
        assert!(perto(t, 2.5));
        assert!(perto(c.tangentes[0][0], visoes[0].fov.esquerda.tan()));
    }
}
