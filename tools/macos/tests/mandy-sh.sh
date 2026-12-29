#!/bin/bash
# Tests of ../mandy.sh with a made-up Wine that writes down what it was started with. Nothing of the game's, Apple's or Microsoft's is needed.
#   tools/macos/tests/mandy-sh.sh
HERE="$(cd "$(dirname "$0")" && pwd)"; MANDY="$HERE/../mandy.sh"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
failed=0; n=0
ok() { n=$((n + 1)); if [ "$1" = "$2" ]; then echo "ok    $3"; else failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: %s\n      got:    %s\n' "$3" "$2" "$1"; fi; }
has() { n=$((n + 1)); case "$1" in *"$2"*) echo "ok    $3";; *) failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: ... %s ...\n      got:    %s\n' "$3" "$2" "$1";; esac; }

# A home, a game and a program of the test's own; blanks and a quote in the names, as people have them.
fresh() {
  rm -rf "$T/all"; A="$T/all"; H="$A/My Mandy"; G="$A/the game's files"; P="$A/a program"; W="$A/wine"
  mkdir -p "$H/prefix/drive_c/windows/system32" "$G" "$P/native" "$W/bin" "$W/lib/external/D3DMetal.framework"
  : > "$G/game_scarlett_master.exe"; : > "$P/leonida.exe"; : > "$P/native/leonida-native.exe"
  printf '[Software\\\\Wine\\\\Mac Driver]\n"RetinaMode"="Y"\n' > "$H/prefix/user.reg"
  printf compiler > "$H/prefix/drive_c/windows/system32/d3dcompiler_47.dll"; SUM=$(printf compiler | shasum -a 256 | cut -d' ' -f1)
  cat > "$W/bin/wine" <<'FAKE'
#!/bin/bash
{ echo "== $*"; pwd; env | grep -E '^(WINE|ROSETTA|LEONIDA)' | sort; } >> "$SAID"
[ "$1" = wineboot ] && mkdir -p "$WINEPREFIX/drive_c/windows/system32"
echo "the game says something"
exit ${FAKE_EXIT:-0}
FAKE
  chmod +x "$W/bin/wine"; export SAID="$A/said"; : > "$SAID"
}
# mandy.sh as a player starts it, with nothing in the environment but what is named here. What it says is in OUT, how it ended in CODE.
run() {
  OUT=$(env -i HOME="$A" PATH="$PATH" SAID="$SAID" MANDY_HOME="$H" MANDY_GAME_DIR="$G" MANDY_PROGRAM="$P" WINE="$W/bin/wine" MANDY_D3DCOMPILER_SHA256="$SUM" MANDY_SCREEN=3840x2160 "$@" 2>&1); CODE=$?
}
said() { grep -m1 "^$1=" "$SAID" | cut -d= -f2-; }

echo "-- a start"
fresh; run bash "$MANDY"
ok "$CODE" 0 "it ends as the game does"
ok "$(said WINEMSYNC)" 1 "WINEMSYNC"
ok "$(said ROSETTA_ADVERTISE_AVX)" 1 "ROSETTA_ADVERTISE_AVX"
ok "$(said WINEPREFIX)" "$H/prefix" "a prefix of its own"
has "$(said WINEDLLOVERRIDES)" "d3d12,d3d12core,dxgi=b" "D3DMetal's d3d12"
has "$(said WINEDLLOVERRIDES)" "d3dcompiler_47=n,b" "Microsoft's compiler first"
ok "$(said LEONIDA_NATIVE)" 1 "the native engine"
ok "$(said LEONIDA_GAME_DIR)" "Z:$(printf %s "$G" | tr / '\\')" "the game's folder as Windows names it"
ok "$(said LEONIDA_DATA_DIR)" "Z:$(printf %s "$H/data" | tr / '\\')" "saves in Mandy's own folder"
ok "$(said LEONIDA_NATIVE_RENDER_PREPARE)" "" "what is missing of the pipelines is compiled before the game"
has "$(grep '^== ' "$SAID")" "== leonida.exe run Z:$(printf %s "$G/game_scarlett_master.exe" | tr / '\\') --console series-s --execute" "what is run"
ok "$(sed -n 2p "$SAID")" "$P" "from the program's folder"
has "$(cat "$H/logs/mandy.log" 2>/dev/null)" "the game says something" "the log is kept"
fresh; run FAKE_EXIT=7 bash "$MANDY"; ok "$CODE" 7 "a game that ends badly is told"
fresh; echo MANDY_CONSOLE=series-x > "$H/mandy.conf"; run bash "$MANDY"; has "$(grep '^== ' "$SAID")" "--console series-x" "the console mandy.conf names"

