#!/bin/bash
# Packs CrossOver's Wine for the Mac's app, without anything of Apple's (docs/macos.md, "What is given out").
#
#   wine-package.sh <wine-cx, as WinMac's tools/macos/build-crossover-wine.sh builds it> <d3dmetal-package.sh's package> <wine.tar.xz>
#
# Apple's package is only read: what it has is left out here, by name, and nothing is written if a file of its is left by its bytes. What only builds programs goes as
# well, with debug data and the name of whoever built it. How that is done is sahib453/WinMac's (tools/macos/package-engine.sh, GPL-3.0-or-later; docs/macos.md).
set -u
stop() { echo "wine-package.sh: $1" >&2; exit 2; }
[ $# = 3 ] || stop "wants Wine's folder, Apple's package and the name of what it makes"
wine=${1%/}; apples=$2; out=$3
[ -x "$wine/bin/wine" ] || stop "there is no Wine in $wine"
[ -f "$apples" ] || stop "$apples is not there"
[ ! -e "$out" ] || stop "$out is there already"
strip=${LLVM_STRIP:-$(command -v llvm-strip || ls /opt/homebrew/opt/llvm/bin/llvm-strip 2>/dev/null)}

work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
mkdir -p "$work/apple" "$work/wine/bin" "$work/wine/lib"
tar -xJf "$apples" -C "$work/apple" --strip-components 1 || stop "$apples cannot be unpacked"
(cd "$work/apple/lib/wine" && find . \( -type f -o -type l \) | sed 's|^\./|/|') > "$work/names" || stop "$apples has no lib/wine"

cp "$wine/bin/wine" "$wine/bin/wineserver" "$work/wine/bin/" || stop "Wine's programs cannot be copied"
find "$wine/lib" -maxdepth 1 -name '*.dylib' -exec cp -P {} "$work/wine/lib/" \;
rsync -a --exclude-from="$work/names" --exclude='aarch64-*' --exclude='*.a' --exclude='wine.unsigned' "$wine/lib/wine/" "$work/wine/lib/wine/" &&
  rsync -a --exclude='/man' "$wine/share/" "$work/wine/share/" || stop "Wine cannot be copied"

# Each with its licence, and where its source is. (WinMac's build leaves what it built from beside the Wine it made.)
built=$(cd "$wine/.." && pwd)
: > "$work/libraries"
licences() { # <name> <the folder of its source> <file>...
  local to="$work/wine/licenses/$1" from=$2 one; shift 2; mkdir -p "$to"
  for one in "$@"; do cp "$from/$one" "$to/" 2>/dev/null || stop "$from/$one is not there, and nothing is handed on without its licence"; done
}
library() { # <name> <its source, but for the version> <what that ends with> <file>...
  local name=$1 at=$2 end=$3 from; shift 3
  from=$(ls -d "$built/deps-build/$name-"* 2>/dev/null | tail -1); from=${from:-$built/deps-build/$name}
  licences "$name" "$from" "$@"
  at=${at//VERSION/${from##*/$name-}}; printf '%s:\n  %s/%s%s\n' "$name" "$at" "${from##*/}" "$end" >> "$work/libraries"
}
licences wine "$built/crossover/sources/wine" LICENSE COPYING.LIB
# (Our own patch goes with it: a Wine built without it breaks its heap now and then. docs/macos.md, `make-pack`.)
grep -q "its neighbour's are its own" "$built/crossover/sources/wine/dlls/ntdll/heap.c" || stop "Wine was built without patches/ntdll-heap-group-flag.patch"
licences wine "$(cd "$(dirname "$0")" && pwd)/patches" ntdll-heap-group-flag.patch
library gmp https://ftp.gnu.org/gnu/gmp .tar.xz COPYING.LESSERv3 COPYINGv2 COPYINGv3
library nettle https://ftp.gnu.org/gnu/nettle .tar.gz COPYING.LESSERv3 COPYINGv2 COPYINGv3
library gnutls https://www.gnupg.org/ftp/gcrypt/gnutls/v3.8 .tar.xz COPYING.LESSERv2
library freetype https://download.savannah.gnu.org/releases/freetype .tar.xz LICENSE.TXT docs/FTL.TXT
library SDL2 https://github.com/libsdl-org/SDL/releases/download/release-VERSION .tar.gz LICENSE.txt

# Windows' own programs without their debug data.
if [ -n "$strip" ]; then find "$work/wine/lib/wine" -type f \( -name '*.dll' -o -name '*.exe' -o -name '*.drv' -o -name '*.sys' \) -print0 | xargs -0 -n 20 -P 6 "$strip" --strip-debug 2>/dev/null; fi
# Libraries find each other wherever the folder is.
for lib in "$work"/wine/lib/*.dylib; do
  [ -f "$lib" ] && [ ! -L "$lib" ] || continue
  install_name_tool -id "@rpath/${lib##*/}" "$lib" 2>/dev/null
  otool -L "$lib" | awk 'NR > 1 { print $1 }' | grep "^$HOME/" | while IFS= read -r ref; do install_name_tool -change "$ref" "@loader_path/${ref##*/}" "$lib" 2>/dev/null; done
done
# Wine has the folders it was built in, and needs them: how its bin and lib lie to each other tells it where its files are. So only the front of them goes, for as many bytes.
python3 -I - "$work/wine" "$HOME" <<'P' || stop "the names in it cannot be taken out"
import os, subprocess, sys
top, home = sys.argv[1], sys.argv[2].encode()
stand_in = b'/mandy'.ljust(len(home), b'_')[:len(home)]
for folder, _, files in os.walk(top):
    for name in files:
        path = os.path.join(folder, name)
        if os.path.islink(path):
            continue
        with open(path, 'rb') as f:
            mach = f.read(4) in (b'\xcf\xfa\xed\xfe', b'\xca\xfe\xba\xbe')
        if mach:
            subprocess.run(['strip', '-S', path], stderr=subprocess.DEVNULL)
        with open(path, 'rb') as f:
            data = f.read()
        new = data.replace(home, stand_in)
        if new != data:
            mode = os.stat(path).st_mode
            with open(path, 'wb') as f:
                f.write(new)
            os.chmod(path, mode)
        if mach:
            subprocess.run(['codesign', '-f', '-s', '-', path], check=True, stderr=subprocess.DEVNULL)
P
[ -z "$(grep -rlaF "$HOME" "$work/wine")" ] || stop "$HOME is still named in it"

sums() { (cd "$1" && find . -type f -size +0 -exec shasum -a 256 {} +) | cut -c1-64 | LC_ALL=C sort -u; }
sums "$work/apple/lib" > "$work/apples"; sums "$work/wine" > "$work/ours"
[ -z "$(LC_ALL=C comm -12 "$work/apples" "$work/ours")" ] && [ -z "$(find "$work/wine" -iname '*D3DMetal*' -o -iname '*metalirconverter*' -o -iname 'libdxcompiler*' -o -name external)" ] || stop "a file of Apple's is left in it"

cat > "$work/wine/SOURCES.txt" <<T
Wine (LGPL-2.1-or-later), as CodeWeavers have it in CrossOver ${CROSSOVER_VERSION:-26.3.0}:
  https://media.codeweavers.com/pub/crossover/source/crossover-sources-${CROSSOVER_VERSION:-26.3.0}.tar.gz
with the patches of https://github.com/sahib453/WinMac (tools/macos/patches), built by its tools/macos/build-crossover-wine.sh.
Mandy's own patch on top of them is in the folder licenses/wine: ntdll-heap-group-flag.patch (dlls/ntdll/heap.c, a mark of the small blocks' heap set under its lock).
The libraries beside it are built by its tools/macos/build-deps.sh. Each may be replaced:
$(cat "$work/libraries")
The licences of all of them are in the folder licenses. Nothing of Apple's is in here.
T
chmod -R u=rwX,go=rX "$work/wine"; xattr -cr "$work/wine"; find "$work/wine" -exec touch -h -t 202601010000 {} +
(cd "$work" && find wine \( -type f -o -type l \) | LC_ALL=C sort > "$work/list" &&
  TZ=UTC /usr/bin/tar --no-xattrs --no-mac-metadata --format ustar --uid 0 --gid 0 --uname '' --gname '' --options xz:compression-level=9,xz:threads=0 -cJf "$work/wine.tar.xz" -T "$work/list") || stop "it cannot be packed"
cp "$work/wine.tar.xz" "$out.part" && mv "$out.part" "$out" || stop "$out cannot be written"
echo "$(shasum -a 256 "$out" | cut -c1-64)  $(basename "$out"), $(($(wc -c < "$out") / 1000000)) MB, $(du -sm "$work/wine" | cut -f1) MiB unpacked"
