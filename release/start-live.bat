@echo off
setlocal
cd /d "%~dp0"

if not exist ".venv-win\Scripts\python.exe" (
    echo [WARN] .venv-win not found. Please run setup-ocr.bat first.
    pause
    exit /b 1
)

start "" "%~dp0arista-bot.exe" --live
