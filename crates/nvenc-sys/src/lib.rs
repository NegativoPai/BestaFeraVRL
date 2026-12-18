//! Tipos e constantes do NVENC (NVIDIA Video Codec SDK 12.1).
//!
//! `bindings.rs` é gerado pelo bindgen a partir do `nvEncodeAPI.h` do projeto
//! nv-codec-headers (tag `n12.1.14.0`, licença MIT, ver `LICENSE-NVIDIA`).
//! Driver mínimo no Windows: 531.61.
//!
//! Para gerar de novo (Linux, com bindgen-cli e libclang):
//!
//! ```text
//! bindgen wrapper.h -o src/bindings.rs \
//!   --allowlist-type '_?NV_.*|_?NVENC.*|_?GUID|PNV.*|PFN.*' --allowlist-var 'NV.*' --blocklist-var '.*_GUID' \
//!   --blocklist-function '.*' --no-doc-comments --use-core --rust-target 1.85 \
//!   -- --target=x86_64-unknown-linux-gnu
//! ```
//!
//! O alvo Linux é de propósito: sem `_WIN32` o cabeçalho define `GUID` e `NVENC_RECT`
//! sozinho, sem precisar do `windows.h`. Em x86_64 o layout é o mesmo do Windows
//! (só `uint32_t`/ponteiros, nada de `long`), e as asserções de tamanho geradas pelo
//! bindgen são conferidas pelo compilador também no build do Windows.
//!
//! As macros com argumento do cabeçalho (versões das structs) e os `static const GUID`
//! não viram Rust no bindgen; estão escritos à mão abaixo, copiados do cabeçalho.

#![no_std]
#![allow(
    non_upper_case_globals,
    non_camel_case_types,
    non_snake_case,
    dead_code,
    missing_docs,
    unnecessary_transmutes,
    clippy::all,
    clippy::pedantic,
    clippy::restriction
)]

include!("bindings.rs");

/// `NVENCAPI_STRUCT_VERSION(ver)` do cabeçalho.
const fn versao_struct(ver: u32) -> u32 {
    NVENCAPI_VERSION | (ver << 16) | (0x7 << 28)
}

/// Versões das structs usadas pelo servidor (linhas indicadas do `nvEncodeAPI.h`).
pub const NV_ENCODE_API_FUNCTION_LIST_VER: u32 = versao_struct(2);
pub const NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER: u32 = versao_struct(1);
pub const NV_ENC_PRESET_CONFIG_VER: u32 = versao_struct(4) | (1 << 31);
pub const NV_ENC_CONFIG_VER: u32 = versao_struct(8) | (1 << 31);
pub const NV_ENC_INITIALIZE_PARAMS_VER: u32 = versao_struct(6) | (1 << 31);
pub const NV_ENC_CREATE_INPUT_BUFFER_VER: u32 = versao_struct(1);
pub const NV_ENC_CREATE_BITSTREAM_BUFFER_VER: u32 = versao_struct(1);
pub const NV_ENC_LOCK_INPUT_BUFFER_VER: u32 = versao_struct(1);
pub const NV_ENC_PIC_PARAMS_VER: u32 = versao_struct(6) | (1 << 31);
pub const NV_ENC_LOCK_BITSTREAM_VER: u32 = versao_struct(1) | (1 << 31);
pub const NV_ENC_CAPS_PARAM_VER: u32 = versao_struct(1);
pub const NV_ENC_EVENT_PARAMS_VER: u32 = versao_struct(1);
pub const NV_ENC_MAP_INPUT_RESOURCE_VER: u32 = versao_struct(4); // nvEncodeAPI.h, linha 2542
pub const NV_ENC_REGISTER_RESOURCE_VER: u32 = versao_struct(4); // nvEncodeAPI.h, linha 2656

const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> GUID {
    GUID {
        Data1: d1,
        Data2: d2,
        Data3: d3,
        Data4: d4,
    }
}

/// Codecs.
pub const NV_ENC_CODEC_H264_GUID: GUID = guid(
    0x6bc8_2762,
    0x4e63,
    0x4ca4,
    [0xaa, 0x85, 0x1e, 0x50, 0xf3, 0x21, 0xf6, 0xbf],
);
pub const NV_ENC_CODEC_HEVC_GUID: GUID = guid(
    0x790c_dc88,
    0x4522,
    0x4d7b,
    [0x94, 0x25, 0xbd, 0xa9, 0x97, 0x5f, 0x76, 0x03],
);

/// Perfis.
pub const NV_ENC_H264_PROFILE_HIGH_GUID: GUID = guid(
    0xe7cb_c309,
    0x4f7a,
    0x4b89,
    [0xaf, 0x2a, 0xd5, 0x37, 0xc9, 0x2b, 0xe3, 0x10],
);
pub const NV_ENC_HEVC_PROFILE_MAIN_GUID: GUID = guid(
    0xb514_c39a,
    0xb55b,
    0x40fa,
    [0x87, 0x8f, 0xf1, 0x25, 0x3b, 0x4d, 0xfd, 0xec],
);

/// Presets (P1 = mais rápido, P7 = melhor qualidade).
pub const NV_ENC_PRESET_P1_GUID: GUID = guid(
    0xfc0a_8d3e,
    0x45f8,
    0x4cf8,
    [0x80, 0xc7, 0x29, 0x88, 0x71, 0x59, 0x0e, 0xbf],
);
pub const NV_ENC_PRESET_P2_GUID: GUID = guid(
    0xf581_cfb8,
    0x88d6,
    0x4381,
    [0x93, 0xf0, 0xdf, 0x13, 0xf9, 0xc2, 0x7d, 0xab],
);
pub const NV_ENC_PRESET_P3_GUID: GUID = guid(
    0x3685_0110,
    0x3a07,
    0x441f,
    [0x94, 0xd5, 0x36, 0x70, 0x63, 0x1f, 0x91, 0xf6],
);
pub const NV_ENC_PRESET_P4_GUID: GUID = guid(
    0x90a7_b826,
    0xdf06,
    0x4862,
    [0xb9, 0xd2, 0xcd, 0x6d, 0x73, 0xa0, 0x86, 0x81],
);

/// Assinaturas das duas funções exportadas pela `nvEncodeAPI64.dll`.
pub type NvEncodeAPICreateInstance =
    unsafe extern "system" fn(lista: *mut NV_ENCODE_API_FUNCTION_LIST) -> NVENCSTATUS;
pub type NvEncodeAPIGetMaxSupportedVersion =
    unsafe extern "system" fn(versao: *mut u32) -> NVENCSTATUS;
