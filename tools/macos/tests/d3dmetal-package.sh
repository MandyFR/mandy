#!/bin/bash
# Tests of ../d3dmetal-package.sh, with made-up images. With MANDY_TEST_GPTK=<Apple's image> the real one is packed too.
HERE="$(cd "$(dirname "$0")" && pwd)"; PACK="$HERE/../d3dmetal-package.sh"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
failed=0; n=0
ok() { n=$((n + 1)); if [ "$1" = "$2" ]; then echo "ok    $3"; else failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: %s\n      got:    %s\n' "$3" "$2" "$1"; fi; }
has() { n=$((n + 1)); case "$1" in *"$2"*) echo "ok    $3";; *) failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: ... %s ...\n      got:    %s\n' "$3" "$2" "$1";; esac; }
pack() { said=$(bash "$PACK" "$@" 2>&1); code=$?; }
image() { hdiutil create -quiet -srcfolder "$1" -volname "$2" -format UDZO "$3" < /dev/null; }
# A made-up environment of version $2 in folder $1.
made_up() {
  local r="$1/redist/lib/external/D3DMetal.framework/Versions/A/Resources"; mkdir -p "$r"
  printf '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>%s</string></dict></plist>' "$2" > "$r/version.plist"
  : > "$1/redist/lib/external/libd3dshared.dylib"; : > "$1/License.rtf"; : > "$1/Acknowledgements.rtf"
}

pack; ok "$code" 2 "it wants two names"
pack "$T/none.dmg" "$T/a.tar.xz"; ok "$code" 2 "an image that is not there"
mkdir "$T/empty" && : > "$T/empty/readme" && image "$T/empty" nothing "$T/empty.dmg"
pack "$T/empty.dmg" "$T/a.zip"; has "$said" "no .tar.xz" "what it makes is a .tar.xz"
: > "$T/there.tar.xz"; pack "$T/empty.dmg" "$T/there.tar.xz"; has "$said" "there already" "nothing is written over"
pack "$T/empty.dmg" "$T/a.tar.xz"; has "$said" "no evaluation environment" "an image of something else"
made_up "$T/old" 3.0 && image "$T/old" old "$T/old.dmg"; pack "$T/old.dmg" "$T/a.tar.xz"; has "$said" "3.0, not 4.0b4" "another version"
# Somebody has the image open: it is read where it is, and stays open.
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$T/open" "$T/old.dmg" < /dev/null; pack "$T/old.dmg" "$T/a.tar.xz"; has "$said" "3.0, not 4.0b4" "an image that is open already"
ok "$([ -d "$T/open/redist" ] && echo yes)" yes "and it stays open"; hdiutil detach -quiet "$T/open"
made_up "$T/new" 4.0b4 && image "$T/new" new "$T/new.dmg"; pack "$T/new.dmg" "$T/a.tar.xz"; has "$said" "not as Apple signed it" "what Apple did not sign"
ok "$(ls "$T"/a.* 2>/dev/null)" "" "nothing is left of what failed"
if [ -f "${MANDY_TEST_GPTK:-}" ]; then
  pack "$MANDY_TEST_GPTK" "$T/one.tar.xz"; ok "$code" 0 "Apple's is packed"; first=$said
  sleep 2; pack "$MANDY_TEST_GPTK" "$T/two.tar.xz"
  ok "$(cmp "$T/one.tar.xz" "$T/two.tar.xz" && echo same)" same "the same bytes each time"
  mkdir "$T/x"; tar -xJf "$T/one.tar.xz" -C "$T/x"
  ok "$(LC_ALL=C ls "$T/x/d3dmetal-4.0b4" | tr '\n' ' ')" "Acknowledgements.rtf License.rtf lib " "with Apple's licence and acknowledgements"
  ok "$(codesign --verify --strict -R='anchor apple' "$T/x/d3dmetal-4.0b4/lib/external/D3DMetal.framework" 2>&1; echo $?)" 0 "it is as Apple signed it once it is unpacked"
  ok "$(readlink "$T/x/d3dmetal-4.0b4/lib/wine/x86_64-unix/d3d12.so")" ../../external/libd3dshared.dylib "its links are links"
  ok "$(tar -tvJf "$T/one.tar.xz" | awk '{print $3 $4}' | sort -u)" 00 "nobody's name is in it"
fi
ok "$(hdiutil info | grep -c "$T")" 0 "no image stays open"
echo "$n checks, $failed failed"; [ "$failed" = 0 ]
