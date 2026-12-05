@echo off
rem Double-click launcher for Install-Auto432.ps1.
rem
rem A .cmd wrapper is used instead of shipping a .exe: it is plain text, needs no code-signing
rem certificate, and does not trip antivirus heuristics the way an unsigned installer would.
rem
rem -NoProfile keeps the user's PowerShell profile from changing the behaviour.
rem -ExecutionPolicy Bypass applies to this one process only; it does not change any system setting.
rem %~dp0 is the folder holding this script, so it works from wherever the zip was extracted.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Install-Auto432.ps1" %*

echo.
echo If the window closed before you could read it, run this from a terminal:
echo   powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Install-Auto432.ps1"
pause