"""Gera a logo do BestaFeraVRL em SVG.

    pip install fonttools
    python ferramentas/gerar_logo.py --fonte-bold Inter-Bold.otf --fonte-semibold Inter-SemiBold.otf

A marca é o mesmo B do BestaFera-ModManager (haste + dois ">", a barriga de baixo um pouco maior),
chegando com um rastro de três traços: o vídeo saindo do PC e chegando no óculos.
O traço do meio é azul; o resto segue as cores neutras da família.

Arquivos gerados em assets/logo/:
- simbolo.svg: só o símbolo, fundo transparente, para fundos escuros;
- icone.svg: símbolo sobre a placa grafite, para onde o fundo pode ser claro ou escuro;
- logo.svg: símbolo + "BESTA FERA" + "VRL", com o texto já convertido em curvas
  (não depende da fonte instalada em quem abre o arquivo).

A fonte é a Inter (SIL Open Font License 1.1). Só os contornos das letras usadas entram no SVG.
"""

from __future__ import annotations

import argparse
from pathlib import Path

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

RAIZ = Path(__file__).resolve().parents[1]
SAIDA = RAIZ / "assets" / "logo"
# A página do projeto (docs/) só pode usar arquivos dentro dela, porque é isso que o GitHub Pages
# publica. Estes dois saem daqui junto com os originais, para o site nunca ficar com uma logo velha.
SAIDA_SITE = RAIZ / "docs" / "assets"
COPIAS_NO_SITE = ("icone.svg",)

CLARO = "#E8EAED"
PLACA = "#2A2E35"
AZUL = "#4EA8DE"
CINZA = "#6B7280"
DIVISOR = "#3D4350"

# Grade de 256 x 256, igual à do ModManager.
RAIO_PLACA = 0.18  # fração do lado
SIMBOLO_NA_PLACA = 0.78  # fração do lado ocupada pelo símbolo
ESCALA_B = 0.66
CENTRO_B = (150, 128)  # o B fica à direita para dar lugar ao rastro
# (y do centro, x inicial, largura, cor): alinhados às pontas dos dois ">" e ao meio do B
RASTRO = ((86, 26, 34, CINZA), (128, 10, 50, AZUL), (170, 26, 34, CINZA))
ALTURA_TRACO = 18
TITULO = "BestaFera VRL"


def _poligono(pontos: list[tuple[float, float]]) -> str:
    return "M" + " L".join(f"{x:g},{y:g}" for x, y in pontos) + " Z"


def _b() -> str:
    """Haste + dois '>' sólidos; ocupa x 36..230 e y 20..236 (mesmo desenho do ModManager)."""
    topo, base, meio = 20, 236, 128
    d = [_poligono([(36, topo), (82, topo), (82, base), (36, base)])]
    x, esp = 98, 48
    for y0, y1, ponta in ((topo, meio, 206), (meio, base, 230)):
        ym = (y0 + y1) / 2
        d.append(_poligono([(x, y0), (x + esp, y0), (ponta, ym), (x + esp, y1), (x, y1), (ponta - esp, ym)]))
    return " ".join(d)


def simbolo() -> str:
    """Conteúdo do símbolo na grade 256, sem o <svg> em volta."""
    cx, cy = CENTRO_B
    tx, ty = cx - 133 * ESCALA_B, cy - 128 * ESCALA_B  # 133 e 128: centro da caixa do B
    partes = [f'<path transform="translate({tx:g} {ty:g}) scale({ESCALA_B})" fill="{CLARO}" d="{_b()}"/>']
    for y, x, largura, cor in RASTRO:
        partes.append(
            f'<rect x="{x}" y="{y - ALTURA_TRACO / 2:g}" width="{largura}" height="{ALTURA_TRACO}" fill="{cor}"/>'
        )
    return "".join(partes)


def _svg(caixa: str, corpo: str) -> str:
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{caixa}" role="img" aria-label="{TITULO}">'
        f"<title>{TITULO}</title>{corpo}</svg>\n"
    )


def _texto(fonte: Path, texto: str, tamanho: float, x: float, y: float, espaco: float = 0) -> tuple[str, float]:
    """Contorno do texto como um único 'd' de <path>; devolve também a largura."""
    f = TTFont(fonte)
    glifos = f.getGlyphSet()
    mapa = f.getBestCmap()
    k = tamanho / f["head"].unitsPerEm
    comandos, cursor = [], x
    for letra in texto:
        nome = mapa[ord(letra)]
        caneta = SVGPathPen(glifos)
        glifos[nome].draw(TransformPen(caneta, (k, 0, 0, -k, cursor, y)))
        comandos.append(caneta.getCommands())
        cursor += glifos[nome].width * k + espaco
    return " ".join(c for c in comandos if c), cursor - espaco - x


def icone() -> str:
    lado = 256
    k = SIMBOLO_NA_PLACA
    desloca = lado / 2 * (1 - k)
    return _svg(
        f"0 0 {lado} {lado}",
        f'<rect width="{lado}" height="{lado}" rx="{lado * RAIO_PLACA:g}" fill="{PLACA}"/>'
        f'<g transform="translate({desloca:g} {desloca:g}) scale({k})">{simbolo()}</g>',
    )


def logo(bold: Path, semibold: Path) -> str:
    nome, l1 = _texto(bold, "BESTA FERA", 96, 300, 146)
    sub, l2 = _texto(semibold, "VRL", 52, 302, 214, espaco=16)
    largura = round(300 + max(l1, l2) + 20)
    return _svg(
        f"0 0 {largura} 256",
        f'<g transform="translate(10 10) scale(0.92)">{simbolo()}</g>'
        f'<rect x="270" y="40" width="2" height="176" fill="{DIVISOR}"/>'
        f'<path fill="{CLARO}" d="{nome}"/><path fill="{AZUL}" d="{sub}"/>',
    )


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--fonte-bold", type=Path, required=True, help="Inter-Bold.otf")
    p.add_argument("--fonte-semibold", type=Path, required=True, help="Inter-SemiBold.otf")
    a = p.parse_args()
    SAIDA.mkdir(parents=True, exist_ok=True)
    arquivos = {
        "simbolo.svg": _svg("0 0 256 256", simbolo()),
        "icone.svg": icone(),
        "logo.svg": logo(a.fonte_bold, a.fonte_semibold),
    }
    SAIDA_SITE.mkdir(parents=True, exist_ok=True)
    for nome, conteudo in arquivos.items():
        (SAIDA / nome).write_text(conteudo, encoding="utf-8", newline="\n")
        print(SAIDA / nome)
        if nome in COPIAS_NO_SITE:
            (SAIDA_SITE / nome).write_text(conteudo, encoding="utf-8", newline="\n")
            print(SAIDA_SITE / nome)


if __name__ == "__main__":
    main()
