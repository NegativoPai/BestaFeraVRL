// Sala 3D de teste do BestaFeraVRL (HLSL, Shader Model 5.0).
//
// Um triângulo cobre a imagem inteira (sem malhas); para cada pixel o shader acha o
// raio que sai do olho, vê o que ele acerta (parede, chão, teto ou a esfera) e pinta.
// Metade esquerda da imagem = olho esquerdo, metade direita = olho direito.
//
// Sala: x e z de -3 a 3 m, y (altura) de 0 a 3 m. Eixos do OpenXR: -Z é a frente.

cbuffer Cena : register(b0)
{
    float4 linhas[2][3];   // rotação olho -> sala, por olho
    float4 posicao[2];     // posição do olho na sala (m)
    float4 tangentes[2];   // tan das bordas: esquerda, direita, cima, baixo
    float4 tempo;          // x = segundos, y = largura de um olho (px), z = altura (px)
};

struct Vertice
{
    float4 posicao : SV_Position;
};

// Triângulo que cobre a tela: vértices (-1,1), (3,1), (-1,-3).
Vertice vs(uint id : SV_VertexID)
{
    float2 uv = float2((id << 1) & 2, id & 2);
    Vertice v;
    v.posicao = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return v;
}

static const float3 SALA_MIN = float3(-3.0, 0.0, -3.0);
static const float3 SALA_MAX = float3(3.0, 3.0, 3.0);

// Grade: 1 nas linhas a cada 0,5 m, 0 no resto, com borda suave (sem serrilhado).
float grade(float2 p)
{
    float2 c = p * 2.0;
    float2 l = abs(frac(c - 0.5) - 0.5) / max(fwidth(c), 1e-4);
    return 1.0 - saturate(min(l.x, l.y) - 0.5);
}

float4 ps(Vertice entrada) : SV_Target
{
    float largura_olho = tempo.y;
    float altura = tempo.z;
    uint olho = entrada.posicao.x >= largura_olho ? 1 : 0;
    float u = (entrada.posicao.x - (float)olho * largura_olho) / largura_olho;
    float v = entrada.posicao.y / altura;

    float4 t = tangentes[olho];
    float3 d_olho = normalize(float3(lerp(t.x, t.y, u), lerp(t.z, t.w, v), -1.0));
    float3 d = float3(dot(linhas[olho][0].xyz, d_olho),
                      dot(linhas[olho][1].xyz, d_olho),
                      dot(linhas[olho][2].xyz, d_olho));
    float3 o = posicao[olho].xyz;

    // Saída do raio da caixa da sala (o olho está dentro).
    float3 inv = 1.0 / (abs(d) < 1e-6 ? (d >= 0 ? 1e-6 : -1e-6) : d);
    float3 alvo = d > 0 ? SALA_MAX : SALA_MIN;
    float3 ts = (alvo - o) * inv;
    float tp = min(ts.x, min(ts.y, ts.z));
    float3 p = o + d * tp;

    // Derivadas (fwidth) fora dos ifs: a GPU calcula em blocos de 2x2 pixels.
    float g_chao = grade(p.xz);
    float g_lado = grade(p.zy);
    float g_frente = grade(p.xy);

    float3 cor;
    float linha;
    if (tp == ts.y) {
        if (d.y < 0) { cor = float3(0.16, 0.18, 0.21); }   // chão
        else         { cor = float3(0.09, 0.10, 0.12); }   // teto
        linha = g_chao;
    } else if (tp == ts.x) {
        cor = d.x < 0 ? float3(0.12, 0.35, 0.22)           // parede esquerda: verde
                      : float3(0.35, 0.16, 0.40);          // parede direita: roxo
        linha = g_lado;
    } else {
        cor = d.z < 0 ? float3(0.18, 0.40, 0.55)           // frente: azul
                      : float3(0.50, 0.28, 0.10);          // atrás: laranja
        linha = g_frente;
    }
    cor = lerp(cor, float3(0.91, 0.92, 0.93), linha * 0.8);

    // Esfera girando na frente, a 1,5 m de altura: mostra movimento e profundidade.
    float s = tempo.x;
    float3 centro = float3(sin(s) * 1.2, 1.5, -1.8 + cos(s) * 0.6);
    float raio = 0.3;
    float3 oc = o - centro;
    float b = dot(oc, d);
    float c = dot(oc, oc) - raio * raio;
    float h = b * b - c;
    if (h > 0) {
        float te = -b - sqrt(h);
        if (te > 0 && te < tp) {
            float3 n = normalize(o + d * te - centro);
            float luz = saturate(dot(n, normalize(float3(0.4, 0.8, 0.3))));
            cor = float3(0.31, 0.66, 0.87) * (0.25 + 0.75 * luz);
        }
    }
    return float4(cor, 1.0);
}
