#!/bin/bash
# Puts Mandy.app, made with `make-app.sh --whole`, into an installer to give out, beside the disk image (make-dmg.sh): two clicks, and nothing to drag.
#   make-pkg.sh <Mandy.app> <Mandy.pkg>
# It puts the app into the player's own Applications folder (~/Applications), which wants nobody's password, and runs nothing of its own. Like the app it has
# no certificate: macOS wants "Open Anyway" once, for the installer.
set -u
HERE="$(cd "$(dirname "$0")" && pwd)"
stop() { echo "make-pkg.sh: $1" >&2; exit 2; }
. "$HERE/given-out.sh"
[ $# = 2 ] || stop "wants the app and the installer's name"
app=${1%/}; out=$2
case "$out" in *.pkg) ;; *) stop "$out is no .pkg";; esac
[ ! -e "$out" ] || stop "$out is there already"
given_out "$app"
of() { /usr/libexec/PlistBuddy -c "Print :$1" "$app/Contents/Info.plist" 2>/dev/null; }
version=$(of CFBundleShortVersionString) && id=$(of CFBundleIdentifier) || stop "$app does not say its version and name"

work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
mkdir "$work/root" "$work/parts" "$work/words" && cp -R "$app" "$work/root/Mandy.app" && xattr -cr "$work/root/Mandy.app" || stop "$app cannot be copied"
pkgbuild --quiet --analyze --root "$work/root" "$work/parts.plist" || stop "the app is not understood"
# (Else the installer looks for a Mandy.app anywhere on the Mac, a developer's too, and writes over that; and keeps a newer one.)
# (By plutil, which also says one that is not in the list: macOS 27's pkgbuild writes no BundleIsRelocatable there, and PlistBuddy's Set fails then.)
for one in BundleIsRelocatable BundleIsVersionChecked; do plutil -replace "0.$one" -bool false "$work/parts.plist" || stop "$one cannot be said"; done
pkgbuild --quiet --root "$work/root" --component-plist "$work/parts.plist" --install-location /Applications --identifier "$id.pkg" --version "$version" \
  --min-os-version 26.0 --compression latest "$work/parts/Mandy.pkg" || stop "the app cannot be packed"
cat > "$work/words/welcome.txt" <<'W'
This puts Mandy into the Applications folder of your home folder. It needs no password.

Mandy needs a Mac with Apple silicon, macOS 26 and your own copy of the game.

At the first PLAY it fetches what else it needs and prepares the game's shaders. That takes a while, once.
W
cat > "$work/distribution.xml" <<D
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <title>Mandy</title>
    <welcome file="welcome.txt" mime-type="text/plain"/>
    <options customize="never" require-scripts="false" hostArchitectures="arm64"/>
    <domains enable_anywhere="false" enable_currentUserHome="true" enable_localSystem="false"/>
    <volume-check><allowed-os-versions><os-version min="26.0"/></allowed-os-versions></volume-check>
    <choices-outline><line choice="mandy"/></choices-outline>
    <choice id="mandy" title="Mandy"><pkg-ref id="$id.pkg"/></choice>
    <pkg-ref id="$id.pkg" version="$version">Mandy.pkg</pkg-ref>
</installer-gui-script>
D
productbuild --quiet --distribution "$work/distribution.xml" --package-path "$work/parts" --resources "$work/words" "$work/Mandy.pkg" || stop "the installer cannot be made"
mv "$work/Mandy.pkg" "$out" || stop "$out cannot be written"
echo "$(shasum -a 256 "$out" | cut -c1-64)  $(basename "$out"), $(($(wc -c < "$out") / 1000000)) MB"
