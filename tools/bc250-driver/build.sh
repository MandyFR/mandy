#!/usr/bin/env bash
# Builds the Vulkan driver that an ASRock BC-250 needs for the game: RADV with DirectMesh 1.4, for x86-64 Linux with glibc 2.36 or later.
# Mandy offers it on that board alone (launcher/src-tauri/src/bc250.rs, which has the SHA-256 and the size), and the player's own driver stays as it is.
#
#   tools/bc250-driver/build.sh OUT [FOLDER WITH THE SOURCES ALREADY THERE]
#
# Needs Docker or Podman and the network. Writes OUT/$NAME.tar.gz and says its SHA-256 and size. Everything that goes in is pinned: the image, the
# day of Debian's packages, the build tools and both sources, so that who releases it can build it again and hold the two against each other.
#
# Not 1.4.1: its author took it back, as it hung this board. 1.4 is under the MIT licence (what came after 1.4.1 is under the GPL, version 3 or later).
set -euo pipefail

NAME=bc250-directmesh-1.4
IMAGE=docker.io/library/debian:12-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
DAY=20261230T000000Z
COMMIT=cac0bcc597c719183d158dd024e687b7fc8416c8
SOURCE=https://github.com/lonewolf0622/Mesh-Shaders-for-Rdna-1-/archive/$COMMIT.tar.gz
SOURCE_SHA256=3882aacd62bd099803dc5a27ef14679aa465327a2fc3a2a72e3b278365993843
# (Debian 12 has an older glslang than Mesa asks for.)
GLSLANG=https://github.com/KhronosGroup/glslang/archive/refs/tags/14.3.0.tar.gz
GLSLANG_SHA256=be6339048e20280938d9cb399fcdd06e04f8654d43e170e8cce5a56c9a754284

if [ "${1:-}" != --inside ]; then
  out=${1:?the folder to write to}; mkdir -p "$out"; out=$(cd "$out" && pwd)
  sources=${2:-$out/sources}; mkdir -p "$sources"; sources=$(cd "$sources" && pwd)
  here=$(cd "$(dirname "$0")" && pwd)
  engine=$(command -v docker || command -v podman) || { echo "Docker or Podman is needed" >&2; exit 1; }
  fetch() { # URL FILE SHA256
    [ -f "$sources/$2" ] || curl -fL --retry 3 -o "$sources/$2" "$1"
    echo "$3  $sources/$2" | (sha256sum -c - 2>/dev/null || shasum -a 256 -c -)
  }
  fetch "$SOURCE" directmesh.tar.gz "$SOURCE_SHA256"
  fetch "$GLSLANG" glslang.tar.gz "$GLSLANG_SHA256"
  exec "$engine" run --rm --platform linux/amd64 -e JOBS="${JOBS:-}" -v "$here/build.sh:/build.sh:ro" -v "$sources:/sources:ro" -v "$out:/out" "$IMAGE" bash /build.sh --inside
fi

