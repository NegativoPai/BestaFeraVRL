//! Encoder NVENC (placas NVIDIA) no Windows, pela API do Video Codec SDK 12.1.
//!
//! Dois caminhos de entrada ([`Entrada`]):
//! - `Nv12Cpu`: quadro NV12 na memória -> buffer de entrada do NVENC -> codifica;
//! - `TexturaGpu`: cada vaga tem uma textura RGBA da placa, registrada no NVENC; quem
//!   usa desenha nela ([`EncoderNvenc::alvo_livre`]) e o NVENC lê direto da GPU, sem
//!   cópia pela CPU (o mesmo caminho que a textura do SteamVR vai usar na fase 3).
//!
//! Modo assíncrono: o encoder tem [`VAGAS`] pares de buffers (entrada + saída) e um
//! evento do Windows por par. [`EncoderNvenc::enviar`] entrega o quadro à GPU e volta
//! na hora; [`EncoderNvenc::receber_ate`] espera o evento do quadro mais antigo, no
//! máximo até a hora do próximo quadro. Assim a CPU prepara o quadro seguinte enquanto
//! a GPU ainda codifica o anterior, e um quadro que demora mais que o período não
//! derruba o fps. Se o driver não tiver modo assíncrono, o mesmo código roda no modo
//! síncrono (a leitura da saída bloqueia).
//!
//! Ajustes para baixa latência: preset P1 com tuning "ultra low latency", taxa de
//! bits constante com buffer de um quadro (VBV), sem B-frames, SPS/PPS repetidos em
//! todo quadro-chave (o óculos pode entrar no meio) e quadro-chave a cada segundo
//! (na fase 1 ainda não existe o pedido de recuperação vindo do óculos).
//!
//! Segurança:
//! - a `nvEncodeAPI64.dll` (instalada pelo driver) é carregada só de `System32`,
//!   nunca da pasta atual, contra DLL plantada;
//! - versão mínima da API conferida antes de qualquer chamada;
//! - todo recurso (sessão, buffers, eventos, DLL) é liberado no `Drop`, inclusive se
//!   a criação falhar no meio; antes de liberar, espera a GPU terminar os quadros em
//!   andamento (no máximo [`ESPERA_MAXIMA`] por quadro), para o driver não escrever
//!   em buffer já destruído.

// Este módulo conversa com uma API em C: o `unsafe` é inevitável e fica só aqui.
// Cada bloco diz por que a chamada é segura.
#![allow(unsafe_code)]

use core::ffi::{CStr, c_void};
use core::ptr;
use core::time::Duration;
use std::time::Instant;

use nvenc_sys as nv;
use windows::Win32::Foundation::{
    CloseHandle, FreeLibrary, HANDLE, HMODULE, WAIT_EVENT, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device, ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CancelWaitableTimer, CreateEventW,
    CreateWaitableTimerExW, SetWaitableTimer, TIMER_ALL_ACCESS, WaitForMultipleObjects,
    WaitForSingleObject,
};
use windows::core::{Interface, PCWSTR, s, w};

use super::{Codec, Configuracao, Entrada, QuadroCodificado};
use crate::padrao::QuadroNv12;

/// Identificador PCI da NVIDIA.
const FABRICANTE_NVIDIA: u32 = 0x10DE;

/// Versão mínima da API do NVENC: 12.1 (driver 531.61 ou mais novo).
const VERSAO_MINIMA: u32 = (12 << 4) | 1;

/// Quantos quadros podem estar na GPU ao mesmo tempo. Três é o que o SDK sugere para
/// baixa latência: um codificando, um esperando e um sendo preenchido pela CPU. Mais
/// vagas não deixam nada mais rápido, só aumentam o atraso quando a GPU atrasa.
pub const VAGAS: usize = 3;

/// Tempo máximo esperando a GPU terminar um quadro. Um quadro leva milissegundos;
/// passar disto quer dizer driver travado ou placa removida.
pub const ESPERA_MAXIMA: Duration = Duration::from_secs(2);

/// Erros do encoder, com o que o usuário pode fazer.
#[derive(Debug)]
pub enum ErroNvenc {
    /// Nenhuma placa NVIDIA encontrada.
    SemGpuNvidia,
    /// Falha do DirectX ao abrir a placa.
    DirectX(windows::core::Error),
    /// `nvEncodeAPI64.dll` não está no `System32` (driver NVIDIA não instalado).
    DllNaoEncontrada(windows::core::Error),
    /// A DLL ou a lista de funções não tem uma função esperada.
    FuncaoAusente(&'static str),
    /// Driver antigo demais para a API 12.1.
    DriverAntigo {
        /// Versão máxima suportada pelo driver, no formato `(major << 4) | minor`.
        suportada: u32,
    },
    /// Uma chamada do NVENC falhou.
    Chamada {
        /// Qual chamada.
        etapa: &'static str,
        /// Código `NVENCSTATUS`.
        codigo: u32,
        /// Mensagem do driver, se houver.
        detalhe: String,
    },
    /// O quadro não tem o tamanho configurado, ou o driver devolveu um buffer estranho.
    Tamanho,
    /// Todas as vagas estão com quadros na GPU: chame `receber` antes de `enviar`.
    FilaCheia,
    /// Chamada do caminho errado (`enviar` com entrada de textura ou vice-versa).
    EntradaErrada,
    /// A GPU não terminou um quadro em [`ESPERA_MAXIMA`].
    GpuNaoRespondeu,
    /// Falha do Windows ao criar ou esperar um evento.
    Windows(windows::core::Error),
}

impl core::fmt::Display for ErroNvenc {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::SemGpuNvidia => write!(f, "nenhuma placa de vídeo NVIDIA encontrada"),
            Self::DirectX(e) => write!(f, "o DirectX não abriu a placa NVIDIA: {e}"),
            Self::DllNaoEncontrada(e) => write!(
                f,
                "nvEncodeAPI64.dll não encontrada no System32; instale o driver da NVIDIA ({e})"
            ),
            Self::FuncaoAusente(nome) => write!(f, "o driver da NVIDIA não tem a função {nome}"),
            Self::DriverAntigo { suportada } => write!(
                f,
                "driver da NVIDIA antigo (API {}.{}); atualize para o 531.61 ou mais novo",
                suportada >> 4,
                suportada & 0xF
            ),
            Self::Chamada {
                etapa,
                codigo,
                detalhe,
            } => write!(f, "NVENC falhou em {etapa} (código {codigo}): {detalhe}"),
            Self::Tamanho => write!(f, "tamanho de quadro ou de buffer inesperado"),
            Self::FilaCheia => write!(f, "todas as vagas do encoder estão ocupadas"),
            Self::EntradaErrada => write!(f, "quadro enviado pelo caminho errado do encoder"),
            Self::GpuNaoRespondeu => write!(
                f,
                "a GPU não terminou o quadro em {} s (driver travado?)",
                ESPERA_MAXIMA.as_secs()
            ),
            Self::Windows(e) => write!(f, "o Windows recusou um evento de espera: {e}"),
        }
    }
}

