#!/usr/bin/env bash
# Builds Mandy's release files for Linux, with what make-release.ps1 puts in mandy-win64.zip (the launcher is Linux's):
#   mandy-linux64.tar.gz         unpack it in a folder of its own and run Mandy, as with the zip
#   mandy_<version>_amd64.deb    Debian, Ubuntu, Mint
#   mandy-<version>-1.x86_64.rpm         Fedora, openSUSE (made where rpmbuild is)
#   mandy-<version>-1-x86_64.pkg.tar.zst Arch and its like (made where makepkg is)
#   bc250-directmesh-1.4.tar.gz  the driver the launcher offers on an ASRock BC-250 alone (--bc250-driver)
#   SHA256SUMS.txt               their SHA-256
# A package has the release files in /usr/share/mandy; the launcher offers to install them in ~/Mandy (selfinstall.rs).
#
# make-release-linux.sh --launcher <Mandy> --leonida <leonida.exe> --recipes <pipeline-recipes.bin>
#   --shader-replace <folder> --shader-pack <all.bin, as pack.mjs presses that folder> --runtime <folder with the three DLLs>
#   --out <folder> [--version <x.y.z>]
#   [--native <folder with the native engine's programs, as scripts/build_native.ps1 leaves them>]
#   [--bc250-driver <bc250-directmesh-1.4.tar.gz, as tools/bc250-driver/build.sh makes it>]
#
# The launcher must be built on the oldest system it is for: it needs that system's glibc or a newer one.
set -euo pipefail
# Whatever the one who makes them has set: every user reads what a package installs.
umask 022

die() { echo "make-release-linux: $*" >&2; exit 1; }
here=$(cd "$(dirname "$(readlink -f "$0")")" && pwd); launcher_dir=$(dirname "$here"); repo=$(dirname "$launcher_dir")
version=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$launcher_dir/src-tauri/tauri.conf.json")
declare -A in=()
while [ $# -gt 0 ]; do
  case $1 in
    --launcher | --leonida | --recipes | --shader-replace | --shader-pack | --runtime | --out | --native | --bc250-driver) in[${1#--}]=$(realpath -m "${2:?$1}") ;;
    --version) version=${2:?} ;;
    *) die "unknown option $1" ;;
  esac
  shift 2
done
for key in launcher leonida recipes shader-replace shader-pack runtime out; do [ -n "${in[$key]:-}" ] || die "--$key is missing"; done
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(\+[0-9A-Za-z.]+)?$ ]] || die "not a version: $version"
[ "$(head -c4 "${in[launcher]}" | tail -c3)" = ELF ] || die "not a Linux launcher: ${in[launcher]}"
[ "$(head -c2 "${in[leonida]}")" = MZ ] || die "not a Windows program: ${in[leonida]}"
if [ -n "${in[bc250-driver]:-}" ]; then
  # The launcher takes that one file and no other, whoever built it.
  wanted=$(sed -n 's/^const SHA256: &str = "\([0-9a-f]\{64\}\)";$/\1/p' "$launcher_dir/src-tauri/src/bc250.rs")
  echo "$wanted  ${in[bc250-driver]}" | sha256sum -c --quiet - || die "not the driver bc250.rs names: ${in[bc250-driver]}"
fi
[ -f "${in[shader-replace]}/shadow-atlas-layout" ] || die "no shadow-atlas-layout mark in ${in[shader-replace]}: not a build of this tree"
[ "$(head -c8 "${in[shader-pack]}")" = MANDYBR1 ] || die "not made by pack.mjs: ${in[shader-pack]}"
[ -z "$(find "${in[shader-replace]}" -type f ! -name '*.part' -newer "${in[shader-pack]}" -print -quit)" ] ||
  die "${in[shader-replace]} has files newer than ${in[shader-pack]}: press it again"

