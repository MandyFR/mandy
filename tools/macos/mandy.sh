#!/bin/bash
# Starts Mandy on a Mac: its native engine under Wine with Apple's D3DMetal (docs/macos.md).
#   mandy.sh [play]   looks whether all is there, and plays
#   mandy.sh check    only looks
#   mandy.sh options  looks, and writes what a first start's picture begins with, if nothing stands there yet
#   mandy.sh exec <program> [...]  for the launcher: looks, and runs that program in the game's surroundings (leonida.exe with a question, taskkill), or with
#                     `leonida.exe run` the game; what it says goes to who asked, and only a game is prepared for
# What it goes by, from the environment or from a line NAME=value in mandy.conf (the environment goes first):
#   MANDY_HOME      Mandy's own folder: its Wine prefix, cache, saves, logs, mandy.conf (~/Library/Application Support/Mandy)
#   MANDY_GAME_DIR  the folder of the player's own copy of the game (it is only read)
#   MANDY_PROGRAM   the folder with leonida.exe and native/
#   MANDY_CONSOLE   the console the game is told it runs on: series-s or series-x (else what the menu, F1, was told last, else series-s)
#   MANDY_SCREEN    the main screen's size in its own pixels, as 3456x2234 (else macOS is asked; a first start alone goes by it)
#   MANDY_MEMORY    the Mac's memory in bytes (else macOS is asked; a first start alone goes by it)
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
mode="${1:-play}"; case "$mode" in play|options|exec) [ $# = 0 ] || shift;; *) mode=play;; esac
[ "$mode" != exec ] || [ $# != 0 ] || { echo "Mandy: exec of what?" >&2; exit 2; }
# Whether a game is to start: a question asks for nothing to be made, and is answered while one runs.
plays=1; [ "$mode" != exec ] || [ "$2" = run ] || plays=

mkdir -p "$MANDY_HOME/logs" "$MANDY_HOME/cache" "$MANDY_HOME/data"
if [ -n "$plays" ] && [ "$mode" != options ]; then
# (After a Mac that went off the number may be anybody's.)
if [ -f "$MANDY_HOME/running" ] && ps -p "$(cat "$MANDY_HOME/running")" -o command= 2>/dev/null | grep -q 'mandy\.sh'; then echo "Mandy: it is running already." >&2; exit 3; fi
echo $$ > "$MANDY_HOME/running"
trap 'rm -f "$MANDY_HOME/running"' EXIT
fi

win() { printf 'Z:%s' "$1" | tr / '\\'; }
export WINEDEBUG="${WINEDEBUG:--all}" WINEMSYNC="${WINEMSYNC:-1}" ROSETTA_ADVERTISE_AVX="${ROSETTA_ADVERTISE_AVX:-1}"
export WINEDLLOVERRIDES="${WINEDLLOVERRIDES:-mscoree,mshtml=;winedbg.exe=d;d3d12,d3d12core,dxgi=b;d3dcompiler_47=n,b}"
export LEONIDA_GAME_DIR="${LEONIDA_GAME_DIR:-$(win "$MANDY_GAME_DIR")}"
# (Where the saves are, as the Mac names it: the launcher gives it as Windows does.)
data="$MANDY_HOME/data"; [ -z "$LEONIDA_DATA_DIR" ] || data="$(printf %s "${LEONIDA_DATA_DIR#[Zz]:}" | tr '\\' /)"
options="$data/7952987A/settings.ini"; [ -d "$data" ] || options=
export LEONIDA_CACHE_DIR="${LEONIDA_CACHE_DIR:-$(win "$MANDY_HOME/cache")}" LEONIDA_DATA_DIR="${LEONIDA_DATA_DIR:-$(win "$MANDY_HOME/data")}"
export LEONIDA_NATIVE="${LEONIDA_NATIVE:-1}"

# Apple's bridge from DLSS to MetalFX comes with D3DMetal, under a name of its own. Wine looks for it as nvngx, and it for the names of NVIDIA's models: empty files do.
# (Links in a folder of ours: Wine's own is not touched. And no D3DM_ENABLE_METALFX: with it the card says it is NVIDIA's, and all programs would be made anew for one.)
lib="$(dirname "$WINE")/../lib"; fx="$MANDY_HOME/metalfx"
if [ -f "$lib/wine/x86_64-windows/nvngx-on-metalfx.dll" ] && [ -f "$lib/external/libd3dshared.dylib" ]; then
  mkdir -p "$fx/x86_64-windows" "$fx/x86_64-unix" "$fx/models"
  ln -sf "$lib/wine/x86_64-windows/nvngx-on-metalfx.dll" "$fx/x86_64-windows/nvngx.dll"
  ln -sf "$lib/external/libd3dshared.dylib" "$fx/x86_64-unix/nvngx.so"
  for model in dlss dlssd dlssg; do [ -e "$fx/models/nvngx_$model.dll" ] || : > "$fx/models/nvngx_$model.dll"; done
  export WINEDLLPATH="$fx${WINEDLLPATH:+:$WINEDLLPATH}" LEONIDA_NATIVE_DLSS_PATH="${LEONIDA_NATIVE_DLSS_PATH:-$(win "$fx/models")}"
  picture='upscaler = dlss\nupscaler_mode = performance\nframe_generation = 2x\n' size=2560x1440
else picture= size=1920x1080; fi
# AMD's frame generation, which the launcher fetches from AMD. (A folder without it is a download that broke off.)
[ ! -f "$MANDY_HOME/fsr/amd_fidelityfx_loader_dx12.dll" ] || export LEONIDA_FSR_PATH="${LEONIDA_FSR_PATH:-$(win "$MANDY_HOME/fsr")}"
# (Mandy's own file, once: a variable would keep the menu from changing it. What was measured with these: docs/macos.md.)
if [ -n "$plays" ] && [ -n "$options" ] && [ ! -e "$options" ]; then
  # On a MacBook's own screen the size that fills it, as the menu recommends there (`suits_a_macs_own_screen` in leonida-game).
  screen="${MANDY_SCREEN:-$(osascript -l JavaScript -e 'ObjC.import("AppKit"); const s = $.NSScreen.screens.js[0], k = s.backingScaleFactor; s.frame.size.width * k + "x" + s.frame.size.height * k' 2>/dev/null)}"
  if [ -n "$picture" ] && [[ "$screen" =~ ^([0-9]{4,5})x([0-9]{3,5})$ ]] && [ "${BASH_REMATCH[1]}" -ge 2304 ] && [ $((BASH_REMATCH[1] * 10)) -le $((BASH_REMATCH[2] * 16)) ]; then size=2304x1440; fi
  # A Mac with no more than 18 GB has little for the card (`limit.rs`): a smaller picture takes less of it, and rays took 1.5 GB (4 to 8 frames a second in the
  # city on an M3 with 16 GB, 16 without them).
  if [ "${MANDY_MEMORY:-$(sysctl -n hw.memsize 2>/dev/null || echo 99999999999)}" -le 19327352832 ]; then
    [ -z "$picture" ] || case $size in 2304x1440) size=1728x1080;; *) size=1920x1080;; esac
    # (The menu keeps that with its own.)
    style="$(dirname "$options")/menu_style.ini"; mkdir -p "$(dirname "$options")"
    grep -qs '^[[:blank:]]*ray_tracing[[:blank:]]*=' "$style" || { [ ! -s "$style" ] || [ -z "$(tail -c 1 "$style")" ] || echo; echo 'ray_tracing = 0'; } >> "$style"
  fi
  picture="resolution = $size\n$picture"
  mkdir -p "$(dirname "$options")" && printf "; What a first start on a Mac begins with. The menu (F1) changes it.\n[picture]\n$picture" > "$options"
fi

[ "$mode" != options ] || exit 0

log="$MANDY_HOME/logs/mandy.log"; [ "$mode" = play ] && [ -f "$log" ] && mv "$log" "$MANDY_HOME/logs/mandy-before.log"
if ! theirs "$COMPILER"; then
  [ -n "$plays" ] || { echo "Mandy: its Wine prefix is not made yet. The first start of the game makes it." >&2; exit 2; }
  "$WINE" wineboot --init >> "$log" 2>&1
  cp "$MANDY_HOME/d3dcompiler_47.dll" "$COMPILER" || { echo "Mandy: d3dcompiler_47.dll could not be put into $WINEPREFIX." >&2; exit 2; }
fi
# (Else Wine draws for a screen of half the size each way, and macOS blows that up. Said once: what the player makes of it stays.)
[ -z "$plays" ] || grep -qs '"RetinaMode"=' "$WINEPREFIX/user.reg" || "$WINE" reg add 'HKCU\Software\Wine\Mac Driver' /v RetinaMode /t REG_SZ /d Y /f >> "$log" 2>&1
# (The native engine knows the console by the command line alone: what the menu keeps for the next start is read here.)
chosen=; [ -z "$options" ] || chosen="$(tr -d '\r' < "$(dirname "$options")/menu_style.ini" 2>/dev/null | sed -n 's/^[[:blank:]]*console[[:blank:]]*=[[:blank:]]*\(series-[sx]\)[[:blank:]]*$/\1/p' | tail -1)"
cd "$MANDY_PROGRAM" || exit 2
if [ "$mode" = exec ]; then "$WINE" "$@"; exit $?; fi
"$WINE" leonida.exe run "$(win "$GAME")" --console "${MANDY_CONSOLE:-${chosen:-series-s}}" --execute "$@" >> "$log" 2>&1
code=$?
[ $code = 0 ] || echo "Mandy: the game ended with $code. Its log: $log" >&2
exit $code
