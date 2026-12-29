#!/bin/bash
# Tests of ../wine-package.sh, with a made-up Wine. With MANDY_TEST_WINE=<a folder with bin/wine> and MANDY_TEST_D3DMETAL=<d3dmetal-package.sh's> a real one is packed too.
HERE="$(cd "$(dirname "$0")" && pwd)"; PACK="$HERE/../wine-package.sh"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
failed=0; n=0
ok() { n=$((n + 1)); if [ "$1" = "$2" ]; then echo "ok    $3"; else failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: %s\n      got:    %s\n' "$3" "$2" "$1"; fi; }
has() { n=$((n + 1)); case "$1" in *"$2"*) echo "ok    $3";; *) failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: ... %s ...\n      got:    %s\n' "$3" "$2" "$1";; esac; }
export HOME="$T/somebody"; mkdir "$HOME"
pack() { said=$(bash "$PACK" "$@" 2>&1); code=$?; }
w="$T/wine-cx"; mkdir -p "$w/bin" "$w/lib/external" "$w/lib/wine/x86_64-unix" "$w/lib/wine/x86_64-windows" "$w/lib/wine/aarch64-windows" "$w/share/wine" "$w/share/man" "$w/include"
cp /usr/bin/true "$w/bin/wine"; cp /usr/bin/true "$w/bin/wineserver"; : > "$w/bin/winegcc"; : > "$w/include/windows.h"; : > "$w/share/man/wine.1"; : > "$w/lib/wine/x86_64-unix/libntdll.a"; : > "$w/lib/wine/aarch64-windows/ntdll.dll"
echo "built in $HOME/src/wine" > "$w/lib/wine/x86_64-unix/ntdll.so"; echo inf > "$w/share/wine/wine.inf"
echo apples > "$w/lib/wine/x86_64-windows/d3d12.dll"; echo apples > "$w/lib/external/libd3dshared.dylib"; ln -s ../../external/libd3dshared.dylib "$w/lib/wine/x86_64-unix/d3d12.so"
mkdir -p "$T/p/d3dmetal-4.0b4/lib/wine/x86_64-windows" "$T/p/d3dmetal-4.0b4/lib/wine/x86_64-unix" "$T/p/d3dmetal-4.0b4/lib/external"
echo apples > "$T/p/d3dmetal-4.0b4/lib/wine/x86_64-windows/d3d12.dll"; ln -s ../../external/libd3dshared.dylib "$T/p/d3dmetal-4.0b4/lib/wine/x86_64-unix/d3d12.so"; echo apples > "$T/p/d3dmetal-4.0b4/lib/external/libd3dshared.dylib"
tar -C "$T/p" -cJf "$T/apples.tar.xz" d3dmetal-4.0b4

pack; ok "$code" 2 "it wants three names"
pack "$T/none" "$T/apples.tar.xz" "$T/wine.tar.xz"; has "$said" "no Wine" "a folder without Wine"
pack "$w" "$T/apples.tar.xz" "$T/wine.tar.xz"; ok "$code" 0 "a Wine is packed"
mkdir "$T/x"; tar -xJf "$T/wine.tar.xz" -C "$T/x"
ok "$(cd "$T/x" && find . \( -type f -o -type l \) | LC_ALL=C sort | tr '\n' ' ')" "./wine/SOURCES.txt ./wine/bin/wine ./wine/bin/wineserver ./wine/lib/wine/x86_64-unix/ntdll.so ./wine/share/wine/wine.inf " "what plays, and nothing of Apple's or for building"
ok "$(grep -rl somebody "$T/x" | wc -l | tr -d ' ')" 0 "nobody's folder is named in it"
ok "$(wc -c < "$T/x/wine/lib/wine/x86_64-unix/ntdll.so")" "$(wc -c < "$w/lib/wine/x86_64-unix/ntdll.so")" "and no byte moved for it"
"$T/x/wine/bin/wine"; ok $? 0 "its programs still run"
echo apples > "$w/lib/wine/x86_64-windows/another-name.dll"; rm "$T/wine.tar.xz"; pack "$w" "$T/apples.tar.xz" "$T/wine.tar.xz"
has "$said" "Apple's" "a file of Apple's under another name stops it"; ok "$(ls "$T"/wine.tar.xz 2>/dev/null)" "" "and nothing is written"
if [ -d "${MANDY_TEST_WINE:-}" ] && [ -f "${MANDY_TEST_D3DMETAL:-}" ]; then
  pack "$MANDY_TEST_WINE" "$MANDY_TEST_D3DMETAL" "${MANDY_TEST_OUT:-$T/real.tar.xz}"; ok "$code" 0 "a real one is packed"; echo "$said"
fi
echo "$n checks, $failed failed"; [ "$failed" = 0 ]
