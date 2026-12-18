@echo off
rem Teste da fase 1 no oculos: abre o app, descobre o IP do oculos pelo cabo e manda
rem 60 segundos de imagem de teste do PC pela rede Wi-Fi. Os numeros do oculos
rem aparecem numa segunda janela (log do app).
rem Uso: "TESTAR OCULOS.bat" [h264 ou hevc] [detalhe]
rem Precisa: app instalado (INSTALAR OCULOS.bat), cabo USB, PC e oculos na mesma rede.
setlocal
set "PASTA=%~dp0"
if not exist "%PASTA%bestafera-servidor.exe" set "PASTA=%~dp0..\target\release\"
if not exist "%PASTA%bestafera-servidor.exe" (echo Nao achei bestafera-servidor.exe. & pause & exit /b 1)
set "CODEC=%~1"
if "%CODEC%"=="" set "CODEC=h264"
if /i not "%CODEC%"=="hevc" if /i not "%CODEC%"=="h264" (echo Codec invalido: use h264 ou hevc. & pause & exit /b 1)
set "EXTRA="
if /i "%~2"=="detalhe" set "EXTRA=--detalhe"

set "ADB=%~dp0platform-tools\adb.exe"
if not exist "%ADB%" for /f "delims=" %%a in ('where adb 2^>nul') do set "ADB=%%a"
if not exist "%ADB%" (echo Nao achei o adb. Veja INSTALAR OCULOS.bat. & pause & exit /b 1)
"%ADB%" devices | findstr /e /c:"device" >nul || (echo Oculos nao encontrado pelo cabo. & pause & exit /b 1)

rem IP do Wi-Fi do oculos: linha "inet 192.168.x.y/24" da wlan0.
set "IP="
for /f "tokens=2" %%a in ('call "%ADB%" shell ip -f inet addr show wlan0 ^| findstr /c:"inet "') do set "IPMASCARA=%%a"
for /f "delims=/" %%b in ("%IPMASCARA%") do set "IP=%%b"
if "%IP%"=="" (echo O oculos nao esta no Wi-Fi. Conecte na mesma rede do PC. & pause & exit /b 1)
echo IP do oculos: %IP%

rem Abre o app e o log dele numa janela separada.
"%ADB%" logcat -c
"%ADB%" shell am start -n io.github.negativopai.bestaferavrl/android.app.NativeActivity < nul >nul
start "BestaFeraVRL - log do oculos" "%ADB%" logcat -s BestaFeraVRL
echo Coloque o oculos. O video comeca em 5 segundos e dura 60.
timeout /t 5 /nobreak >nul
"%PASTA%bestafera-servidor.exe" --destino %IP% --codec %CODEC% --segundos 60 %EXTRA%
echo.
echo Fim. Copie as ultimas linhas das duas janelas e mande para revisar.
pause
