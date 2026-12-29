#!/bin/bash
# Tests of ../parts.sh, with a made-up Wine and made-up images. With MANDY_TEST_GPTK=<Apple's image> the real D3DMetal is put in too.
HERE="$(cd "$(dirname "$0")" && pwd)"; PARTS="$HERE/../parts.sh"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
export MANDY_HOME="$T/a home"
failed=0; n=0
ok() { n=$((n + 1)); if [ "$1" = "$2" ]; then echo "ok    $3"; else failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: %s\n      got:    %s\n' "$3" "$2" "$1"; fi; }
has() { n=$((n + 1)); case "$1" in *"$2"*) echo "ok    $3";; *) failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: ... %s ...\n      got:    %s\n' "$3" "$2" "$1";; esac; }
parts() { said=$(bash "$PARTS" "$@" 2>&1); code=$?; }
image() { hdiutil create -quiet -srcfolder "$1" -volname "$2" -format UDZO "$3" < /dev/null; }
# A made-up Wine that says $2, packed as $1.
wine() {
  rm -rf "$T/w"; mkdir -p "$T/w/wine/bin" "$T/w/wine/lib/wine/x86_64-unix"
  printf '#!/bin/bash\necho %s\n' "$2" > "$T/w/wine/bin/wine"; chmod +x "$T/w/wine/bin/wine"; echo wines > "$T/w/wine/lib/wine/x86_64-unix/ntdll.so"
  tar -C "$T/w" -cJf "$1" wine
}
made_up() {
  local r="$1/redist/lib/external/D3DMetal.framework/Versions/A/Resources"; mkdir -p "$r"
  printf '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>%s</string></dict></plist>' "$2" > "$r/version.plist"
  : > "$1/redist/lib/external/libd3dshared.dylib"; : > "$1/License.rtf"; : > "$1/Acknowledgements.rtf"
}
its="$MANDY_HOME/wine"

parts; ok "$code" 2 "it wants to be told what"
parts wine "$T/none.tar.xz"; has "$said" "is not there" "a Wine that is not there"
wine "$T/one.tar.xz" one; parts wine "$T/one.tar.xz"; ok "$code $("$its/bin/wine")" "0 one" "Wine is unpacked into Mandy's folder"
echo mine > "$its/mark"; parts wine "$T/one.tar.xz"; ok "$code $(cat "$its/mark" 2>/dev/null)" "0 mine" "the same one is left as it is"
wine "$T/two.tar.xz" two; parts wine "$T/two.tar.xz"; ok "$code $("$its/bin/wine") $(ls "$its/mark" 2>/dev/null)" "0 two " "another one takes its place"
echo broken > "$T/bad.tar.xz"; parts wine "$T/bad.tar.xz"; ok "$code $("$its/bin/wine")" "2 two" "one that does not unpack leaves the old one"
rm "$its/bin/wine"; parts wine "$T/two.tar.xz"; ok "$code $("$its/bin/wine")" "0 two" "one that lost its program is made anew"

mkdir "$T/empty" && : > "$T/empty/readme" && image "$T/empty" nothing "$T/empty.dmg"
parts d3dmetal "$T/none.dmg"; has "$said" "is not there" "an image that is not there"
parts d3dmetal "$T/empty.dmg"; has "$said" "no evaluation environment" "an image of something else"
made_up "$T/old" 3.0 && image "$T/old" old "$T/old.dmg"; parts d3dmetal "$T/old.dmg"; has "$said" "3.0, not 4.0b4" "another version"
made_up "$T/new" 4.0b4 && image "$T/new" new "$T/new.dmg"; parts d3dmetal "$T/new.dmg"; has "$said" "not as Apple signed it" "what Apple did not sign"
mkdir -p "$T/p/d3dmetal-4.0b4" && cp -R "$T/new/redist/lib" "$T/p/d3dmetal-4.0b4/lib" && tar -C "$T/p" -cJf "$T/p.tar.xz" d3dmetal-4.0b4
parts d3dmetal "$T/p.tar.xz"; has "$said" "not as Apple signed it" "nor in a package"
ok "$(ls -A "$MANDY_HOME" | tr '\n' ' ')$(ls "$its/lib")" "wine wine" "nothing is left of what failed"
if [ -f "${MANDY_TEST_GPTK:-}" ]; then
  parts d3dmetal "$MANDY_TEST_GPTK"; ok "$code" 0 "Apple's own image"
  signed() { codesign --verify --strict -R='anchor apple' "$its/lib/external/D3DMetal.framework" 2>&1; echo $?; }
  ok "$(signed) $(cat "$its/lib/wine/x86_64-unix/ntdll.so") $(readlink "$its/lib/wine/x86_64-unix/d3d12.so")" "0 wines ../../external/libd3dshared.dylib" "it lies in Wine, whose own files stay"
  ok "$(LC_ALL=C ls "$MANDY_HOME/d3dmetal" | tr '\n' ' ')" "Acknowledgements.rtf License.rtf lib " "and apart, with Apple's licence"
  wine "$T/three.tar.xz" three; parts wine "$T/three.tar.xz"; ok "$code $("$its/bin/wine") $(signed)" "0 three 0" "a new Wine has it at once"
  bash "$HERE/../d3dmetal-package.sh" "$MANDY_TEST_GPTK" "$T/real.tar.xz" > /dev/null; rm -rf "$MANDY_HOME/d3dmetal" "$its/lib/external"
  parts d3dmetal "$T/real.tar.xz"; ok "$code $(signed)" "0 0" "out of the package as well"
fi
ok "$(hdiutil info | grep -c "$T")" 0 "no image stays open"
echo "$n checks, $failed failed"; [ "$failed" = 0 ]
