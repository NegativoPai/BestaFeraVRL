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

Medição de latência (fase 1): o PC manda 10 pings por segundo e o óculos devolve, por quadro mostrado, quanto tempo o quadro passou em cada etapa dentro dele (`controle` no protocolo). Como cada lado só mede intervalos no próprio relógio, não é preciso acertar os relógios: o PC desconta o tempo que o óculos segurou o quadro do tempo de ida e volta e estima a volta como metade do ping. Total = PC (carimbo até a última fatia sair) + rede (última fatia até o quadro completo) + óculos (completo até ir para a tela) + até a tela (estimativa pela próxima exibição prevista do OpenXR).

Tela acompanhando a cabeça (fase 1): a cada quadro do óculos, a thread do OpenXR pega a posição e o campo de visão dos dois olhos na exibição prevista (`xrLocateViews` no espaço LOCAL) e a thread do vídeo manda ao PC (`Pose`, 96 bytes, só enquanto o PC manda vídeo). O PC desenha a sala da pose mais nova (a origem do LOCAL fica na altura dos olhos; a sala sobe 1,6 m) e manda, logo antes das fatias de cada quadro, de que pose ele foi desenhado (`VisaoQuadro`). Quando o quadro vai para a tela, o óculos entrega ao compositor uma camada de projeção com essa pose, metade esquerda no olho esquerdo e metade direita no direito; o compositor corrige o que a cabeça girou entre o desenho e a exibição. Sem `VisaoQuadro` recente (500 ms), por exemplo com `--cena padrao`, volta para a tela plana. Limite conhecido: o decodificador escreve na superfície e o compositor pega a imagem mais nova dela quando quer; a pose entregue é a do último quadro mandado para a tela, então pode ficar um quadro fora de sincronia (a correção do compositor esconde a maior parte).

Quadro-chave a pedido: quando o portão do óculos fecha (quadro sumido ou descartado), o óculos manda `PedirChave` a cada 50 ms até o quadro-chave chegar, e o servidor força um IDR (com SPS/PPS) no próximo quadro, no máximo um a cada 100 ms.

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
| `crates/protocolo` | Formato dos datagramas: cabeçalho de 22 bytes, `fatiar` (PC) e `Remontador` (óculos); mensagens de controle (`controle`: ping, pong, tempos de cada quadro, pedido de quadro-chave, pose da cabeça e visão de cada quadro, tamanho exato; pose com número não finito, quaternion longe de unitário, posição a mais de 100 m ou campo de visão impossível é recusada); regra de rede local (`endereco_local`); leitura do vídeo Annex B (`annexb`: unidades NAL, codec, quadro-chave) | Sem dependências, sem `unsafe`, nunca entra em pânico, teto de memória |
| `crates/nvenc-sys` | Tipos e constantes do NVENC, gerados pelo bindgen do `nvEncodeAPI.h` 12.1 (MIT) | Só código gerado + versões e GUIDs copiados do cabeçalho; nenhuma lógica |
| `crates/servidor` | Servidor no PC. Fase 1: sala 3D de teste desenhada na placa (D3D11, `cena/`) numa textura RGBA de cada vaga do encoder → NVENC lendo direto da GPU (placa NVIDIA, modo assíncrono com 3 vagas e eventos do Windows) → UDP; a sala é desenhada da pose da cabeça mandada pelo óculos (`pose.rs`; visão fixa sem ela) e cada quadro sai com a pose de onde foi desenhado; `--cena padrao` usa a imagem NV12 feita na CPU; thread `latencia` com pings e o cálculo da latência por etapa | `unsafe` só em `encoder/nvenc.rs` e `cena/d3d.rs`, cada bloco com `SAFETY`; DLLs do NVENC e do compilador de shader (`d3dcompiler_47.dll`) só de `System32`; o shader é texto fixo dentro do exe; destino só na rede local |
| `crates/oculos` | App do óculos (Android, NativeActivity, sem Java/Kotlin). Fase 1: UDP → `Remontador` → portão de quadro-chave → MediaCodec → superfície Android do OpenXR (`XR_KHR_android_surface_swapchain`) mostrada numa camada de projeção com a pose de cada quadro (ou numa tela plana a 1,6 m, sem ela); manda a pose da cabeça, responde aos pings e devolve os tempos de cada quadro ao PC do vídeo | `unsafe` só em `egl.rs`, `xr.rs`, `registro.rs` e na entrada (`app.rs`), cada bloco com `SAFETY`; só aceita vídeo da rede local e de um PC por vez; só responde a esse PC, com mensagens do tamanho do ping ou menores e no máximo um pong a cada 5 ms; a pose (uma por quadro do óculos) só sai enquanto esse PC manda vídeo; única permissão Android: INTERNET |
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
