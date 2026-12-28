#!/bin/bash
# What gnullvm-cc.sh links asks for no DLL of MinGW's: nothing would put one beside the program. Needs what the script needs (docs/macos.md), and says so if it is not there.
HERE="$(cd "$(dirname "$0")" && pwd)"; CC="$HERE/../gnullvm-cc.sh"
LLVM="${LLVM_PREFIX:-/opt/homebrew/opt/llvm}"
[ -x "$LLVM/bin/llvm-objdump" ] && "$CC" --version > /dev/null 2>&1 || { echo "gnullvm-cc: not tried: brew install llvm lld mingw-w64"; exit 0; }
t="$(mktemp -d)"; trap 'rm -r "$t"' EXIT
cat > "$t/a.cpp" << 'CPP'
#include <mutex>
#include <stdexcept>
#include <string>
#include <vector>
std::mutex one;
int main(int n, char **) {
    std::lock_guard<std::mutex> held(one);
    std::vector<std::string> all(n, "x");
    try { throw std::runtime_error(all[0]); } catch (const std::exception &e) { return e.what()[0] != 'x'; }
}
CPP
"$CC" -std=c++17 -c "$t/a.cpp" -o "$t/a.o" && "$CC" "$t/a.o" -lstdc++ -lunwind -o "$t/a.exe" || { echo "FAIL gnullvm-cc: it does not link C++"; exit 1; }
asked="$("$LLVM/bin/llvm-objdump" -p "$t/a.exe" | sed -n 's/.*DLL Name: //p')"
theirs="$(echo "$asked" | grep -iE '^lib|stdc|winpthread|gcc|unwind')"
[ -n "$asked" ] && [ -z "$theirs" ] || { echo "FAIL gnullvm-cc: the program asks for" $theirs; exit 1; }
echo "gnullvm-cc: ok"
