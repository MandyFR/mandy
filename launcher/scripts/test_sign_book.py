"""python -I launcher/scripts/test_sign_book.py"""

import base64
import importlib.util
import json
import os
import shutil
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("sign_book", os.path.join(HERE, "sign_book.py"))
sign_book = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sign_book)

EXAMPLE = os.path.join(HERE, "signed-book.example.json")


def made_up_key(folder, seed=1):
    """A key anybody can make: of the seed 1, 1, 1... It signs the example and nothing else."""
    der = bytes.fromhex("302e020100300506032b657004220420") + bytes([seed]) * 32
    path = os.path.join(folder, "key.pem")
    with open(path, "w", encoding="ascii", newline="\n") as f:
        f.write("-----BEGIN PRIVATE KEY-----\n%s\n-----END PRIVATE KEY-----\n" % base64.b64encode(der).decode())
    return path


@unittest.skipUnless(shutil.which(os.environ.get("OPENSSL", "openssl")), "no openssl here")
class SignBook(unittest.TestCase):
    def test_the_example_is_what_is_written_today(self):
        """src-tauri/src/seal.rs reads the same file."""
        with open(EXAMPLE, encoding="utf-8") as f:
            example = json.load(f)
        with tempfile.TemporaryDirectory() as folder:
            self.assertEqual(sign_book.sealed(example, made_up_key(folder)), example)

    def test_a_book_signed_again_has_one_signature_and_the_message_of_now(self):
        with tempfile.TemporaryDirectory() as folder:
            key = made_up_key(folder)
            first = sign_book.sealed({"seq": 1}, key, b"{}")
            self.assertIn("message", json.loads(first["signed"]))
            again = sign_book.sealed({**first, "seq": 2}, key)
            self.assertEqual(json.loads(again["signed"]), {"seq": 2})
            self.assertNotEqual(first["signature"], again["signature"])

    def test_a_seq_says_one_thing_only(self):
        with tempfile.TemporaryDirectory() as folder:
            key = made_up_key(folder)
            first = sign_book.sealed({"seq": 2, "version": "2.3.0", "size": 1}, key)
            self.assertEqual(sign_book.sealed(first, key), first)
            for changed, message in (({"version": "2.4.0"}, None), ({"size": True}, None), ({"seq": 1}, None), ({}, b"{}")):
                with self.assertRaisesRegex(SystemExit, "Put seq 3 or more"):
                    sign_book.sealed({**first, **changed}, key, message)

    def test_a_key_is_never_written_over(self):
        with tempfile.TemporaryDirectory() as folder:
            key = made_up_key(folder)
            with self.assertRaises(SystemExit):
                sign_book.main(["--new-key", key])


if __name__ == "__main__":
    unittest.main()
