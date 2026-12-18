@echo off
rem Abre o app do BestaFeraVRL no oculos, espera 15 segundos e grava o log do
rem oculos em log-oculos.txt (nesta pasta), abrindo no Bloco de Notas.
rem Serve para descobrir por que o app fechou ou travou. O log so tem mensagens do
rem app e erros do sistema; confira antes de mandar para alguem.
rem Uso: "LOG OCULOS.bat"
setlocal
set "ADB=%~dp0platform-tools\adb.exe"
if not exist "%ADB%" for /f "delims=" %%a in ('where adb 2^>nul') do set "ADB=%%a"
if not exist "%ADB%" (echo Nao achei o adb. Veja INSTALAR OCULOS.bat. & pause & exit /b 1)
"%ADB%" devices | findstr /e /c:"device" >nul || (echo Oculos nao encontrado pelo cabo. Coloque o oculos e confira o cabo. & pause & exit /b 1)
set "LOG=%~dp0log-oculos.txt"
"%ADB%" logcat -c
rem "< nul": sem isso o adb shell le o teclado e engole o resto.
"%ADB%" shell am start -n io.github.negativopai.bestaferavrl/android.app.NativeActivity < nul
echo Esperando 15 segundos...
timeout /t 15 /nobreak >nul
"%ADB%" logcat -d -v time BestaFeraVRL:V AndroidRuntime:E DEBUG:V libc:E OpenXR:V *:E > "%LOG%"
"%ADB%" shell am force-stop io.github.negativopai.bestaferavrl < nul
echo Log gravado em: %LOG%
start "" notepad "%LOG%"
pause
