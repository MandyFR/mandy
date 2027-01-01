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
src() { mkdir -p "$T/$1"; for one in ${@:2}; do mkdir -p "$(dirname "$T/$1/$one")"; echo "$1/$one" > "$T/$1/$one"; done; }
src crossover/sources/wine LICENSE COPYING.LIB dlls/ntdll/heap.c; echo "/* its neighbour's are its own */" > "$T/crossover/sources/wine/dlls/ntdll/heap.c"; src deps-build/gmp-6.3.0 COPYING.LESSERv3 COPYINGv2 COPYINGv3; src deps-build/nettle-3.10 COPYING.LESSERv3 COPYINGv2 COPYINGv3
src deps-build/gnutls-3.8.13 COPYING.LESSERv2; src deps-build/freetype-2.14.3 LICENSE.TXT docs/FTL.TXT; src deps-build/SDL2-2.32.10 LICENSE.txt
mkdir -p "$T/p/d3dmetal-4.0b4/lib/wine/x86_64-windows" "$T/p/d3dmetal-4.0b4/lib/wine/x86_64-unix" "$T/p/d3dmetal-4.0b4/lib/external"
echo apples > "$T/p/d3dmetal-4.0b4/lib/wine/x86_64-windows/d3d12.dll"; ln -s ../../external/libd3dshared.dylib "$T/p/d3dmetal-4.0b4/lib/wine/x86_64-unix/d3d12.so"; echo apples > "$T/p/d3dmetal-4.0b4/lib/external/libd3dshared.dylib"
tar -C "$T/p" -cJf "$T/apples.tar.xz" d3dmetal-4.0b4

pack; ok "$code" 2 "it wants three names"
pack "$T/none" "$T/apples.tar.xz" "$T/wine.tar.xz"; has "$said" "no Wine" "a folder without Wine"
pack "$w" "$T/apples.tar.xz" "$T/wine.tar.xz"; ok "$code" 0 "a Wine is packed"
mkdir "$T/x"; tar -xJf "$T/wine.tar.xz" -C "$T/x"
ok "$(cd "$T/x" && find . \( -type f -o -type l \) | grep -v /licenses/ | LC_ALL=C sort | tr '\n' ' ')" "./wine/SOURCES.txt ./wine/bin/wine ./wine/bin/wineserver ./wine/lib/wine/x86_64-unix/ntdll.so ./wine/share/wine/wine.inf " "what plays, and nothing of Apple's or for building"
ok "$(cd "$T/x/wine/licenses" && find . -type f | LC_ALL=C sort | tr '\n' ' ')" "./SDL2/LICENSE.txt ./freetype/FTL.TXT ./freetype/LICENSE.TXT ./gmp/COPYING.LESSERv3 ./gmp/COPYINGv2 ./gmp/COPYINGv3 ./gnutls/COPYING.LESSERv2 ./nettle/COPYING.LESSERv3 ./nettle/COPYINGv2 ./nettle/COPYINGv3 ./wine/COPYING.LIB ./wine/LICENSE ./wine/ntdll-heap-group-flag.patch " "each with its licence, and our patch of Wine"
ok "$(grep -c '^  https://' "$T/x/wine/SOURCES.txt")" 6 "and with where its source is"
has "$(cat "$T/x/wine/SOURCES.txt")" "https://ftp.gnu.org/gnu/nettle/nettle-3.10.tar.gz" "by the version that was built"
ok "$(grep -rl somebody "$T/x" | wc -l | tr -d ' ')" 0 "nobody's folder is named in it"
ok "$(wc -c < "$T/x/wine/lib/wine/x86_64-unix/ntdll.so")" "$(wc -c < "$w/lib/wine/x86_64-unix/ntdll.so")" "and no byte moved for it"
"$T/x/wine/bin/wine"; ok $? 0 "its programs still run"
mv "$T/crossover/sources/wine/COPYING.LIB" "$T/kept"; rm "$T/wine.tar.xz"; pack "$w" "$T/apples.tar.xz" "$T/wine.tar.xz"
has "$said" "without its licence" "nothing is handed on without its licence"; ok "$(ls "$T"/wine.tar.xz 2>/dev/null)" "" "and nothing is written"; mv "$T/kept" "$T/crossover/sources/wine/COPYING.LIB"
echo no > "$T/crossover/sources/wine/dlls/ntdll/heap.c"; pack "$w" "$T/apples.tar.xz" "$T/wine.tar.xz"
has "$said" "ntdll-heap-group-flag.patch" "a Wine built without our patch is not handed on"; ok "$(ls "$T"/wine.tar.xz 2>/dev/null)" "" "and nothing is written"; echo "its neighbour's are its own" > "$T/crossover/sources/wine/dlls/ntdll/heap.c"
echo apples > "$w/lib/wine/x86_64-windows/another-name.dll"; pack "$w" "$T/apples.tar.xz" "$T/wine.tar.xz"
has "$said" "Apple's" "a file of Apple's under another name stops it"; ok "$(ls "$T"/wine.tar.xz 2>/dev/null)" "" "and nothing is written"
if [ -d "${MANDY_TEST_WINE:-}" ] && [ -f "${MANDY_TEST_D3DMETAL:-}" ]; then
  pack "$MANDY_TEST_WINE" "$MANDY_TEST_D3DMETAL" "${MANDY_TEST_OUT:-$T/real.tar.xz}"; ok "$code" 0 "a real one is packed"; echo "$said"
fi
echo "$n checks, $failed failed"; [ "$failed" = 0 ]
