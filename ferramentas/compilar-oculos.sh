#!/usr/bin/env bash
# Monta o APK do app do óculos: compila a crate Rust para ARM 64 bits (Android) e
# empacota com o Gradle. Usado pelo CI (job `oculos`); também roda num Linux com
# o Android SDK + NDK instalados.
#
# Precisa de: ANDROID_NDK_HOME (NDK), ANDROID_HOME (SDK), JDK 17+, `gradle` no PATH
# e o alvo do Rust: rustup target add aarch64-linux-android
# Saída: android/app/build/outputs/apk/debug/app-debug.apk (conferido no fim)
set -euo pipefail
cd "$(dirname "$0")/.."

: "${ANDROID_NDK_HOME:?defina ANDROID_NDK_HOME com a pasta do NDK}"
API=29
ALVO=aarch64-linux-android
CLANG="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/${ALVO}${API}-clang"
[ -x "$CLANG" ] || { echo "não achei $CLANG" >&2; exit 1; }

# O Rust usa o clang do NDK só para ligar a biblioteca final.
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CLANG"
cargo build --release --locked -p bestafera-oculos --target "$ALVO"

DESTINO=android/app/src/main/jniLibs/arm64-v8a
rm -rf android/app/src/main/jniLibs
mkdir -p "$DESTINO"
cp "target/$ALVO/release/libbestafera_oculos.so" "$DESTINO/"

# Confere a biblioteca: o Android só abre a NativeActivity se ela exportar
# ANativeActivity_onCreate.
READELF="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-readelf"
# (saída guardada antes: grep -q num pipe pode cortar o readelf e o pipefail acusar erro)
SIMBOLOS=$("$READELF" --dyn-syms "$DESTINO/libbestafera_oculos.so")
grep -q ' ANativeActivity_onCreate$' <<<"$SIMBOLOS" \
    || { echo "libbestafera_oculos.so não exporta ANativeActivity_onCreate" >&2; exit 1; }

# O Maven Central às vezes responde 429 (muitos pedidos) para os runners do GitHub,
# que dividem IPs. Tenta de novo até 3 vezes, esperando 30 s e depois 60 s.
for tentativa in 1 2 3; do
    if gradle -p android --no-daemon assembleDebug; then
        break
    fi
    if [ "$tentativa" -eq 3 ]; then
        echo "o Gradle falhou 3 vezes" >&2
        exit 1
    fi
    espera=$((tentativa * 30))
    echo "Gradle falhou (tentativa $tentativa); tentando de novo em ${espera} s" >&2
    sleep "$espera"
done
APK=android/app/build/outputs/apk/debug/app-debug.apk
ls -l "$APK"

# Confere o APK: as duas bibliotecas (app e loader do OpenXR).
CONTEUDO=$(unzip -l "$APK")
for arquivo in lib/arm64-v8a/libbestafera_oculos.so lib/arm64-v8a/libopenxr_loader.so; do
    grep -q " $arquivo\$" <<<"$CONTEUDO" || { echo "faltou $arquivo no APK" >&2; exit 1; }
done
# O Gradle sempre gera um classes.dex pequeno (classes de recursos), mas o
# manifesto tem hasCode="false": o Android não carrega código Java deste app.
grep '\.dex$' <<<"$CONTEUDO" || true
echo "APK conferido: $APK"
