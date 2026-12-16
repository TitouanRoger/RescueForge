@echo off
setlocal
cd /d "%~dp0"
title RescueForge Rust - build
set "PATH=%PATH%;%USERPROFILE%\.cargo\bin"

where cargo >nul 2>&1
if errorlevel 1 (
  echo [ERREUR] Rust ^(cargo^) introuvable. Installez-le depuis https://rustup.rs
  goto :fail
)

cargo build --release || goto :fail

if not exist dist mkdir dist
copy /y target\release\rescueforge.exe dist\RescueForge.exe >nul || goto :fail
echo.
echo ===== OK : dist\RescueForge.exe =====

set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" set "ISCC=%ProgramFiles%\Inno Setup 6\ISCC.exe"
if exist "%ISCC%" (
  "%ISCC%" /Qp installer\RescueForge.iss || goto :fail
  echo ===== OK : dist\RescueForge-Setup.exe =====
) else (
  echo Inno Setup 6 non installe : installeur ignore ^(https://jrsoftware.org/isinfo.php^).
)
pause
exit /b 0

:fail
echo.
echo ===== ECHEC : lisez le message d'erreur ci-dessus =====
pause
exit /b 1
