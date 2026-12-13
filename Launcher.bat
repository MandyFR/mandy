@echo off
rem Mandy 2 replaces the launcher this file started: double-click shows where to download it (tools\leonida_launcher.py).
rem cmd reads a batch file line by line from the byte where it stopped: when the launcher's Update replaces this
rem file while it runs, cmd goes on at that byte of the new file. The :: lines below (labels: cmd skips them, from
rem any byte) cover where the older Launcher.bat stopped (byte 749), and lead to a clean exit. Keep them.
goto :start
::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::
::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::
::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::
::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::
::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::
::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::
::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::
::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::
::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::
::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::
::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::::
exit /b %ERRORLEVEL%
:start
title Mandy
rem tools\leonida_launcher.py shows the window, on the PC's windowed Python (pyw, else pythonw.exe on PATH). Without
rem one, the same text is shown here and the releases page opens in the browser. Nothing is built or started.
setlocal
cd /d "%~dp0"
set "PYW="
where pyw >nul 2>nul && set "PYW=pyw"
if not defined PYW for %%P in (pythonw.exe) do set "PYW=%%~$PATH:P"
if defined PYW (start "" "%PYW%" -I "%~dp0tools\leonida_launcher.py" && exit /b 0)
echo Mandy 2 is out: the new launcher replaces this one. Download Mandy.exe from the releases page and run it.
echo Your saves are not moved automatically: use Import saves in the new launcher.
echo https://clearfieldswimming.com/leonida/mandy/releases/latest
start "" "https://clearfieldswimming.com/leonida/mandy/releases/latest"
if not defined LEONIDA_NO_PAUSE pause
exit /b 0
