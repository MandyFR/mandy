#!/bin/sh
# The linker and the C and C++ compiler for x86_64-pc-windows-gnullvm on macOS: Mandy built on a Mac, to run there
# under Wine (docs/macos.md). What is given out for Windows is still built with MSVC.
#
# That target keeps Rust's thread-locals in static TLS as the MSVC one does, which the loader relies on. Homebrew has
# no llvm-mingw, so this drives Homebrew's clang and lld against its mingw-w64 runtime, and MinGW's libgcc_eh and
# libstdc++ stand in for LLVM's libunwind and libc++.
# Adapted from sahib453/WinMac, GPL-3.0 (see docs/credits.md).
M="${MINGW_PREFIX:-/opt/homebrew/opt/mingw-w64/toolchain-x86_64}"
LLVM="${LLVM_PREFIX:-/opt/homebrew/opt/llvm}"
LLD="${LLD_PREFIX:-/opt/homebrew/opt/lld}"
for needed in "$LLVM/bin/clang" "$LLD/bin/ld.lld" "$M/x86_64-w64-mingw32"; do
    [ -e "$needed" ] || { echo "gnullvm-cc.sh: $needed is missing: brew install llvm lld mingw-w64" >&2; exit 1; }
done
GCC_LIB="$(ls -d "$M"/lib/gcc/x86_64-w64-mingw32/* | tail -n 1)"
CXX=
for a in "$@"; do
    case "$a" in
        # C++: clang does not look for MinGW's headers where Homebrew keeps them.
        -std=c++*|-std=gnu++*) CXX="$(ls -d "$M"/x86_64-w64-mingw32/include/c++/* | tail -n 1)"; set -- "$@" "$a" ;;
        -lunwind) set -- "$@" -lgcc_eh -lgcc ;;
        # (Both from their static libraries, libstdc++ and winpthreads, with which it locks: no DLL to carry along. libuuid has IID_IUnknown.)
        -lc++|-lstdc++) set -- "$@" -l:libstdc++.a -l:libwinpthread.a -luuid ;;
        *) set -- "$@" "$a" ;;
    esac
    shift
done
exec "$LLVM/bin/clang" --target=x86_64-w64-windows-gnu -Qunused-arguments \
    --sysroot="$M/x86_64-w64-mingw32" -fuse-ld="$LLD/bin/ld.lld" \
    ${CXX:+-isystem "$CXX" -isystem "$CXX/x86_64-w64-mingw32"} \
    -L"$GCC_LIB" -L"$M/x86_64-w64-mingw32/lib" "$@"
