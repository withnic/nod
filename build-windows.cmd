@echo off
setlocal
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0build-windows.ps1"
set "build_exit=%ERRORLEVEL%"
if not "%~1"=="--no-pause" pause
exit /b %build_exit%
