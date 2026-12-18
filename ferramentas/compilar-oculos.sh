#!/usr/bin/env bash
# Monta o APK do app do óculos: compila a crate Rust para ARM 64 bits (Android) e
# empacota com o Gradle. Usado pelo CI (job `oculos`); também roda num Linux com
# o Android SDK + NDK instalados.
#
# Precisa de: ANDROID_NDK_HOME (NDK), ANDROID_HOME (SDK), JDK 17+, `gradle` no PATH
# e o alvo do Rust: rustup target add aarch64-linux-android
# Saída: android/app/build/outputs/apk/debug/app-debug.apk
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

gradle -p android --no-daemon assembleDebug
ls -l android/app/build/outputs/apk/debug/app-debug.apk
