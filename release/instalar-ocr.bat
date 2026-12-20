@echo off
setlocal
cd /d "%~dp0"

echo ==================================================
echo  Arista Bot - Instalador del worker OCR (Windows)
echo ==================================================
echo.

where python >nul 2>&1
if errorlevel 1 (
    echo [ERROR] Python 3.12+ no esta en PATH.
    echo Descargalo desde https://www.python.org/downloads/ y marca "Add python.exe to PATH".
    pause
    exit /b 1
)

if not exist ".venv-win\Scripts\python.exe" (
    echo [1/3] Creando entorno virtual .venv-win...
    python -m venv .venv-win
    if errorlevel 1 (
        echo [ERROR] No se pudo crear .venv-win.
        pause
        exit /b 1
    )
)

echo [2/3] Instalando dependencias OCR + DirectML GPU...
".venv-win\Scripts\pip.exe" install --upgrade pip
".venv-win\Scripts\pip.exe" install -r requirements-windows.txt
if errorlevel 1 (
    echo [ERROR] Fallo la instalacion de dependencias.
    pause
    exit /b 1
)

echo [3/3] Verificando proveedores ONNX (DirectML GPU)...
".venv-win\Scripts\python.exe" -c "import onnxruntime as ort; print('Providers:', ort.get_available_providers())"

echo.
echo Instalacion completada. Ya puedes ejecutar iniciar-dry-run.bat o iniciar-live.bat.
pause
