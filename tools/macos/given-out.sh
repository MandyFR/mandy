# What an app has to be before it is given out, for make-dmg.sh and make-pkg.sh: `given_out <Mandy.app>` says why it is not (`stop`, theirs).
given_out() {
  [ -f "$1/Contents/Info.plist" ] || stop "there is no app at $1"
  [ -f "$1/Contents/Resources/wine.tar.xz" ] && [ -f "$1/Contents/Resources/program/leonida.exe" ] || stop "$1 was not made with make-app.sh --whole"
  [ -z "$(find "$1" \( -iname '*D3DMetal*' -o -iname 'libd3dshared*' -o -iname '*metalirconverter*' -o -iname 'libdxcompiler*' \) -print | head -1)" ] || stop "a file of Apple's is in $1"
  [ -z "$(find "$1" \( -iname 'game_scarlett*' -o -iname '*.rpf' \) -print | head -1)" ] || stop "a file of the game's is in $1"
  codesign --verify --strict "$1" 2>/dev/null || stop "$1 is not as it was signed"
}
