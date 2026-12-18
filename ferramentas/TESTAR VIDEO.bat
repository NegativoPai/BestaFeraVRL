@echo off
rem Teste da fase 1 sem o oculos: o receptor de teste abre numa janela, o servidor manda
rem 10 segundos de imagem de teste pelo NVENC para este mesmo PC (127.0.0.1), e o video
rem fica gravado na pasta testes-video. Abra o arquivo no VLC para ver.
rem Usa os .exe desta pasta (zip baixado do GitHub Actions) ou, se nao houver, os de target\release.
setlocal
set "PASTA=%~dp0"
set "BASE=%~dp0"
if not exist "%PASTA%bestafera-servidor.exe" (set "PASTA=%~dp0..\target\release\" & set "BASE=%~dp0..\")
if not exist "%PASTA%bestafera-servidor.exe" (echo Nao achei bestafera-servidor.exe. Rode COMPILAR.bat antes. & pause & exit /b 1)
if not exist "%BASE%testes-video" mkdir "%BASE%testes-video"
set "CODEC=%1"
if "%CODEC%"=="" set "CODEC=hevc"
for /f %%t in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss"') do set "HORA=%%t"
set "SAIDA=%BASE%testes-video\teste-%HORA%.%CODEC%"
start "Receptor de teste" "%PASTA%bestafera-receptor-teste.exe" --saida "%SAIDA%" --origem 127.0.0.1 --segundos 20
timeout /t 2 /nobreak >nul
"%PASTA%bestafera-servidor.exe" --destino 127.0.0.1 --codec %CODEC% --segundos 10
echo.
echo Video gravado em: %SAIDA%
echo (o receptor fecha sozinho em alguns segundos)
pause
