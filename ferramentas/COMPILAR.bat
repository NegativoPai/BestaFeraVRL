@echo off
rem Compila o servidor e o receptor de teste do BestaFeraVRL (target\release).
rem Precisa do Rust (rustup.rs) e do "Visual Studio Build Tools" com C++ (o rustup oferece instalar).
cd /d "%~dp0.."
where cargo >nul 2>nul || (echo Rust nao encontrado. Instale pelo https://rustup.rs e abra um cmd novo. & pause & exit /b 1)
cargo test --workspace --locked || (echo Os testes falharam: nada foi compilado. Mande o texto acima para revisar. & pause & exit /b 1)
cargo build --release --locked -p bestafera-servidor -p bestafera-receptor-teste || (pause & exit /b 1)
echo.
echo Pronto: target\release\bestafera-servidor.exe e target\release\bestafera-receptor-teste.exe
if "%1"=="nopause" exit /b 0
pause
