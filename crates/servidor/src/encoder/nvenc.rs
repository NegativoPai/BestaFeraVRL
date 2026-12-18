//! Encoder NVENC (placas NVIDIA) no Windows, pela API do Video Codec SDK 12.1.
//!
//! Caminho de cada quadro (fase 1, imagem gerada na CPU):
//! quadro NV12 na memória -> buffer de entrada do NVENC -> codifica -> bytes Annex B.
//! Na fase 3 a entrada passa a ser a textura do SteamVR, sem passar pela CPU.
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
//! - todo recurso (sessão, buffers, DLL) é liberado no `Drop`, inclusive se a criação
//!   falhar no meio.

// Este módulo conversa com uma API em C: o `unsafe` é inevitável e fica só aqui.
// Cada bloco diz por que a chamada é segura.
#![allow(unsafe_code)]

use core::ffi::{CStr, c_void};
use core::ptr;

use nvenc_sys as nv;
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{Interface, s, w};

use super::{Codec, Configuracao, QuadroCodificado};
use crate::padrao::QuadroNv12;

/// Identificador PCI da NVIDIA.
const FABRICANTE_NVIDIA: u32 = 0x10DE;

/// Versão mínima da API do NVENC: 12.1 (driver 531.61 ou mais novo).
const VERSAO_MINIMA: u32 = (12 << 4) | 1;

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

