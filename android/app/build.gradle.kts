plugins {
    id("com.android.application")
}

android {
    namespace = "io.github.negativopai.bestaferavrl"
    compileSdk = 35

    defaultConfig {
        applicationId = "io.github.negativopai.bestaferavrl"
        // 29 = Android 10, o mínimo dos óculos atuais; 32 = o alvo que os óculos pedem.
        minSdk = 29
        targetSdk = 32
        versionCode = 1
        versionName = "0.1.0"
        ndk {
            // Os óculos são todos ARM 64 bits.
            abiFilters += "arm64-v8a"
        }
    }

    packaging {
        jniLibs {
            // Bibliotecas ficam dentro do APK, sem extrair (menos espaço, carga mais rápida).
            useLegacyPackaging = false
        }
    }
}

dependencies {
    // Loader oficial do OpenXR da Khronos (Apache-2.0): só a libopenxr_loader.so,
    // sem código Java. Versão fixa; trocar só conferindo as notas da Khronos.
    implementation("org.khronos.openxr:openxr_loader_for_android:1.1.65")
}
