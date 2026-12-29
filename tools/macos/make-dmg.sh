#!/bin/bash
# Puts Mandy.app, made with `make-app.sh --whole`, into a disk image to give out: the player drags it into Applications.
#   make-dmg.sh <Mandy.app> <Mandy.dmg>
# The window it opens in is laid out beforehand (dmg/: the picture, and what the Finder wrote down of the places, layout.sh).
# It looks once more that nothing of Apple's or the game's is in it.
set -u
HERE="$(cd "$(dirname "$0")" && pwd)"
stop() { echo "make-dmg.sh: $1" >&2; exit 2; }
. "$HERE/given-out.sh"
[ $# = 2 ] || stop "wants the app and the image's name"
app=${1%/}; out=$2
case "$out" in *.dmg) ;; *) stop "$out is no .dmg";; esac
[ ! -e "$out" ] || stop "$out is there already"
given_out "$app"

work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
mkdir "$work/disk" && cp -cR "$app" "$work/disk/Mandy.app" 2>/dev/null || { rm -rf "$work/disk/Mandy.app"; cp -R "$app" "$work/disk/Mandy.app"; } || stop "$app cannot be copied"
ln -s /Applications "$work/disk/Applications"; xattr -cr "$work/disk/Mandy.app"
mkdir "$work/disk/.background" && cp "$HERE/dmg/background.jpg" "$work/disk/.background/" && cp "$HERE/dmg/DS_Store" "$work/disk/.DS_Store" || stop "the window's layout is missing (dmg/)"
hdiutil create -quiet -srcfolder "$work/disk" -volname Mandy -fs HFS+ -format ULMO "$work/Mandy.dmg" < /dev/null || stop "the image cannot be made"
mv "$work/Mandy.dmg" "$out" || stop "$out cannot be written"
echo "$(shasum -a 256 "$out" | cut -c1-64)  $(basename "$out"), $(($(wc -c < "$out") / 1000000)) MB"
