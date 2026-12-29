#!/bin/bash
# Has the Finder lay out Mandy.dmg's window once, and keeps what it writes down (DS_Store): make-dmg.sh puts that into every image, whose name has to stay "Mandy".
# To be run by hand where the window changes. macOS asks once whether the Finder may be told.
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"
[ ! -e /Volumes/Mandy ] || { echo "layout.sh: a disk named Mandy is open already" >&2; exit 2; }
work=$(mktemp -d); trap 'hdiutil detach -quiet /Volumes/Mandy 2>/dev/null || true; rm -rf "$work"' EXIT
mkdir -p "$work/disk/.background" "$work/disk/Mandy.app/Contents"; cp "$HERE/background.jpg" "$work/disk/.background/"; ln -s /Applications "$work/disk/Applications"
hdiutil create -quiet -srcfolder "$work/disk" -volname Mandy -fs HFS+ -format UDRW -size 20m "$work/Mandy.dmg" < /dev/null
hdiutil attach -quiet -readwrite -noautoopen "$work/Mandy.dmg" < /dev/null
osascript > /dev/null <<'S'
tell application "Finder"
  tell disk "Mandy"
    open
    set w to container window
    set current view of w to icon view
    set toolbar visible of w to false
    set statusbar visible of w to false
    set pathbar visible of w to false
    set sidebar width of w to 0
    set the bounds of w to {240, 160, 960, 642}
    set o to the icon view options of w
    set arrangement of o to not arranged
    set icon size of o to 112
    set text size of o to 13
    set label position of o to bottom
    set shows item info of o to false
    set shows icon preview of o to false
    set background picture of o to file ".background:background.jpg"
    set position of item "Mandy.app" to {180, 276}
    set position of item "Applications" to {540, 276}
    update without registering applications
    delay 1
    close
    -- (With its toolbar gone the window is another size the next time: 720 by 450 and its title.)
    open
    delay 1
    set w to container window
    set sidebar width of w to 0
    set the bounds of w to {240, 160, 960, 642}
    delay 2
    close
  end tell
end tell
S
sync; sleep 2
cp /Volumes/Mandy/.DS_Store "$HERE/DS_Store"; ls -la "$HERE/DS_Store"
