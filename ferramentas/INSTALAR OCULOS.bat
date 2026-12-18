@echo off
rem Instala o app do BestaFeraVRL no oculos pelo cabo USB (adb).
rem Precisa: modo de desenvolvedor ligado no oculos, cabo USB ligado e o "Android
rem Platform Tools" (adb) extraido na pasta platform-tools ao lado deste arquivo.
rem Uso: "INSTALAR OCULOS.bat"
setlocal
call :achar_adb || exit /b 1
set "APK=%~dp0bestafera-vrl-oculos.apk"
if not exist "%APK%" (echo Nao achei bestafera-vrl-oculos.apk nesta pasta. & pause & exit /b 1)
call :conferir_oculos || exit /b 1
echo Instalando...
"%ADB%" install -r "%APK%" > "%TEMP%\bestafera-adb.txt" 2>&1
type "%TEMP%\bestafera-adb.txt"
findstr /c:"INSTALL_FAILED_UPDATE_INCOMPATIBLE" "%TEMP%\bestafera-adb.txt" >nul && goto reinstalar
findstr /c:"Success" "%TEMP%\bestafera-adb.txt" >nul || (echo A instalacao falhou. Mande o texto acima para revisar. & pause & exit /b 1)
goto pronto
:reinstalar
rem Cada build de teste do GitHub sai com outra chave de teste; o Android so troca
rem o app se a versao antiga sair antes. Nao ha dados do app para perder.
echo A versao instalada foi assinada com outra chave de teste. Trocando...
"%ADB%" uninstall io.github.negativopai.bestaferavrl
"%ADB%" install "%APK%" || (echo A instalacao falhou. Mande o texto acima para revisar. & pause & exit /b 1)
:pronto
echo.
echo Pronto. No oculos: Biblioteca, filtro "Fontes desconhecidas", BestaFera VRL.
echo Para testar com video do PC, rode "TESTAR OCULOS.bat".
pause
exit /b 0

:achar_adb
set "ADB=%~dp0platform-tools\adb.exe"
if exist "%ADB%" exit /b 0
for /f "delims=" %%a in ('where adb 2^>nul') do (set "ADB=%%a" & exit /b 0)
echo Nao achei o adb. Extraia o platform-tools do Android dentro desta pasta:
echo %~dp0platform-tools\adb.exe
pause
exit /b 1

:conferir_oculos
"%ADB%" devices | findstr /e /c:"device" >nul && exit /b 0
"%ADB%" devices | findstr /c:"unauthorized" >nul && (echo Coloque o oculos e aceite "Permitir depuracao USB", depois rode de novo. & pause & exit /b 1)
echo Oculos nao encontrado. Confira o cabo, o modo de desenvolvedor e se o oculos esta ligado.
pause
exit /b 1
