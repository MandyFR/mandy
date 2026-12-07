"""Tests for scripts/fetch_vkd3d_proton.py: the package is published whole, or the previous one is left alone.

    python -I tests/test_fetch_vkd3d_proton.py

No network: `fetch` is stubbed and the release archive is built here from synthetic bytes.
"""
from __future__ import annotations

import contextlib
import io
import os
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))

import fetch_vkd3d_proton as fetch_tool  # noqa: E402

try:  # the release is a .tar.zst, and only Python 3.14 or newer reads it
    import compression.zstd as zstd
except ImportError:
    zstd = None

DLL_BYTES = {"d3d12.dll": b"synthetic d3d12", "d3d12core.dll": b"synthetic d3d12core"}
PACKAGE_FILES = ["COPYING", "LICENSE", "SOURCE.txt", "d3d12.dll", "d3d12core.dll"]


def release_archive():
    """The release archive's shape, vkd3d-proton-<version>/x64/<dll>, from synthetic bytes only."""
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w") as tar:
        for name, data in DLL_BYTES.items():
            info = tarfile.TarInfo(f"vkd3d-proton-{fetch_tool.VERSION}/x64/{name}")
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    return zstd.compress(buffer.getvalue())


class Package(unittest.TestCase):
    def setUp(self):
        if zstd is None:
            self.skipTest("compression.zstd needs Python 3.14 or newer")
        self.archive = release_archive()
        self.real_fetch = fetch_tool.fetch
        self.addCleanup(self.restore)

    def restore(self):
        fetch_tool.fetch = self.real_fetch

    def stub_fetch(self, fail_on=None):
        def fake_fetch(url, sha256):
            if fail_on is not None and url == fail_on:
                raise SystemExit(f"{url}: simulated interruption")
            if url == fetch_tool.RELEASE[0]:
                return self.archive
            return f"synthetic {url}".encode()

        fetch_tool.fetch = fake_fetch

    def run_tool(self, out, fail_on=None):
        self.stub_fetch(fail_on)
        with contextlib.redirect_stdout(io.StringIO()):
            return fetch_tool.main(["--out", str(out)])

    def test_publishes_the_whole_package(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "vkd3d-proton"
            self.assertEqual(self.run_tool(out), 0)
            self.assertEqual(sorted(p.name for p in out.iterdir()), PACKAGE_FILES)
            self.assertEqual((out / "d3d12.dll").read_bytes(), DLL_BYTES["d3d12.dll"])

    def test_an_interrupted_download_leaves_the_previous_package_byte_for_byte(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "vkd3d-proton"
            self.run_tool(out)
            before = {p.name: p.read_bytes() for p in out.iterdir()}

            # The last download: the license the previous code opened for writing before fetching it.
            with self.assertRaises(SystemExit):
                self.run_tool(out, fail_on=fetch_tool.LICENSE_FILES["LICENSE"][0])

            self.assertEqual({p.name: p.read_bytes() for p in out.iterdir()}, before)
            self.assertEqual([p.name for p in Path(tmp).iterdir()], ["vkd3d-proton"], "staging left behind")

    def test_a_failure_on_a_fresh_folder_creates_nothing(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "vkd3d-proton"
            with self.assertRaises(SystemExit):
                self.run_tool(out, fail_on=fetch_tool.LICENSE_FILES["LICENSE"][0])
            self.assertFalse(out.exists())
            self.assertEqual([p.name for p in Path(tmp).iterdir()], [], "staging left behind")


class Publish(unittest.TestCase):
    """publish() itself, which needs no zstd: the CI jobs run Python 3.12, where the release archive cannot be read."""

    FILES = {"a.txt": b"AA", "b.txt": b"B", "c.txt": b"C"}

    def test_publishes_every_file_into_a_new_folder(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "pkg"
            fetch_tool.publish(str(out), self.FILES)
            self.assertEqual({p.name: p.read_bytes() for p in out.iterdir()}, self.FILES)
            self.assertEqual([p.name for p in Path(tmp).iterdir()], ["pkg"], "staging or previous left behind")

    def test_it_replaces_a_previous_package_whole(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "pkg"
            out.mkdir()
            (out / "stale.txt").write_bytes(b"old")
            fetch_tool.publish(str(out), self.FILES)
            self.assertEqual(sorted(p.name for p in out.iterdir()), sorted(self.FILES))
            self.assertEqual([p.name for p in Path(tmp).iterdir()], ["pkg"], "staging or previous left behind")

    def test_an_interruption_during_the_swap_puts_the_previous_package_back(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "pkg"
            out.mkdir()
            (out / "keep.txt").write_bytes(b"before")
            real_rename = fetch_tool.os.rename

            def interrupted(src, dst):
                if str(src).endswith(".staging"):
                    raise KeyboardInterrupt("simulated")
                return real_rename(src, dst)

            fetch_tool.os.rename = interrupted
            try:
                with self.assertRaises(KeyboardInterrupt):
                    fetch_tool.publish(str(out), self.FILES)
            finally:
                fetch_tool.os.rename = real_rename
            self.assertEqual({p.name: p.read_bytes() for p in out.iterdir()}, {"keep.txt": b"before"})
            self.assertEqual([p.name for p in Path(tmp).iterdir()], ["pkg"], "staging or previous left behind")

    def test_a_trailing_separator_is_the_same_folder(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "pkg"
            fetch_tool.publish(str(out) + os.sep, self.FILES)
            self.assertEqual({p.name: p.read_bytes() for p in out.iterdir()}, self.FILES)
            self.assertEqual([p.name for p in Path(tmp).iterdir()], ["pkg"], "staging or previous left behind")

    def test_a_failure_while_the_staging_folder_is_written_keeps_the_previous_package(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "pkg"
            out.mkdir()
            (out / "keep.txt").write_bytes(b"before")
            with self.assertRaises(TypeError):
                fetch_tool.publish(str(out), {"a.txt": b"AA", "b.txt": None})
            self.assertEqual({p.name: p.read_bytes() for p in out.iterdir()}, {"keep.txt": b"before"})
            self.assertEqual([p.name for p in Path(tmp).iterdir()], ["pkg"], "staging or previous left behind")


if __name__ == "__main__":
    unittest.main()
