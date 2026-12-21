//! OpenXR: abre a sessão e cria a superfície onde o vídeo aparece.
//!
//! A superfície é criada pelo próprio OpenXR (`XR_KHR_android_surface_swapchain`):
//! o decodificador desenha nela e o compositor do óculos a mostra, sem o app copiar
//! nem desenhar nada. Com a pose de cada quadro vinda do PC, ela vai numa camada de
//! projeção (cada metade num olho); sem a pose, numa camada plana (quad).

// Chamadas em C para o OpenXR e o JNI do Android; o `unsafe` fica só aqui e cada
// bloco diz por que é seguro.
#![allow(unsafe_code)]

use core::ffi::c_void;
use core::ptr;

use ndk::native_window::NativeWindow;
use openxr as xr;
use xr::sys::Handle as _;

use crate::egl::Egl;
use crate::tela::{ALTURA_VIDEO, LARGURA_VIDEO};

/// Versão do OpenXR pedida: 1.0 (a que todo óculos com OpenXR tem).
const VERSAO_API: xr::Version = xr::Version::new(1, 0, 0);

/// Tudo do OpenXR que vive enquanto o app está aberto.
///
/// Ordem de liberação (campos caem na ordem escrita): tela, espaço, sessão,
/// instância; o contexto EGL fica com quem chamou e cai depois.
pub struct Xr {
    /// Superfície da tela (swapchain do OpenXR ligado a uma superfície Android).
    pub tela: xr::Swapchain<xr::OpenGlEs>,
    /// Espaço "LOCAL": parado no mundo, na frente de onde a cabeça estava ao abrir.
    pub espaco: xr::Space,
    /// Sessão.
    pub sessao: xr::Session<xr::OpenGlEs>,
    /// Espera o momento de cada quadro do compositor.
    pub espera: xr::FrameWaiter,
    /// Entrega cada quadro ao compositor.
    pub entrega: xr::FrameStream<xr::OpenGlEs>,
    /// Instância.
    pub instancia: xr::Instance,
}

/// Abre o OpenXR e cria a tela. Devolve também a janela Android onde o
/// decodificador vai desenhar.
///
/// `vm` e `atividade` são o `JavaVM` e a `Activity` do app (da `AndroidApp`).
pub fn abrir(
    vm: *mut c_void,
    atividade: *mut c_void,
    egl: &Egl,
) -> Result<(Xr, NativeWindow), String> {
    // SAFETY: `vm` e `atividade` vêm da AndroidApp e valem enquanto o app existir.
    let plataforma = unsafe { xr::AndroidPlatformInfo::new(vm, atividade) };
    // SAFETY: carrega a libopenxr_loader.so da Khronos que vai dentro do APK (pelo
    // Gradle), que segue a especificação do OpenXR.
    let entrada = unsafe { xr::Entry::load(&plataforma) }
        .map_err(|e| format!("não carreguei o loader do OpenXR: {e}"))?;

    let disponiveis = entrada
        .enumerate_extensions()
        .map_err(|e| format!("OpenXR: {e}"))?;
    if !disponiveis.khr_android_create_instance
        || !disponiveis.khr_opengl_es_enable
        || !disponiveis.khr_android_surface_swapchain
    {
        return Err("o OpenXR deste óculos não tem as extensões necessárias \
             (android_create_instance, opengl_es_enable, android_surface_swapchain)"
            .into());
    }
    let mut extensoes = xr::ExtensionSet::default();
    extensoes.khr_android_create_instance = true;
    extensoes.khr_opengl_es_enable = true;
    extensoes.khr_android_surface_swapchain = true;
    // Opcional: converte a hora do OpenXR para o relógio do sistema, para estimar
    // quando cada quadro aparece. Sem ela, a medição sai sem a etapa "até a tela".
    extensoes.khr_convert_timespec_time = disponiveis.khr_convert_timespec_time;
    if !disponiveis.khr_convert_timespec_time {
        crate::registro::info("sem XR_KHR_convert_timespec_time: latência sem a etapa até a tela");
    }

    let instancia = entrada
        .create_instance(
            &xr::ApplicationInfo {
                application_name: "BestaFera VRL",
                application_version: 1,
                engine_name: "BestaFera VRL",
                engine_version: 1,
                api_version: VERSAO_API,
            },
            &extensoes,
            &[],
            &plataforma,
        )
        .map_err(|e| format!("OpenXR recusou a instância: {e}"))?;
    let sistema = instancia
        .system(xr::FormFactor::HEAD_MOUNTED_DISPLAY)
        .map_err(|e| format!("OpenXR não achou o óculos: {e}"))?;
    // A especificação exige perguntar os requisitos antes de criar a sessão.
    let _requisitos = instancia
        .graphics_requirements::<xr::OpenGlEs>(sistema)
        .map_err(|e| format!("OpenXR: {e}"))?;

    // SAFETY: display, config e contexto vêm do Egl vivo e ativo nesta thread; o
    // chamador mantém o Egl vivo até depois de o Xr cair.
    let (sessao, espera, entrega) = unsafe {
        instancia.create_session::<xr::OpenGlEs>(
            sistema,
            &xr::opengles::SessionCreateInfo::Android {
                display: egl.display,
                config: egl.config,
                context: egl.contexto,
            },
        )
    }
    .map_err(|e| format!("OpenXR recusou a sessão: {e}"))?;

    let espaco = sessao
        .create_reference_space(xr::ReferenceSpaceType::LOCAL, xr::Posef::IDENTITY)
        .map_err(|e| format!("OpenXR: {e}"))?;

    let (tela, janela) = criar_tela(&instancia, &sessao, vm)?;
    Ok((
        Xr {
            tela,
            espaco,
            sessao,
            espera,
            entrega,
            instancia,
        },
        janela,
    ))
}

