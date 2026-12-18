# Arquitetura do BestaFeraVRL

Streaming de jogos de PC VR para o óculos, sem fio, pela rede local. Este documento é a fonte da verdade da arquitetura; mudou uma decisão, muda aqui no mesmo pull request.

## Princípios

- Só rede local. Sem conta, sem nuvem, sem telemetria.
- Pareamento obrigatório e tudo criptografado (vídeo, áudio, pose e controles).
- Leve e estável antes de cheio de recursos.
- Um app no óculos para vários modelos: o app descobre o que o aparelho suporta e o PC escolhe o modo. Nenhum modelo fica fixo no código.
- Código de rede nunca entra em pânico com dados recebidos e tem teto de memória.

## Peças

```
PC (Windows)                                        Óculos (Android + OpenXR)
------------                                        -------------------------
jogo -> ponte com o jogo                            pose e controles ----(UDP)----> PC
        (driver SteamVR; depois runtime OpenXR)
     -> encoder da GPU (NVENC)
     -> protocolo: fatia em datagramas
     -> criptografia (fase 2) ------(UDP, Wi-Fi)--> criptografia -> protocolo: remonta
                                                    -> decoder de hardware (MediaCodec)
                                                    -> camada OpenXR + reprojeção
```

Dois canais: **controle** (confiável: pareamento, configuração, estatísticas) e **mídia** (UDP: vídeo, áudio, pose). Vídeo nunca é reenviado; quadro velho é descartado.

## Decisões

| Assunto | Decisão | Por quê |
|---|---|---|
| Linguagem | Rust em tudo; C++ só onde a API do SteamVR obriga | Memória segura, sem coletor de lixo, mesmo código de protocolo nos dois lados |
| Ponte com o jogo | Driver OpenVR do SteamVR primeiro; runtime OpenXR próprio numa fase depois | Quase todo jogo roda cedo; depois a opção sem SteamVR |
| Codec | H.264 e HEVC na primeira versão; AV1 depois | Funciona em qualquer GPU e óculos; AV1 só com GPU e óculos novos |
| Encoder | NVENC direto (cabeçalho do Video Codec SDK, MIT, via nv-codec-headers); AMD e Intel com código próprio depois | Sem FFmpeg: menos código de terceiros e controle da latência |
| Microfone | Fora da primeira versão | Precisa de driver de áudio virtual assinado |

## Crates

| Crate | O que faz | Regras |
|---|---|---|
| `crates/protocolo` | Formato dos datagramas: cabeçalho de 22 bytes, `fatiar` (PC) e `Remontador` (óculos); regra de rede local (`endereco_local`); leitura do vídeo Annex B (`annexb`: unidades NAL, codec, quadro-chave) | Sem dependências, sem `unsafe`, nunca entra em pânico, teto de memória |
| `crates/nvenc-sys` | Tipos e constantes do NVENC, gerados pelo bindgen do `nvEncodeAPI.h` 12.1 (MIT) | Só código gerado + versões e GUIDs copiados do cabeçalho; nenhuma lógica |
| `crates/servidor` | Servidor no PC. Fase 1: imagem de teste NV12 → NVENC (D3D11, placa NVIDIA, modo assíncrono com 3 vagas e eventos do Windows) → UDP | `unsafe` só em `encoder/nvenc.rs`, cada bloco com `SAFETY`; DLL do NVENC só de `System32`; destino só na rede local |
| `crates/oculos` | App do óculos (Android, NativeActivity, sem Java/Kotlin). Fase 1: UDP → `Remontador` → portão de quadro-chave → MediaCodec → superfície Android do OpenXR (`XR_KHR_android_surface_swapchain`) mostrada como tela plana (quad) a 1,6 m | `unsafe` só em `egl.rs`, `xr.rs`, `registro.rs` e na entrada (`app.rs`), cada bloco com `SAFETY`; só aceita vídeo da rede local e de um PC por vez; única permissão Android: INTERNET |
| `android/` | Projeto Gradle que só empacota o APK: a `.so` do Rust + o loader OpenXR oficial da Khronos (Apache-2.0, versão fixa) | Gradle fixado por versão e SHA-256 no CI; sem repositório além de Google e Maven Central |
| `crates/receptor-teste` | Faz o papel do óculos no PC: remonta e grava o vídeo, confere a estrutura (NAL) e salva um quadro em PNG pelo decodificador do Windows (Media Foundation) | Só aceita pacotes da rede local; nunca sobrescreve arquivo; `unsafe` só em `decodificar.rs` |

Lints do workspace (`Cargo.toml`): `unsafe` proibido e `unwrap`, `expect`, `panic`, indexação direta, aritmética com estouro e cast que trunca viram erro. Uma crate que precise de `unsafe` (NVENC, SteamVR, Android) libera só no módulo que precisa, com o motivo escrito.

## Segurança

- O servidor só fala com endereços de rede privada e nunca abre porta para a internet.
- Pareamento por código de 6 dígitos com PAKE; depois, handshake Noise com as chaves guardadas (DPAPI no Windows, Keystore no Android). Pacotes com AEAD e janela anti-replay.
- Nada de criptografia caseira: só bibliotecas conhecidas e auditadas.
- DLL do sistema (como a do NVENC) é carregada só de `System32`, nunca da pasta atual.

## Fases

0. Estudo e arquitetura.
1. Prova de conceito de vídeo: imagem de teste do PC para o óculos, medindo latência e perda.
2. Pareamento e criptografia.
3. Driver SteamVR: pose, previsão, reprojeção, controles e vibração.
4. Áudio do PC para o óculos.
5. Estabilidade e qualidade: bitrate adaptativo, FEC, codificação foveada, AV1, 120 Hz.
6. Distribuição: interface no PC, instalador, APK assinado, release assinada.
7. Runtime OpenXR próprio.
