#!/bin/sh
# Runs a program built for x86_64-pc-windows-gnullvm on a Mac under Wine: cargo's runner for that target
# (.cargo/config.toml), so `cargo test --target x86_64-pc-windows-gnullvm` works here as it does on Windows.
#   WINE        the wine to run it with, else target/wine-cx/bin/wine of this checkout
#   WINEPREFIX  else target/wineprefix of this checkout
# The settings are those of sahib453/WinMac's tools/macos/test-wine.sh, GPL-3.0 (see docs/credits.md).
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
WINE="${WINE:-$ROOT/target/wine-cx/bin/wine}"
[ -x "$WINE" ] || { echo "wine-run.sh: no $WINE: name a wine in WINE" >&2; exit 1; }
export WINEPREFIX="${WINEPREFIX:-$ROOT/target/wineprefix}" WINEDEBUG="${WINEDEBUG:--all}"
# (A new prefix would wait for an answer to its questions about Mono and Gecko, and a crash for one in Wine's window.)
export WINEDLLOVERRIDES="mscoree,mshtml=;winedbg.exe=d${WINEDLLOVERRIDES:+;$WINEDLLOVERRIDES}"
export ROSETTA_ADVERTISE_AVX="${ROSETTA_ADVERTISE_AVX:-1}"
exec "$WINE" "$@"
