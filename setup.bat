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

echo [1/4] Calisan panom-windows.exe varsa durduruluyor...
taskkill /F /IM panom-windows.exe >nul 2>&1
if not errorlevel 1 powershell -NoProfile -Command "Wait-Process -Name panom-windows -Timeout 5 -ErrorAction SilentlyContinue" >nul 2>&1

echo [2/4] NSIS onbellegi kontrol ediliyor...
set "TAURI_NSIS_DIR=%LOCALAPPDATA%\tauri\NSIS"
set "TAURI_NSIS_UTILS=%TAURI_NSIS_DIR%\Plugins\x86-unicode\nsis_tauri_utils.dll"
if exist "%TAURI_NSIS_DIR%\makensis.exe" (
    echo [BILGI] Yerel NSIS onbellegi kullaniliyor: %TAURI_NSIS_DIR%
    if not exist "%TAURI_NSIS_UTILS%" (
        echo [UYARI] nsis_tauri_utils.dll onbellekte bulunamadi; Tauri yalnizca eksik eklentiyi indirmeyi deneyebilir.
    )
    goto :nsis_ready
)

set "SYS_NSIS_DIR="
for /f "delims=" %%I in ('where makensis 2^>nul') do (
    if not defined SYS_NSIS_DIR (
        if exist "%%~dpIPlugins" (
            set "SYS_NSIS_DIR=%%~dpI"
        ) else if exist "%%~dpI..\apps\nsis\current\makensis.exe" (
            set "SYS_NSIS_DIR=%%~dpI..\apps\nsis\current\"
        )
    )
)
if not defined SYS_NSIS_DIR if exist "%ProgramFiles(x86)%\NSIS\makensis.exe" set "SYS_NSIS_DIR=%ProgramFiles(x86)%\NSIS\"
if not defined SYS_NSIS_DIR if exist "%ProgramFiles%\NSIS\makensis.exe" set "SYS_NSIS_DIR=%ProgramFiles%\NSIS\"

if defined SYS_NSIS_DIR (
    for %%D in ("%SYS_NSIS_DIR%.") do set "SYS_NSIS_DIR=%%~fD"
    call :copy_nsis_cache
) else (
    echo [UYARI] Yerel NSIS bulunamadi; Tauri build internetten indirmeyi deneyecek.
)

:nsis_ready
echo [3/4] Kurulum paketi (NSIS Setup) derleniyor (pnpm tauri build --bundles nsis)...
call pnpm tauri build --bundles nsis
if errorlevel 1 (
    echo [HATA] Setup derlemesi basarisiz oldu.
    if not exist "%TAURI_NSIS_DIR%\makensis.exe" (
        echo.
        echo [IPUCU] Kurumsal ag/proxy veya sertifika ^(SEC_E_UNTRUSTED_ROOT^) nedeniyle NSIS indirilememis olabilir.
        echo         1^) Sisteminize tek seferlik NSIS kurun ^(winget install NSIS.NSIS^).
        echo         2^) Veya NSIS paketini %TAURI_NSIS_DIR% klasorune acin.
        echo         3^) Ardindan setup.bat dosyasini tekrar calistirin.
    ) else if not exist "%TAURI_NSIS_UTILS%" (
        echo.
        echo [IPUCU] makensis.exe yerel onbellekte var ancak Tauri eklentisi eksik:
        echo         %TAURI_NSIS_UTILS%
        echo         Internet erisimi olan bir makineden bu DLL dosyasini ayni yola kopyalayip setup.bat'i tekrar calistirin.
    )
    goto :fail
)

set "NSIS_EXE="
for %%F in ("src-tauri\target\release\bundle\nsis\*-setup.exe") do (
    set "NSIS_EXE=%%~fF"
)

if "%NSIS_EXE%"=="" (
    echo [HATA] Setup ikilisi bulunamadi: src-tauri\target\release\bundle\nsis\*-setup.exe
    goto :fail
)

echo [4/4] Setup dosyasi kok klasore kopyalaniyor (setup.exe)...
copy /Y "%NSIS_EXE%" "%~dp0setup.exe" >nul
if errorlevel 1 (
    echo [HATA] setup.exe kopyalamasi basarisiz oldu.
    goto :fail
)

for %%F in ("%~dp0setup.exe") do set "SETUP_BYTES=%%~zF"
echo.
echo [BASARILI] Kurulum dosyasi olusturuldu: %~dp0setup.exe (%SETUP_BYTES% byte)
echo            Kaynak paket: %NSIS_EXE%
if /I not "%~1"=="--no-pause" pause
exit /b 0

:copy_nsis_cache
echo [BILGI] Sistemde NSIS bulundu: %SYS_NSIS_DIR%
if not exist "%TAURI_NSIS_DIR%" mkdir "%TAURI_NSIS_DIR%" >nul 2>&1
xcopy /E /I /Y /Q "%SYS_NSIS_DIR%\*" "%TAURI_NSIS_DIR%\" >nul 2>&1
if exist "%TAURI_NSIS_DIR%\makensis.exe" (
    echo [BILGI] NSIS dosyalari cevrimdisi onbellege kopyalandi: %TAURI_NSIS_DIR%
    if not exist "%TAURI_NSIS_UTILS%" (
        echo [UYARI] Standart NSIS paketi nsis_tauri_utils.dll icermez; tamamen cevrimdisi derleme icin Plugins\x86-unicode\nsis_tauri_utils.dll da gereklidir.
    )
) else (
    echo [UYARI] NSIS onbellege kopyalanamadi; Tauri indirmeyi deneyecek.
)
exit /b 0

:fail
echo.
if /I not "%~1"=="--no-pause" pause
exit /b 1