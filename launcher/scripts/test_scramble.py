"""Tests of scramble.py: python -m unittest discover -s launcher/scripts"""

import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import scramble

TEXT = b'{"seq": 1, "version": "2.2.1"}'
# The same as in src-tauri/src/scramble.rs: what one writes the other reads.
FILE = "01020304050607083a6cfd275cbf237501a7946454da029d56821722b55ffc526bb46fb8413c"


class Scramble(unittest.TestCase):
    def test_the_launcher_reads_what_is_written(self):
        self.assertEqual("".join(scramble.scramble(TEXT, bytes(range(1, 9))).split()), FILE)
        self.assertEqual(scramble.unscramble(FILE), TEXT)

    def test_each_place_has_its_own_file(self):
        with tempfile.TemporaryDirectory() as folder:
            book = os.path.join(folder, "book.json")
            with open(book, "wb") as f:
                f.write(b'{"hosts": ["https://one.example/mandy-win64.zip"]}')
            out = os.path.join(folder, "out")
            self.assertEqual(scramble.main([book, out, "a.dat", "b.txt"]), 0)
            files = []
            for name in ("a.dat", "b.txt"):
                with open(os.path.join(out, name), encoding="ascii") as f:
                    files.append(f.read())
            self.assertNotEqual(files[0], files[1])
            for file in files:
                self.assertNotIn("mandy", file)
                self.assertIn(b"mandy", scramble.unscramble(file))

    def test_a_name_that_a_search_finds_or_that_two_places_share_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            book = os.path.join(folder, "book.json")
            with open(book, "wb") as f:
                f.write(b"{}")
            for names in (["where-is-Mandy.json"], ["a.dat", "a.dat"]):
                self.assertEqual(scramble.main([book, folder] + names), 2)
            self.assertEqual(os.listdir(folder), ["book.json"])


if __name__ == "__main__":
    unittest.main()
