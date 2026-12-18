@echo off
rem Teste da fase 1 sem o oculos: o receptor de teste roda nesta mesma janela, o servidor
rem manda 10 segundos de imagem de teste pelo NVENC para este mesmo PC (127.0.0.1), e o video
rem fica gravado na pasta testes-video, junto com um PNG de um quadro (abre no visualizador de fotos).
rem Uso: "TESTAR VIDEO.bat" [hevc ou h264] [detalhe]
rem   detalhe = imagem com ruido, para a taxa de bits chegar aos 30 Mbps pedidos.
rem Usa os .exe desta pasta (zip baixado do GitHub Actions) ou, se nao houver, os de target\release.
setlocal
set "PASTA=%~dp0"
set "BASE=%~dp0"
if not exist "%PASTA%bestafera-servidor.exe" (set "PASTA=%~dp0..\target\release\" & set "BASE=%~dp0..\")
if not exist "%PASTA%bestafera-servidor.exe" (echo Nao achei bestafera-servidor.exe. Rode COMPILAR.bat antes. & pause & exit /b 1)
set "CODEC=%~1"
if "%CODEC%"=="" set "CODEC=hevc"
if /i not "%CODEC%"=="hevc" if /i not "%CODEC%"=="h264" (echo Codec invalido: use hevc ou h264. & pause & exit /b 1)
set "EXTRA="
if /i "%~2"=="detalhe" set "EXTRA=--detalhe"
if not exist "%BASE%testes-video" mkdir "%BASE%testes-video"
rem Nome livre: teste-1, teste-2... (nunca sobrescreve um teste anterior).
set N=1
:procura
if exist "%BASE%testes-video\teste-%N%.%CODEC%" (set /a N+=1 & goto procura)
set "SAIDA=%BASE%testes-video\teste-%N%.%CODEC%"
start "" /b "%PASTA%bestafera-receptor-teste.exe" --saida "%SAIDA%" --origem 127.0.0.1 --segundos 15
timeout /t 2 /nobreak >nul
"%PASTA%bestafera-servidor.exe" --destino 127.0.0.1 --codec %CODEC% --segundos 10 %EXTRA%
rem Espera o receptor terminar e mostrar o resumo dele.
timeout /t 4 /nobreak >nul
echo.
echo Video gravado em: %SAIDA%
if exist "%SAIDA%.png" (echo Imagem de um quadro: %SAIDA%.png & start "" "%SAIDA%.png")
pause
