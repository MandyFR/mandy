"""d3d12/scripts/play-nvidia.ps1, the fresh driver cache block: before the precompile, this game's NVIDIA cache files
(those driver-cache-files.txt notes) are removed and warm-done.txt is put aside when the last precompile found that
cache full, and only then: a new translation alone leaves the cache as it is, and a precompile that started afresh
does not mark it full again (no hour-long precompile at every start). The block is run alone in Windows PowerShell
with a stand-in for leonida.exe and temporary folders: no game, no driver cache of this PC is touched."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "d3d12" / "scripts" / "play-nvidia.ps1"
BEGIN = "        # Begin of the fresh driver cache block."
END = "        # End of the fresh driver cache block."


def block() -> str:
    text = SCRIPT.read_text(encoding="utf-8-sig")
    return text[text.index(BEGIN):text.index(END)]


def ps(value: str) -> str:
    return "'" + value.replace("'", "''") + "'"


@unittest.skipUnless(os.name == "nt", "Windows PowerShell launcher")
class FreshDriverCacheTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        self.cache = root / "DXCache"
        self.pipes = root / "pipelines"
        self.cache.mkdir()
        self.pipes.mkdir()
        for name in ("0002aaaa1111.nvph", "0002aaaa2222.nvph", "ffffother.nvph"):
            (self.cache / name).write_bytes(b"x" * 16)
        (self.pipes / "driver-cache-files.txt").write_text(
            "0002aaaa1111.nvph 16\n0002aaaa2222.nvph 16\nnot-a-cache-file.txt 3\n", encoding="ascii")
        (self.cache / "not-a-cache-file.txt").write_text("keep", encoding="ascii")
        (self.pipes / "warm-done.txt").write_text("oldmark key1\n", encoding="ascii")
        self.root = root

    def tearDown(self):
        self.tmp.cleanup()

    def start(self, made_before: int, env_off: bool = False) -> dict:
        warm = self.root / "fake-leonida.ps1"
        warm.write_text(
            f"Write-Output '93682 pipelines known, {made_before} made before (newmark), 0 bad; 0 to make, 1 processes'\n",
            encoding="utf-8-sig")
        driver = self.root / "driver.ps1"
        driver.write_text(
            "$ErrorActionPreference = 'Stop'\n"
            f"$env:LEONIDA_DRIVER_CACHE_FRESH = {ps('0' if env_off else '')}\n"
            f"$leonida = {ps(str(warm))}\n"
            f"$dxCache = {ps(str(self.cache))}\n"
            f"$pipelineDir = {ps(str(self.pipes))}\n"
            f"$dxNoted = {ps(str(self.pipes / 'driver-cache-files.txt'))}\n"
            "$dxBefore = @{ 'x' = 1 }\n"
            "$warmArgs = @('warm')\n"
            + block()
            + "\n[pscustomobject]@{ args = @($warmArgs); before = $dxBefore.Count } | ConvertTo-Json -Compress\n",
            encoding="utf-8-sig",
        )
        res = subprocess.run(
            ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", str(driver)],
            capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=60,
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        out = res.stdout.strip().splitlines()
        ran = json.loads(out[-1])
        ran["said"] = "\n".join(out[:-1])
        return ran

    def left(self) -> set:
        return {p.name for p in self.cache.iterdir()}

    def test_a_new_translation_alone_keeps_the_cache(self):
        ran = self.start(made_before=0)
        self.assertEqual(len(self.left()), 4)
        self.assertNotIn("--again", ran["args"])
        self.assertTrue((self.pipes / "warm-done.txt").exists())
        self.assertTrue((self.pipes / "driver-cache-files.txt").exists())

    def test_a_translation_made_here_before_keeps_the_cache(self):
        ran = self.start(made_before=90000)
        self.assertEqual(len(self.left()), 4)
        self.assertNotIn("--again", ran["args"])
        self.assertTrue((self.pipes / "warm-done.txt").exists())

    def test_a_cache_seen_full_is_started_afresh(self):
        (self.pipes / "driver-cache-full.txt").write_text("0002aaaa1111.nvph", encoding="ascii")
        ran = self.start(made_before=90000)
        self.assertEqual(self.left(), {"ffffother.nvph", "not-a-cache-file.txt"})
        self.assertIn("--again", ran["args"])
        self.assertEqual(ran["before"], 0)
        self.assertFalse((self.pipes / "driver-cache-full.txt").exists())
        self.assertFalse((self.pipes / "warm-done.txt").exists())
        self.assertTrue((self.pipes / "warm-done.txt.old").exists())
        self.assertFalse((self.pipes / "driver-cache-files.txt").exists())
        self.assertIn("2 old files removed", ran["said"])
        self.assertIn("it was full", ran["said"])

    def test_the_switch_turns_it_off(self):
        (self.pipes / "driver-cache-full.txt").write_text("0002aaaa1111.nvph", encoding="ascii")
        ran = self.start(made_before=0, env_off=True)
        self.assertEqual(len(self.left()), 4)
        self.assertNotIn("--again", ran["args"])

    def test_nothing_happens_without_a_note_of_the_files(self):
        (self.pipes / "driver-cache-full.txt").write_text("0002aaaa1111.nvph", encoding="ascii")
        (self.pipes / "driver-cache-files.txt").unlink()
        ran = self.start(made_before=0)
        self.assertEqual(len(self.left()), 4)
        self.assertNotIn("--again", ran["args"])

    def test_the_precompile_marks_a_full_cache_unless_it_started_afresh(self):
        # Marked full after an ordinary precompile only: a cache emptied just before that one translation fills
        # again would otherwise be emptied at every start.
        text = SCRIPT.read_text(encoding="utf-8-sig")
        self.assertIn("if ($fullMark -and -not $freshWhy) { Set-Content -Path $fullMark", text)
        self.assertEqual(text.count("Set-Content -Path $fullMark"), 1)


if __name__ == "__main__":
    unittest.main()
