// Troca entre português e inglês. A página traz os dois textos no HTML: aqui só se marca qual
// deles aparece (o CSS esconde o outro). Sem JavaScript, fica o português do atributo lang.
// A escolha é guardada no navegador de quem visita; nada é enviado para lugar nenhum.
(function () {
  "use strict";

  var IDIOMAS = { pt: "pt-BR", en: "en-US" };
  var CHAVE = "bfvrl-idioma";
  var raiz = document.documentElement;
  var botoes = document.querySelectorAll("[data-escolher]");

  function aplicar(idioma) {
    raiz.setAttribute("data-idioma", idioma);
    raiz.setAttribute("lang", IDIOMAS[idioma]);
    botoes.forEach(function (botao) {
      botao.setAttribute("aria-pressed", String(botao.getAttribute("data-escolher") === idioma));
    });
  }

  function guardado() {
    try {
      var salvo = localStorage.getItem(CHAVE);
      return Object.prototype.hasOwnProperty.call(IDIOMAS, salvo) ? salvo : null;
    } catch (erro) {
      return null; // janela privada ou armazenamento bloqueado: segue sem guardar
    }
  }

  function doNavegador() {
    var curto = (navigator.language || "").toLowerCase().slice(0, 2);
    return Object.prototype.hasOwnProperty.call(IDIOMAS, curto) ? curto : "en";
  }

  aplicar(guardado() || doNavegador());

  botoes.forEach(function (botao) {
    botao.addEventListener("click", function () {
      var idioma = botao.getAttribute("data-escolher");
      aplicar(idioma);
      try {
        localStorage.setItem(CHAVE, idioma);
      } catch (erro) {
        /* sem armazenamento: a escolha vale só para esta visita */
      }
    });
  });

  var ano = document.getElementById("ano");
  if (ano) {
    ano.textContent = String(new Date().getFullYear());
  }
})();
