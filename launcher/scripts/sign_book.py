"""Signs the address book (docs/where-is-mandy.md), for the launchers that have the public half of the key.

    python -I launcher/scripts/sign_book.py where-is-mandy.json <key.pem> [--message launcher-message.json]
    python -I launcher/scripts/sign_book.py --new-key <key.pem>

The first adds to the file `signed`, the book once more as a text, and `signature`; the fields the other launchers read stay
as they are. With --message, the book names that message too: a launcher that has a key shows no other. The second makes a
key, which never leaves the PC it is on, and prints the line of its public half for the list of places.

It runs `openssl` (OPENSSL names another one): Python has no Ed25519 of its own. Standard library only.
"""

import hashlib
import json
import os
import subprocess
import sys
import tempfile

OF_A_BOOK = b"mandy address book\n"
ADDED = ("signed", "signature")


def openssl(*args):
    return subprocess.run([os.environ.get("OPENSSL", "openssl"), *args], check=True, capture_output=True).stdout


def public_half(key):
    # The last 32 bytes of it are the key, the rest says which kind it is.
    return openssl("pkey", "-in", key, "-pubout", "-outform", "DER")[-32:].hex()


def sign(text, key):
    with tempfile.TemporaryDirectory() as folder:
        source = os.path.join(folder, "text")
        with open(source, "wb") as f:
            f.write(OF_A_BOOK + text.encode("utf-8"))
        signature = openssl("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", source)
    if len(signature) != 64:
        raise SystemExit("This key is not an Ed25519 one")
    return signature.hex()


def sealed(book, key, message=None):
    """The book with its signature, and the SHA-256 of `message`, the text of the team's message, if there is one.

    A book signed before is signed again under the same `seq` only when it says the same: a launcher keeps the first it read.
    """
    before = book.get("signed")
    book = {name: value for name, value in book.items() if name not in ADDED + ("message",)}
    if message is not None:
        book["message"] = hashlib.sha256(message).hexdigest()
    if before is not None:
        before = json.loads(before)
        # As texts: to Python 1 is true, to the launcher it is not.
        if json.dumps(book, sort_keys=True) != json.dumps(before, sort_keys=True) and book["seq"] <= before["seq"]:
            raise SystemExit(
                "Not signed: this book says something else than the one signed before in this file, and its seq (%s) is not "
                "higher than that one's (%s). Put seq %s or more." % (book["seq"], before["seq"], before["seq"] + 1)
            )
    text = json.dumps(book, ensure_ascii=False, separators=(",", ":"))
    return {**book, "signed": text, "signature": sign(text, key)}


def main(args):
    if len(args) == 2 and args[0] == "--new-key":
        if os.path.exists(args[1]):
            raise SystemExit("There is a file there already: a key is never written over")
        openssl("genpkey", "-algorithm", "ed25519", "-out", args[1])
        print("key " + public_half(args[1]))
        return 0
    if len(args) not in (2, 4) or len(args) == 4 and args[2] != "--message":
        print(__doc__, file=sys.stderr)
        return 2
    with open(args[0], encoding="utf-8-sig") as f:
        book = json.load(f)
    message = None
    if len(args) == 4:
        with open(args[3], "rb") as f:
            message = f.read()
        json.loads(message.decode("utf-8-sig"))
    text = json.dumps(sealed(book, args[1], message), ensure_ascii=False, indent=2) + "\n"
    with open(args[0], "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    print("signed: book %s, v%s, %s" % (book.get("seq"), book.get("version"), "with the message" if message is not None else "without a message"))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
