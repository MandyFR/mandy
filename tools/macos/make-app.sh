#!/bin/bash
# Makes Mandy.app, for a double click: the launcher (launcher/src-tauri, built for this Mac), or without one a small script that asks once where the
# game is, says in a window what is missing, and starts mandy.sh.
#   make-app.sh --program <the folder with leonida.exe and native/> [--launcher <leonida-launcher>] [--wine <wine>] [<where>/Mandy.app]     (else target/macos/Mandy.app)
#   make-app.sh --program <...> --launcher <...> --whole <wine-package.sh's wine.tar.xz> [<where>/Mandy.app]
# The app names both and has neither in it, nor anything of Apple's, Microsoft's or the game's: it is for the Mac it was made on. mandy.conf goes before them.
# With --whole it has the program and Wine in it and is for any Mac: the launcher puts Wine into the player's folder, with the D3DMetal the player has from Apple (parts.sh).
set -e
HERE="$(cd "$(dirname "$0")" && pwd)"; ROOT="$(cd "$HERE/../.." && pwd)"
program=; launcher=; whole=; wine="$ROOT/target/wine-cx/bin/wine"; app="$ROOT/target/macos/Mandy.app"
while [ $# -gt 0 ]; do
  case "$1" in
    --program) program="$2"; shift 2;; --launcher) launcher="$2"; shift 2;; --wine) wine="$2"; shift 2;; --whole) whole="$2"; shift 2;;
    -*) echo "make-app.sh: what is $1?" >&2; exit 2;;
    *) app="${1%/}"; shift;;
  esac
done
case "$app" in *.app) ;; *) echo "make-app.sh: $app is no name of an app (…/Mandy.app)" >&2; exit 2;; esac
# (What is there goes, and only one of these does.)
[ ! -e "$app" ] || [ -f "$app/Contents/Resources/made-for" ] || { echo "make-app.sh: $app is there and was not made by this" >&2; exit 2; }
[ -f "$program/leonida.exe" ] || { echo "make-app.sh: --program names no folder with leonida.exe" >&2; exit 2; }
[ -z "$launcher" ] || [ -x "$launcher" ] || { echo "make-app.sh: --launcher names no program" >&2; exit 2; }
if [ -n "$whole" ]; then
  [ -f "$whole" ] || { echo "make-app.sh: --whole names no wine.tar.xz" >&2; exit 2; }
  [ -n "$launcher" ] || { echo "make-app.sh: --whole wants the --launcher that unpacks it" >&2; exit 2; }
  named=$(grep -rlaF "$HOME/" "$program" "$launcher" | head -3)
  [ -z "$named" ] || { echo "make-app.sh: $HOME is named in what would be given out: $named" >&2; exit 2; }
fi
# (The launcher takes an engine in scripts/, where a release has it, for a newer one, and puts it over native/.)
shipped="$program/scripts/native/leonida_native.dll"
if [ -n "$launcher" ] && [ -f "$shipped" ] && [ -f "$program/native/leonida_native.dll" ] && ! cmp -s "$shipped" "$program/native/leonida_native.dll"; then
  echo "make-app.sh: $program/scripts/native has another engine than $program/native, and the launcher would put it there: take one of them away" >&2; exit 2
