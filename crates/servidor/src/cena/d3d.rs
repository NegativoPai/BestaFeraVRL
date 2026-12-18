//! Desenha a sala de teste com o Direct3D 11 na mesma placa do NVENC.
//!
//! O shader (`sala.hlsl`) é compilado ao abrir, pelo `d3dcompiler_47.dll` que vem
//! com o Windows. A DLL é carregada só de `System32` (como a do NVENC), nunca da
//! pasta do programa, contra DLL plantada; e é liberada logo depois de compilar.
//!
//! Cada quadro: atualiza o bloco de constantes (poses e tempo) e desenha um
//! triângulo que cobre a textura inteira; o pixel shader faz o resto. Nada da
//! imagem passa pela CPU.

// Este módulo conversa com o Direct3D (COM) e carrega uma DLL do sistema: o
// `unsafe` é inevitável e fica só aqui e em `encoder/nvenc.rs`. Cada bloco diz por
// que a chamada é segura.
#![allow(unsafe_code)]

use core::ffi::c_void;
use core::ptr;

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE, D3D11_MAP_WRITE_DISCARD,
    D3D11_MAPPED_SUBRESOURCE, D3D11_USAGE_DYNAMIC, D3D11_VIEWPORT, ID3D11Buffer,
    ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RenderTargetView, ID3D11VertexShader,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{HRESULT, Interface, PCSTR, s, w};

use super::{Constantes, TAMANHO_CONSTANTES};

/// Código do shader, embutido no executável.
const FONTE: &str = include_str!("sala.hlsl");

/// `D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3` (d3dcompiler.h).
const FLAGS_COMPILAR: u32 = (1 << 11) | (1 << 15);

/// Assinatura do `D3DCompile` (d3dcompiler.h), com os ponteiros crus.
type FnCompilar = unsafe extern "system" fn(
    fonte: *const c_void,
    tamanho: usize,
    nome: PCSTR,
    definicoes: *const c_void,
    include: *mut c_void,
    entrada: PCSTR,
    alvo: PCSTR,
    flags1: u32,
    flags2: u32,
    codigo: *mut *mut c_void,
    erros: *mut *mut c_void,
) -> HRESULT;

/// Erros ao preparar ou desenhar a sala.
#[derive(Debug)]
pub enum ErroCena {
    /// `d3dcompiler_47.dll` não está no `System32` (Windows sem o componente).
    SemCompilador(windows::core::Error),
    /// O shader não compilou (mensagem do compilador).
    Shader(String),
    /// Falha do Direct3D.
    DirectX(windows::core::Error),
}

impl core::fmt::Display for ErroCena {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::SemCompilador(e) => {
                write!(f, "d3dcompiler_47.dll não encontrada no System32 ({e})")
            }
            Self::Shader(m) => write!(f, "o shader da sala não compilou: {m}"),
            Self::DirectX(e) => write!(f, "o Direct3D recusou a sala de teste: {e}"),
        }
    }
}

impl std::error::Error for ErroCena {}

/// DLL do compilador, liberada ao sair de escopo.
struct Compilador(HMODULE);

