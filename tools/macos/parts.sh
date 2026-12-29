#!/bin/bash
# Puts what a Mac's Mandy runs on into the player's own folder, for the launcher (docs/macos.md). An app that writes into itself would no longer be as it was signed.
#
#   parts.sh wine <wine.tar.xz>        CrossOver's Wine as the app brings it, into MANDY_HOME/wine. Nothing if it is that one already.
#   parts.sh d3dmetal <image|package>  Apple's D3DMetal, into MANDY_HOME/d3dmetal and that Wine: out of the Game Porting Toolkit's image as Apple gives it to the player, or
#                                      out of what d3dmetal-package.sh made of one.
#
# It ends with 2 and says why, and then all is as it was. Only what Apple signed is taken, and only VERSION.
set -u
VERSION=${MANDY_D3DMETAL:-4.0b4}
MANDY_HOME="${MANDY_HOME:-$HOME/Library/Application Support/Mandy}"
wine=$MANDY_HOME/wine; metal=$MANDY_HOME/d3dmetal
stop() { echo "Mandy: $1" >&2; exit 2; }
[ $# = 2 ] || stop "parts.sh wants to be told wine or d3dmetal, and a file"
[ -f "$2" ] || stop "$2 is not there"
mkdir -p "$MANDY_HOME" || stop "$MANDY_HOME cannot be made"

work=$(mktemp -d "$MANDY_HOME/.parts-XXXXXX") || stop "$MANDY_HOME cannot be written to"; mounts=()
clean() { for m in ${mounts[@]+"${mounts[@]}"}; do hdiutil detach -quiet "$m" 2>/dev/null || hdiutil detach -force -quiet "$m" 2>/dev/null; done; rm -rf "$work"; }
trap clean EXIT
# Folder $1 comes to stand at $2, whatever stood there.
put() {
  if [ -e "$2" ]; then mv "$2" "$work/before" || stop "$2 is in use"; fi
  mv "$1" "$2" || { [ ! -e "$work/before" ] || mv "$work/before" "$2"; stop "$2 cannot be written"; }
  rm -rf "$work/before"
}
# Apple's files of folder $1 over those of the Wine in $2. (Clones: they take no room of their own.)
into() { cp -cR "$1/lib/." "$2/lib/" 2>/dev/null || cp -R "$1/lib/." "$2/lib/" || stop "D3DMetal cannot be put into Wine"; }

if [ "$1" = wine ]; then
  is=$(shasum -a 256 "$2" | cut -c1-64)
  [ -x "$wine/bin/wine" ] && [ "$(cat "$wine/.is" 2>/dev/null)" = "$is" ] && exit 0
  tar -xJf "$2" -C "$work" 2>/dev/null && [ -x "$work/wine/bin/wine" ] || stop "Wine cannot be unpacked from $2"
  [ ! -d "$metal/lib" ] || into "$metal" "$work/wine"
  echo "$is" > "$work/wine/.is"
  put "$work/wine" "$wine"; exit 0
fi
[ "$1" = d3dmetal ] || stop "parts.sh knows no $1"

# Opens image $1, and says in $from where. (One that somebody has open already is read there, and stays open.)
open_image() {
  from=$work/$2; mkdir -p "$from"
  if hdiutil attach -quiet -nobrowse -readonly -noautoopen -mountpoint "$from" "$1" < /dev/null; then mounts=("$from" ${mounts[@]+"${mounts[@]}"}); return; fi
  local file; file=$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")
  from=$(hdiutil info | awk -v file="$file" '/^image-path/ { sub(/^image-path *: /, ""); its = ($0 == file || "/private" $0 == file || $0 == "/private" file) } its && /\t\// { sub(/^.*\t/, ""); print; exit }')
  [ -n "$from" ] && [ -d "$from" ] || stop "$1 does not open"
}
case "$2" in
  *.tar.xz)
    tar -xJf "$2" -C "$work" 2>/dev/null || stop "$2 cannot be unpacked"
    from=$work/d3dmetal-$VERSION; lib=$from/lib;;
  *)
    open_image "$2" outer
    if [ ! -d "$from/redist/lib" ]; then
      inner=$(find "$from" -maxdepth 2 -name 'Evaluation environment*.dmg' | head -1)
      [ -n "$inner" ] || stop "$2 has no evaluation environment in it: it is not Apple's Game Porting Toolkit"
      open_image "$inner" inner
    fi
    lib=$from/redist/lib;;
esac
framework=$lib/external/D3DMetal.framework
[ -d "$framework" ] || stop "$2 has no D3DMetal in it"
is=$(plutil -extract CFBundleShortVersionString raw "$framework/Versions/A/Resources/version.plist" 2>/dev/null)
[ "$is" = "$VERSION" ] || stop "that is D3DMetal ${is:-of no version}, not $VERSION"
# (Copied first and looked at then: what is put there is what was looked at.)
new=$work/d3dmetal; mkdir "$new" && cp -R "$lib" "$new/lib" || stop "D3DMetal cannot be copied"
for said in License.rtf Acknowledgements.rtf; do [ ! -f "$from/$said" ] || cp "$from/$said" "$new/"; done
chmod -R u+rwX "$new"; xattr -cr "$new"
for signed in "$new/lib/external/D3DMetal.framework" "$new/lib/external/CrossArchitecture.framework" "$new/lib/external/libd3dshared.dylib"; do
  codesign --verify --strict -R='anchor apple' "$signed" 2>/dev/null || stop "$(basename "$signed") is not as Apple signed it"
done
[ ! -d "$wine/lib" ] || into "$new" "$wine"
put "$new" "$metal"
