#!/bin/bash
# Starts Mandy on a Mac: its native engine under Wine with Apple's D3DMetal (docs/macos.md).
#   mandy.sh [play]   looks whether all is there, and plays
#   mandy.sh check    only looks
# What it goes by, from the environment or from a line NAME=value in mandy.conf (the environment goes first):
#   MANDY_HOME      Mandy's own folder: its Wine prefix, cache, saves, logs, mandy.conf (~/Library/Application Support/Mandy)
#   MANDY_GAME_DIR  the folder of the player's own copy of the game (it is only read)
#   MANDY_PROGRAM   the folder with leonida.exe and native/
#   MANDY_CONSOLE   the console the game is told it runs on: series-s or series-x (else what the menu, F1, was told last, else series-s)
#   WINE            CrossOver's Wine with D3DMetal in it (else target/wine-cx/bin/wine of this checkout)
#   LEONIDA_*, WINE*, ROSETTA_*  anything of the game's or Wine's own: what the player says goes before what stands here
# It ends with 2 and says what is missing, with 3 if Mandy is running already, else as the game ended.
# Wine's settings are those of sahib453/WinMac's tools/macos/winmac.sh, GPL-3.0 (docs/credits.md).
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
MANDY_HOME="${MANDY_HOME:-$HOME/Library/Application Support/Mandy}"

# (Read, not run: a value is taken as it stands.)
if [ -f "$MANDY_HOME/mandy.conf" ]; then
  while IFS= read -r line || [ -n "$line" ]; do
    name="${line%%=*}"
    case "$line" in *=*) ;; *) continue;; esac
    case "$name" in *[!A-Z0-9_]*) continue;; MANDY_GAME_DIR|MANDY_PROGRAM|MANDY_CONSOLE|LEONIDA_?*|WINE*|ROSETTA_?*) ;; *) continue;; esac
    [ -n "${!name}" ] || export "$name=${line#*=}"
  done < "$MANDY_HOME/mandy.conf"
fi

WINE="${WINE:-$ROOT/target/wine-cx/bin/wine}"
export WINEPREFIX="${WINEPREFIX:-$MANDY_HOME/prefix}"
GAME="$MANDY_GAME_DIR/game_scarlett_master.exe"
COMPILER="$WINEPREFIX/drive_c/windows/system32/d3dcompiler_47.dll"
# Microsoft's file, the one the Linux launcher puts there as well (launcher/src-tauri/src/proton_setup.rs has where it is from).
COMPILER_IS="${MANDY_D3DCOMPILER_SHA256:-4432bbd1a390874f3f0a503d45cc48d346abc3a8c0213c289f4b615bf0ee84f3}"
theirs() { [ -f "$1" ] && [ "$(shasum -a 256 "$1" | cut -d' ' -f1)" = "$COMPILER_IS" ]; }

missing=0
lacks() { missing=1; echo "Mandy: $1" >&2; }
if [ ! -x "$WINE" ]; then lacks "Wine is missing: no $WINE. (CrossOver's Wine, as WinMac's tools/macos/build-crossover-wine.sh builds it; WINE names another.)"
elif [ ! -d "$(dirname "$WINE")/../lib/external/D3DMetal.framework" ]; then
  lacks "D3DMetal is missing: copy redist/lib of the evaluation environment in Apple's Game Porting Toolkit over $(dirname "$(dirname "$WINE")")/lib."
fi
theirs "$COMPILER" || theirs "$MANDY_HOME/d3dcompiler_47.dll" ||
  lacks "Microsoft's d3dcompiler_47.dll is missing: put it into $MANDY_HOME. (Wine's own does not do; its SHA-256 is $COMPILER_IS.)"
if [ -z "$MANDY_GAME_DIR" ]; then lacks "the game is missing: MANDY_GAME_DIR names no folder."
elif [ ! -f "$GAME" ]; then lacks "the game is missing: no game_scarlett_master.exe in $MANDY_GAME_DIR."; fi
if [ -z "$MANDY_PROGRAM" ]; then lacks "Mandy's own program is missing: MANDY_PROGRAM names no folder with leonida.exe."
else for f in leonida.exe native/leonida-native.exe; do [ -f "$MANDY_PROGRAM/$f" ] || lacks "Mandy's own program is missing: no $f in $MANDY_PROGRAM."; done; fi
[ $missing = 0 ] || exit 2
[ "${1:-play}" = check ] && { echo "Mandy: all is there."; exit 0; }
[ "$1" = play ] && shift

mkdir -p "$MANDY_HOME/logs" "$MANDY_HOME/cache" "$MANDY_HOME/data"
# (After a Mac that went off the number may be anybody's.)
if [ -f "$MANDY_HOME/running" ] && ps -p "$(cat "$MANDY_HOME/running")" -o command= 2>/dev/null | grep -q 'mandy\.sh'; then echo "Mandy: it is running already." >&2; exit 3; fi
echo $$ > "$MANDY_HOME/running"
trap 'rm -f "$MANDY_HOME/running"' EXIT

