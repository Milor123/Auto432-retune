@echo off
rem Double-click launcher for the uninstaller. Same approach as Install-Auto432.cmd.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Install-Auto432.ps1" -Uninstall %*

echo.
echo If the window closed before you could read it, run this from a terminal:
echo   powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Install-Auto432.ps1" -Uninstall
pause