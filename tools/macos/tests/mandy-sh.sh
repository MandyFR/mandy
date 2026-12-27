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
  OUT=$(env -i HOME="$A" PATH="$PATH" SAID="$SAID" MANDY_HOME="$H" MANDY_GAME_DIR="$G" MANDY_PROGRAM="$P" WINE="$W/bin/wine" MANDY_D3DCOMPILER_SHA256="$SUM" "$@" 2>&1); CODE=$?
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
has "$(grep '^== ' "$SAID")" "== leonida.exe run Z:$(printf %s "$G/game_scarlett_master.exe" | tr / '\\') --console series-s --execute" "what is run"
ok "$(sed -n 2p "$SAID")" "$P" "from the program's folder"
has "$(cat "$H/logs/mandy.log" 2>/dev/null)" "the game says something" "the log is kept"
fresh; run FAKE_EXIT=7 bash "$MANDY"; ok "$CODE" 7 "a game that ends badly is told"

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
fresh; mkdir -p "$H"; echo $$ > "$H/running"; run bash "$MANDY"
ok "$CODE" 3 "a second start is refused"; has "$OUT" "running" "and says why"; ok "$(cat "$SAID")" "" "and starts nothing"
fresh; echo 999999 > "$H/running"; run bash "$MANDY"; ok "$CODE" 0 "one that ended badly does not stand in the way"
fresh; run bash "$MANDY"; ok "$([ -e "$H/running" ] && echo there)" "" "nothing is left behind"

echo "$n checks, $failed failed"; [ "$failed" = 0 ]