echo "-- the console chosen in the menu"
MENU="data/7952987A/menu_style.ini"; menu() { mkdir -p "$H/data/7952987A"; printf "$1" > "$H/$MENU"; }
console() { sed -n 's/^== leonida.exe .*--console \([^ ]*\).*/\1/p' "$SAID"; }
fresh; menu 'menu_size = 120\nconsole = series-x\n'; run bash "$MANDY"; ok "$(console)" series-x "it is there at the next start"
fresh; menu 'console = series-x\r\n'; run bash "$MANDY"; ok "$(console)" series-x "with the line ends of Windows too"
fresh; menu 'console = series-x\nconsole=series-s\n'; run bash "$MANDY"; ok "$(console)" series-s "the last line goes, as in the menu"
fresh; menu 'console = series-x\n'; run MANDY_CONSOLE=series-s bash "$MANDY"; ok "$(console)" series-s "MANDY_CONSOLE goes before it"
fresh; menu 'console = $(touch ran) --strict\n'; run bash "$MANDY"; ok "$(console)" series-s "a word that is no console is none"
fresh; menu 'menu_size = 120\n'; run bash "$MANDY"; ok "$(console)" series-s "nothing chosen: Series S"

echo "-- what the player chose stays"
fresh; run WINEMSYNC=0 LEONIDA_RESOLUTION=1280x720 LEONIDA_NATIVE_RAY_TRACING=off bash "$MANDY"
ok "$(said WINEMSYNC)" 0 "WINEMSYNC from outside"
ok "$(said LEONIDA_RESOLUTION)" 1280x720 "LEONIDA_RESOLUTION from outside"
ok "$(said LEONIDA_NATIVE_RAY_TRACING)" off "rays from outside"
fresh; printf 'LEONIDA_RESOLUTION=1600x900\nLEONIDA_LANGUAGE=$(touch %s/ran)\n# a remark\nPATH=/nowhere\n' "$A" | tr -d "'" > "$H/mandy.conf"; run bash "$MANDY"
ok "$(said LEONIDA_RESOLUTION)" 1600x900 "from mandy.conf"
ok "$([ -e "$A/ran" ] && echo ran)" "" "nothing in mandy.conf is run"
ok "$CODE" 0 "other names in it are left alone"
fresh; echo 'LEONIDA_RESOLUTION=1600x900' > "$H/mandy.conf"; run LEONIDA_RESOLUTION=1280x720 bash "$MANDY"
ok "$(said LEONIDA_RESOLUTION)" 1280x720 "outside goes before mandy.conf"
fresh; echo "MANDY_GAME_DIR=$G" > "$H/mandy.conf"; run MANDY_GAME_DIR= bash "$MANDY"
ok "$CODE" 0 "the game's folder from mandy.conf"

echo "-- the picture a first start begins with"
INI="data/7952987A/settings.ini"; option() { sed -n "s/^$1 = //p" "$H/$INI" 2>/dev/null; }
bridge() { mkdir -p "$W/lib/wine/x86_64-windows"; : > "$W/lib/wine/x86_64-windows/nvngx-on-metalfx.dll"; : > "$W/lib/external/libd3dshared.dylib"; }
fresh; bridge; run bash "$MANDY"
ok "$(option resolution) $(option upscaler) $(option upscaler_mode) $(option frame_generation)" "2560x1440 dlss performance 2x" "with MetalFX"
ok "$(said LEONIDA_RESOLUTION)$(said LEONIDA_DISPLAY_MODE)$(said LEONIDA_NATIVE_FRAME_GENERATION)" "" "no variable says it: the menu may change it"
for of in "3456x2234 2304x1440" "2560x1664 2304x1440" "2560x1600 2304x1440" "1728x1117 2560x1440" "5120x2880 2560x1440" "nonsense 2560x1440"; do
  fresh; bridge; run MANDY_SCREEN="${of% *}" bash "$MANDY"; ok "$(option resolution)" "${of#* }" "on a screen of ${of% *}"
