//! Decodifica um quadro-chave com o decodificador que vem no Windows (Media Foundation)
//! e devolve a imagem em NV12. Serve só para o teste: provar que o vídeo que chegou
//! abre de verdade, sem instalar programa nenhum.
//!
//! H.264: o decodificador vem com o Windows. HEVC: precisa da "Extensão de Vídeo HEVC"
//! da Microsoft Store; sem ela, devolve um erro dizendo isso.

// Este módulo conversa com a API COM do Media Foundation: o `unsafe` é inevitável e
// fica só aqui. Cada bloco diz por que a chamada é segura.
#![allow(unsafe_code)]

use core::mem::ManuallyDrop;

use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFMediaType, IMFSample, IMFTransform, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE,
    MF_MT_SUBTYPE, MF_VERSION, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFMediaType_Video, MFSTARTUP_NOSOCKET, MFShutdown, MFStartup, MFT_CATEGORY_VIDEO_DECODER,
    MFT_ENUM_FLAG_LOCALMFT, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
    MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_INFO,
    MFT_REGISTER_TYPE_INFO, MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};

use bestafera_protocolo::annexb::Codec;

/// Imagem NV12 decodificada, com o passo (bytes por linha) e a altura do buffer
/// (pode ser maior que a imagem, alinhada a 16).
pub struct ImagemDecodificada {
    /// Largura visível.
    pub largura: usize,
    /// Altura visível.
    pub altura: usize,
    /// Bytes por linha.
    pub passo: usize,
    /// Linhas no buffer (o plano UV começa em `passo * linhas_buffer`).
    pub linhas_buffer: usize,
    /// Bytes NV12.
    pub dados: Vec<u8>,
}

/// Liga e desliga o Media Foundation.
struct MediaFoundation;

impl MediaFoundation {
    fn ligar() -> Result<Self, String> {
        // SAFETY: inicializa o COM desta thread; se já estava, devolve S_FALSE (ok).
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // SAFETY: chamada sem ponteiros; desligada no Drop.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }
            .map_err(|e| format!("Media Foundation não iniciou: {e}"))?;
        Ok(Self)
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        // SAFETY: par do MFStartup bem-sucedido acima.
        let _ = unsafe { MFShutdown() };
    }
}

/// Acha o decodificador do Windows para o codec.
fn achar_decodificador(codec: Codec) -> Result<IMFTransform, String> {
    let subtipo = match codec {
        Codec::H264 => MFVideoFormat_H264,
        Codec::Hevc => MFVideoFormat_HEVC,
    };
    let entrada = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: subtipo,
    };
    let mut lista: *mut Option<IMFActivate> = core::ptr::null_mut();
    let mut quantos = 0u32;
    // SAFETY: ponteiros para variáveis locais vivas; o Windows aloca a lista, que é
    // liberada com CoTaskMemFree logo abaixo.
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_DECODER,
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&raw const entrada),
            None,
            &raw mut lista,
            &raw mut quantos,
        )
    }
    .map_err(|e| format!("não consegui listar os decodificadores: {e}"))?;

    let mut transformacao = None;
    if !lista.is_null() {
        let quantos = usize::try_from(quantos).unwrap_or(0);
        // SAFETY: o Windows devolveu `quantos` entradas contíguas em `lista`.
        let ativadores = unsafe { core::slice::from_raw_parts_mut(lista, quantos) };
        for ativador in ativadores.iter_mut() {
            // Tira a referência da lista (o Drop dela faz o Release).
            if let Some(ativador) = ativador.take() {
                if transformacao.is_none() {
                    // SAFETY: ativador válido devolvido pelo MFTEnumEx.
                    transformacao = unsafe { ativador.ActivateObject::<IMFTransform>() }.ok();
                }
            }
        }
        // SAFETY: memória alocada pelo MFTEnumEx; as referências já foram liberadas acima.
        unsafe { CoTaskMemFree(Some(lista.cast_const().cast())) };
    }
    transformacao.ok_or_else(|| match codec {
        Codec::H264 => "o Windows não tem decodificador H.264 (versão N do Windows?)".to_string(),
        Codec::Hevc => "o Windows não tem decodificador HEVC: instale a \"Extensão de Vídeo HEVC\" pela Microsoft Store, ou teste com h264".to_string(),
    })
}

