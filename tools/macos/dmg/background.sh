#!/bin/bash
# Makes background.jpg of background.html, with any Chrome: twice the points each way, and says so (144 dpi), for the Finder shows it by that.
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"; chrome="${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}"
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
"$chrome" --headless --user-data-dir="$work/profile" --allow-file-access-from-files --hide-scrollbars --force-device-scale-factor=2 --window-size=720,450 --virtual-time-budget=4000 \
  --screenshot="$work/background.png" "file://$HERE/background.html" 2> /dev/null
sips -s format jpeg -s formatOptions 88 -s dpiWidth 144 -s dpiHeight 144 "$work/background.png" --out "$HERE/background.jpg" > /dev/null
sips -g pixelWidth -g pixelHeight -g dpiWidth "$HERE/background.jpg" | tail -3