done
macos() { mkdir "$A/macos"; printf '#!/bin/bash\n%s\n' "$1" > "$A/macos/osascript"; chmod +x "$A/macos/osascript"; }
fresh; bridge; macos 'echo 3024x1964'; run MANDY_SCREEN= PATH="$A/macos:$PATH" bash "$MANDY"; ok "$(option resolution)" 2304x1440 "macOS is asked for the screen where nobody says it"
fresh; bridge; macos 'exit 1'; run MANDY_SCREEN= PATH="$A/macos:$PATH" bash "$MANDY"; ok "$CODE $(option resolution)" "0 2560x1440" "and need not answer"
fresh; run MANDY_SCREEN=3456x2234 bash "$MANDY"; ok "$(option resolution)" 1920x1080 "without MetalFX the Mac's own screen changes nothing"
fresh; bridge; run MANDY_MEMORY=17179869184 MANDY_SCREEN=2940x1912 bash "$MANDY"; ok "$(option resolution)" 1728x1080 "a Mac with 16 GB begins with a smaller picture"
fresh; bridge; run MANDY_MEMORY=19327352832 MANDY_SCREEN=3840x2160 bash "$MANDY"; ok "$(option resolution)" 1920x1080 "so does one with 18, on a screen of another shape"
fresh; bridge; run MANDY_MEMORY=25769803776 MANDY_SCREEN=2940x1912 bash "$MANDY"; ok "$(option resolution)" 2304x1440 "one with 24 does not"
rays() { tr -d '\r' < "$H/$MENU" 2>/dev/null | sed -n 's/^ray_tracing = //p' | tr '\n' ' '; }
ok "$(rays)" "" "nor without rays"
fresh; bridge; run MANDY_MEMORY=17179869184 bash "$MANDY"; ok "$(rays)" "0 " "one with 16 begins without rays, as the menu keeps it"
ok "$(said LEONIDA_NATIVE_RAY_TRACING)" "" "and no variable says it: the menu may change it"
run MANDY_MEMORY=17179869184 bash "$MANDY"; ok "$(rays)" "0 " "once"
menu 'ray_tracing = 1\n'; run MANDY_MEMORY=17179869184 bash "$MANDY"; ok "$(rays)" "1 " "what the player makes of it stays"
fresh; menu 'console = series-x'; run MANDY_MEMORY=19327352832 bash "$MANDY"; ok "$(rays)$(console)" "0 series-x" "so does one with 18, beside what the launcher wrote there"
fresh; menu 'ray_tracing = 1\n'; run MANDY_MEMORY=17179869184 bash "$MANDY"; ok "$(rays)" "1 " "but for a player who chose before the first start"
fresh; bridge; run MANDY_MEMORY=17179869184 MANDY_SCREEN=2940x1912 bash "$MANDY"
echo "upscaler = fsr" > "$H/$INI"; run bash "$MANDY"
ok "$(cat "$H/$INI")" "upscaler = fsr" "a file that is there is the player's"
fresh; run bash "$MANDY"
ok "$(option resolution) $(option upscaler)$(option frame_generation)" "1920x1080 " "without MetalFX: the size alone"
fresh; run LEONIDA_DATA_DIR='Z:\\elsewhere' bash "$MANDY"
ok "$([ -e "$H/$INI" ] && echo there)" "" "saves elsewhere: nothing is written for them here"
fresh; run bash "$MANDY" check; ok "$([ -e "$H/data" ] && echo there)" "" "check writes none"

