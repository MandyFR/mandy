#!/bin/bash
# Tests of ../make-app.sh: the app it makes, started with a made-up Wine and a made-up osascript that answers for the player.
HERE="$(cd "$(dirname "$0")" && pwd)"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
failed=0; n=0
ok() { n=$((n + 1)); if [ "$1" = "$2" ]; then echo "ok    $3"; else failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: %s\n      got:    %s\n' "$3" "$2" "$1"; fi; }
has() { n=$((n + 1)); case "$1" in *"$2"*) echo "ok    $3";; *) failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: ... %s ...\n      got:    %s\n' "$3" "$2" "$1";; esac; }

A="$T/a home"; H="$A/Library/Application Support/Mandy"; G="$A/the game's files"; P="$A/a program"; W="$A/wine"; BIN="$A/bin"
mkdir -p "$H/prefix/drive_c/windows/system32" "$G" "$P/native" "$W/bin" "$W/lib/external/D3DMetal.framework" "$BIN"
: > "$G/game_scarlett_master.exe"; : > "$P/leonida.exe"; : > "$P/native/leonida-native.exe"
printf compiler > "$H/prefix/drive_c/windows/system32/d3dcompiler_47.dll"; SUM=$(printf compiler | shasum -a 256 | cut -d' ' -f1)
printf '#!/bin/bash\necho "== $*" >> "$SAID"\necho "shows=$MANDY_LAUNCHER" >> "$SAID"\nsleep ${FAKE_TAKES:-0}\nexit ${FAKE_EXIT:-0}\n' > "$W/bin/wine"
# (Answers a question for a folder with ANSWER, or as somebody who gives up; writes down all it was asked and told.)
printf '#!/bin/bash\necho "$*" >> "$ASKED"\ncase "$*" in *"choose folder"*) [ -n "$ANSWER" ] || exit 1; echo "$ANSWER";; esac\n' > "$BIN/osascript"
chmod +x "$W/bin/wine" "$BIN/osascript"

bash "$HERE/../make-app.sh" --program "$P" --wine "$W/bin/wine" "$T/out/Mandy.app" > "$T/made" 2>&1; ok $? 0 "it is made"
APP="$T/out/Mandy.app"; RUNS="$APP/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print CFBundleExecutable' "$APP/Contents/Info.plist" 2>/dev/null)"
ok "$(plutil -lint "$APP/Contents/Info.plist" >/dev/null 2>&1; echo $?)" 0 "its Info.plist is one"
ok "$([ -f "$RUNS" ] && [ -x "$RUNS" ] && echo yes)" yes "what it names can be run"
ok "$([ -s "$APP/Contents/Resources/Mandy.icns" ] && echo yes)" yes "it has an icon"
ok "$(find "$APP" -name '*.dll' -o -name '*.exe' -o -name '*.framework' | head -1)" "" "nothing of the game's, Apple's or Microsoft's is in it"

# What is there already goes only if it is an app this made: the place may be named wrongly.
mk() { bash "$HERE/../make-app.sh" --program "$P" --wine "$W/bin/wine" "$@" > "$T/made" 2>&1; }
mkdir -p "$T/Desktop" "$T/Theirs.app/Contents"; : > "$T/Desktop/work"; : > "$T/Theirs.app/Contents/work"
mk "$T/Desktop"; ok "$? $(ls "$T/Desktop")" "2 work" "a folder that is no app is left alone"
mk "$T/Theirs.app"; ok "$? $(ls "$T/Theirs.app/Contents")" "2 work" "so is somebody else's app"
mk --wien "$T/Desktop"; ok "$? $(ls "$T/Desktop")" "2 work" "a word that is mistyped is no place"
mk "$APP"; ok "$? $([ -x "$RUNS" ] && echo runs)" "0 runs" "our own is made anew"

start() { : > "$A/said"; : > "$A/asked"; env -i HOME="$A" PATH="$BIN:/usr/bin:/bin:/usr/sbin:/sbin" SAID="$A/said" ASKED="$A/asked" MANDY_D3DCOMPILER_SHA256="$SUM" "$@" "$RUNS" > "$A/out" 2>&1; CODE=$?; }
start ANSWER="$G/"
has "$(cat "$A/asked")" "choose folder" "the first start asks for the game's folder"
has "$(cat "$A/said")" "== leonida.exe run" "and then the game runs"
ok "$(grep -c '^MANDY_GAME_DIR=' "$H/mandy.conf" 2>/dev/null)" 1 "the folder is kept"
start
ok "$(grep -c 'choose folder' "$A/asked")" 0 "the next start does not ask"
has "$(cat "$A/said")" "== leonida.exe run" "and plays"
mv "$G" "$A/moved"; start ANSWER="$A/moved/"
has "$(cat "$A/asked")" "choose folder" "a game that was moved: it asks again"
has "$(cat "$A/said")" "== leonida.exe run Z:$(printf %s "$A/moved" | tr / '\\')" "and plays that one"
ok "$(grep -c '^MANDY_GAME_DIR=' "$H/mandy.conf")" 1 "which is the only one kept"
mv "$A/moved" "$G"
printf 'LEONIDA_NATIVE_FRAME_RATE=40' > "$H/mandy.conf"; start ANSWER="$G/"
ok "$(head -1 "$H/mandy.conf")" "LEONIDA_NATIVE_FRAME_RATE=40" "a last line without an end is not written on"
rm "$H/mandy.conf"; start
ok "$(cat "$A/said")" "" "somebody who gives up starts nothing"; ok "$CODE" 0 "and gets no error for it"
D="$A/Documents/the game"; mkdir -p "$D"; : > "$D/game_scarlett_master.exe"; start ANSWER="$D/"
has "$(cat "$A/asked")" "Allow" "a game in Documents: what macOS is about to ask is told first"
has "$(cat "$A/said")" "== leonida.exe run" "and then it plays"
start; ok "$(grep -c Allow "$A/asked")" 0 "once"
rm -f "$H/mandy.conf" "$H/told-of-access"
mkdir -p "$A/empty"; start ANSWER="$A/empty/"
has "$(cat "$A/asked")" "game_scarlett_master.exe" "a folder without the game: it is said"
ok "$(cat "$H/mandy.conf" 2>/dev/null | grep -c MANDY_GAME_DIR)" 0 "and not kept"
echo "MANDY_GAME_DIR=$G" > "$H/mandy.conf"; start FAKE_TAKES=1
has "$(cat "$A/said")" "shows=1" "Mandy is asked to say how far it is"
has "$(cat "$A/asked")" "progress.js $H/logs/mandy.log" "and a window follows that log"
mv "$P/leonida.exe" "$P/away"; start
has "$(cat "$A/asked")" "leonida.exe" "what is missing is said in a window"; ok "$(cat "$A/said")" "" "and nothing is started"
mv "$P/away" "$P/leonida.exe"; start FAKE_EXIT=9
has "$(cat "$A/asked")" "mandy.log" "a game that ends badly: the window names the log"