impl std::error::Error for ErroNvenc {}

/// A DLL do NVENC, liberada com `FreeLibrary` ao sair de escopo.
struct Biblioteca(HMODULE);

impl Drop for Biblioteca {
    fn drop(&mut self) {
        // SAFETY: o HMODULE veio de LoadLibraryExW e é liberado uma única vez, aqui.
        // Quando este Drop roda, a sessão do NVENC já foi destruída (ver EncoderNvenc::drop).
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

/// Um evento do Windows (reinício automático), fechado no `Drop`.
struct Evento(HANDLE);

impl Evento {
    fn new() -> Result<Self, ErroNvenc> {
        // SAFETY: sem atributos nem nome (evento só deste processo); reinício
        // automático, começa desligado. O handle é checado pelo `?`.
        let handle = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map_err(ErroNvenc::Windows)?;
        Ok(Self(handle))
    }
}

impl Drop for Evento {
    fn drop(&mut self) {
        // SAFETY: handle criado por CreateEventW e fechado uma única vez, aqui. Quando
        // este Drop roda, o evento já saiu do NVENC (ver EncoderNvenc::drop).
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Temporizador para acordar na hora do próximo quadro com precisão de microssegundos
/// (o tempo limite comum do Windows anda em passos de ~15,6 ms, grande demais a 72 qps).
struct Temporizador(HANDLE);

impl Temporizador {
    fn new() -> Result<Self, ErroNvenc> {
        let criar = |flags| {
            // SAFETY: sem atributos nem nome (só deste processo); flags e acesso fixos.
            unsafe { CreateWaitableTimerExW(None, PCWSTR::null(), flags, TIMER_ALL_ACCESS.0) }
        };
        // Alta resolução existe desde o Windows 10 1803; antes disso, o comum.
        let handle = criar(CREATE_WAITABLE_TIMER_HIGH_RESOLUTION)
            .or_else(|_| criar(0))
            .map_err(ErroNvenc::Windows)?;
        Ok(Self(handle))
    }

    /// Liga o temporizador para tocar daqui a `falta`.
    fn armar(&self, falta: Duration) -> Result<(), ErroNvenc> {
        // Relativo = negativo, em unidades de 100 ns; pelo menos uma unidade.
        let unidades = i64::try_from(falta.as_nanos().div_ceil(100)).unwrap_or(i64::MAX);
        let prazo = unidades.max(1).saturating_neg();
        // SAFETY: handle vivo; `prazo` vive durante a chamada; sem rotina de APC.
        unsafe { SetWaitableTimer(self.0, &raw const prazo, 0, None, None, false) }
            .map_err(ErroNvenc::Windows)
    }

    fn desarmar(&self) {
        // SAFETY: handle vivo. Falhar aqui só deixa um toque sobrando, que `esperar`
        // ignora conferindo o relógio.
        unsafe {
            let _ = CancelWaitableTimer(self.0);
        }
    }
}

impl Drop for Temporizador {
    fn drop(&mut self) {
        // SAFETY: handle criado por CreateWaitableTimerExW e fechado uma única vez.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Um par de buffers (entrada + saída) e o que se sabe do quadro que está nele.
struct Vaga {
    /// Buffer de entrada do NVENC (só na entrada `Nv12Cpu`).
    entrada: nv::NV_ENC_INPUT_PTR,
    /// Textura da placa onde o quadro é desenhado (só na entrada `TexturaGpu`).
    textura: Option<ID3D11Texture2D>,
    /// Vista de desenho da textura.
    alvo: Option<ID3D11RenderTargetView>,
    /// A textura registrada no NVENC.
    registrado: nv::NV_ENC_REGISTERED_PTR,
    /// A textura mapeada para o quadro em andamento (desmapeada ao ler a saída).
    mapeado: nv::NV_ENC_INPUT_PTR,
    saida: nv::NV_ENC_OUTPUT_PTR,
    /// Evento que o driver liga ao terminar o quadro (só no modo assíncrono).
    evento: Option<Evento>,
    /// `true` depois de `nvEncRegisterAsyncEvent` dar certo.
    evento_registrado: bool,
    numero: u64,
    tempo_copia: Duration,
    enviado_em: Instant,
}

/// Encoder NVENC pronto para receber quadros NV12.
///
/// Uso: [`enviar`](Self::enviar) um quadro por período e, entre um e outro,
/// [`receber_ate`](Self::receber_ate) a hora do próximo. Os quadros saem na ordem em
/// que entraram. No fim, [`receber`](Self::receber) até devolver `None`.
pub struct EncoderNvenc {
    api: nv::NV_ENCODE_API_FUNCTION_LIST,
    sessao: *mut c_void,
    configuracao: Configuracao,
    indice: u32,
    assincrono: bool,
    vagas: Vec<Vaga>,
    /// Vaga que recebe o próximo quadro enviado.
    proxima: usize,
    /// Vaga do quadro mais antigo ainda na GPU.
    mais_antiga: usize,
    /// Quantos quadros estão na GPU agora.
    em_andamento: usize,
    temporizador: Option<Temporizador>,
    // Ordem de liberação: o Drop do EncoderNvenc espera a GPU e fecha a sessão; depois
    // os campos caem na ordem em que estão escritos (eventos e texturas, temporizador,
    // placa, DLL).
    dispositivo: ID3D11Device,
    _biblioteca: Biblioteca,
}

/// Próxima vaga no anel.
fn avancar(vaga: usize) -> usize {
    let seguinte = vaga.saturating_add(1);
    if seguinte >= VAGAS { 0 } else { seguinte }
}

/// Milissegundos para o tempo limite do Windows, arredondados para cima.
fn em_ms(duracao: Duration) -> u32 {
    u32::try_from(duracao.as_micros().div_ceil(1000)).unwrap_or(u32::MAX)
}

/// GUIDs do codec e do perfil.
fn guids(codec: Codec) -> (nv::GUID, nv::GUID) {
    match codec {
        Codec::H264 => (
            nv::NV_ENC_CODEC_H264_GUID,
            nv::NV_ENC_H264_PROFILE_HIGH_GUID,
        ),
        Codec::Hevc => (
            nv::NV_ENC_CODEC_HEVC_GUID,
            nv::NV_ENC_HEVC_PROFILE_MAIN_GUID,
        ),
    }
}

/// Chama uma função da lista do NVENC e transforma o status em `Result`.
macro_rules! nvenc {
    ($api:expr, $sessao:expr, $funcao:ident ( $($arg:expr),* $(,)? )) => {{
        let funcao = $api.$funcao.ok_or(ErroNvenc::FuncaoAusente(stringify!($funcao)))?;
        // SAFETY: a função veio da lista preenchida por NvEncodeAPICreateInstance para
        // a versão de API conferida; os argumentos são structs zeradas com `version`
        // preenchida ou ponteiros para variáveis vivas durante toda a chamada.
        let status = unsafe { funcao($($arg),*) };
        verificar(&$api, $sessao, status, stringify!($funcao))
    }};
}

fn verificar(
    api: &nv::NV_ENCODE_API_FUNCTION_LIST,
    sessao: *mut c_void,
    status: nv::NVENCSTATUS,
    etapa: &'static str,
) -> Result<(), ErroNvenc> {
    if status == nv::_NVENCSTATUS_NV_ENC_SUCCESS {
        return Ok(());
    }
    let mut detalhe = String::new();
    if let (Some(ultimo_erro), false) = (api.nvEncGetLastErrorString, sessao.is_null()) {
        // SAFETY: a sessão é válida (não nula, aberta por nós) e o driver devolve uma
        // string C terminada em zero que vive até a próxima chamada na sessão.
        let texto = unsafe { ultimo_erro(sessao) };
        if !texto.is_null() {
            // SAFETY: ponteiro não nulo para string terminada em zero (contrato da API).
            detalhe = unsafe { CStr::from_ptr(texto) }
                .to_string_lossy()
                .into_owned();
        }
    }
    Err(ErroNvenc::Chamada {
        etapa,
        codigo: status,
        detalhe,
    })
}

/// Struct do NVENC toda zerada.
fn zerada<T>() -> T {
    // SAFETY: só é usada com structs do nvEncodeAPI.h, feitas de inteiros, arrays,
    // ponteiros e `Option<fn>`; todos têm zero como valor válido (o próprio SDK
    // manda zerar com memset antes de usar).
    unsafe { core::mem::zeroed() }
}

/// Abre a primeira placa NVIDIA pelo DXGI (num notebook, a integrada vem antes).
fn abrir_placa_nvidia() -> Result<ID3D11Device, ErroNvenc> {
    // SAFETY: função COM sem ponteiros de entrada; o resultado é checado.
    let fabrica: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.map_err(ErroNvenc::DirectX)?;
    let mut numero = 0u32;
    let adaptador = loop {
        // SAFETY: EnumAdapters1 devolve erro quando acaba a lista; não há ponteiros nossos.
        let Ok(adaptador) = (unsafe { fabrica.EnumAdapters1(numero) }) else {
            return Err(ErroNvenc::SemGpuNvidia);
        };
        // SAFETY: adaptador válido recém-obtido.
        let descricao = unsafe { adaptador.GetDesc1() }.map_err(ErroNvenc::DirectX)?;
        if descricao.VendorId == FABRICANTE_NVIDIA {
            break adaptador;
        }
        numero = numero.checked_add(1).ok_or(ErroNvenc::SemGpuNvidia)?;
    };
    let adaptador: IDXGIAdapter = adaptador.cast().map_err(ErroNvenc::DirectX)?;

    let mut dispositivo: Option<ID3D11Device> = None;
    // SAFETY: adaptador válido; `dispositivo` vive até o fim da chamada; driver
    // UNKNOWN é o exigido quando se passa um adaptador.
    unsafe {
        D3D11CreateDevice(
            &adaptador,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&raw mut dispositivo),
            None,
            None,
        )
    }
    .map_err(ErroNvenc::DirectX)?;
    dispositivo.ok_or(ErroNvenc::SemGpuNvidia)
}

/// Carrega a DLL do NVENC de `System32`, confere a versão e preenche a lista de funções.
fn carregar_api() -> Result<(Biblioteca, nv::NV_ENCODE_API_FUNCTION_LIST), ErroNvenc> {
    // SAFETY: nome fixo; LOAD_LIBRARY_SEARCH_SYSTEM32 impede achar a DLL na pasta atual.
    let modulo =
        unsafe { LoadLibraryExW(w!("nvEncodeAPI64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(ErroNvenc::DllNaoEncontrada)?;
    let biblioteca = Biblioteca(modulo);

    // SAFETY: módulo válido e nome fixo terminado em zero.
    let versao_maxima =
        unsafe { GetProcAddress(biblioteca.0, s!("NvEncodeAPIGetMaxSupportedVersion")) }.ok_or(
            ErroNvenc::FuncaoAusente("NvEncodeAPIGetMaxSupportedVersion"),
        )?;
    // SAFETY: a função exportada tem exatamente esta assinatura (nvEncodeAPI.h:4272).
    let versao_maxima: nv::NvEncodeAPIGetMaxSupportedVersion =
        unsafe { core::mem::transmute(versao_maxima) };
    let mut suportada = 0u32;
    // SAFETY: ponteiro para variável local viva.
    let status = unsafe { versao_maxima(&raw mut suportada) };
    if status != nv::_NVENCSTATUS_NV_ENC_SUCCESS || suportada < VERSAO_MINIMA {
        return Err(ErroNvenc::DriverAntigo { suportada });
    }

    // SAFETY: módulo válido e nome fixo terminado em zero.
    let criar = unsafe { GetProcAddress(biblioteca.0, s!("NvEncodeAPICreateInstance")) }
        .ok_or(ErroNvenc::FuncaoAusente("NvEncodeAPICreateInstance"))?;
    // SAFETY: a função exportada tem exatamente esta assinatura (nvEncodeAPI.h:4443).
    let criar: nv::NvEncodeAPICreateInstance = unsafe { core::mem::transmute(criar) };
    let mut api: nv::NV_ENCODE_API_FUNCTION_LIST = zerada();
    api.version = nv::NV_ENCODE_API_FUNCTION_LIST_VER;
    // SAFETY: lista zerada com a versão certa, viva durante a chamada.
    let status = unsafe { criar(&raw mut api) };
    verificar(&api, ptr::null_mut(), status, "NvEncodeAPICreateInstance")?;
    Ok((biblioteca, api))
}

impl EncoderNvenc {
    /// Abre a placa NVIDIA e prepara o encoder.
    ///
    /// # Errors
    ///
    /// [`ErroNvenc`] com o motivo (sem placa NVIDIA, driver antigo, configuração recusada...).
    pub fn new(configuracao: Configuracao) -> Result<Self, ErroNvenc> {
        let dispositivo = abrir_placa_nvidia()?;
        let (biblioteca, api) = carregar_api()?;

        let mut encoder = Self {
            api,
            sessao: ptr::null_mut(),
            configuracao,
            indice: 0,
            assincrono: false,
            vagas: Vec::with_capacity(VAGAS),
            proxima: 0,
            mais_antiga: 0,
            em_andamento: 0,
            temporizador: None,
            dispositivo,
            _biblioteca: biblioteca,
        };
        // A partir daqui, qualquer `?` cai no Drop, que libera o que já foi criado.
        encoder.abrir_sessao()?;
        encoder.assincrono = encoder.suporta_assincrono()?;
        if encoder.assincrono {
            encoder.temporizador = Some(Temporizador::new()?);
        }
        encoder.inicializar()?;
        encoder.criar_vagas()?;
        Ok(encoder)
    }

    /// `true` se o encoder roda no modo assíncrono (eventos do Windows).
    pub fn assincrono(&self) -> bool {
        self.assincrono
    }

    /// Quantos quadros estão na GPU agora (de 0 a [`VAGAS`]).
    pub fn em_andamento(&self) -> usize {
        self.em_andamento
    }

    /// A placa (Direct3D 11) do encoder: quem desenha nas texturas usa a mesma.
    pub fn dispositivo(&self) -> &ID3D11Device {
        &self.dispositivo
    }

    /// Onde desenhar o próximo quadro (entrada `TexturaGpu`): a textura da próxima
    /// vaga livre. Depois de desenhar, chame [`enviar_textura`](Self::enviar_textura).
    ///
    /// # Errors
    ///
    /// [`ErroNvenc::FilaCheia`] se não há vaga livre (chame `receber` antes) ou
    /// [`ErroNvenc::EntradaErrada`] na entrada `Nv12Cpu`.
    pub fn alvo_livre(&self) -> Result<&ID3D11RenderTargetView, ErroNvenc> {
        if self.em_andamento >= VAGAS {
            return Err(ErroNvenc::FilaCheia);
        }
        self.vagas
            .get(self.proxima)
            .and_then(|v| v.alvo.as_ref())
            .ok_or(ErroNvenc::EntradaErrada)
    }

    fn abrir_sessao(&mut self) -> Result<(), ErroNvenc> {
        let mut parametros: nv::NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS = zerada();
        parametros.version = nv::NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
        parametros.deviceType = nv::_NV_ENC_DEVICE_TYPE_NV_ENC_DEVICE_TYPE_DIRECTX;
        parametros.device = self.dispositivo.as_raw();
        parametros.apiVersion = nv::NVENCAPI_VERSION;
        let mut sessao = ptr::null_mut();
        nvenc!(
            self.api,
            ptr::null_mut(),
            nvEncOpenEncodeSessionEx(&raw mut parametros, &raw mut sessao)
        )?;
        self.sessao = sessao;
        Ok(())
    }

    /// Pergunta ao driver se esta placa codifica no modo assíncrono.
    fn suporta_assincrono(&self) -> Result<bool, ErroNvenc> {
        let (codec_guid, _) = guids(self.configuracao.codec);
        let mut pedido: nv::NV_ENC_CAPS_PARAM = zerada();
        pedido.version = nv::NV_ENC_CAPS_PARAM_VER;
        pedido.capsToQuery = nv::_NV_ENC_CAPS_NV_ENC_CAPS_ASYNC_ENCODE_SUPPORT;
        let mut valor: core::ffi::c_int = 0;
        nvenc!(
            self.api,
            self.sessao,
            nvEncGetEncodeCaps(self.sessao, codec_guid, &raw mut pedido, &raw mut valor)
        )?;
        Ok(valor != 0)
    }

    fn inicializar(&mut self) -> Result<(), ErroNvenc> {
        let c = self.configuracao;
        let (codec_guid, perfil_guid) = guids(c.codec);
        let preset_guid = nv::NV_ENC_PRESET_P1_GUID;
        let ajuste = nv::NV_ENC_TUNING_INFO_NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;

        let mut preset: nv::NV_ENC_PRESET_CONFIG = zerada();
        preset.version = nv::NV_ENC_PRESET_CONFIG_VER;
        preset.presetCfg.version = nv::NV_ENC_CONFIG_VER;
        nvenc!(
            self.api,
            self.sessao,
            nvEncGetEncodePresetConfigEx(
                self.sessao,
                codec_guid,
                preset_guid,
                ajuste,
                &raw mut preset
            )
        )?;

        let mut config = preset.presetCfg;
        config.version = nv::NV_ENC_CONFIG_VER;
        config.profileGUID = perfil_guid;
        // Quadro-chave a cada segundo: na fase 1 é o único jeito de o óculos se
        // recuperar de perda. Sem B-frames (frameIntervalP = 1): B-frame atrasa.
        config.gopLength = c.fps;
        config.frameIntervalP = 1;
        config.rcParams.rateControlMode = nv::_NV_ENC_PARAMS_RC_MODE_NV_ENC_PARAMS_RC_CBR;
        config.rcParams.averageBitRate = c.bits_por_segundo;
        config.rcParams.maxBitRate = c.bits_por_segundo;
        // VBV de um quadro: nenhum quadro fica muito maior que a média (menos picos na rede).
        let por_quadro = c
            .bits_por_segundo
            .checked_div(c.fps)
            .ok_or(ErroNvenc::Tamanho)?;
        config.rcParams.vbvBufferSize = por_quadro;
        config.rcParams.vbvInitialDelay = por_quadro;
        match c.codec {
            Codec::H264 => {
                // SAFETY: a união é a do codec escolhido acima (H.264).
                let h264 = unsafe { &mut config.encodeCodecConfig.h264Config };
                h264.idrPeriod = c.fps;
                h264.set_repeatSPSPPS(1);
            }
            Codec::Hevc => {
                // SAFETY: a união é a do codec escolhido acima (HEVC).
                let hevc = unsafe { &mut config.encodeCodecConfig.hevcConfig };
                hevc.idrPeriod = c.fps;
                hevc.set_repeatSPSPPS(1);
            }
        }

        let mut inicio: nv::NV_ENC_INITIALIZE_PARAMS = zerada();
        inicio.version = nv::NV_ENC_INITIALIZE_PARAMS_VER;
        inicio.encodeGUID = codec_guid;
        inicio.presetGUID = preset_guid;
        inicio.tuningInfo = ajuste;
        inicio.encodeWidth = c.largura;
        inicio.encodeHeight = c.altura;
        inicio.darWidth = c.largura;
        inicio.darHeight = c.altura;
        inicio.maxEncodeWidth = c.largura;
        inicio.maxEncodeHeight = c.altura;
        inicio.frameRateNum = c.fps;
        inicio.frameRateDen = 1;
        inicio.enablePTD = 1;
        inicio.enableEncodeAsync = u32::from(self.assincrono);
        inicio.encodeConfig = &raw mut config;
        nvenc!(
            self.api,
            self.sessao,
            nvEncInitializeEncoder(self.sessao, &raw mut inicio)
        )
    }

    /// Cria as [`VAGAS`] (buffers de entrada e saída e, no modo assíncrono, o evento
    /// registrado no driver). Cada vaga entra na lista logo que nasce, para o `Drop`
    /// liberar o que já existir se algo falhar no meio.
    fn criar_vagas(&mut self) -> Result<(), ErroNvenc> {
        for _ in 0..VAGAS {
            self.vagas.push(Vaga {
                entrada: ptr::null_mut(),
                textura: None,
                alvo: None,
                registrado: ptr::null_mut(),
                mapeado: ptr::null_mut(),
                saida: ptr::null_mut(),
                evento: None,
                evento_registrado: false,
                numero: 0,
                tempo_copia: Duration::ZERO,
                enviado_em: Instant::now(),
            });
            let indice = self.vagas.len().saturating_sub(1);

            match self.configuracao.entrada {
                Entrada::Nv12Cpu => {
                    let mut entrada: nv::NV_ENC_CREATE_INPUT_BUFFER = zerada();
                    entrada.version = nv::NV_ENC_CREATE_INPUT_BUFFER_VER;
                    entrada.width = self.configuracao.largura;
                    entrada.height = self.configuracao.altura;
                    entrada.bufferFmt = nv::_NV_ENC_BUFFER_FORMAT_NV_ENC_BUFFER_FORMAT_NV12;
                    nvenc!(
                        self.api,
                        self.sessao,
                        nvEncCreateInputBuffer(self.sessao, &raw mut entrada)
                    )?;
                    self.vaga(indice)?.entrada = entrada.inputBuffer;
                }
                Entrada::TexturaGpu => self.criar_textura(indice)?,
            }

            let mut saida: nv::NV_ENC_CREATE_BITSTREAM_BUFFER = zerada();
            saida.version = nv::NV_ENC_CREATE_BITSTREAM_BUFFER_VER;
            nvenc!(
                self.api,
                self.sessao,
                nvEncCreateBitstreamBuffer(self.sessao, &raw mut saida)
            )?;
            self.vaga(indice)?.saida = saida.bitstreamBuffer;

            if self.assincrono {
                let evento = Evento::new()?;
                let handle = evento.0;
                self.vaga(indice)?.evento = Some(evento);
                let mut registro: nv::NV_ENC_EVENT_PARAMS = zerada();
                registro.version = nv::NV_ENC_EVENT_PARAMS_VER;
                registro.completionEvent = handle.0;
                nvenc!(
                    self.api,
                    self.sessao,
                    nvEncRegisterAsyncEvent(self.sessao, &raw mut registro)
                )?;
                self.vaga(indice)?.evento_registrado = true;
            }
        }
        Ok(())
    }

    fn vaga(&mut self, indice: usize) -> Result<&mut Vaga, ErroNvenc> {
        self.vagas.get_mut(indice).ok_or(ErroNvenc::Tamanho)
    }

    /// Cria a textura RGBA de uma vaga, a vista de desenho e o registro no NVENC.
    fn criar_textura(&mut self, indice: usize) -> Result<(), ErroNvenc> {
        let descricao = D3D11_TEXTURE2D_DESC {
            Width: self.configuracao.largura,
            Height: self.configuracao.altura,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: u32::try_from(D3D11_BIND_RENDER_TARGET.0).unwrap_or(0),
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut textura = None;
        // SAFETY: descrição válida e viva; sem dados iniciais; saída aponta para
        // variável viva.
        unsafe {
            self.dispositivo
                .CreateTexture2D(&raw const descricao, None, Some(&raw mut textura))
        }
        .map_err(ErroNvenc::DirectX)?;
        let textura = textura.ok_or(ErroNvenc::Tamanho)?;
        let mut alvo = None;
        // SAFETY: textura desta placa, criada com BIND_RENDER_TARGET; sem descrição
        // (usa a da textura); saída aponta para variável viva.
        unsafe {
            self.dispositivo
                .CreateRenderTargetView(&textura, None, Some(&raw mut alvo))
        }
        .map_err(ErroNvenc::DirectX)?;

        let mut registro: nv::NV_ENC_REGISTER_RESOURCE = zerada();
        registro.version = nv::NV_ENC_REGISTER_RESOURCE_VER;
        registro.resourceType = nv::_NV_ENC_INPUT_RESOURCE_TYPE_NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;
        registro.width = self.configuracao.largura;
        registro.height = self.configuracao.altura;
        registro.pitch = 0;
        registro.resourceToRegister = textura.as_raw();
        // ABGR do NVENC = bytes R, G, B, A na memória = DXGI R8G8B8A8_UNORM.
        registro.bufferFormat = nv::_NV_ENC_BUFFER_FORMAT_NV_ENC_BUFFER_FORMAT_ABGR;
        registro.bufferUsage = nv::_NV_ENC_BUFFER_USAGE_NV_ENC_INPUT_IMAGE;
        // A textura entra na vaga antes de registrar: se o registro falhar, o Drop
        // ainda a libera.
        let vaga = self.vaga(indice)?;
        vaga.textura = Some(textura);
        vaga.alvo = alvo;
        nvenc!(
            self.api,
            self.sessao,
            nvEncRegisterResource(self.sessao, &raw mut registro)
        )?;
        self.vaga(indice)?.registrado = registro.registeredResource;
        Ok(())
    }

    /// Entrega à GPU o quadro desenhado na textura de [`alvo_livre`](Self::alvo_livre)
    /// e volta sem esperar a codificação.
    ///
    /// # Errors
    ///
    /// [`ErroNvenc::FilaCheia`], [`ErroNvenc::EntradaErrada`] na entrada `Nv12Cpu`, ou
    /// a falha do NVENC.
    pub fn enviar_textura(
        &mut self,
        numero: u64,
        carimbo_us: u64,
        forcar_chave: bool,
    ) -> Result<(), ErroNvenc> {
        if self.em_andamento >= VAGAS {
            return Err(ErroNvenc::FilaCheia);
        }
        let indice = self.proxima;
        let registrado = self.vagas.get(indice).ok_or(ErroNvenc::Tamanho)?.registrado;
        if registrado.is_null() {
            return Err(ErroNvenc::EntradaErrada);
        }
        let mut mapa: nv::NV_ENC_MAP_INPUT_RESOURCE = zerada();
        mapa.version = nv::NV_ENC_MAP_INPUT_RESOURCE_VER;
        mapa.registeredResource = registrado;
        nvenc!(
            self.api,
            self.sessao,
            nvEncMapInputResource(self.sessao, &raw mut mapa)
        )?;
        self.vaga(indice)?.mapeado = mapa.mappedResource;
        let resultado = self.codificar(
            indice,
            mapa.mappedResource,
            mapa.mappedBufferFmt,
            self.configuracao.largura,
            Duration::ZERO,
            (numero, carimbo_us, forcar_chave),
        );
        if resultado.is_err() {
            // O quadro não entrou: a textura volta a ficar livre.
            self.desmapear(indice);
        }
        resultado
    }

    /// Desmapeia a textura da vaga, se estiver mapeada. Erro aqui não tem o que
    /// fazer além de seguir (o próximo map da mesma textura avisaria).
    fn desmapear(&mut self, indice: usize) {
        let Some(vaga) = self.vagas.get_mut(indice) else {
            return;
        };
        if vaga.mapeado.is_null() {
            return;
        }
        if let Some(desmapear) = self.api.nvEncUnmapInputResource {
            // SAFETY: recurso mapeado nesta sessão, desmapeado uma única vez.
            let _ = unsafe { desmapear(self.sessao, vaga.mapeado) };
        }
        vaga.mapeado = ptr::null_mut();
    }

    /// Entrega um quadro à GPU e volta sem esperar a codificação. `numero` volta junto
    /// com o quadro codificado; `forcar_chave` pede um quadro-chave agora.
    ///
    /// # Errors
    ///
    /// [`ErroNvenc::FilaCheia`] se as [`VAGAS`] estiverem ocupadas (chame
    /// [`receber`](Self::receber) antes), [`ErroNvenc::Tamanho`] se o quadro tiver
    /// outro tamanho, ou a falha do NVENC.
    pub fn enviar(
        &mut self,
        quadro: &QuadroNv12,
        numero: u64,
        carimbo_us: u64,
        forcar_chave: bool,
    ) -> Result<(), ErroNvenc> {
        let largura = usize::try_from(self.configuracao.largura).map_err(|_| ErroNvenc::Tamanho)?;
        let altura = usize::try_from(self.configuracao.altura).map_err(|_| ErroNvenc::Tamanho)?;
        if quadro.largura != largura || quadro.altura != altura {
            return Err(ErroNvenc::Tamanho);
        }
        if self.em_andamento >= VAGAS {
            return Err(ErroNvenc::FilaCheia);
        }
        let indice = self.proxima;
        let entrada = self.vagas.get(indice).ok_or(ErroNvenc::Tamanho)?.entrada;
        if entrada.is_null() {
            return Err(ErroNvenc::EntradaErrada);
        }

        let inicio_copia = Instant::now();
        let pitch = self.copiar_entrada(entrada, quadro)?;
        let tempo_copia = inicio_copia.elapsed();
        self.codificar(
            indice,
            entrada,
            nv::_NV_ENC_BUFFER_FORMAT_NV_ENC_BUFFER_FORMAT_NV12,
            pitch,
            tempo_copia,
            (numero, carimbo_us, forcar_chave),
        )
    }

    /// Manda a vaga `indice` para a GPU com a imagem em `entrada` e avança a fila.
    /// Comum aos dois caminhos: buffer NV12 preenchido pela CPU ou textura mapeada.
    fn codificar(
        &mut self,
        indice: usize,
        entrada: nv::NV_ENC_INPUT_PTR,
        formato: nv::NV_ENC_BUFFER_FORMAT,
        pitch: u32,
        tempo_copia: Duration,
        (numero, carimbo_us, forcar_chave): (u64, u64, bool),
    ) -> Result<(), ErroNvenc> {
        let vaga = self.vagas.get(indice).ok_or(ErroNvenc::Tamanho)?;
        let saida = vaga.saida;
        let evento = vaga.evento.as_ref().map_or(ptr::null_mut(), |e| e.0.0);
        let enviado_em = Instant::now();

        let mut imagem: nv::NV_ENC_PIC_PARAMS = zerada();
        imagem.version = nv::NV_ENC_PIC_PARAMS_VER;
        imagem.inputWidth = self.configuracao.largura;
        imagem.inputHeight = self.configuracao.altura;
        imagem.inputPitch = pitch;
        imagem.inputBuffer = entrada;
        imagem.outputBitstream = saida;
        imagem.completionEvent = evento;
        imagem.bufferFmt = formato;
        imagem.pictureStruct = nv::_NV_ENC_PIC_STRUCT_NV_ENC_PIC_STRUCT_FRAME;
        imagem.inputTimeStamp = carimbo_us;
        imagem.frameIdx = self.indice;
        if forcar_chave {
            // IDR com SPS/PPS junto: o óculos consegue começar a decodificar só com ele.
            imagem.encodePicFlags = nv::_NV_ENC_PIC_FLAGS_NV_ENC_PIC_FLAG_FORCEIDR
                | nv::_NV_ENC_PIC_FLAGS_NV_ENC_PIC_FLAG_OUTPUT_SPSPPS;
        }
        self.indice = self.indice.wrapping_add(1);

        let funcao = self
            .api
            .nvEncEncodePicture
            .ok_or(ErroNvenc::FuncaoAusente("nvEncEncodePicture"))?;
        // SAFETY: sessão aberta, buffers e evento desta sessão, struct viva na chamada.
        let status = unsafe { funcao(self.sessao, &raw mut imagem) };
        if status == nv::_NVENCSTATUS_NV_ENC_ERR_NEED_MORE_INPUT {
            // Só acontece com B-frames, que estão desligados. Se acontecer, a saída
            // deste quadro viria depois, fora de ordem com as vagas: melhor parar.
            return Err(ErroNvenc::Chamada {
                etapa: "nvEncEncodePicture",
                codigo: status,
                detalhe: "o driver segurou o quadro (B-frames deveriam estar desligados)".into(),
            });
        }
        verificar(&self.api, self.sessao, status, "nvEncEncodePicture")?;

        let vaga = self.vaga(indice)?;
        vaga.numero = numero;
        vaga.tempo_copia = tempo_copia;
        vaga.enviado_em = enviado_em;
        self.proxima = avancar(indice);
        self.em_andamento = self.em_andamento.saturating_add(1);
        Ok(())
    }

    /// Devolve o quadro mais antigo se a GPU terminar até `prazo`. `None` se não há
    /// quadro na GPU ou se o prazo chegou antes (o quadro continua lá).
    ///
    /// # Errors
    ///
    /// Falha do NVENC ou do Windows, ou [`ErroNvenc::GpuNaoRespondeu`].
    pub fn receber_ate(&mut self, prazo: Instant) -> Result<Option<QuadroCodificado>, ErroNvenc> {
        self.receber_com(Some(prazo))
    }

    /// Espera o quadro mais antigo (no máximo [`ESPERA_MAXIMA`]). `None` se não há
    /// quadro na GPU.
    ///
    /// # Errors
    ///
    /// Falha do NVENC ou do Windows, ou [`ErroNvenc::GpuNaoRespondeu`].
    pub fn receber(&mut self) -> Result<Option<QuadroCodificado>, ErroNvenc> {
        self.receber_com(None)
    }

    fn receber_com(
        &mut self,
        prazo: Option<Instant>,
    ) -> Result<Option<QuadroCodificado>, ErroNvenc> {
        if self.em_andamento == 0 {
            return Ok(None);
        }
        let indice = self.mais_antiga;
        let vaga = self.vagas.get(indice).ok_or(ErroNvenc::Tamanho)?;
        let saida = vaga.saida;
        // No modo síncrono não há evento: a leitura da saída já espera a GPU.
        if let Some(evento) = vaga.evento.as_ref().map(|e| e.0) {
            if !esperar(evento, self.temporizador.as_ref(), prazo)? {
                return Ok(None);
            }
        }
        let lido = self.ler_saida(saida);
        // A GPU terminou de ler a textura: ela volta a ficar livre para desenhar.
        self.desmapear(indice);
        let mut codificado = lido?;
        let vaga = self.vagas.get(indice).ok_or(ErroNvenc::Tamanho)?;
        codificado.numero = vaga.numero;
        codificado.tempo_copia = vaga.tempo_copia;
        codificado.tempo_gpu = vaga.enviado_em.elapsed();
        self.mais_antiga = avancar(indice);
        self.em_andamento = self.em_andamento.saturating_sub(1);
        Ok(Some(codificado))
    }

    /// Copia o quadro para um buffer de entrada e devolve o pitch usado.
    fn copiar_entrada(
        &mut self,
        entrada: nv::NV_ENC_INPUT_PTR,
        quadro: &QuadroNv12,
    ) -> Result<u32, ErroNvenc> {
        let mut trava: nv::NV_ENC_LOCK_INPUT_BUFFER = zerada();
        trava.version = nv::NV_ENC_LOCK_INPUT_BUFFER_VER;
        trava.inputBuffer = entrada;
        nvenc!(
            self.api,
            self.sessao,
            nvEncLockInputBuffer(self.sessao, &raw mut trava)
        )?;

        let resultado = copiar_nv12(quadro, trava.bufferDataPtr.cast::<u8>(), trava.pitch);

        // Destrava sempre, mesmo se a cópia foi recusada.
        nvenc!(
            self.api,
            self.sessao,
            nvEncUnlockInputBuffer(self.sessao, entrada)
        )?;
        resultado.map(|()| trava.pitch)
    }

    /// Trava um buffer de saída, copia os bytes do quadro e destrava.
    fn ler_saida(&mut self, saida: nv::NV_ENC_OUTPUT_PTR) -> Result<QuadroCodificado, ErroNvenc> {
        let mut trava: nv::NV_ENC_LOCK_BITSTREAM = zerada();
        trava.version = nv::NV_ENC_LOCK_BITSTREAM_VER;
        trava.outputBitstream = saida;
        nvenc!(
            self.api,
            self.sessao,
            nvEncLockBitstream(self.sessao, &raw mut trava)
        )?;

        let tamanho = usize::try_from(trava.bitstreamSizeInBytes).unwrap_or(usize::MAX);
        let dados = if trava.bitstreamBufferPtr.is_null()
            || tamanho > bestafera_protocolo::TAMANHO_MAX_QUADRO
        {
            None
        } else {
            // SAFETY: com o buffer travado, o driver garante `bitstreamSizeInBytes`
            // bytes válidos a partir de `bitstreamBufferPtr` até o unlock abaixo.
            let bytes = unsafe {
                core::slice::from_raw_parts(trava.bitstreamBufferPtr.cast::<u8>(), tamanho)
            };
            Some(bytes.to_vec())
        };
        let tipo = trava.pictureType;
        let carimbo_us = trava.outputTimeStamp;

        nvenc!(
            self.api,
            self.sessao,
            nvEncUnlockBitstream(self.sessao, saida)
        )?;
        let dados = dados.ok_or(ErroNvenc::Tamanho)?;
        Ok(QuadroCodificado {
            dados,
            quadro_chave: tipo == nv::_NV_ENC_PIC_TYPE_NV_ENC_PIC_TYPE_IDR
                || tipo == nv::_NV_ENC_PIC_TYPE_NV_ENC_PIC_TYPE_I,
            numero: 0,
            carimbo_us,
            tempo_copia: Duration::ZERO,
            tempo_gpu: Duration::ZERO,
        })
    }
}

/// Espera o evento de um quadro. Com `prazo`, desiste quando ele chega e devolve
/// `false`; sem prazo, espera até [`ESPERA_MAXIMA`].
fn esperar(
    evento: HANDLE,
    temporizador: Option<&Temporizador>,
    prazo: Option<Instant>,
) -> Result<bool, ErroNvenc> {
    let limite = Instant::now()
        .checked_add(ESPERA_MAXIMA)
        .ok_or(ErroNvenc::GpuNaoRespondeu)?;
    loop {
        let agora = Instant::now();
        let resto = em_ms(limite.saturating_duration_since(agora));
        let resultado = match (prazo, temporizador) {
            // Prazo vencido: só olha se já terminou, sem esperar.
            (Some(p), _) if p <= agora => {
                // SAFETY: evento vivo, registrado nesta sessão.
                let r = unsafe { WaitForSingleObject(evento, 0) };
                return interpretar(r).map(|pronto| pronto == Some(true));
            }
            (Some(p), Some(temporizador)) => {
                temporizador.armar(p.saturating_duration_since(agora))?;
                // SAFETY: os dois handles estão vivos durante a espera.
                let r = unsafe { WaitForMultipleObjects(&[evento, temporizador.0], false, resto) };
                temporizador.desarmar();
                r
            }
            // Sem prazo (ou sem temporizador, o que não acontece no assíncrono).
            _ => {
                // SAFETY: evento vivo, registrado nesta sessão.
                unsafe { WaitForSingleObject(evento, resto) }
            }
        };
        match interpretar(resultado)? {
            Some(true) => return Ok(true),
            // O temporizador tocou: volta ao começo, que confere o relógio.
            Some(false) => {}
            None => return Err(ErroNvenc::GpuNaoRespondeu),
        }
    }
}

/// Resultado de uma espera: `Some(true)` = o evento do quadro (primeiro handle),
/// `Some(false)` = o temporizador (segundo handle), `None` = tempo esgotado.
fn interpretar(resultado: WAIT_EVENT) -> Result<Option<bool>, ErroNvenc> {
    if resultado == WAIT_OBJECT_0 {
        Ok(Some(true))
    } else if resultado.0 == WAIT_OBJECT_0.0.saturating_add(1) {
        Ok(Some(false))
    } else if resultado == WAIT_TIMEOUT {
        Ok(None)
    } else {
        Err(ErroNvenc::Windows(windows::core::Error::from_thread()))
    }
}

/// Copia os planos Y e UV para o buffer travado do NVENC, linha a linha, respeitando o pitch.
fn copiar_nv12(quadro: &QuadroNv12, destino: *mut u8, pitch: u32) -> Result<(), ErroNvenc> {
    let largura = quadro.largura;
    let altura = quadro.altura;
    let pitch = usize::try_from(pitch).map_err(|_| ErroNvenc::Tamanho)?;
    // Confere o que o driver devolveu antes de escrever: pitch menor que a linha ou
    // absurdo (mais de 4x a largura) é recusado.
    if destino.is_null() || pitch < largura || pitch > largura.saturating_mul(4) {
        return Err(ErroNvenc::Tamanho);
    }
    let inicio_uv = pitch.checked_mul(altura).ok_or(ErroNvenc::Tamanho)?;

    let linhas_y = quadro.plano_y().chunks_exact(largura).map(|l| (0, l));
    let linhas_uv = quadro
        .plano_uv()
        .chunks_exact(largura)
        .map(|l| (inicio_uv, l));
    let por_plano = linhas_y.enumerate().chain(linhas_uv.enumerate());
    for (numero, (base, linha)) in por_plano {
        let deslocamento = numero
            .checked_mul(pitch)
            .and_then(|d| d.checked_add(base))
            .ok_or(ErroNvenc::Tamanho)?;
        // SAFETY: o buffer NV12 travado tem `pitch * altura * 3 / 2` bytes (contrato do
        // NVENC para o tamanho com que foi criado). Linhas Y: numero < altura, então
        // deslocamento + largura <= pitch * altura. Linhas UV: numero < altura / 2, então
        // fica abaixo de pitch * altura * 3 / 2. As regiões não se sobrepõem à origem.
        unsafe {
            ptr::copy_nonoverlapping(linha.as_ptr(), destino.add(deslocamento), largura);
        }
    }
    Ok(())
}

impl Drop for EncoderNvenc {
    fn drop(&mut self) {
        // Ordem do SDK: esperar a GPU, tirar os eventos, liberar os buffers e então a
        // sessão. Erros aqui são ignorados: não há o que fazer além de seguir liberando.
        if self.sessao.is_null() {
            return;
        }
        // Quadros ainda na GPU: espera cada um (no máximo ESPERA_MAXIMA) para o driver
        // não escrever num buffer já destruído.
        while self.em_andamento > 0 && matches!(self.receber(), Ok(Some(_))) {}
        for indice in 0..self.vagas.len() {
            self.desmapear(indice);
        }
        for vaga in &mut self.vagas {
            if !vaga.registrado.is_null() {
                if let Some(tirar) = self.api.nvEncUnregisterResource {
                    // SAFETY: recurso registrado nesta sessão, já desmapeado acima,
                    // tirado uma única vez e antes de a textura ser liberada.
                    let _ = unsafe { tirar(self.sessao, vaga.registrado) };
                }
                vaga.registrado = ptr::null_mut();
            }
            if let (true, Some(evento), Some(tirar)) = (
                vaga.evento_registrado,
                vaga.evento.as_ref(),
                self.api.nvEncUnregisterAsyncEvent,
            ) {
                let mut registro: nv::NV_ENC_EVENT_PARAMS = zerada();
                registro.version = nv::NV_ENC_EVENT_PARAMS_VER;
                registro.completionEvent = evento.0.0;
                // SAFETY: evento registrado nesta sessão, tirado uma única vez.
                let _ = unsafe { tirar(self.sessao, &raw mut registro) };
                vaga.evento_registrado = false;
            }
            if !vaga.entrada.is_null() {
                if let Some(destruir) = self.api.nvEncDestroyInputBuffer {
                    // SAFETY: buffer criado por esta sessão, destruído uma única vez.
                    let _ = unsafe { destruir(self.sessao, vaga.entrada) };
                }
                vaga.entrada = ptr::null_mut();
            }
            if !vaga.saida.is_null() {
                if let Some(destruir) = self.api.nvEncDestroyBitstreamBuffer {
                    // SAFETY: buffer criado por esta sessão, destruído uma única vez.
                    let _ = unsafe { destruir(self.sessao, vaga.saida) };
                }
                vaga.saida = ptr::null_mut();
            }
        }
        if let Some(destruir) = self.api.nvEncDestroyEncoder {
            // SAFETY: sessão aberta por nós e não usada depois daqui.
            let _ = unsafe { destruir(self.sessao) };
        }
        self.sessao = ptr::null_mut();
        // Os eventos (dentro de `vagas`) e o temporizador fecham quando os campos caem.
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn vagas_dao_a_volta() {
        let mut vaga = 0;
        let mut vistas = Vec::new();
        for _ in 0..(VAGAS * 2) {
            vistas.push(vaga);
            vaga = avancar(vaga);
        }
        let esperado: Vec<usize> = (0..VAGAS).chain(0..VAGAS).collect();
        assert_eq!(vistas, esperado);
    }

    #[test]
    fn milissegundos_arredondam_para_cima() {
        assert_eq!(em_ms(Duration::ZERO), 0);
        assert_eq!(em_ms(Duration::from_micros(1)), 1);
        assert_eq!(em_ms(Duration::from_millis(5)), 5);
        assert_eq!(em_ms(Duration::from_secs(u64::MAX)), u32::MAX);
    }

    // As esperas abaixo usam eventos do Windows de verdade, sem precisar de GPU.

    #[test]
    fn prazo_chega_antes_do_quadro() -> Result<(), ErroNvenc> {
        let evento = Evento::new()?;
        let temporizador = Temporizador::new()?;
        let inicio = Instant::now();
        let prazo = inicio + Duration::from_millis(5);
        assert!(!esperar(evento.0, Some(&temporizador), Some(prazo))?);
        let passou = inicio.elapsed();
        assert!(
            passou >= Duration::from_millis(5),
            "acordou cedo: {passou:?}"
        );
        assert!(
            passou < Duration::from_millis(500),
            "acordou tarde: {passou:?}"
        );
        Ok(())
    }

    #[test]
    fn quadro_pronto_volta_na_hora() -> Result<(), ErroNvenc> {
        let evento = Evento::new()?;
        let temporizador = Temporizador::new()?;
        // SAFETY: evento vivo, criado acima.
        unsafe { windows::Win32::System::Threading::SetEvent(evento.0) }
            .map_err(ErroNvenc::Windows)?;
        let prazo = Instant::now() + Duration::from_secs(1);
        assert!(esperar(evento.0, Some(&temporizador), Some(prazo))?);
        // Reinício automático: o sinal foi consumido.
        assert!(!esperar(
            evento.0,
            Some(&temporizador),
            Some(Instant::now())
        )?);
        Ok(())
    }

    #[test]
    fn prazo_vencido_so_confere() -> Result<(), ErroNvenc> {
        let evento = Evento::new()?;
        let antes = Instant::now();
        assert!(!esperar(evento.0, None, Some(antes))?);
        assert!(antes.elapsed() < Duration::from_millis(500));
        Ok(())
    }
}
