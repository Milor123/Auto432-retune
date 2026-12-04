@echo off
REM Live A4 monitor: shows the tuning of whatever is playing on this PC.
REM Double-click to open. Ctrl+C to stop.
REM
REM On first run uv downloads Python and the dependencies by itself. Nothing to install by hand.

setlocal
cd /d "%~dp0"

powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\a4_monitor.ps1" %*
set EXITCODE=%ERRORLEVEL%

if not "%EXITCODE%"=="0" (
    echo.
    echo   The monitor exited with code %EXITCODE%.
    pause
)

endlocal