impl Xr {
    /// Quanto falta, em ns, de agora até `tempo` (hora do OpenXR). `None` sem a
    /// extensão de conversão de relógio, se a hora já passou ou se der erro.
    pub fn falta_ns(&self, tempo: xr::Time) -> Option<u64> {
        // `Instance::now` entra em pânico sem a extensão: confere antes.
        self.instancia.exts().khr_convert_timespec_time.as_ref()?;
        let agora = self.instancia.now().ok()?;
        u64::try_from(tempo.as_nanos().checked_sub(agora.as_nanos())?).ok()
    }
}

/// Cria o swapchain ligado a uma superfície Android e a janela nativa dela.
fn criar_tela(
    instancia: &xr::Instance,
    sessao: &xr::Session<xr::OpenGlEs>,
    vm: *mut c_void,
) -> Result<(xr::Swapchain<xr::OpenGlEs>, NativeWindow), String> {
    let extensao = instancia
        .exts()
        .khr_android_surface_swapchain
        .ok_or("extensão android_surface_swapchain não carregou")?;
    let info = xr::sys::SwapchainCreateInfo {
        ty: xr::sys::SwapchainCreateInfo::TYPE,
        next: ptr::null(),
        create_flags: xr::SwapchainCreateFlags::EMPTY,
        usage_flags: xr::SwapchainUsageFlags::EMPTY,
        // A especificação do XR_KHR_android_surface_swapchain exige zero nestes cinco
        // campos (quem decide o formato é o produtor da superfície, aqui o MediaCodec).
        // Com 1, o óculos recusa com ERROR_VALIDATION_FAILURE.
        format: 0,
        sample_count: 0,
        width: LARGURA_VIDEO,
        height: ALTURA_VIDEO,
        face_count: 0,
        array_size: 0,
        mip_count: 0,
    };
    let mut handle = xr::sys::Swapchain::NULL;
    let mut superficie: xr::sys::platform::jobject = ptr::null_mut();
    // SAFETY: sessão viva; `info` preenchida com o tipo certo e sem cadeia `next`;
    // os dois ponteiros de saída apontam para variáveis vivas.
    let resultado = unsafe {
        (extensao.create_swapchain_android_surface)(
            sessao.as_raw(),
            &raw const info,
            &raw mut handle,
            &raw mut superficie,
        )
    };
    if resultado.into_raw() < 0 || superficie.is_null() {
        return Err(format!(
            "OpenXR não criou a superfície da tela: {resultado:?} (pedido: {}x{}, formato {}, \
             amostras {}, faces {}, camadas {}, mipmaps {}, uso {:?}, criação {:?})",
            info.width,
            info.height,
            info.format,
            info.sample_count,
            info.face_count,
            info.array_size,
            info.mip_count,
            info.usage_flags,
            info.create_flags
        ));
    }
    // SAFETY: `handle` acabou de ser criado nesta sessão e passa a ter um dono só
    // (o Swapchain, que o destrói no Drop).
    let tela = unsafe { xr::Swapchain::from_raw(sessao.clone(), handle) };

    let env = jni_desta_thread(vm)?;
    // SAFETY: `env` é o JNIEnv desta thread; `superficie` é um android.view.Surface
    // vivo enquanto o swapchain existir. A janela pega a sua própria referência.
    let janela = unsafe { NativeWindow::from_surface(env, superficie.cast()) }
        .ok_or("a superfície da tela não virou janela nativa")?;
    Ok((tela, janela))
}

/// Liga esta thread à máquina Java (se ainda não estiver) e devolve o `JNIEnv` dela.
fn jni_desta_thread(vm: *mut c_void) -> Result<*mut jni_sys::JNIEnv, String> {
    let vm = vm.cast::<jni_sys::JavaVM>();
    if vm.is_null() {
        return Err("sem JavaVM".into());
    }
    // SAFETY: `vm` é o JavaVM do app (não nulo, conferido acima), cuja tabela de
    // funções vale enquanto o processo existir.
    let anexar = unsafe { (**vm).AttachCurrentThread }.ok_or("JavaVM sem AttachCurrentThread")?;
    let mut env: *mut c_void = ptr::null_mut();
    // SAFETY: função da própria tabela do JavaVM; `env` é uma variável viva; sem
    // argumentos extras. Chamar numa thread já ligada só devolve o JNIEnv dela.
    let codigo = unsafe { anexar(vm, &raw mut env, ptr::null_mut()) };
    if codigo != jni_sys::JNI_OK || env.is_null() {
        return Err(format!("AttachCurrentThread falhou ({codigo})"));
    }
    Ok(env.cast())
}
