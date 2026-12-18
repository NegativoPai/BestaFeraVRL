// Projeto Android do app do óculos. Só empacota: o código é todo em Rust
// (crates/oculos), compilado antes para app/src/main/jniLibs/arm64-v8a/.
// Quem monta tudo é ferramentas/compilar-oculos.sh (usado pelo CI).
pluginManagement {
    repositories {
        google()
        mavenCentral()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "bestafera-vrl-oculos"
include(":app")
