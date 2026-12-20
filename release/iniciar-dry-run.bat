@echo off
setlocal
cd /d "%~dp0"

if not exist ".venv-win\Scripts\python.exe" (
    echo [AVISO] No se encontro .venv-win. Ejecuta primero instalar-ocr.bat
    pause
    exit /b 1
)

echo Iniciando Arista Bot en modo seguro (DRY-RUN)...
echo Panel web: http://127.0.0.1:8800
start "" http://127.0.0.1:8800
"%~dp0murderbot-rust.exe"
pause