echo "-- for the launcher: exec runs what it names, in the same surroundings"
args() { grep '^== ' "$SAID" | tail -1; }
fresh; bridge; run LEONIDA_LANGUAGE=fr bash "$MANDY" exec leonida.exe run 'Z:\game' --console series-x --execute -- -skipToIIS
ok "$CODE" 0 "it ends as the program does"; ok "$(args)" '== leonida.exe run Z:\game --console series-x --execute -- -skipToIIS' "with these arguments and no others"
has "$OUT" "the game says something" "what it says goes to who asked"; ok "$(cat "$H/logs/mandy.log" 2>/dev/null)" "" "and not into the log"
ok "$(said WINEMSYNC) $(said LEONIDA_NATIVE) $(said LEONIDA_LANGUAGE) $(said WINEDLLPATH)" "1 1 fr $H/metalfx" "Wine's settings, and the caller's"
ok "$([ -e "$H/running" ] && echo there)" "" "nothing is left behind"
ok "$(option resolution)" "2560x1440" "a first start's picture is written for it too"
fresh; run FAKE_EXIT=7 bash "$MANDY" exec leonida.exe run x; ok "$CODE" 7 "one that ends badly is told"
fresh; echo $$ > "$H/running"; run bash "$MANDY" exec leonida.exe displays; ok "$CODE $(args)" "0 == leonida.exe displays" "a question"; ok "$([ -e "$H/$INI" ] && echo there)" "" "writes nothing"
ok "$(cat "$H/running")" "$$" "nor touches who plays"
fresh; ln -s /bin/sleep "$A/mandy.sh"; "$A/mandy.sh" 60 & other=$!; echo $other > "$H/running"
run bash "$MANDY" exec leonida.exe run x; ok "$CODE" 3 "a second game is refused"
: > "$SAID"; run bash "$MANDY" exec taskkill -im leonida.exe; ok "$CODE $(args)" "0 == taskkill -im leonida.exe" "one that runs can be asked to close"; kill $other
fresh; rm -r "$H/prefix"; printf compiler > "$H/d3dcompiler_47.dll"; run bash "$MANDY" exec leonida.exe displays
ok "$CODE $(cat "$SAID")" "2 " "a question makes no prefix"; run bash "$MANDY" exec leonida.exe run x; ok "$CODE" 0 "a game does"; has "$(sed -n 1p "$SAID")" "wineboot" "by wineboot, first"
fresh; run bash "$MANDY" exec; ok "$CODE $(cat "$SAID")" "2 " "exec of nothing"

echo "-- options writes a first start's picture, and does no more"
fresh; bridge; run bash "$MANDY" options; ok "$CODE $(option resolution)$(cat "$SAID")" "0 2560x1440" "it is there before a start"
fresh; bridge; mkdir "$A/other saves"; run LEONIDA_DATA_DIR="Z:$(printf %s "$A/other saves" | tr / '\\')" bash "$MANDY" options
ok "$(sed -n 's/^resolution = //p' "$A/other saves/7952987A/settings.ini" 2>/dev/null)$([ -e "$H/$INI" ] && echo here)" 2560x1440 "where the saves are"
fresh; rm "$W/bin/wine"; run bash "$MANDY" options; ok "$CODE $([ -e "$H/$INI" ] && echo there)" "2 " "not before all is there: what Wine can do decides it"

echo "-- the screen's own pixels"
retina() { grep '^== reg' "$SAID"; }
fresh; run bash "$MANDY"; ok "$(retina)" "" "a prefix that says something of them is left alone"
fresh; printf '"RetinaMode"="N"\n' > "$H/prefix/user.reg"; run bash "$MANDY"; ok "$(retina)" "" "whatever it says"
fresh; : > "$H/prefix/user.reg"; run bash "$MANDY"
ok "$(retina)" '== reg add HKCU\Software\Wine\Mac Driver /v RetinaMode /t REG_SZ /d Y /f' "else Wine is told once to use them"
has "$(grep '^== ' "$SAID" | tail -1)" "== leonida.exe run" "before the game"

echo "-- MetalFX, where D3DMetal brings its bridge"
fresh; bridge; run bash "$MANDY"
ok "$(said WINEDLLPATH)" "$H/metalfx" "Wine finds the bridge by the name it goes by"
ok "$(readlink "$H/metalfx/x86_64-windows/nvngx.dll") $(readlink "$H/metalfx/x86_64-unix/nvngx.so")" "$W/bin/../lib/wine/x86_64-windows/nvngx-on-metalfx.dll $W/bin/../lib/external/libd3dshared.dylib" "links to Apple's files, no copies"
ok "$(said LEONIDA_NATIVE_DLSS_PATH)" "Z:$(printf %s "$H/metalfx/models" | tr / '\\')" "the folder it looks for models in"
ok "$(cat "$H"/metalfx/models/* | wc -c | tr -d ' ') $(ls "$H/metalfx/models" | tr '\n' ' ')" "0 nvngx_dlss.dll nvngx_dlssd.dll nvngx_dlssg.dll " "their names are enough: the files are empty"
run bash "$MANDY"; ok "$CODE" 0 "a second start finds them there"
fresh; run bash "$MANDY"; ok "$(said WINEDLLPATH)$(said LEONIDA_NATIVE_DLSS_PATH)" "" "without a bridge nothing is said of it"
fresh; bridge; run LEONIDA_NATIVE_DLSS_PATH=mine WINEDLLPATH=/theirs bash "$MANDY"
ok "$(said LEONIDA_NATIVE_DLSS_PATH) $(said WINEDLLPATH)" "mine $H/metalfx:/theirs" "what the player named stays"

