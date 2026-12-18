# Contributing / Como contribuir

**[English](#english)** · **[Português](#português)**

---

## English

Thanks for helping. Issues and pull requests can be written in English or Portuguese. By taking part you agree to the [code of conduct](CODE_OF_CONDUCT.md).

### Where things stand

The code is just starting. How to set up the environment and which checks must pass will be written here as soon as there is something to build. Until then, issues with ideas, measurements and questions are the most useful help.

### Pull requests

- One subject per pull request, with a short explanation of why.
- A bug fix comes with a test that fails without the fix, whenever the code allows it.
- Commits to `main` must be signed (GitHub shows them as **Verified**).
- Comments and docstrings are in Portuguese. Comment the *why*, not the obvious *what*.

### Code from other projects

Don't paste code from other projects (other streaming apps included) without saying where it came from and under which license. If the license is compatible with GPL-3.0-or-later (MIT, BSD and Apache-2.0 are), keep its notice. If you are not sure, ask in an issue first.

### Security rules (not negotiable)

Found a vulnerability? Don't open a public issue: see [SECURITY.md](SECURITY.md).

- The server only listens on the local network, and only streams to a headset that was paired and approved on the PC.
- Everything between the PC and the headset is encrypted. No "debug mode" that turns that off in a release.
- The server never runs commands, opens files or launches programs because the headset asked. The headset sends input and receives video and audio, nothing more.
- Data that comes over the network is untrusted: check sizes and limits before using it.
- Signing keys, keystores and passwords never go into the repository.

### Privacy (LGPD)

**No telemetry, no analytics, no sending user data anywhere.** Nothing goes to the internet unless the user asks for it (for example, checking for updates), and logs stay on the user's own PC without personal information beyond what is needed to diagnose a problem.

### Using AI

By sending a contribution you agree that it is licensed under the project's license, GPL-3.0-or-later ([LICENSE](../LICENSE)).

You may use AI tools. Say so in the pull request, and make sure you understand, reviewed and tested every line you submit. This project already discloses its own AI assistance in the README.

---

## Português

Obrigado por ajudar. Issues e pull requests podem ser escritos em português ou inglês. Ao participar, você concorda com o [código de conduta](CODE_OF_CONDUCT.md).

### Em que pé está

O código está começando. Como montar o ambiente e quais verificações precisam passar vão entrar aqui assim que houver o que compilar. Até lá, issues com ideias, medições e dúvidas são a ajuda mais útil.

### Pull requests

- Um assunto por pull request, com uma explicação curta do porquê.
- Correção de bug vem com um teste que falha sem a correção, sempre que o código permitir.
- Os commits que entram na `main` precisam ser assinados (o GitHub mostra **Verified**).
- Comentários e docstrings em português. Comente o *porquê*, não o *o quê* óbvio.

### Código de outros projetos

Não cole código de outros projetos (outros apps de streaming inclusive) sem dizer de onde veio e qual a licença. Se a licença for compatível com a GPL-3.0-or-later (MIT, BSD e Apache-2.0 são), mantenha o aviso dela. Na dúvida, pergunte numa issue antes.

### Regras de segurança (não se negociam)

Achou uma falha de segurança? Não abra issue pública: veja o [SECURITY.md](SECURITY.md).

- O servidor só escuta na rede local e só transmite para um óculos pareado e aprovado no PC.
- Tudo entre o PC e o óculos é criptografado. Nada de "modo debug" que desligue isso numa versão publicada.
- O servidor nunca executa comando, abre arquivo ou inicia programa porque o óculos pediu. O óculos manda os controles e recebe vídeo e áudio, só isso.
- Dado que chega pela rede é suspeito: confira tamanho e limites antes de usar.
- Chave de assinatura, keystore e senha nunca entram no repositório.

### Privacidade (LGPD)

**Nada de telemetria, nada de analytics, nada de enviar dados do usuário para lugar nenhum.** Nada vai para a internet sem o usuário pedir (por exemplo, procurar atualização), e os logs ficam no PC do próprio usuário, sem informação pessoal além do necessário para diagnosticar um problema.

### Uso de IA

Ao enviar uma contribuição, você concorda que ela fica sob a licença do projeto, GPL-3.0-or-later ([LICENSE](../LICENSE)).

Pode usar ferramentas de IA. Avise no pull request e garanta que entende, revisou e testou cada linha enviada. O próprio projeto já declara no README a ajuda de IA que recebeu.
