@echo off
setlocal
title Mandy - Series X (Keyboard + Mouse)
set "leonida_ROOT=%~dp0"
if "%leonida_ROOT:~-1%"=="\" set "leonida_ROOT=%leonida_ROOT:~0,-1%"

if not exist "%leonida_ROOT%\game-dir.txt" (
    echo ERROR: game-dir.txt not found!
    echo Please run 1-Select-Game-Folder.bat first to choose your game folder.
    pause
    exit /b 1
)

rem game-dir.txt is UTF-8 (written by 1-Select-Game-Folder.bat): read it with code page 65001, then restore.
set "leonida_OLD_CP="
for /f "tokens=2 delims=:." %%c in ('chcp') do set /a "leonida_OLD_CP=%%c"
chcp 65001 >nul
set /p "leonida_GAME_DIR="<"%leonida_ROOT%\game-dir.txt"
if defined leonida_OLD_CP chcp %leonida_OLD_CP% >nul
set "leonida_GAME_DIR=%leonida_GAME_DIR:"=%"
if "%leonida_GAME_DIR:~-1%"=="\" set "leonida_GAME_DIR=%leonida_GAME_DIR:~0,-1%"
set "leonida_GAME_EXE=%leonida_GAME_DIR%\game_scarlett_master.exe"

if not exist "%leonida_GAME_EXE%" (
    echo ERROR: game_scarlett_master.exe not found at:
    echo   %leonida_GAME_EXE%
    echo Please re-run 1-Select-Game-Folder.bat and pick the correct folder.
    pause
    exit /b 1
)

if not exist "%leonida_ROOT%\cache" mkdir "%leonida_ROOT%\cache"
if not exist "%leonida_ROOT%\data" mkdir "%leonida_ROOT%\data"
if not exist "%leonida_ROOT%\logs" mkdir "%leonida_ROOT%\logs"
if not exist "%leonida_ROOT%\mods" mkdir "%leonida_ROOT%\mods"

set "leonida_CACHE_DIR=%leonida_ROOT%\cache"
set "leonida_DATA_DIR=%leonida_ROOT%\data"
set "leonida_DLSS_PATH=%leonida_ROOT%\bin\dlss"
set "leonida_FSR_PATH=%leonida_ROOT%\bin\fsr"
set "leonida_SHADER_REPLACE=%leonida_ROOT%\bin\shader-replace"
set "leonida_CONTROLS=mnk"
set "leonida_CONTROLS_INI=%leonida_ROOT%\controls.ini"
set "leonida_PROMPTS=keys"
set "leonida_MOUSE_CAMERA=direct"
set "leonida_KEYBOARD_DRIVING=1"
set "leonida_VEHICLE_AUTO_CENTER=0"
set "leonida_DISPLAY_MODE=borderless"
set "leonida_PRELOAD_THREADS=high"

echo Starting leonida (Series X, Keyboard + Mouse)...
echo Game:     %leonida_GAME_DIR%
echo Mode:     Keyboard + Mouse (PC key prompts, direct 1:1 mouse, keyboard driving)
echo Data:     %leonida_DATA_DIR%
echo Cache:    %leonida_CACHE_DIR%
echo In-game:  F10 = Settings, F9 = Overlay, F7 = 1st-Person, Alt+Enter = Fullscreen
echo.

pushd "%leonida_ROOT%"
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$log = Join-Path (Join-Path $env:leonida_ROOT 'logs') ('leonida-seriesx-kbm-{0:yyyyMMdd-HHmmss}.log' -f (Get-Date)); Write-Host ('Log: ' + $log); & (Join-Path $env:leonida_ROOT 'bin\leonida.exe') run $env:leonida_GAME_EXE --console series-x --execute 2>&1 | Tee-Object -LiteralPath $log; exit $LASTEXITCODE"
set "RC=%ERRORLEVEL%"
popd
if not "%RC%"=="0" (
    echo.
    echo leonida ended with code %RC%. Bundling the logs for a bug report:
    "%leonida_ROOT%\bin\leonida.exe" zip-logs
    echo Attach the zip named above to your report. Review it for personal information first.
    pause
)
exit /b %RC%