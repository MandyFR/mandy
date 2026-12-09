@echo off
setlocal
title Mandy - Series X (Keyboard + Mouse)
set "LEONIDA_ROOT=%~dp0"
if "%LEONIDA_ROOT:~-1%"=="\" set "LEONIDA_ROOT=%LEONIDA_ROOT:~0,-1%"

if not exist "%LEONIDA_ROOT%\game-dir.txt" (
    echo ERROR: game-dir.txt not found!
    echo Please run 1-Select-Game-Folder.bat first to choose your game folder.
    pause
    exit /b 1
)

rem game-dir.txt is UTF-8 (written by 1-Select-Game-Folder.bat): read it with code page 65001, then restore.
set "LEONIDA_OLD_CP="
for /f "tokens=2 delims=:." %%c in ('chcp') do set /a "LEONIDA_OLD_CP=%%c"
chcp 65001 >nul
set /p "LEONIDA_GAME_DIR="<"%LEONIDA_ROOT%\game-dir.txt"
if defined LEONIDA_OLD_CP chcp %LEONIDA_OLD_CP% >nul
set "LEONIDA_GAME_DIR=%LEONIDA_GAME_DIR:"=%"
if "%LEONIDA_GAME_DIR:~-1%"=="\" set "LEONIDA_GAME_DIR=%LEONIDA_GAME_DIR:~0,-1%"
set "LEONIDA_GAME_EXE=%LEONIDA_GAME_DIR%\game_scarlett_master.exe"

if not exist "%LEONIDA_GAME_EXE%" (
    echo ERROR: game_scarlett_master.exe not found at:
    echo   %LEONIDA_GAME_EXE%
    echo Please re-run 1-Select-Game-Folder.bat and pick the correct folder.
    pause
    exit /b 1
)

if not exist "%LEONIDA_ROOT%\cache" mkdir "%LEONIDA_ROOT%\cache"
if not exist "%LEONIDA_ROOT%\data" mkdir "%LEONIDA_ROOT%\data"
if not exist "%LEONIDA_ROOT%\logs" mkdir "%LEONIDA_ROOT%\logs"
if not exist "%LEONIDA_ROOT%\mods" mkdir "%LEONIDA_ROOT%\mods"

set "LEONIDA_CACHE_DIR=%LEONIDA_ROOT%\cache"
set "LEONIDA_DATA_DIR=%LEONIDA_ROOT%\data"
set "LEONIDA_DLSS_PATH=%LEONIDA_ROOT%\bin\dlss"
set "LEONIDA_FSR_PATH=%LEONIDA_ROOT%\bin\fsr"
set "LEONIDA_SHADER_REPLACE=%LEONIDA_ROOT%\bin\shader-replace"
set "LEONIDA_CONTROLS=mnk"
set "LEONIDA_CONTROLS_INI=%LEONIDA_ROOT%\controls.ini"
set "LEONIDA_PROMPTS=keys"
set "LEONIDA_MOUSE_CAMERA=direct"
set "LEONIDA_KEYBOARD_DRIVING=1"
set "LEONIDA_VEHICLE_AUTO_CENTER=0"
set "LEONIDA_DISPLAY_MODE=borderless"
set "LEONIDA_PRELOAD_THREADS=high"

echo Starting Leonida (Series X, Keyboard + Mouse)...
echo Game:     %LEONIDA_GAME_DIR%
echo Mode:     Keyboard + Mouse (PC key prompts, direct 1:1 mouse, keyboard driving)
echo Data:     %LEONIDA_DATA_DIR%
echo Cache:    %LEONIDA_CACHE_DIR%
echo In-game:  F10 = Settings, F9 = Overlay, F7 = 1st-Person, Alt+Enter = Fullscreen
echo.

pushd "%LEONIDA_ROOT%"
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$log = Join-Path (Join-Path $env:LEONIDA_ROOT 'logs') ('leonida-seriesx-kbm-{0:yyyyMMdd-HHmmss}.log' -f (Get-Date)); Write-Host ('Log: ' + $log); & (Join-Path $env:LEONIDA_ROOT 'bin\leonida.exe') run $env:LEONIDA_GAME_EXE --console series-x --execute 2>&1 | Tee-Object -LiteralPath $log; exit $LASTEXITCODE"
set "RC=%ERRORLEVEL%"
popd
if not "%RC%"=="0" (
    echo.
    echo Leonida ended with code %RC%. Bundling the logs for a bug report:
    "%LEONIDA_ROOT%\bin\leonida.exe" zip-logs
    echo Attach the zip named above to your report. Review it for personal information first.
    pause
)
exit /b %RC%