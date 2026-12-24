@echo off
setlocal
cd /d "%~dp0"

if not defined ARISTA_ROOT if exist "%~dp0..\accounts_rust.json" set "ARISTA_ROOT=%~dp0.."
if not defined ARISTA_PYTHON set "ARISTA_PYTHON=%~dp0.venv-win\Scripts\python.exe"
if not exist "%ARISTA_PYTHON%" (
    echo [WARN] .venv-win not found. Please run setup-ocr.bat first.
    pause
    exit /b 1
)

set "opts="
if /i "%~1"=="--no-browser" set "opts=--no-browser"
title Arista Bot - dry-run - Cierra esta ventana para salir
"%~dp0arista-bot.exe" --dry-run %opts%
exit /b %errorlevel%