fi
version=$(sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' "$ROOT/launcher/src-tauri/tauri.conf.json" | head -1)

rm -rf "$app"; mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$HERE/mandy.sh" "$HERE/progress.js" "$app/Contents/Resources/"
if [ -n "$whole" ]; then
  : > "$app/Contents/Resources/made-for"
  cp "$HERE/parts.sh" "$app/Contents/Resources/"; cp "$whole" "$app/Contents/Resources/wine.tar.xz"
  # (Without what starts Mandy elsewhere, the usual engine's own programs, which no Mac runs, and what a build leaves beside it.)
  mkdir "$app/Contents/Resources/program"
  (cd "$program" && find . -mindepth 1 -maxdepth 1 ! -name mandy-launcher.exe ! -name linux ! -name shader-replace ! -name 'native-*' ! -name 'leonida-*' ! -name '.*' -exec cp -cR {} "$app/Contents/Resources/program/" \;)
else printf 'MANDY_PROGRAM=%s\nWINE=%s\n' "$(cd "$program" && pwd)" "$wine" > "$app/Contents/Resources/made-for"; fi

set="$(mktemp -d)/Mandy.iconset"; mkdir "$set"
for s in 16 32 128 256 512; do
  sips -z $s $s "$ROOT/launcher/src-tauri/icons/icon.png" --out "$set/icon_${s}x$s.png" > /dev/null
  sips -z $((2 * s)) $((2 * s)) "$ROOT/launcher/src-tauri/icons/icon.png" --out "$set/icon_${s}x$s@2x.png" > /dev/null
done
iconutil -c icns "$set" -o "$app/Contents/Resources/Mandy.icns"; rm -r "$(dirname "$set")"

# (The script has no icon of its own in the Dock while it runs, LSUIElement: the game's window has one. The launcher has.)
[ -n "$launcher" ] && dock= || dock='
  <key>LSUIElement</key><true/>'
why="Mandy reads your copy of the game, wherever you keep it."
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Mandy</string>
  <key>CFBundleIdentifier</key><string>app.mandy.mac</string>
  <key>CFBundleExecutable</key><string>Mandy</string>
  <key>CFBundleIconFile</key><string>Mandy</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>26.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSDocumentsFolderUsageDescription</key><string>$why</string>
  <key>NSDesktopFolderUsageDescription</key><string>$why</string>
  <key>NSDownloadsFolderUsageDescription</key><string>$why</string>
  <key>NSRemovableVolumesUsageDescription</key><string>$why</string>
  <key>NSNetworkVolumesUsageDescription</key><string>$why</string>$dock
</dict></plist>
PLIST

if [ -n "$launcher" ]; then
  cp "$launcher" "$app/Contents/MacOS/Mandy"; chmod +x "$app/Contents/MacOS/Mandy"; rm "$app/Contents/Resources/progress.js"
  codesign --force --sign - "$app" 2> /dev/null; echo "$app"; exit 0
fi
cat > "$app/Contents/MacOS/Mandy" <<'APP'
#!/bin/bash
HERE="$(cd "$(dirname "$0")/../Resources" && pwd)"
export MANDY_HOME="${MANDY_HOME:-$HOME/Library/Application Support/Mandy}"
conf="$MANDY_HOME/mandy.conf"; mkdir -p "$MANDY_HOME"
# (What is told goes in as an argument: nothing of a path is taken for AppleScript.)
tell() { osascript -e 'on run what' -e 'display dialog (item 1 of what) with title "Mandy" buttons {"OK"} default button 1 with icon caution' -e 'end run' "$1" > /dev/null 2>&1; }
while IFS= read -r line; do
  name="${line%%=*}"
  [ -n "${!name}" ] || grep -q "^$name=" "$conf" 2>/dev/null || export "$name=${line#*=}"
done < "$HERE/made-for"
named="$(sed -n 's/^MANDY_GAME_DIR=//p' "$conf" 2>/dev/null | head -1)"
# (One that is named and gone was moved, or its disk is not there: it is asked for again.)
if [ -z "$MANDY_GAME_DIR" ] && [ ! -f "$named/game_scarlett_master.exe" ]; then
  at=$(osascript -e 'POSIX path of (choose folder with prompt "Where is your copy of the game? (The folder with game_scarlett_master.exe)")' 2>/dev/null) || exit 0
  at="${at%/}"
  [ -f "$at/game_scarlett_master.exe" ] || { tell "There is no game_scarlett_master.exe in $at."; exit 2; }
  { grep -v '^MANDY_GAME_DIR=' "$conf" 2>/dev/null; echo "MANDY_GAME_DIR=$at"; } > "$conf.new" && mv "$conf.new" "$conf"
fi
said=$(bash "$HERE/mandy.sh" check 2>&1) || { tell "$said"; exit 2; }
# (macOS guards these folders and asks the first time somebody reads them. It asks for Wine, which nobody has heard of, and until then the game stands still.)
game="${MANDY_GAME_DIR:-$(sed -n 's/^MANDY_GAME_DIR=//p' "$conf" 2>/dev/null | head -1)}"
case "$game" in "$HOME/Documents"/*|"$HOME/Desktop"/*|"$HOME/Downloads"/*|/Volumes/*)
  if [ ! -e "$MANDY_HOME/told-of-access" ]; then
    : > "$MANDY_HOME/told-of-access"
    tell "macOS is about to ask whether “wine” may open the folder your game is in ($game). That is Mandy: it runs the game with Wine. Click Allow. It asks once."
  fi;;
esac
# (A first start takes minutes before the game has a window: this one says how far it is.)
export MANDY_LAUNCHER=1
osascript -l JavaScript "$HERE/progress.js" "$MANDY_HOME/logs/mandy.log" $$ > /dev/null 2>&1 &
said=$(bash "$HERE/mandy.sh" play 2>&1); code=$?
[ $code = 0 ] || tell "$said"
exit $code
APP
chmod +x "$app/Contents/MacOS/Mandy"
echo "$app"
