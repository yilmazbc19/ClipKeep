@echo off
chcp 65001 >nul
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\release.ps1"
if errorlevel 1 (
  echo.
  echo Islem sirasinda hata olustu!
)
pause