/// Escolhe NV12 na saída do decodificador.
fn escolher_saida_nv12(decodificador: &IMFTransform) -> Result<IMFMediaType, String> {
    for indice in 0..64 {
        // SAFETY: stream 0 existe em decodificador de vídeo; índice fora da lista dá erro.
        let Ok(tipo) = (unsafe { decodificador.GetOutputAvailableType(0, indice) }) else {
            break;
        };
        // SAFETY: tipo válido recém-obtido.
        if unsafe { tipo.GetGUID(&MF_MT_SUBTYPE) }.ok() == Some(MFVideoFormat_NV12) {
            // SAFETY: tipo oferecido pelo próprio decodificador.
            unsafe { decodificador.SetOutputType(0, &tipo, 0) }
                .map_err(|e| format!("decodificador recusou NV12: {e}"))?;
            return Ok(tipo);
        }
    }
    Err("o decodificador não oferece saída NV12".into())
}

/// Decodifica um quadro-chave completo (com os parâmetros) e devolve a imagem.
///
/// # Errors
///
/// Mensagem em português (decodificador ausente, quadro inválido...).
pub fn decodificar_quadro_chave(codec: Codec, quadro: &[u8]) -> Result<ImagemDecodificada, String> {
    let _mf = MediaFoundation::ligar()?;
    let decodificador = achar_decodificador(codec)?;

    // SAFETY: chamadas COM com argumentos locais válidos.
    let tipo_entrada = unsafe { MFCreateMediaType() }.map_err(|e| e.to_string())?;
    // SAFETY: tipo recém-criado; GUIDs constantes.
    unsafe {
        tipo_entrada
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|e| e.to_string())?;
        tipo_entrada
            .SetGUID(
                &MF_MT_SUBTYPE,
                match codec {
                    Codec::H264 => &MFVideoFormat_H264,
                    Codec::Hevc => &MFVideoFormat_HEVC,
                },
            )
            .map_err(|e| e.to_string())?;
        decodificador
            .SetInputType(0, &tipo_entrada, 0)
            .map_err(|e| format!("decodificador recusou a entrada: {e}"))?;
    }
    let mut tipo_saida = escolher_saida_nv12(&decodificador)?;

    // SAFETY: mensagens sem parâmetro, na ordem que a documentação pede.
    unsafe {
        decodificador
            .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
            .map_err(|e| e.to_string())?;
        decodificador
            .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
            .map_err(|e| e.to_string())?;
    }

    // Entrada: o quadro inteiro num buffer do Media Foundation.
    let tamanho = u32::try_from(quadro.len()).map_err(|_| "quadro grande demais")?;
    // SAFETY: tamanho conferido acima.
    let buffer = unsafe { MFCreateMemoryBuffer(tamanho) }.map_err(|e| e.to_string())?;
    let mut destino: *mut u8 = core::ptr::null_mut();
    // SAFETY: buffer recém-criado com `tamanho` bytes; travado só durante a cópia.
    unsafe {
        buffer
            .Lock(&raw mut destino, None, None)
            .map_err(|e| e.to_string())?;
        if !destino.is_null() {
            core::ptr::copy_nonoverlapping(quadro.as_ptr(), destino, quadro.len());
        }
        buffer.Unlock().map_err(|e| e.to_string())?;
        buffer
            .SetCurrentLength(tamanho)
            .map_err(|e| e.to_string())?;
    }
    // SAFETY: objetos COM válidos criados acima.
    let amostra = unsafe { MFCreateSample() }.map_err(|e| e.to_string())?;
    // SAFETY: idem.
    unsafe {
        amostra.AddBuffer(&buffer).map_err(|e| e.to_string())?;
        amostra.SetSampleTime(0).map_err(|e| e.to_string())?;
        decodificador
            .ProcessInput(0, &amostra, 0)
            .map_err(|e| format!("decodificador recusou o quadro: {e}"))?;
        // Sem mais quadros: pede para entregar o que tiver.
        decodificador
            .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
            .map_err(|e| e.to_string())?;
    }

    for _ in 0..8 {
        match tirar_saida(&decodificador)? {
            Saida::Amostra(saida) => return copiar_imagem(&saida, &tipo_saida),
            Saida::MudouFormato => tipo_saida = escolher_saida_nv12(&decodificador)?,
            Saida::Nada => break,
        }
    }
    Err("o decodificador não devolveu imagem para o quadro-chave".into())
}

enum Saida {
    Amostra(IMFSample),
    MudouFormato,
    Nada,
}

