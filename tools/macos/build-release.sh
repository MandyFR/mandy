#!/bin/bash
# Builds what is given out for Macs: Mandy's program, the launcher and Mandy.app with all of it, in an installer
# (docs/macos.md, "What is given out").
#
#   build-release.sh --wine <wine-package.sh's wine.tar.xz> --from <a release's folder: what is not built here> [--places <file>] <Mandy.pkg>
#
# It builds in target/macos-release, apart from a developer's builds, and names nobody's folders in what it makes (make-app.sh looks). --places: where the launcher
# looks for updates and counts who is in game (MANDY_BOOK_PLACES, launcher/src-tauri/build.rs); without it knows of none.
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"; ROOT="$(cd "$HERE/../.." && pwd)"
stop() { echo "build-release.sh: $1" >&2; exit 2; }
wine=; from=; places=; out=
while [ $# -gt 0 ]; do
  case "$1" in --wine) wine=$2; shift 2;; --from) from=${2%/}; shift 2;; --places) places=$2; shift 2;; -*) stop "what is $1?";; *) out=$1; shift;; esac
done
[ -f "$wine" ] || stop "--wine names no wine.tar.xz"
[ -f "$from/pipeline-recipes.bin" ] && [ -d "$from/shader-replace" ] || stop "--from names no release's folder"
case "$out" in *.pkg) ;; *) stop "wants the name of a .pkg";; esac
[ ! -e "$out" ] || stop "$out is there already"

export PATH="/opt/homebrew/opt/rustup/bin:/opt/homebrew/bin:$PATH" CARGO_TARGET_DIR="$ROOT/target/macos-release"
[ -z "$places" ] || export MANDY_BOOK_PLACES="$(cd "$(dirname "$places")" && pwd)/$(basename "$places")"
target=x86_64-pc-windows-gnullvm
# (What the native engine's log calls its build: the commit, as scripts/build_native.ps1 has it for Windows. Without it a player's log says "dev".)
export LEONIDA_NATIVE_BUILD_ID="$(git -C "$ROOT" rev-parse --short=12 HEAD)"
# (Panics and assertions have the names of source files in them.)
named="$ROOT=mandy ${CARGO_HOME:-$HOME/.cargo}=cargo $(rustc --print sysroot)=rust $HOME=home"
flags=; c=; for one in $named; do flags="$flags --remap-path-prefix=$one"; c="$c -ffile-prefix-map=$one"; done
export DXC="${DXC:-$HERE/dxc-wine.sh}" RUSTFLAGS="$flags" CFLAGS="$c" CXXFLAGS="$c" CARGO_PROFILE_RELEASE_DEBUG=false CARGO_PROFILE_RELEASE_STRIP=symbols
(cd "$ROOT" && cargo build --release --locked -p leonida --target $target)
(cd "$ROOT/native" && cargo build --release --locked -p leonida-native -p leonida-native-pack --target $target)
(cd "$ROOT/launcher" && { [ -d node_modules ] || pnpm install --frozen-lockfile; } && pnpm build && cd src-tauri && cargo build --release --locked)

work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
program=$work/program; mkdir -p "$program/native"
for one in LICENSE licenses pipeline-recipes.bin shader-replace msvcp140.dll vcruntime140.dll vcruntime140_1.dll; do cp -R "$from/$one" "$program/"; done
cp -R "$from/native/D3D12" "$program/native/"
built=$CARGO_TARGET_DIR/$target/release
cp "$built/leonida.exe" "$program/"; cp "$built/leonida-native.exe" "$built/leonida_native.dll" "$built/make-pack.exe" "$program/native/"
# (Two crates have the folder they were built in as a value, to keep a game's files out of it: no flag changes that one. As many bytes, as in wine-package.sh.)
python3 -I - "$HOME" "$program/leonida.exe" "$program"/native/*.exe "$program"/native/*.dll <<'P'
import sys
home = sys.argv[1].encode()
for path in sys.argv[2:]:
    with open(path, 'rb') as f:
        data = f.read()
    new = data.replace(home, b'/mandy'.ljust(len(home), b'_')[:len(home)])
    if new != data:
        with open(path, 'wb') as f:
            f.write(new)
P
bash "$HERE/make-app.sh" --program "$program" --launcher "$CARGO_TARGET_DIR/release/leonida-launcher" --whole "$wine" "$work/Mandy.app"
bash "$HERE/make-pkg.sh" "$work/Mandy.app" "$out"