/// Encoder NVENC pronto para receber quadros NV12.
pub struct EncoderNvenc {
    api: nv::NV_ENCODE_API_FUNCTION_LIST,
    sessao: *mut c_void,
    entrada: nv::NV_ENC_INPUT_PTR,
    saida: nv::NV_ENC_OUTPUT_PTR,
    configuracao: Configuracao,
    indice: u32,
    // Ordem de liberação: o Drop do EncoderNvenc fecha a sessão; depois os campos
    // abaixo caem nesta ordem (a placa e então a DLL).
    _dispositivo: ID3D11Device,
    _biblioteca: Biblioteca,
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
            entrada: ptr::null_mut(),
            saida: ptr::null_mut(),
            configuracao,
            indice: 0,
            _dispositivo: dispositivo,
            _biblioteca: biblioteca,
        };
        // A partir daqui, qualquer `?` cai no Drop, que libera o que já foi criado.
        encoder.abrir_sessao()?;
        encoder.inicializar()?;
        encoder.criar_buffers()?;
        Ok(encoder)
    }

    fn abrir_sessao(&mut self) -> Result<(), ErroNvenc> {
        let mut parametros: nv::NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS = zerada();
        parametros.version = nv::NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
        parametros.deviceType = nv::_NV_ENC_DEVICE_TYPE_NV_ENC_DEVICE_TYPE_DIRECTX;
        parametros.device = self._dispositivo.as_raw();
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

    fn inicializar(&mut self) -> Result<(), ErroNvenc> {
        let c = self.configuracao;
        let (codec_guid, perfil_guid) = match c.codec {
            Codec::H264 => (
                nv::NV_ENC_CODEC_H264_GUID,
                nv::NV_ENC_H264_PROFILE_HIGH_GUID,
            ),
            Codec::Hevc => (
                nv::NV_ENC_CODEC_HEVC_GUID,
                nv::NV_ENC_HEVC_PROFILE_MAIN_GUID,
            ),
        };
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
        inicio.encodeConfig = &raw mut config;
        nvenc!(
            self.api,
            self.sessao,
            nvEncInitializeEncoder(self.sessao, &raw mut inicio)
        )
    }

    fn criar_buffers(&mut self) -> Result<(), ErroNvenc> {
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
        self.entrada = entrada.inputBuffer;

        let mut saida: nv::NV_ENC_CREATE_BITSTREAM_BUFFER = zerada();
        saida.version = nv::NV_ENC_CREATE_BITSTREAM_BUFFER_VER;
        nvenc!(
            self.api,
            self.sessao,
            nvEncCreateBitstreamBuffer(self.sessao, &raw mut saida)
        )?;
        self.saida = saida.bitstreamBuffer;
        Ok(())
    }

    /// Codifica um quadro. `forcar_chave` pede um quadro-chave agora.
    ///
    /// Devolve `None` se o driver pediu mais quadros antes de entregar (não deve
    /// acontecer sem B-frames, mas a API permite).
    ///
    /// # Errors
    ///
    /// [`ErroNvenc`] se o quadro tiver outro tamanho ou o NVENC falhar.
    pub fn codificar(
        &mut self,
        quadro: &QuadroNv12,
        carimbo_us: u64,
        forcar_chave: bool,
    ) -> Result<Option<QuadroCodificado>, ErroNvenc> {
        let largura = usize::try_from(self.configuracao.largura).map_err(|_| ErroNvenc::Tamanho)?;
        let altura = usize::try_from(self.configuracao.altura).map_err(|_| ErroNvenc::Tamanho)?;
        if quadro.largura != largura || quadro.altura != altura {
            return Err(ErroNvenc::Tamanho);
        }

        let inicio_copia = std::time::Instant::now();
        let pitch = self.copiar_entrada(quadro)?;
        let tempo_copia = inicio_copia.elapsed();
        let inicio_gpu = std::time::Instant::now();

        let mut imagem: nv::NV_ENC_PIC_PARAMS = zerada();
        imagem.version = nv::NV_ENC_PIC_PARAMS_VER;
        imagem.inputWidth = self.configuracao.largura;
        imagem.inputHeight = self.configuracao.altura;
        imagem.inputPitch = pitch;
        imagem.inputBuffer = self.entrada;
        imagem.outputBitstream = self.saida;
        imagem.bufferFmt = nv::_NV_ENC_BUFFER_FORMAT_NV_ENC_BUFFER_FORMAT_NV12;
        imagem.pictureStruct = nv::_NV_ENC_PIC_STRUCT_NV_ENC_PIC_STRUCT_FRAME;
        imagem.inputTimeStamp = carimbo_us;
        imagem.frameIdx = self.indice;
        if forcar_chave {
            imagem.encodePicFlags = nv::_NV_ENC_PIC_FLAGS_NV_ENC_PIC_FLAG_FORCEIDR;
        }
        self.indice = self.indice.wrapping_add(1);

        let funcao = self
            .api
            .nvEncEncodePicture
            .ok_or(ErroNvenc::FuncaoAusente("nvEncEncodePicture"))?;
        // SAFETY: sessão aberta, buffers criados por esta sessão, struct viva na chamada.
        let status = unsafe { funcao(self.sessao, &raw mut imagem) };
        if status == nv::_NVENCSTATUS_NV_ENC_ERR_NEED_MORE_INPUT {
            return Ok(None);
        }
        verificar(&self.api, self.sessao, status, "nvEncEncodePicture")?;

        let mut codificado = self.ler_saida()?;
        codificado.tempo_copia = tempo_copia;
        codificado.tempo_gpu = inicio_gpu.elapsed();
        Ok(Some(codificado))
    }

    /// Copia o quadro para o buffer de entrada e devolve o pitch usado.
    fn copiar_entrada(&mut self, quadro: &QuadroNv12) -> Result<u32, ErroNvenc> {
        let mut trava: nv::NV_ENC_LOCK_INPUT_BUFFER = zerada();
        trava.version = nv::NV_ENC_LOCK_INPUT_BUFFER_VER;
        trava.inputBuffer = self.entrada;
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
            nvEncUnlockInputBuffer(self.sessao, self.entrada)
        )?;
        resultado.map(|()| trava.pitch)
    }

    /// Trava o buffer de saída, copia os bytes do quadro e destrava.
    fn ler_saida(&mut self) -> Result<QuadroCodificado, ErroNvenc> {
        let mut trava: nv::NV_ENC_LOCK_BITSTREAM = zerada();
        trava.version = nv::NV_ENC_LOCK_BITSTREAM_VER;
        trava.outputBitstream = self.saida;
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

        nvenc!(
            self.api,
            self.sessao,
            nvEncUnlockBitstream(self.sessao, self.saida)
        )?;
        let dados = dados.ok_or(ErroNvenc::Tamanho)?;
        Ok(QuadroCodificado {
            dados,
            quadro_chave: tipo == nv::_NV_ENC_PIC_TYPE_NV_ENC_PIC_TYPE_IDR
                || tipo == nv::_NV_ENC_PIC_TYPE_NV_ENC_PIC_TYPE_I,
            tempo_copia: core::time::Duration::ZERO,
            tempo_gpu: core::time::Duration::ZERO,
        })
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
        // Ordem do SDK: buffers, depois a sessão. Erros aqui são ignorados: não há o
        // que fazer além de seguir liberando o resto.
        if self.sessao.is_null() {
            return;
        }
        if !self.entrada.is_null() {
            if let Some(destruir) = self.api.nvEncDestroyInputBuffer {
                // SAFETY: buffer criado por esta sessão, destruído uma única vez.
                let _ = unsafe { destruir(self.sessao, self.entrada) };
            }
        }
        if !self.saida.is_null() {
            if let Some(destruir) = self.api.nvEncDestroyBitstreamBuffer {
                // SAFETY: buffer criado por esta sessão, destruído uma única vez.
                let _ = unsafe { destruir(self.sessao, self.saida) };
            }
        }
        if let Some(destruir) = self.api.nvEncDestroyEncoder {
            // SAFETY: sessão aberta por nós e não usada depois daqui.
            let _ = unsafe { destruir(self.sessao) };
        }
        self.sessao = ptr::null_mut();
    }
}
