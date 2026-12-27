#!/bin/bash
# Tests of ../progress.js: what it makes of Mandy's log (its window is not opened here).
HERE="$(cd "$(dirname "$0")" && pwd)"; T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT; failed=0; n=0
says() { printf "$1" > "$T/log"; got=$(osascript -l JavaScript "$HERE/../progress.js" --read "$T/log" 2>&1); n=$((n + 1)); if [ "$got" = "$2" ]; then echo "ok    $3"; else failed=$((failed + 1)); printf 'FAIL  %s\n      wanted: %s\n      got:    %s\n' "$3" "$2" "$got"; fi; }
says "" "nothing" "an empty log"
says "msync: up and running.\n" "nothing" "nothing of it so far"
says "@progress shaders 6600 26400 250\n" "25 % | Getting the game's programs ready for this Mac, once | about 5 minutes left" "the programs"
says "@progress shaders 1 26400 0\r\n@progress shaders 13200 26400 45\r\n" "50 % | Getting the game's programs ready for this Mac, once | less than a minute left" "the last line counts, with Windows' line ends"
says "@progress pipelines 100 1000 61\n" "10 % | Compiling for this Mac's graphics | about 2 minutes left" "the pipelines"
says "@progress shaders 0 0 0\n" "nothing" "of nothing"
says "@progress shaders 26400 26400 0\nnative: ready in 340 s, 1168 MB\n" "nothing" "that is done, and the next has not begun"
says "@progress pipelines 9 10 5\nnative: the game begins\n" "over" "the game has begun"
says "@progress shaders 5 abc" "nothing" "half a line"
echo "$n checks, $failed failed"; [ "$failed" = 0 ]