work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
files=$work/mandy-linux64; mkdir -p "$files/licenses" "${in[out]}"
put() { [ -s "$1" ] || die "missing or empty: $1"; install -m644 "$1" "$files/$2"; }
put "${in[leonida]}" leonida.exe
put "${in[recipes]}" pipeline-recipes.bin
for dll in vcruntime140.dll vcruntime140_1.dll msvcp140.dll; do put "${in[runtime]}/$dll" $dll; done
put "$repo/LICENSE" LICENSE
put "$repo/THIRD-PARTY-NOTICES.txt" licenses/THIRD-PARTY-NOTICES.txt
# As in the zip for Windows, in one file: the game takes that one before any beside it, so a package with loose ones, put over an
# install that had it, would leave the programs of the release before in use.
mkdir -p "$files/shader-replace/packed"
put "${in[shader-pack]}" shader-replace/packed/all.bin
if [ -n "${in[native]:-}" ]; then
  # (In scripts/, as in the zip for Windows: launchers up to 2.2.1 take it from nowhere else. The launcher puts it in its place.)
  mkdir -p "$files/scripts/native/D3D12" "$files/licenses/native"
  for file in leonida-native.exe leonida_native.dll make-pack.exe D3D12/D3D12Core.dll; do put "${in[native]}/$file" "scripts/native/$file"; done
  put "$repo/native/NOTICE.md" licenses/native/NOTICE.md
  for of in "$repo"/native/third-party/*/COPYING; do put "$of" "licenses/native/$(basename "$(dirname "$of")")-COPYING.txt"; done
  put "$repo/native/crates/leonida-native-pc/shaders/nis/LICENSE.txt" licenses/native/nis-LICENSE.txt
else
  echo "no --native: this release is without the native engine, and its launcher does not offer it" >&2
fi
# Which version this is, as the launcher notes it (updater.rs): the archive unpacked straight into ~/Mandy installs nothing,
# and an older package that comes later must see it. No end of line, as in the launcher's own.
printf %s "${version%%+*}" > "$files/runtime-version.txt"
find "$files" -name '*.part' -delete
[ -z "$(find "$files" -type f -size +128M)" ] || die "a file is over the updater's 128 MiB limit"

# What every package puts on the PC. Not made with Tauri's bundler: it adds a GStreamer plugin it downloads, and changes
# the launcher.
root=$work/root; mkdir -p "$root/usr/bin" "$root/usr/share/applications" "$root/usr/share/metainfo" "$root/usr/share/licenses/mandy"
install -m755 "${in[launcher]}" "$root/usr/bin/Mandy"
cp -r "$files" "$root/usr/share/mandy"
install -m644 "$repo/LICENSE" "$root/usr/share/licenses/mandy/LICENSE"
install -m644 "$here/linux/app.mandy.launcher.desktop" "$root/usr/share/applications/"
install -m644 "$here/linux/app.mandy.launcher.metainfo.xml" "$root/usr/share/metainfo/"
for icon in 32x32:32x32 128x128:128x128 icon:256x256; do
  install -Dm644 "$launcher_dir/src-tauri/icons/${icon%%:*}.png" "$root/usr/share/icons/hicolor/${icon##*:}/apps/app.mandy.launcher.png"
done
# What is made again here goes first. A package only another system can make stays when it is of this version (pacman's from
# Arch, then the rpm on Fedora, in the same folder).
rm -f "${in[out]}"/{mandy_*.deb,mandy-linux64.tar.gz}
for old in "${in[out]}"/{mandy-*.rpm,mandy-*.pkg.tar.zst}; do
  case ${old##*/} in
    "mandy-$version-1.x86_64.rpm") tool=rpmbuild ;;
    "mandy-$version-1-x86_64.pkg.tar.zst") tool=makepkg ;;
    *) tool= ;;
  esac
  if [ -z "$tool" ] || command -v "$tool" > /dev/null; then rm -f "$old"; fi
done
packed() { tar --owner=0 --group=0 --numeric-owner --sort=name "$@"; }

glibc=$(objdump -T "${in[launcher]}" | grep -oE 'GLIBC_[0-9.]+' | sort -uV | tail -1)
mkdir "$work/deb"; cat > "$work/deb/control" <<EOF
Package: mandy
Version: $version
Architecture: amd64
Maintainer: Mandy
Section: games
Priority: optional
Installed-Size: $(du -sk --apparent-size "$root" | cut -f1)
Depends: libc6 (>= ${glibc#GLIBC_}), libgcc-s1, libwebkit2gtk-4.1-0, libgtk-3-0, libsoup-3.0-0, libdbus-1-3, python3, tar, xdg-utils, hicolor-icon-theme
Recommends: gstreamer1.0-plugins-good, gstreamer1.0-libav, vulkan-tools, gamemode, pkexec | policykit-1
Description: Launcher and runtime of Mandy
 A compatibility layer for your own copy of the game, and the launcher that sets
 it up. Holds no game files.
EOF
(cd "$root" && find usr -type f -print0 | sort -z | xargs -0 md5sum) > "$work/deb/md5sums"
echo 2.0 > "$work/deb/debian-binary"
packed -C "$work/deb" -cJf "$work/deb/control.tar.xz" ./control ./md5sums
packed -C "$root" -c ./usr | xz -T0 > "$work/deb/data.tar.xz"
(cd "$work/deb" && ar rcD "${in[out]}/mandy_${version}_amd64.deb" debian-binary control.tar.xz data.tar.xz)

# The two others need their own system's tool.
if command -v makepkg > /dev/null; then
  mkdir "$work/arch"; cp "$here/linux/PKGBUILD" "$work/arch/"
  (cd "$work/arch" && MANDY_VERSION=$version MANDY_ROOT=$root PKGDEST=${in[out]} PKGEXT=.pkg.tar.zst makepkg --nodeps --force)
else
  echo "no makepkg here: the pacman package is not made" >&2
fi
if command -v rpmbuild > /dev/null; then
  rpmbuild -bb --quiet --define "_topdir $work/rpm" --define "mandy_version $version" --define "mandy_root $root" "$here/linux/mandy.spec"
  cp "$work"/rpm/RPMS/x86_64/mandy-*.rpm "${in[out]}/"
else
  echo "no rpmbuild here: the rpm is not made" >&2
fi

install -m755 "${in[launcher]}" "$files/Mandy"
packed -C "$work" -czf "${in[out]}/mandy-linux64.tar.gz" mandy-linux64
driver=()
if [ -n "${in[bc250-driver]:-}" ]; then
  driver=(bc250-directmesh-1.4.tar.gz)
  install -m644 "${in[bc250-driver]}" "${in[out]}/${driver[0]}.new" && mv "${in[out]}/${driver[0]}.new" "${in[out]}/${driver[0]}"
else
  echo "no --bc250-driver: Linux's launcher offers it on an ASRock BC-250 and will not find it in this release" >&2
fi
cd "${in[out]}"
# Of the Windows files, when make-release.ps1 made them here: one list for the whole release.
others=$(grep -E '  mandy-win64\.zip$' SHA256SUMS.txt 2> /dev/null || true)
[ -n "$others" ] || echo "no line of mandy-win64.zip in ${in[out]}/SHA256SUMS.txt: Windows' launcher needs it, so add it before the release (or give make-release.ps1's folder as --out)" >&2
{ [ -z "$others" ] || echo "$others"; sha256sum mandy-linux64.tar.gz mandy[-_][0-9]* "${driver[@]}"; } > SHA256SUMS.new
mv SHA256SUMS.new SHA256SUMS.txt; ls -l; cat SHA256SUMS.txt
