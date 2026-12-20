@echo off
setlocal
cd /d "%~dp0"

echo ==================================================
echo  Arista Bot - OCR Worker Setup (Windows GPU)
echo ==================================================
echo.

where python >nul 2>&1
if errorlevel 1 (
    echo [ERROR] Python 3.12+ was not found in PATH.
    echo Download it from https://www.python.org/downloads/ and check "Add python.exe to PATH".
    pause
    exit /b 1
)

if not exist ".venv-win\Scripts\python.exe" (
    echo [1/3] Creating virtual environment .venv-win...
    python -m venv .venv-win
    if errorlevel 1 (
        echo [ERROR] Failed to create .venv-win.
        pause
        exit /b 1
    )
)

echo [2/3] Installing RapidOCR + DirectML GPU dependencies...
".venv-win\Scripts\pip.exe" install --upgrade pip
".venv-win\Scripts\pip.exe" install -r requirements-windows.txt
if errorlevel 1 (
    echo [ERROR] Dependency installation failed.
    pause
    exit /b 1
)

echo [3/3] Checking ONNX execution providers (DirectML GPU)...
".venv-win\Scripts\python.exe" -c "import onnxruntime as ort; print('Providers:', ort.get_available_providers())"

echo.
echo Setup complete. Run start-dry-run.bat or start-live.bat to launch Arista Bot.
pause