fn tirar_saida(decodificador: &IMFTransform) -> Result<Saida, String> {
    // SAFETY: stream 0 existe.
    let info: MFT_OUTPUT_STREAM_INFO =
        unsafe { decodificador.GetOutputStreamInfo(0) }.map_err(|e| e.to_string())?;
    // MFT_OUTPUT_STREAM_PROVIDES_SAMPLES (0x100) ou CAN_PROVIDE_SAMPLES (0x200).
    let fornece = info.dwFlags & 0x300 != 0;
    let nossa_amostra = if fornece {
        None
    } else {
        let tamanho = info.cbSize.max(1);
        // SAFETY: chamadas COM com tamanho informado pelo próprio decodificador.
        unsafe {
            let amostra = MFCreateSample().map_err(|e| e.to_string())?;
            let buffer = MFCreateMemoryBuffer(tamanho).map_err(|e| e.to_string())?;
            amostra.AddBuffer(&buffer).map_err(|e| e.to_string())?;
            Some(amostra)
        }
    };

    let mut saidas = [MFT_OUTPUT_DATA_BUFFER {
        dwStreamID: 0,
        pSample: ManuallyDrop::new(nossa_amostra),
        dwStatus: 0,
        pEvents: ManuallyDrop::new(None),
    }];
    let mut status = 0u32;
    // SAFETY: array de um elemento para o stream 0; `status` é local.
    let resultado = unsafe { decodificador.ProcessOutput(0, &mut saidas, &raw mut status) };
    let [saida] = &mut saidas;
    // Assume a posse das referências (amostra e eventos) para liberar certo.
    // SAFETY: cada ManuallyDrop é tirado uma única vez e não é usado depois.
    let amostra = unsafe { ManuallyDrop::take(&mut saida.pSample) };
    // SAFETY: idem.
    drop(unsafe { ManuallyDrop::take(&mut saida.pEvents) });

    match resultado {
        Ok(()) => amostra.map_or(Ok(Saida::Nada), |a| Ok(Saida::Amostra(a))),
        Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Saida::Nada),
        Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => Ok(Saida::MudouFormato),
        Err(e) => Err(format!("o decodificador falhou: {e}")),
    }
}

fn copiar_imagem(amostra: &IMFSample, tipo: &IMFMediaType) -> Result<ImagemDecodificada, String> {
    // SAFETY: tipo de saída válido; atributos ausentes viram erro tratado.
    let tamanho = unsafe { tipo.GetUINT64(&MF_MT_FRAME_SIZE) }.map_err(|e| e.to_string())?;
    let largura = usize::try_from(tamanho >> 32).map_err(|_| "largura inválida")?;
    let altura = usize::try_from(tamanho & 0xFFFF_FFFF).map_err(|_| "altura inválida")?;
    // SAFETY: idem; sem o atributo, o passo é a largura.
    let passo = unsafe { tipo.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
        .ok()
        .and_then(|p| usize::try_from(p).ok())
        .filter(|p| *p >= largura)
        .unwrap_or(largura);

    // SAFETY: amostra devolvida pelo decodificador.
    let buffer = unsafe { amostra.ConvertToContiguousBuffer() }.map_err(|e| e.to_string())?;
    let mut origem: *mut u8 = core::ptr::null_mut();
    let mut comprimento = 0u32;
    // SAFETY: buffer travado só durante a cópia; o tamanho vem do próprio buffer.
    let dados = unsafe {
        buffer
            .Lock(&raw mut origem, None, Some(&raw mut comprimento))
            .map_err(|e| e.to_string())?;
        let copia = if origem.is_null() {
            Vec::new()
        } else {
            let n = usize::try_from(comprimento).unwrap_or(0);
            core::slice::from_raw_parts(origem, n).to_vec()
        };
        buffer.Unlock().map_err(|e| e.to_string())?;
        copia
    };

    // NV12 ocupa passo * linhas * 3 / 2; as linhas do buffer podem ser mais que a altura.
    let linhas_buffer = dados
        .len()
        .checked_div(passo)
        .and_then(|l| l.checked_mul(2))
        .and_then(|l| l.checked_div(3))
        .unwrap_or(0);
    if largura == 0 || altura == 0 || linhas_buffer < altura {
        return Err("imagem decodificada com tamanho inesperado".into());
    }
    Ok(ImagemDecodificada {
        largura,
        altura,
        passo,
        linhas_buffer,
        dados,
    })
}
