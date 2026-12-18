# Security / Segurança

**[English](#english)** · **[Português](#português)**

---

## English

BestaFera VRL opens a network connection between your PC and your headset, so security problems matter. Thank you for reporting them responsibly.

### How to report

**Please do not open a public issue.** Use GitHub's private reporting instead:

1. Open the **Security** tab of this repository.
2. Click **Report a vulnerability**.
3. Describe the problem, the version, and how to reproduce it.

Only the maintainer sees the report. Reports can be written in English or Portuguese.

### What counts

Anything that breaks the project's safety promises, for example:

- the server accepting a connection from a device that was not paired and approved on the PC, or from outside the local network;
- a way to read, change or inject into the stream between the PC and the headset;
- the headset (or anyone pretending to be it) making the server run commands, read files or launch programs;
- data from the network crashing the server or the app in a way that could be exploited (buffer overflows, huge allocations and the like);
- the PC or the headset app sending anything about the user to the internet;
- an update that is installed without its signature and hash being checked.

### What to expect

This is an open source project maintained by one person in their free time. Reports are read as soon as possible, fixes for confirmed issues get priority over everything else, and you will be credited in the release notes if you want.

Only the latest release receives security fixes.

---

## Português

O BestaFera VRL abre uma conexão de rede entre o seu PC e o seu óculos, então problema de segurança é coisa séria. Obrigado por relatar com responsabilidade.

### Como relatar

**Por favor, não abra uma issue pública.** Use o relato privado do GitHub:

1. Abra a aba **Security** deste repositório.
2. Clique em **Report a vulnerability**.
3. Descreva o problema, a versão e como reproduzir.

Só o mantenedor vê o relato. Pode escrever em português ou em inglês.

### O que conta

Qualquer coisa que quebre as promessas de segurança do projeto, por exemplo:

- o servidor aceitar conexão de um aparelho que não foi pareado e aprovado no PC, ou de fora da rede local;
- um jeito de ler, alterar ou injetar algo na transmissão entre o PC e o óculos;
- o óculos (ou alguém se passando por ele) fazer o servidor executar comando, ler arquivo ou abrir programa;
- dado vindo da rede derrubar o servidor ou o app de um jeito que dê para explorar (estouro de buffer, alocação gigante e afins);
- o PC ou o app do óculos mandar qualquer coisa sobre o usuário para a internet;
- uma atualização ser instalada sem conferir a assinatura e o hash.

### O que esperar

É um projeto de código aberto mantido por uma pessoa, no tempo livre. Os relatos são lidos assim que possível, a correção de um problema confirmado tem prioridade sobre todo o resto, e você recebe o crédito nas notas da versão, se quiser.

Só a versão mais recente recebe correções de segurança.
