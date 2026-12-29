#!/bin/bash
# Tests of ../make-dmg.sh, with a made-up app.
HERE="$(cd "$(dirname "$0")" && pwd)"; DMG="$HERE/../make-dmg.sh"
T="$(mktemp -d)"; trap 'hdiutil detach -quiet "$T/open" 2>/dev/null; rm -rf "$T"' EXIT
failed=0; n=0
ok() { n=$((n + 1)); if [ "$1" = "$2" ]; then echo "ok    $3"; else failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: %s\n      got:    %s\n' "$3" "$2" "$1"; fi; }
has() { n=$((n + 1)); case "$1" in *"$2"*) echo "ok    $3";; *) failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: ... %s ...\n      got:    %s\n' "$3" "$2" "$1";; esac; }
dmg() { said=$(bash "$DMG" "$@" 2>&1); code=$?; }
A="$T/Mandy.app"; mkdir -p "$A/Contents/MacOS" "$A/Contents/Resources/program"; cp /usr/bin/true "$A/Contents/MacOS/Mandy"; : > "$A/Contents/Resources/program/leonida.exe"; echo wine > "$A/Contents/Resources/wine.tar.xz"
printf '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>Mandy</string><key>CFBundleIdentifier</key><string>app.mandy.test</string></dict></plist>' > "$A/Contents/Info.plist"
codesign --force --sign - "$A" 2>/dev/null

dmg "$A"; ok "$code" 2 "it wants two names"
dmg "$T/None.app" "$T/a.dmg"; has "$said" "no app" "an app that is not there"
dmg "$A" "$T/a.zip"; has "$said" "no .dmg" "what it makes is a .dmg"
dmg "$A" "$T/a.dmg"; ok "$code" 0 "an app is packed"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$T/open" "$T/a.dmg" < /dev/null
ok "$(ls "$T/open" | tr '\n' ' ') $(readlink "$T/open/Applications")" "Applications Mandy.app  /Applications" "the app, and where it is dragged to"
ok "$(cmp "$HERE/../dmg/DS_Store" "$T/open/.DS_Store" && cmp "$HERE/../dmg/background.jpg" "$T/open/.background/background.jpg" && echo same)" same "its window is laid out, with the picture behind it"
ok "$(diskutil info "$T/open" | awk -F': *' '/Volume Name/ {print $2}')" Mandy "by the name the layout was made for"
codesign --verify --strict "$T/open/Mandy.app" 2>/dev/null; ok $? 0 "it is signed as before"
hdiutil detach -quiet "$T/open"
dmg "$A" "$T/a.dmg"; has "$said" "there already" "nothing is written over"
rm "$A/Contents/Resources/wine.tar.xz"; codesign --force --sign - "$A" 2>/dev/null; dmg "$A" "$T/b.dmg"; has "$said" "--whole" "an app for this Mac alone is not given out"
echo wine > "$A/Contents/Resources/wine.tar.xz"; mkdir -p "$A/Contents/Resources/lib/D3DMetal.framework"; codesign --force --sign - "$A" 2>/dev/null; dmg "$A" "$T/b.dmg"; has "$said" "Apple's" "nor one with Apple's files in it"
rm -r "$A/Contents/Resources/lib"; : > "$A/Contents/Resources/game_scarlett_master.exe"; dmg "$A" "$T/b.dmg"; has "$said" "the game's" "nor the game's"
rm "$A/Contents/Resources/game_scarlett_master.exe"; echo changed >> "$A/Contents/Resources/program/leonida.exe"; dmg "$A" "$T/b.dmg"; has "$said" "signed" "nor one that was changed after it was signed"
ok "$(ls "$T"/b.dmg* 2>/dev/null)" "" "nothing is left of what failed"
echo "$n checks, $failed failed"; [ "$failed" = 0 ]