echo "-- AMD's frame generation, once the launcher has fetched it"
fresh; run bash "$MANDY"; ok "$(said LEONIDA_FSR_PATH)" "" "without its files nothing is said of it"
fresh; mkdir "$H/fsr"; run bash "$MANDY"; ok "$(said LEONIDA_FSR_PATH)" "" "nor of an empty folder: a download that broke off"
: > "$H/fsr/amd_fidelityfx_loader_dx12.dll"; run bash "$MANDY"
ok "$(said LEONIDA_FSR_PATH)" "Z:$(printf %s "$H/fsr" | tr / '\\')" "they lie with the player's things, where an update of the app leaves them"
fresh; mkdir "$H/fsr"; : > "$H/fsr/amd_fidelityfx_loader_dx12.dll"; run LEONIDA_FSR_PATH=mine bash "$MANDY"; ok "$(said LEONIDA_FSR_PATH)" "mine" "what the player named stays"

echo "-- what is missing is named, and nothing is started"
missing() { ok "$CODE" 2 "$1: it stops"; has "$OUT" "$2" "$1: it is named"; ok "$(cat "$SAID")" "" "$1: nothing was started"; }
fresh; rm "$W/bin/wine"; run bash "$MANDY"; missing "no Wine" "Wine"
fresh; rm -r "$W/lib/external"; run bash "$MANDY"; missing "no D3DMetal" "D3DMetal"
fresh; rm "$H/prefix/drive_c/windows/system32/d3dcompiler_47.dll"; run bash "$MANDY"; missing "no compiler" "d3dcompiler_47.dll"
fresh; printf other > "$H/prefix/drive_c/windows/system32/d3dcompiler_47.dll"; run bash "$MANDY"; missing "Wine's own compiler" "d3dcompiler_47.dll"
fresh; rm "$G/game_scarlett_master.exe"; run bash "$MANDY"; missing "no game there" "$G"
fresh; run MANDY_GAME_DIR= bash "$MANDY"; missing "no game chosen" "MANDY_GAME_DIR"
fresh; rm "$P/leonida.exe"; run bash "$MANDY"; missing "no program" "leonida.exe"
fresh; rm "$P/native/leonida-native.exe"; run bash "$MANDY"; missing "no native engine" "leonida-native.exe"
fresh; rm -r "$W/lib/external"; rm "$P/leonida.exe"; run bash "$MANDY"; has "$OUT" "leonida.exe" "all that is missing at once"; has "$OUT" "D3DMetal" "all that is missing at once, the other"
fresh; rm "$P/leonida.exe"; run bash "$MANDY" check; ok "$CODE" 2 "check says the same"
fresh; run bash "$MANDY" check; ok "$CODE" 0 "check, with all there"; ok "$(cat "$SAID")" "" "check starts nothing"

echo "-- a new prefix"
fresh; rm -r "$H/prefix"; printf compiler > "$H/d3dcompiler_47.dll"; run bash "$MANDY"
ok "$CODE" 0 "it is made"
has "$(sed -n 1p "$SAID")" "wineboot" "by wineboot, first"
ok "$(cat "$H/prefix/drive_c/windows/system32/d3dcompiler_47.dll" 2>/dev/null)" compiler "with Microsoft's compiler in it"

echo "-- one at a time"
fresh; ln -s /bin/sleep "$A/mandy.sh"; "$A/mandy.sh" 60 & other=$!; echo $other > "$H/running"; run bash "$MANDY"; kill $other
ok "$CODE" 3 "a second start is refused"; has "$OUT" "running" "and says why"; ok "$(cat "$SAID")" "" "and starts nothing"
fresh; echo 999999 > "$H/running"; run bash "$MANDY"; ok "$CODE" 0 "one that ended badly does not stand in the way"
fresh; echo $$ > "$H/running"; run bash "$MANDY"; ok "$CODE" 0 "nor does its number, once it is another program's"
fresh; run bash "$MANDY"; ok "$([ -e "$H/running" ] && echo there)" "" "nothing is left behind"

echo "$n checks, $failed failed"; [ "$failed" = 0 ]