impl Drop for Compilador {
    fn drop(&mut self) {
        // SAFETY: HMODULE vindo de LoadLibraryExW, liberado uma única vez; nenhum
        // ponteiro de função dela é usado depois (o blob é COM e vive por conta própria).
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

/// Compila uma função do [`FONTE`] para o alvo pedido (`vs_5_0`, `ps_5_0`).
///
/// `entrada` e `alvo` têm de terminar em zero (use `s!`).
///
/// # Errors
///
/// [`ErroCena`] sem a DLL ou se o shader não compilar.
pub fn compilar(entrada: PCSTR, alvo: PCSTR) -> Result<Vec<u8>, ErroCena> {
    // SAFETY: nome fixo; LOAD_LIBRARY_SEARCH_SYSTEM32 impede achar a DLL na pasta atual.
    let modulo =
        unsafe { LoadLibraryExW(w!("d3dcompiler_47.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(ErroCena::SemCompilador)?;
    let compilador = Compilador(modulo);
    // SAFETY: módulo válido e nome fixo terminado em zero.
    let funcao = unsafe { GetProcAddress(compilador.0, s!("D3DCompile")) }
        .ok_or_else(|| ErroCena::SemCompilador(windows::core::Error::from_thread()))?;
    // SAFETY: a função exportada `D3DCompile` tem exatamente esta assinatura
    // (d3dcompiler.h, todas as versões 47).
    let funcao: FnCompilar = unsafe { core::mem::transmute(funcao) };

    let mut codigo: *mut c_void = ptr::null_mut();
    let mut erros: *mut c_void = ptr::null_mut();
    // SAFETY: fonte e tamanho vêm de um &str vivo; nome, entrada e alvo terminam em
    // zero; sem definições nem include; as duas saídas apontam para variáveis vivas.
    let resultado = unsafe {
        funcao(
            FONTE.as_ptr().cast(),
            FONTE.len(),
            s!("sala.hlsl"),
            ptr::null(),
            ptr::null_mut(),
            entrada,
            alvo,
            FLAGS_COMPILAR,
            0,
            &raw mut codigo,
            &raw mut erros,
        )
    };
    // Os blobs passam a ter dono (Release no Drop) antes de qualquer retorno.
    // SAFETY: ponteiros não nulos devolvidos pelo D3DCompile são ID3DBlob com uma
    // referência que passa a ser nossa.
    let codigo = (!codigo.is_null()).then(|| unsafe { ID3DBlob::from_raw(codigo) });
    // SAFETY: idem.
    let erros = (!erros.is_null()).then(|| unsafe { ID3DBlob::from_raw(erros) });

    if resultado.is_err() {
        let mensagem = erros.as_ref().map_or_else(
            || resultado.message(),
            |blob| String::from_utf8_lossy(bytes_do_blob(blob)).into_owned(),
        );
        return Err(ErroCena::Shader(mensagem));
    }
    let codigo = codigo.ok_or_else(|| ErroCena::Shader("sem código".into()))?;
    Ok(bytes_do_blob(&codigo).to_vec())
}

/// Bytes de um blob do Direct3D (válidos enquanto o blob existir).
fn bytes_do_blob(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: o blob é dono do buffer, que vive enquanto ele viver (e o retorno
    // empresta do blob); ponteiro e tamanho vêm do próprio blob.
    unsafe {
        let ponteiro = blob.GetBufferPointer();
        if ponteiro.is_null() {
            return &[];
        }
        core::slice::from_raw_parts(ponteiro.cast::<u8>(), blob.GetBufferSize())
    }
}

/// Shaders e bloco de constantes da sala, prontos para desenhar.
pub struct Cena {
    contexto: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    constantes: ID3D11Buffer,
}

impl Cena {
    /// Compila os shaders e cria o bloco de constantes na placa `dispositivo`.
    ///
    /// # Errors
    ///
    /// [`ErroCena`] se o shader não compilar ou o Direct3D recusar algo.
    pub fn new(dispositivo: &ID3D11Device) -> Result<Self, ErroCena> {
        let codigo_vs = compilar(s!("vs"), s!("vs_5_0"))?;
        let codigo_ps = compilar(s!("ps"), s!("ps_5_0"))?;

        let mut vs = None;
        // SAFETY: bytecode recém-compilado para vs_5_0; saída aponta para variável viva.
        unsafe { dispositivo.CreateVertexShader(&codigo_vs, None, Some(&raw mut vs)) }
            .map_err(ErroCena::DirectX)?;
        let mut ps = None;
        // SAFETY: bytecode recém-compilado para ps_5_0; saída aponta para variável viva.
        unsafe { dispositivo.CreatePixelShader(&codigo_ps, None, Some(&raw mut ps)) }
            .map_err(ErroCena::DirectX)?;

        let descricao = D3D11_BUFFER_DESC {
            ByteWidth: u32::try_from(TAMANHO_CONSTANTES).unwrap_or(0),
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: u32::try_from(D3D11_BIND_CONSTANT_BUFFER.0).unwrap_or(0),
            CPUAccessFlags: u32::try_from(D3D11_CPU_ACCESS_WRITE.0).unwrap_or(0),
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut constantes = None;
        // SAFETY: descrição válida e viva; sem dados iniciais; saída aponta para variável viva.
        unsafe { dispositivo.CreateBuffer(&raw const descricao, None, Some(&raw mut constantes)) }
            .map_err(ErroCena::DirectX)?;

        // SAFETY: dispositivo válido; o contexto imediato é só desta thread (a do vídeo).
        let contexto = unsafe { dispositivo.GetImmediateContext() }.map_err(ErroCena::DirectX)?;
        let faltou = || ErroCena::DirectX(windows::core::Error::from_thread());
        Ok(Self {
            contexto,
            vs: vs.ok_or_else(faltou)?,
            ps: ps.ok_or_else(faltou)?,
            constantes: constantes.ok_or_else(faltou)?,
        })
    }

    /// Desenha a sala em `alvo` (`largura` × `altura` pixels, os dois olhos lado a
    /// lado) e manda a placa começar. Volta sem esperar a GPU terminar: o NVENC, na
    /// mesma placa, só lê a textura depois do desenho.
    ///
    /// # Errors
    ///
    /// [`ErroCena::DirectX`] se o bloco de constantes não puder ser escrito.
    pub fn desenhar(
        &self,
        alvo: &ID3D11RenderTargetView,
        largura: u32,
        altura: u32,
        constantes: &Constantes,
    ) -> Result<(), ErroCena> {
        let bytes = constantes.bytes();
        let mut mapa = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: buffer dinâmico desta placa, mapeado só para escrita (DISCARD);
        // saída aponta para variável viva.
        unsafe {
            self.contexto.Map(
                &self.constantes,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&raw mut mapa),
            )
        }
        .map_err(ErroCena::DirectX)?;
        if !mapa.pData.is_null() {
            // SAFETY: o buffer mapeado tem TAMANHO_CONSTANTES bytes (criado assim) e
            // `bytes` tem exatamente esse tamanho; as regiões não se sobrepõem.
            unsafe {
                ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    mapa.pData.cast::<u8>(),
                    bytes.len().min(TAMANHO_CONSTANTES),
                );
            }
        }
        // SAFETY: o mesmo buffer mapeado logo acima, desmapeado uma vez.
        unsafe { self.contexto.Unmap(&self.constantes, 0) };

        let janela = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: largura as f32,
            Height: altura as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        // SAFETY: todos os objetos são desta placa e vivem durante as chamadas; o
        // contexto imediato só é usado nesta thread.
        unsafe {
            self.contexto
                .OMSetRenderTargets(Some(&[Some(alvo.clone())]), None::<&ID3D11DepthStencilView>);
            self.contexto.RSSetViewports(Some(&[janela]));
            self.contexto.IASetInputLayout(None::<&ID3D11InputLayout>);
            self.contexto
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.contexto.VSSetShader(&self.vs, None);
            self.contexto.PSSetShader(&self.ps, None);
            self.contexto
                .PSSetConstantBuffers(0, Some(&[Some(self.constantes.clone())]));
            self.contexto.Draw(3, 0);
            // Solta a textura antes do NVENC usar e manda os comandos para a placa.
            self.contexto
                .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            self.contexto.Flush();
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod testes {
    use super::*;

    /// O shader da sala compila com o compilador do Windows (roda no CI do Windows,
    /// que tem o `d3dcompiler_47.dll`; não precisa de placa de vídeo).
    #[test]
    fn shader_da_sala_compila() {
        for (entrada, alvo) in [(s!("vs"), s!("vs_5_0")), (s!("ps"), s!("ps_5_0"))] {
            match compilar(entrada, alvo) {
                Ok(codigo) => assert!(!codigo.is_empty()),
                Err(erro) => panic!("{erro}"),
            }
        }
    }
}
