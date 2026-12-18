# Changelog do BestaFeraVRL

## Próxima versão (0.1.0)
**Base**
- Workspace em Rust com a versão fixada e regras rígidas para o código: sem `unsafe`, e o programa não pode cair com dados vindos da rede.
- Formato dos pacotes de vídeo entre o PC e o óculos: cada quadro é cortado em pacotes de até 1200 bytes e remontado no óculos, aceitando pacotes fora de ordem, repetidos ou perdidos, sem nunca esperar por quadro atrasado e com limite de memória.

**Projeto**
- Organização no mesmo molde do BestaFera Mod Manager: regras de contribuição, segurança e conduta em `.github/`, política de marca em `docs/`, arquitetura em `docs/ARQUITETURA.md` e mapa do código em inglês em `docs/CODE-MAP.md`.
- Testes automáticos no Windows (onde o servidor roda) e no Linux, em todo pull request.