win() { printf 'Z:%s' "$1" | tr / '\\'; }
export WINEDEBUG="${WINEDEBUG:--all}" WINEMSYNC="${WINEMSYNC:-1}" ROSETTA_ADVERTISE_AVX="${ROSETTA_ADVERTISE_AVX:-1}"
export WINEDLLOVERRIDES="${WINEDLLOVERRIDES:-mscoree,mshtml=;winedbg.exe=d;d3d12,d3d12core,dxgi=b;d3dcompiler_47=n,b}"
export LEONIDA_GAME_DIR="${LEONIDA_GAME_DIR:-$(win "$MANDY_GAME_DIR")}"
options="$MANDY_HOME/data/7952987A/settings.ini"; [ -z "$LEONIDA_DATA_DIR" ] || options=
export LEONIDA_CACHE_DIR="${LEONIDA_CACHE_DIR:-$(win "$MANDY_HOME/cache")}" LEONIDA_DATA_DIR="${LEONIDA_DATA_DIR:-$(win "$MANDY_HOME/data")}"
export LEONIDA_NATIVE="${LEONIDA_NATIVE:-1}" LEONIDA_NATIVE_RAY_TRACING="${LEONIDA_NATIVE_RAY_TRACING:-hardware}"
export LEONIDA_NATIVE_RENDER_PREPARE="${LEONIDA_NATIVE_RENDER_PREPARE:-0}"

# Apple's bridge from DLSS to MetalFX comes with D3DMetal, under a name of its own. Wine looks for it as nvngx, and it for the names of NVIDIA's models: empty files do.
# (Links in a folder of ours: Wine's own is not touched. And no D3DM_ENABLE_METALFX: with it the card says it is NVIDIA's, and all programs would be made anew for one.)
lib="$(dirname "$WINE")/../lib"; fx="$MANDY_HOME/metalfx"
if [ -f "$lib/wine/x86_64-windows/nvngx-on-metalfx.dll" ] && [ -f "$lib/external/libd3dshared.dylib" ]; then
  mkdir -p "$fx/x86_64-windows" "$fx/x86_64-unix" "$fx/models"
  ln -sf "$lib/wine/x86_64-windows/nvngx-on-metalfx.dll" "$fx/x86_64-windows/nvngx.dll"
  ln -sf "$lib/external/libd3dshared.dylib" "$fx/x86_64-unix/nvngx.so"
  for model in dlss dlssd dlssg; do [ -e "$fx/models/nvngx_$model.dll" ] || : > "$fx/models/nvngx_$model.dll"; done
  export WINEDLLPATH="$fx${WINEDLLPATH:+:$WINEDLLPATH}" LEONIDA_NATIVE_DLSS_PATH="${LEONIDA_NATIVE_DLSS_PATH:-$(win "$fx/models")}"
  picture='resolution = 2560x1440\nupscaler = dlss\nupscaler_mode = performance\nframe_generation = 2x\n'
else picture='resolution = 1920x1080\n'; fi
# (Mandy's own file, once: a variable would keep the menu from changing it. What was measured with these: docs/macos.md.)
if [ -n "$options" ] && [ ! -e "$options" ]; then
  mkdir -p "$(dirname "$options")" && printf "; What a first start on a Mac begins with. The menu (F1) changes it.\n[picture]\n$picture" > "$options"
fi

log="$MANDY_HOME/logs/mandy.log"; [ -f "$log" ] && mv "$log" "$MANDY_HOME/logs/mandy-before.log"
if ! theirs "$COMPILER"; then
  "$WINE" wineboot --init >> "$log" 2>&1
  cp "$MANDY_HOME/d3dcompiler_47.dll" "$COMPILER" || { echo "Mandy: d3dcompiler_47.dll could not be put into $WINEPREFIX." >&2; exit 2; }
fi
# (Else Wine draws for a screen of half the size each way, and macOS blows that up. Said once: what the player makes of it stays.)
grep -qs '"RetinaMode"=' "$WINEPREFIX/user.reg" || "$WINE" reg add 'HKCU\Software\Wine\Mac Driver' /v RetinaMode /t REG_SZ /d Y /f >> "$log" 2>&1
# (The native engine knows the console by the command line alone: what the menu keeps for the next start is read here.)
chosen=; [ -z "$options" ] || chosen="$(tr -d '\r' < "$(dirname "$options")/menu_style.ini" 2>/dev/null | sed -n 's/^[[:blank:]]*console[[:blank:]]*=[[:blank:]]*\(series-[sx]\)[[:blank:]]*$/\1/p' | tail -1)"
cd "$MANDY_PROGRAM" || exit 2
"$WINE" leonida.exe run "$(win "$GAME")" --console "${MANDY_CONSOLE:-${chosen:-series-s}}" --execute "$@" >> "$log" 2>&1
code=$?
[ $code = 0 ] || echo "Mandy: the game ended with $code. Its log: $log" >&2
exit $code
