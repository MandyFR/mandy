#!/bin/sh
# Microsoft's dxc.exe under Wine, for a build of Mandy on a Mac: `DXC=tools/macos/dxc-wine.sh` (its whole path).
# It signs what it compiles, which neither a dxc built here nor D3DMetal's library does, and the layer asks for that.
#   DXC_EXE     dxc.exe of a DirectXShaderCompiler release, with dxcompiler.dll and dxil.dll beside it
#   WINE        the wine to run it with, else target/wine-cx/bin/wine of this checkout
#   WINEPREFIX  else target/wineprefix of this checkout
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DXC_EXE="${DXC_EXE:-$ROOT/target/dxc/bin/x64/dxc.exe}"
WINE="${WINE:-$ROOT/target/wine-cx/bin/wine}"
[ -f "$DXC_EXE" ] || { echo "dxc-wine.sh: no $DXC_EXE: name Microsoft's dxc.exe in DXC_EXE" >&2; exit 1; }
[ -x "$WINE" ] || { echo "dxc-wine.sh: no $WINE: name a wine in WINE" >&2; exit 1; }
export WINEPREFIX="${WINEPREFIX:-$ROOT/target/wineprefix}" WINEDEBUG="${WINEDEBUG:--all}"
export WINEDLLOVERRIDES="mscoree,mshtml=;winedbg.exe=d"
for a in "$@"; do
    case "$a" in
        # (A path from the root would be an option to dxc.)
        /*) set -- "$@" "Z:$(printf %s "$a" | tr / '\\')" ;;
        *) set -- "$@" "$a" ;;
    esac
    shift
done
# (And one in an `#include` is looked for in the folders named: the root is one.)
exec "$WINE" "$DXC_EXE" -I 'Z:\' "$@"
