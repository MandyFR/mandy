"""Writes a file of Mandy's places (docs/where-is-mandy.md) so that a search does not find it, and reads one back.

    python -I launcher/scripts/scramble.py where-is-mandy.json <folder> <name> [<name> ...]
    python -I launcher/scripts/scramble.py --read <file>

The first writes the file once for each place, under the name it has there, each one different from the others; the second
prints the text of one. src-tauri/src/scramble.rs says what the file is, and what this does not do: it hides nothing from
whoever has the source. Standard library only.
"""

import hashlib
import json
import os
import secrets
import sys

DRAWN = 8


def changed(text, drawn):
    stream = b"".join(hashlib.sha256(drawn + n.to_bytes(4, "little")).digest() for n in range(len(text) // 32 + 1))
    return bytes(a ^ b for a, b in zip(text, stream))


def scramble(text, drawn=None):
    """The file, in lines of 64 characters."""
    drawn = secrets.token_bytes(DRAWN) if drawn is None else drawn
    digits = (drawn + changed(text, drawn)).hex()
    return "".join(digits[at : at + 64] + "\n" for at in range(0, len(digits), 64))


def unscramble(file):
    data = bytes.fromhex("".join(file.split()))
    return changed(data[DRAWN:], data[:DRAWN])


def main(args):
    if len(args) == 2 and args[0] == "--read":
        with open(args[1], encoding="ascii") as f:
            sys.stdout.buffer.write(unscramble(f.read()))
        return 0
    if len(args) < 3:
        print(__doc__, file=sys.stderr)
        return 2
    source, folder, names = args[0], args[1], args[2:]
    with open(source, "rb") as f:
        text = f.read()
    json.loads(text.decode("utf-8-sig"))
    if len(set(names)) != len(names) or any("mandy" in name.lower() for name in names):
        print("Each place has a name of its own, without the word that is searched for", file=sys.stderr)
        return 2
    os.makedirs(folder, exist_ok=True)
    for name in names:
        with open(os.path.join(folder, name), "w", encoding="ascii", newline="\n") as f:
            f.write(scramble(text))
    print("%d files written, one for each place" % len(names))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