# --- in the container -------------------------------------------------------------------------------------------------------------------------------
jobs=${JOBS:-$(nproc)}
export SOURCE_DATE_EPOCH=1794173556 LC_ALL=C TZ=UTC DEBIAN_FRONTEND=noninteractive
rm -f /etc/apt/sources.list.d/*
# (The image has the security updates of its day: without theirs some packages do not fit it.)
echo "deb [check-valid-until=no] http://snapshot.debian.org/archive/debian/$DAY bookworm main
deb [check-valid-until=no] http://snapshot.debian.org/archive/debian-security/$DAY bookworm-security main" > /etc/apt/sources.list
apt-get -qq update
apt-get -qq install -y --no-install-recommends ca-certificates build-essential cmake pkg-config bison flex python3 python3-venv python3-pip git \
  libx11-dev libx11-xcb-dev libxcb1-dev libxcb-dri3-dev libxcb-present-dev libxcb-xfixes0-dev libxcb-sync-dev libxcb-randr0-dev libxcb-shm0-dev \
  libxcb-keysyms1-dev libxshmfence-dev libwayland-dev libudev-dev libexpat1-dev zlib1g-dev libzstd-dev libelf-dev > /tmp/apt.log 2>&1 \
  || { tail -20 /tmp/apt.log; exit 1; }
python3 -m venv /venv
/venv/bin/pip install -q --disable-pip-version-check meson==1.9.1 ninja==1.13.0 mako==1.3.10 markupsafe==3.0.3 pyyaml==6.0.3 packaging==25.0
export PATH=/tools/bin:/venv/bin:$PATH

mkdir -p /b/glslang /b/mesa
tar -xzf /sources/glslang.tar.gz -C /b/glslang --strip-components=1
echo "glslang $(date +%T)"
{ cmake -S /b/glslang -B /b/glslang/build -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/tools -DENABLE_OPT=OFF -DGLSLANG_TESTS=OFF \
    -DBUILD_SHARED_LIBS=OFF -DCMAKE_CXX_FLAGS="-include cstdint" && cmake --build /b/glslang/build -j "$jobs" && cmake --install /b/glslang/build
} > /b/glslang.log 2>&1 || { tail -30 /b/glslang.log; exit 1; }

# (Its folder of tests and the like is left out: it is nearly all of the archive.)
tar -xzf /sources/directmesh.tar.gz -C /b/mesa --strip-components=1
echo "driver $(date +%T)"
# As DirectMesh's own installer sets it up, with the C++ library inside, so that an older one on the PC does not matter.
cd /b/mesa
meson setup /b/build /b/mesa --prefix /usr --libdir lib -Dbuildtype=release -Db_ndebug=true -Dstrip=true \
  -Dvulkan-drivers=amd -Dgallium-drivers= -Dplatforms=x11,wayland -Dllvm=disabled -Dvideo-codecs= -Dglx=disabled -Degl=disabled -Dgbm=disabled \
  -Dopengl=false -Dgles1=disabled -Dgles2=disabled -Dvulkan-layers= -Dtools= -Dbuild-tests=false -Dvalgrind=disabled -Dlibunwind=disabled \
  -Dlmsensors=disabled -Ddisplay-info=disabled -Dspirv-tools=disabled -Dxlib-lease=disabled -Dallow-fallback-for=libdrm \
  --force-fallback-for=libdrm -Dlibdrm:default_library=static -Dlibdrm:intel=disabled -Dlibdrm:radeon=disabled -Dlibdrm:nouveau=disabled \
  -Dlibdrm:vmwgfx=disabled -Dlibdrm:freedreno=disabled -Dlibdrm:vc4=disabled -Dlibdrm:etnaviv=disabled -Dlibdrm:exynos=disabled \
  -Dlibdrm:omap=disabled -Dlibdrm:tegra=disabled -Dlibdrm:cairo-tests=disabled -Dlibdrm:man-pages=disabled -Dlibdrm:valgrind=disabled \
  -Dlibdrm:tests=false "-Dcpp_link_args=-static-libstdc++ -static-libgcc" > /b/setup.log 2>&1 || { tail -40 /b/setup.log; exit 1; }
ninja -C /b/build -j "$jobs" src/amd/vulkan/libvulkan_radeon.so > /b/build.log 2>&1 || { grep -B2 -A12 -m3 "error\|FAILED\|Killed" /b/build.log; tail -20 /b/build.log; exit 1; }

echo "archive $(date +%T)"
to=/b/$NAME; mkdir -p "$to/licenses"
strip --strip-unneeded -o "$to/libvulkan_radeon.so" /b/build/src/amd/vulkan/libvulkan_radeon.so
grep -q RADV_DIRECTMESH "$to/libvulkan_radeon.so" || { echo "this is no DirectMesh" >&2; exit 1; }
api=$(python3 -I - /b/mesa/include/vulkan/vulkan_core.h <<'P'
import re, sys
text = open(sys.argv[1]).read()
minor = max(int(n) for n in re.findall(r'#define VK_API_VERSION_1_(\d+) ', text))
print('1.%d.%s' % (minor, re.search(r'#define VK_HEADER_VERSION (\d+)', text).group(1)))
P
)
# (The driver lies beside the file that names it, wherever the folder is.)
printf '{\n    "ICD": {\n        "api_version": "%s",\n        "library_arch": "64",\n        "library_path": "./libvulkan_radeon.so"\n    },\n    "file_format_version": "1.0.1"\n}\n' "$api" > "$to/radeon_icd.x86_64.json"
cp /b/mesa/licenses/MIT /b/mesa/licenses/BSL-1.0 /b/mesa/licenses/Apache-2.0 "$to/licenses/"; cp /b/mesa/docs/license.rst "$to/licenses/mesa.rst"
cat > "$to/README.txt" <<T
RADV, Mesa's Vulkan driver for AMD's cards, version $(cat /b/mesa/VERSION), with DirectMesh 1.4: mesh shaders for an ASRock BC-250.
By lonewolf0622, https://github.com/lonewolf0622/Mesh-Shaders-for-Rdna-1-, commit $COMMIT, and the authors of Mesa. Under the MIT licence.
Built from that source, unchanged, by Mandy's tools/bc250-driver/build.sh. Mandy uses it for the game alone.
T
find "$to" -type f -exec chmod 644 {} +
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@$SOURCE_DATE_EPOCH -C /b -cf - "$NAME" | gzip -9n > "/out/$NAME.tar.gz"
echo "needs: $(objdump -p "$to/libvulkan_radeon.so" | awk '/NEEDED/{print $2}' | tr '\n' ' ')"
echo "newest symbols: $(objdump -T "$to/libvulkan_radeon.so" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1)"
sha256sum "/out/$NAME.tar.gz"; stat -c '%s bytes' "/out/$NAME.tar.gz"
