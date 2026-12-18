//! Contexto OpenGL ES mínimo, só para abrir a sessão do OpenXR.
//!
//! O OpenXR exige uma API gráfica para criar a sessão. Na fase 1 nada é desenhado
//! pelo app (o vídeo vai direto do decodificador para a superfície do compositor),
//! então basta um contexto EGL com uma superfície de 16x16 fora da tela.

// Chamadas em C para a libEGL do Android; o `unsafe` fica só aqui e cada bloco diz
// por que é seguro.
#![allow(unsafe_code)]

use core::ffi::c_void;
use core::ptr;

type EglDisplay = *mut c_void;
type EglConfig = *mut c_void;
type EglContext = *mut c_void;
type EglSurface = *mut c_void;
type EglInt = i32;
type EglBoolean = u32;

const EGL_FALSE: EglBoolean = 0;
const EGL_NONE: EglInt = 0x3038;
const EGL_RED_SIZE: EglInt = 0x3024;
const EGL_GREEN_SIZE: EglInt = 0x3023;
const EGL_BLUE_SIZE: EglInt = 0x3022;
const EGL_ALPHA_SIZE: EglInt = 0x3021;
const EGL_SURFACE_TYPE: EglInt = 0x3033;
const EGL_PBUFFER_BIT: EglInt = 0x0001;
const EGL_RENDERABLE_TYPE: EglInt = 0x3040;
const EGL_OPENGL_ES3_BIT: EglInt = 0x0040;
const EGL_CONTEXT_CLIENT_VERSION: EglInt = 0x3098;
const EGL_WIDTH: EglInt = 0x3057;
const EGL_HEIGHT: EglInt = 0x3056;

#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetDisplay(display_id: *mut c_void) -> EglDisplay;
    fn eglInitialize(display: EglDisplay, major: *mut EglInt, minor: *mut EglInt) -> EglBoolean;
    fn eglChooseConfig(
        display: EglDisplay,
        atributos: *const EglInt,
        configs: *mut EglConfig,
        tamanho: EglInt,
        quantos: *mut EglInt,
    ) -> EglBoolean;
    fn eglCreateContext(
        display: EglDisplay,
        config: EglConfig,
        compartilhar: EglContext,
        atributos: *const EglInt,
    ) -> EglContext;
    fn eglCreatePbufferSurface(
        display: EglDisplay,
        config: EglConfig,
        atributos: *const EglInt,
    ) -> EglSurface;
    fn eglMakeCurrent(
        display: EglDisplay,
        desenho: EglSurface,
        leitura: EglSurface,
        contexto: EglContext,
    ) -> EglBoolean;
    fn eglDestroySurface(display: EglDisplay, superficie: EglSurface) -> EglBoolean;
    fn eglDestroyContext(display: EglDisplay, contexto: EglContext) -> EglBoolean;
    fn eglTerminate(display: EglDisplay) -> EglBoolean;
    fn eglGetError() -> EglInt;
}

/// Contexto EGL (OpenGL ES 3) ativo nesta thread. Liberado no `Drop`.
pub struct Egl {
    /// Display EGL.
    pub display: EglDisplay,
    /// Configuração escolhida.
    pub config: EglConfig,
    /// Contexto OpenGL ES 3.
    pub contexto: EglContext,
    superficie: EglSurface,
}

fn falha(etapa: &str) -> String {
    // SAFETY: função sem argumentos; só lê o último erro desta thread.
    let codigo = unsafe { eglGetError() };
    format!("EGL falhou em {etapa} (0x{codigo:04X})")
}

impl Egl {
    /// Abre o display padrão, cria o contexto e o deixa ativo nesta thread.
    pub fn new() -> Result<Self, String> {
        // SAFETY: EGL_DEFAULT_DISPLAY é o ponteiro nulo; o resultado é conferido.
        let display = unsafe { eglGetDisplay(ptr::null_mut()) };
        if display.is_null() {
            return Err(falha("eglGetDisplay"));
        }
        let mut egl = Self {
            display,
            config: ptr::null_mut(),
            contexto: ptr::null_mut(),
            superficie: ptr::null_mut(),
        };
        // A partir daqui, qualquer `?` cai no Drop, que libera o que já foi criado.
        let (mut major, mut minor) = (0, 0);
        // SAFETY: display válido; os dois ponteiros apontam para variáveis vivas.
        if unsafe { eglInitialize(display, &raw mut major, &raw mut minor) } == EGL_FALSE {
            return Err(falha("eglInitialize"));
        }

        let atributos = [
            EGL_RED_SIZE,
            8,
            EGL_GREEN_SIZE,
            8,
            EGL_BLUE_SIZE,
            8,
            EGL_ALPHA_SIZE,
            8,
            EGL_SURFACE_TYPE,
            EGL_PBUFFER_BIT,
            EGL_RENDERABLE_TYPE,
            EGL_OPENGL_ES3_BIT,
            EGL_NONE,
        ];
        let mut config = ptr::null_mut();
        let mut quantos = 0;
        // SAFETY: lista terminada em EGL_NONE; espaço para 1 config; tudo vivo na chamada.
        let ok = unsafe {
            eglChooseConfig(
                display,
                atributos.as_ptr(),
                &raw mut config,
                1,
                &raw mut quantos,
            )
        };
        if ok == EGL_FALSE || quantos < 1 || config.is_null() {
            return Err(falha("eglChooseConfig"));
        }
        egl.config = config;

        let atributos_contexto = [EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE];
        // SAFETY: display e config válidos; sem compartilhar; lista terminada em EGL_NONE.
        let contexto = unsafe {
            eglCreateContext(
                display,
                config,
                ptr::null_mut(),
                atributos_contexto.as_ptr(),
            )
        };
        if contexto.is_null() {
            return Err(falha("eglCreateContext"));
        }
        egl.contexto = contexto;

        let atributos_superficie = [EGL_WIDTH, 16, EGL_HEIGHT, 16, EGL_NONE];
        // SAFETY: display e config válidos; lista terminada em EGL_NONE.
        let superficie =
            unsafe { eglCreatePbufferSurface(display, config, atributos_superficie.as_ptr()) };
        if superficie.is_null() {
            return Err(falha("eglCreatePbufferSurface"));
        }
        egl.superficie = superficie;

        // SAFETY: os três objetos são deste display e estão vivos.
        if unsafe { eglMakeCurrent(display, superficie, superficie, contexto) } == EGL_FALSE {
            return Err(falha("eglMakeCurrent"));
        }
        Ok(egl)
    }
}

impl Drop for Egl {
    fn drop(&mut self) {
        // Erros aqui são ignorados: não há o que fazer além de seguir liberando.
        // SAFETY: display inicializado por nós; cada objeto é destruído uma única vez
        // (os ponteiros nulos são pulados) e depois de desligado desta thread.
        unsafe {
            let _ = eglMakeCurrent(
                self.display,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
            if !self.superficie.is_null() {
                let _ = eglDestroySurface(self.display, self.superficie);
            }
            if !self.contexto.is_null() {
                let _ = eglDestroyContext(self.display, self.contexto);
            }
            let _ = eglTerminate(self.display);
        }
    }
}
