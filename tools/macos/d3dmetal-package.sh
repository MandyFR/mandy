#!/bin/bash
# Packs Apple's D3DMetal, which a Mac's Mandy runs on, for the launcher to fetch (docs/macos.md, "D3DMetal").
#
#   d3dmetal-package.sh <Game_Porting_Toolkit_4.0_beta_4.dmg> <out.tar.xz>
#
# Out of the image Apple has at https://developer.apple.com/games/game-porting-toolkit/ (the player's or the team's own download: nothing is fetched here): the
# whole of redist/lib as it is, with Apple's licence and acknowledgements. The licence lets the framework and the redistributables be handed on apart from the
# rest for non-commercial purposes only, with every notice (sections 2A and 2C). Nothing of it belongs in the repository or a release.
#
# Only what Apple signed is packed, and only VERSION. The same image gives the same bytes, so that anybody can make it again and compare.
set -u
VERSION=${MANDY_D3DMETAL:-4.0b4}
stop() { echo "d3dmetal-package.sh: $1" >&2; exit 2; }
[ $# = 2 ] || stop "wants Apple's image and the package's name"
image=$1; out=$2
[ -f "$image" ] || stop "$image is not there"
case "$out" in *.tar.xz) ;; *) stop "$out is no .tar.xz";; esac
[ ! -e "$out" ] || stop "$out is there already"

work=$(mktemp -d); mounts=()
clean() { for m in ${mounts[@]+"${mounts[@]}"}; do hdiutil detach -quiet "$m" 2>/dev/null || hdiutil detach -force -quiet "$m" 2>/dev/null; done; rm -rf "$work"; }
trap clean EXIT
# Opens image $1, and says in $from where. (One that somebody has open already is read there, and stays open.)
open_image() {
  from=$work/$2; mkdir -p "$from"
  if hdiutil attach -quiet -nobrowse -readonly -noautoopen -mountpoint "$from" "$1" < /dev/null; then mounts=("$from" ${mounts[@]+"${mounts[@]}"}); return; fi
  local file; file=$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")
  from=$(hdiutil info | awk -v file="$file" '/^image-path/ { sub(/^image-path *: /, ""); its = ($0 == file || "/private" $0 == file || $0 == "/private" file) } its && /\t\// { sub(/^.*\t/, ""); print; exit }')
  [ -n "$from" ] && [ -d "$from" ] || stop "$1 does not open"
}

# The toolkit's image has the evaluation environment's in it. (Either will do.)
open_image "$image" outer
if [ ! -d "$from/redist/lib" ]; then
  inner=$(find "$from" -maxdepth 2 -name 'Evaluation environment*.dmg' | head -1)
  [ -n "$inner" ] || stop "$image has no evaluation environment in it"
  open_image "$inner" inner
fi
metal=$from/redist/lib/external/D3DMetal.framework
[ -d "$metal" ] || stop "$image has no redist/lib/external/D3DMetal.framework"
is=$(plutil -extract CFBundleShortVersionString raw "$metal/Versions/A/Resources/version.plist" 2>/dev/null)
[ "$is" = "$VERSION" ] || stop "that is D3DMetal ${is:-of no version}, not $VERSION"
for signed in "$metal" "$from/redist/lib/external/CrossArchitecture.framework" "$from/redist/lib/external/libd3dshared.dylib"; do
  codesign --verify --strict -R='anchor apple' "$signed" 2>/dev/null || stop "$(basename "$signed") is not as Apple signed it"
done
for said in License.rtf Acknowledgements.rtf; do [ -f "$from/$said" ] || stop "$image has no $said"; done

pack=$work/pack/d3dmetal-$VERSION; mkdir -p "$pack"
cp -R "$from/redist/lib" "$pack/lib" && cp "$from/License.rtf" "$from/Acknowledgements.rtf" "$pack/" || stop "it cannot be copied"
# The same bytes each time: one owner, one time, one order.
xattr -cr "$pack"; chmod -R u=rwX,go=rX "$pack"; find "$pack" -exec touch -h -t 202601010000 {} +
(cd "$work/pack" && find "d3dmetal-$VERSION" \( -type f -o -type l \) | LC_ALL=C sort > "$work/list" &&
  packed() { TZ=UTC /usr/bin/tar --no-xattrs --no-mac-metadata --format ustar --uid 0 --gid 0 --uname '' --gname '' "$@" -T "$work/list"; } &&
  packed -cf "$work/pack.tar" && packed --options xz:compression-level=9 -cJf "$work/pack.tar.xz") || stop "it cannot be packed"
cp "$work/pack.tar.xz" "$out.part" && mv "$out.part" "$out" || stop "$out cannot be written"
echo "$(shasum -a 256 "$out" | cut -c1-64)  $(basename "$out")"
# (Another macOS may press it otherwise. This is what it holds.)
echo "$(shasum -a 256 "$work/pack.tar" | cut -c1-64)  the same before xz"
