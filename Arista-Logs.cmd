@echo off
setlocal
title Arista Bot - Registros en directo - Cerrar para apagar
cd /d "%~dp0"
set "PYTHON=python.exe"
if exist "..\.venv-win\Scripts\python.exe" set "PYTHON=..\.venv-win\Scripts\python.exe"
if exist ".venv-win\Scripts\python.exe" set "PYTHON=.venv-win\Scripts\python.exe"
"%PYTHON%" -u "%~dp0arista_logs.py"
if errorlevel 1 pause
