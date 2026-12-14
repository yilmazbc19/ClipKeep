@echo off
setlocal EnableExtensions
chcp 65001 >nul
cd /d "%~dp0"

set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"

where pnpm >nul 2>&1
if errorlevel 1 (
    echo [HATA] pnpm bulunamadi. Node.js / pnpm kurulu ve PATH icinde olmali.
    goto :fail
)

echo [1/4] Portable release derlemesi baslatiliyor (pnpm tauri build --no-bundle)...
call pnpm tauri build --no-bundle
if errorlevel 1 (
    echo [HATA] Derleme basarisiz oldu.
    goto :fail
)

if not exist "src-tauri\target\release\panom-windows.exe" (
    echo [HATA] Release ikilisi bulunamadi: src-tauri\target\release\panom-windows.exe
    goto :fail
)

echo [2/4] Calisan panom-windows.exe varsa durduruluyor...
taskkill /F /IM panom-windows.exe >nul 2>&1
if not errorlevel 1 powershell -NoProfile -Command "Wait-Process -Name panom-windows -Timeout 5 -ErrorAction SilentlyContinue" >nul 2>&1

echo [3/4] panom-windows.exe kok klasore kopyalaniyor...
copy /Y "src-tauri\target\release\panom-windows.exe" "%~dp0panom-windows.exe" >nul
if errorlevel 1 (
    echo [HATA] Kok klasore kopyalama basarisiz oldu.
    goto :fail
)

echo [4/4] Tam tasinabilir klasor hazirlaniyor (Panom-Portable\)...
if not exist "%~dp0Panom-Portable" mkdir "%~dp0Panom-Portable"
copy /Y "src-tauri\target\release\panom-windows.exe" "%~dp0Panom-Portable\panom-windows.exe" >nul
if errorlevel 1 (
    echo [HATA] Panom-Portable kopyalamasi basarisiz oldu.
    goto :fail
)
if not exist "%~dp0Panom-Portable\portable.flag" (
    type nul > "%~dp0Panom-Portable\portable.flag"
)

for %%F in ("%~dp0panom-windows.exe") do set "EXE_BYTES=%%~zF"
echo.
echo [BASARILI] Kok klasorde olusturuldu: %~dp0panom-windows.exe (%EXE_BYTES% byte)
echo [BASARILI] Tasinabilir USB klasoru: %~dp0Panom-Portable\ (portable.flag dahil)
if /I not "%~1"=="--no-pause" pause
exit /b 0

:fail
echo.
if /I not "%~1"=="--no-pause" pause
exit /b 1
