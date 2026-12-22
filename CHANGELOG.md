# Changelog do BestaFeraVRL

## Próxima versão (0.1.0)
**Licença**
- O código sai sob a **GNU GPL v3 ou posterior** (GPL-3.0-or-later), a mesma do BestaFera Mod Manager. Continua livre para usar, estudar, alterar e compartilhar; quem distribuir o programa, alterado ou não, tem de oferecer o código-fonte sob a mesma licença. O nome e a logo seguem a política do `docs/TRADEMARK.md`.

**Base**
- Workspace em Rust com a versão fixada e regras rígidas para o código: sem `unsafe`, e o programa não pode cair com dados vindos da rede.
- Formato dos pacotes de vídeo entre o PC e o óculos: cada quadro é cortado em pacotes de até 1200 bytes e remontado no óculos, aceitando pacotes fora de ordem, repetidos ou perdidos, sem nunca esperar por quadro atrasado e com limite de memória.
- Servidor no PC (fase 1): gera uma imagem de teste animada, codifica em H.264 ou HEVC na placa NVIDIA (NVENC, driver 531.61 ou mais novo) com ajustes de baixa latência e manda pela rede local. Endereço da internet é recusado. O encoder trabalha no modo assíncrono: até 3 quadros na GPU ao mesmo tempo, cada um mandado assim que fica pronto, então um quadro mais lento não derruba o fps (o relatório mostra "fila cheia" quando a GPU não deu conta).
- Receptor de teste: faz o papel do óculos no próprio PC, grava o vídeo, confere se cada quadro-chave veio com os parâmetros e, no Windows, salva um quadro em PNG usando o decodificador do próprio Windows (sem instalar programa; HEVC precisa da Extensão de Vídeo HEVC da Microsoft Store). `ferramentas\TESTAR VIDEO.bat` roda os dois juntos. Mostra quanto tempo cada etapa leva (gerar a imagem, copiar, GPU) e, com `detalhe`, usa uma imagem com ruído para a taxa de bits chegar ao valor pedido.
- App do óculos (fase 1): recebe o vídeo do PC pela rede local, decodifica no decodificador de hardware do óculos e mostra numa tela plana parada a 1,6 m, sem passar a imagem pela CPU. Todo em Rust, sem Java. Fica preso a um PC por vez e ignora endereço que não seja da rede local. Se um quadro se perde, espera o próximo quadro-chave em vez de mostrar imagem quebrada. `ferramentas\INSTALAR OCULOS.bat` instala pelo cabo e `ferramentas\TESTAR OCULOS.bat` descobre o IP do óculos, abre o app e manda 60 segundos de vídeo, com o log do óculos numa janela ao lado e, no fim, salvo em `log-oculos.txt`.
- Medição da latência de ponta a ponta: o óculos responde a pings do PC e devolve os tempos de cada quadro, e o servidor mostra a cada segundo a latência separada em PC, rede, óculos e até a tela (estimativa pelo OpenXR), mais o ping e quanto o quadro leva para chegar inteiro. Não precisa acertar os relógios do PC e do óculos. O óculos só responde ao PC de onde vem o vídeo.
- Sala 3D de teste: o servidor agora desenha na placa de vídeo uma sala com paredes coloridas, chão em grade e uma esfera girando, um olho de cada lado, e entrega a imagem direto ao NVENC, sem passar pela CPU (é o caminho que a imagem do jogo vai fazer). No óculos ela ainda aparece na tela plana, de um ponto fixo. A imagem antiga continua em `--cena padrao`.
- Quadro-chave na hora: quando um quadro some no Wi-Fi, o óculos pede um quadro-chave ao PC (repetindo a cada 50 ms até chegar) em vez de deixar a tela parada até o próximo da sequência normal, que podia levar até 1 segundo. O PC atende no máximo um pedido a cada 100 ms, para não encher a rede.

**Projeto**
- Organização no mesmo molde do BestaFera Mod Manager: regras de contribuição, segurança e conduta em `.github/`, política de marca em `docs/`, arquitetura em `docs/ARQUITETURA.md` e mapa do código em inglês em `docs/CODE-MAP.md`.
- Testes automáticos no Windows (onde o servidor roda) e no Linux, em todo pull request.
- Página do projeto em `docs/` (GitHub Pages), em português e inglês: o que é, como funciona, em que pé está, requisitos e perguntas. Não carrega nada de fora (sem fonte, script ou rastreador de terceiros) e diz na primeira linha que ainda não há nada para baixar.
