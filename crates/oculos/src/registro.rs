//! Mensagens no log do Android, com a etiqueta `BestaFeraVRL`.
//!
//! Para ver no PC: `adb logcat -s BestaFeraVRL`.

// Uma chamada em C (`__android_log_write`); o `unsafe` fica só aqui.
#![allow(unsafe_code)]

use std::ffi::CString;

use ndk_sys::android_LogPriority;

const ETIQUETA: &core::ffi::CStr = c"BestaFeraVRL";

fn escrever(prioridade: android_LogPriority, texto: &str) {
    // Texto com zero no meio vira um texto sem ele (não acontece com as nossas mensagens).
    let texto = CString::new(texto.replace('\0', "")).unwrap_or_default();
    // SAFETY: etiqueta e texto são strings C válidas e terminadas em zero que vivem
    // até o fim da chamada; a função só lê os dois.
    unsafe {
        ndk_sys::__android_log_write(
            i32::try_from(prioridade.0).unwrap_or(0),
            ETIQUETA.as_ptr(),
            texto.as_ptr(),
        );
    }
}

/// Mensagem comum.
pub fn info(texto: &str) {
    escrever(android_LogPriority::ANDROID_LOG_INFO, texto);
}

/// Erro.
pub fn erro(texto: &str) {
    escrever(android_LogPriority::ANDROID_LOG_ERROR, texto);
}