# With the launcher: it is what the app runs, and what it has beside it is what it looks for (launcher/src-tauri/src/mac.rs).
printf 'the launcher' > "$T/leonida-launcher"; chmod +x "$T/leonida-launcher"
mk --launcher "$T/leonida-launcher" "$T/out/With.app"; ok $? 0 "with the launcher: it is made"
APP="$T/out/With.app"; of() { /usr/libexec/PlistBuddy -c "Print $1" "$APP/Contents/Info.plist" 2>/dev/null; }
ok "$(cat "$APP/Contents/MacOS/$(of CFBundleExecutable)")" "the launcher" "it is what runs"; ok "$([ -x "$APP/Contents/MacOS/$(of CFBundleExecutable)" ] && echo runs)" runs "and can"
ok "$(of LSUIElement)" "" "it has its icon in the Dock"
ok "$(cmp "$HERE/../mandy.sh" "$APP/Contents/Resources/mandy.sh" && echo same)" same "mandy.sh lies beside it"
ok "$(cat "$APP/Contents/Resources/made-for")" "$(printf 'MANDY_PROGRAM=%s\nWINE=%s' "$P" "$W/bin/wine")" "with what it was made for"
has "$(of NSDocumentsFolderUsageDescription)" "game" "what macOS asks for is said why"
codesign --verify "$APP" 2>/dev/null; ok $? 0 "it is signed, by nobody"
mk --launcher "$T/none" "$T/out/None.app"; ok "$? $([ -e "$T/out/None.app" ] && echo made)" "2 " "no launcher there: nothing is made"
# (The launcher puts what lies in scripts/native in the place of native/: launcher/src-tauri/src/native_engine.rs, settle.)
mkdir -p "$P/scripts/native"; echo built > "$P/native/leonida_native.dll"; echo published > "$P/scripts/native/leonida_native.dll"
mk --launcher "$T/leonida-launcher" "$T/out/Two.app"; ok "$? $([ -e "$T/out/Two.app" ] && echo made)" "2 " "another engine in scripts/native, which the launcher would take: nothing is made"
has "$(cat "$T/made")" "$P/scripts/native" "and it says where"
cp "$P/native/leonida_native.dll" "$P/scripts/native/"; mk --launcher "$T/leonida-launcher" "$T/out/Two.app"; ok $? 0 "the same engine twice does no harm"
rm -r "$P/scripts" "$P/native/leonida_native.dll"

# With all of it: for any Mac. The program and Wine lie in the app, and it names nothing of this one.
rm -r "$P/scripts"; mkdir -p "$P/linux" "$P/shader-replace"; : > "$P/shader-replace/0011.compute.dxil"; : > "$P/mandy-launcher.exe"; : > "$P/linux/Mandy"; echo packed > "$T/wine.tar.xz"
mk --launcher "$T/leonida-launcher" --whole "$T/wine.tar.xz" "$T/out/Whole.app"; ok $? 0 "with all of it: it is made"
R="$T/out/Whole.app/Contents/Resources"
ok "$(cd "$R" && ls -d program/leonida.exe program/native/leonida-native.exe wine.tar.xz mandy.sh parts.sh 2>/dev/null | tr '\n' ' ')" "mandy.sh parts.sh program/leonida.exe program/native/leonida-native.exe wine.tar.xz " "the program, Wine and what puts them to use are in it"
ok "$(ls "$R/program" | grep -c 'mandy-launcher.exe\|linux\|shader-replace')" 0 "what other systems start, and the usual engine's programs, are not"
ok "$(cat "$R/made-for")" "" "it names no place"
ok "$(grep -rlF "$A" "$T/out/Whole.app" | head -1)" "" "nor does anything in it"
codesign --verify "$T/out/Whole.app" 2>/dev/null; ok $? 0 "it is signed, by nobody"
echo "$A/src" >> "$P/leonida.exe"; HOME="$A" mk --launcher "$T/leonida-launcher" --whole "$T/wine.tar.xz" "$T/out/Named.app"
ok "$? $([ -e "$T/out/Named.app" ] && echo made)" "2 " "a program that names its maker's folder is not given out"
mk --whole "$T/wine.tar.xz" "$T/out/None.app"; ok "$? $([ -e "$T/out/None.app" ] && echo made)" "2 " "without the launcher nobody would unpack it: nothing is made"
echo "$n checks, $failed failed"; [ "$failed" = 0 ]
