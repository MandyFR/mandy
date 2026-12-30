#!/bin/bash
# Tests of ../make-pkg.sh, with a made-up app. Nothing is installed.
HERE="$(cd "$(dirname "$0")" && pwd)"; PKG="$HERE/../make-pkg.sh"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
failed=0; n=0
ok() { n=$((n + 1)); if [ "$1" = "$2" ]; then echo "ok    $3"; else failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: %s\n      got:    %s\n' "$3" "$2" "$1"; fi; }
has() { n=$((n + 1)); case "$1" in *"$2"*) echo "ok    $3";; *) failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: ... %s ...\n      got:    %s\n' "$3" "$2" "$1";; esac; }
pkg() { said=$(bash "$PKG" "$@" 2>&1); code=$?; }
A="$T/Mandy.app"; mkdir -p "$A/Contents/MacOS" "$A/Contents/Resources/program"; cp /usr/bin/true "$A/Contents/MacOS/Mandy"; : > "$A/Contents/Resources/program/leonida.exe"; echo wine > "$A/Contents/Resources/wine.tar.xz"
printf '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>Mandy</string><key>CFBundleIdentifier</key><string>app.mandy.test</string><key>CFBundleShortVersionString</key><string>9.8.7</string></dict></plist>' > "$A/Contents/Info.plist"
codesign --force --sign - "$A" 2>/dev/null; xattr -w com.apple.quarantine '0081;0;Safari;' "$A"

pkg "$A"; ok "$code" 2 "it wants two names"
pkg "$T/None.app" "$T/a.pkg"; has "$said" "no app" "an app that is not there"
pkg "$A" "$T/a.dmg"; has "$said" "no .pkg" "what it makes is a .pkg"
pkg "$A" "$T/a.pkg"; ok "$code" 0 "an app is packed"
pkgutil --expand-full "$T/a.pkg" "$T/open"; I=$(cat "$T/open"/*.pkg/PackageInfo 2>/dev/null); D=$(cat "$T/open/Distribution" 2>/dev/null)
ok "$(cd "$T/open"/*.pkg/Payload && ls)" "Mandy.app" "the app and nothing else"
codesign --verify --strict "$T/open"/*.pkg/Payload/Mandy.app 2>/dev/null; ok $? 0 "it is signed as before"
ok "$(xattr "$T/open"/*.pkg/Payload/Mandy.app | grep quarantine)" "" "and not marked as downloaded"
has "$I" 'install-location="/Applications"' "it goes among the applications"
has "$I" 'version="9.8.7"' "with the app's version"
ok "$(printf %s "$I" | tr -d '\n' | grep -c '<relocate> *<bundle')" 0 "never over a Mandy.app that lies elsewhere"
ok "$(printf %s "$I" | tr -d '\n' | grep -c '<bundle-version> *<bundle')" 0 "also over a newer one"
has "$D" 'enable_currentUserHome="true"' "for the player alone:"
has "$D" 'enable_localSystem="false"' "so nobody's password is asked for"
has "$D" 'hostArchitectures="arm64"' "for Apple Silicon"
has "$D" '<os-version min="26.0"' "and macOS 26"
ok "$(find "$T/open" -name Scripts | wc -l | tr -d ' ')" 0 "it runs nothing of its own"
pkg "$A" "$T/a.pkg"; has "$said" "there already" "nothing is written over"
# (A pkgbuild that leaves a key out of its list, as macOS 27.3's does.)
mkdir "$T/bin"; cat > "$T/bin/pkgbuild" <<'F'
#!/bin/bash
/usr/bin/pkgbuild "$@" || exit $?
case " $* " in *" --analyze "*) plutil -remove 0.BundleIsRelocatable "${@: -1}";; esac
F
chmod +x "$T/bin/pkgbuild"; said=$(PATH="$T/bin:$PATH" bash "$PKG" "$A" "$T/27.pkg" 2>&1); ok $? 0 "macOS 27's pkgbuild will do"
pkgutil --expand "$T/27.pkg" "$T/open27" 2>/dev/null; ok "$(cat "$T/open27"/*.pkg/PackageInfo 2>/dev/null | tr -d '\n' | grep -c '<relocate> *<bundle')" 0 "and there too never over a Mandy.app that lies elsewhere"
rm "$A/Contents/Resources/wine.tar.xz"; codesign --force --sign - "$A" 2>/dev/null; pkg "$A" "$T/b.pkg"; has "$said" "--whole" "an app for this Mac alone is not given out"
echo wine > "$A/Contents/Resources/wine.tar.xz"; mkdir -p "$A/Contents/Resources/lib/D3DMetal.framework"; codesign --force --sign - "$A" 2>/dev/null; pkg "$A" "$T/b.pkg"; has "$said" "Apple's" "nor one with Apple's files in it"
rm -r "$A/Contents/Resources/lib"; : > "$A/Contents/Resources/game_scarlett_master.exe"; pkg "$A" "$T/b.pkg"; has "$said" "the game's" "nor the game's"
rm "$A/Contents/Resources/game_scarlett_master.exe"; echo changed >> "$A/Contents/Resources/program/leonida.exe"; pkg "$A" "$T/b.pkg"; has "$said" "signed" "nor one that was changed after it was signed"
ok "$(ls "$T"/b.pkg* 2>/dev/null)" "" "nothing is left of what failed"
echo "$n checks, $failed failed"; [ "$failed" = 0 ]
