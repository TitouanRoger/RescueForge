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

set "ISCC="
for %%V in (7 6) do (
  for %%D in ("%LOCALAPPDATA%\Programs" "%ProgramFiles%" "%ProgramFiles(x86)%") do (
    if not defined ISCC if exist "%%~D\Inno Setup %%V\ISCC.exe" set "ISCC=%%~D\Inno Setup %%V\ISCC.exe"
  )
)
if defined ISCC (
  "%ISCC%" /Qp installer\RescueForge.iss || goto :fail
  echo ===== OK : dist\RescueForge-Setup.exe =====
) else (
  echo Inno Setup non installe : installeur ignore ^(https://jrsoftware.org/isinfo.php^).
)
pause
exit /b 0

:fail
echo.
echo ===== ECHEC : lisez le message d'erreur ci-dessus =====
pause
exit /b 1
