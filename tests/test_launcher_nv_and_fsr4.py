"""tools/leonida_launcher.py: the FSR 4 card test (as the beta's play-nvidia.ps1 has it) and the answers of
`leonida nv-profile --cache/--check`, read without any NVIDIA driver or game."""

import importlib.util
import subprocess
import sys
import unittest
from pathlib import Path

PATH = Path(__file__).resolve().parents[1] / "tools" / "leonida_launcher.py"
spec = importlib.util.spec_from_file_location("leonida_launcher_nv", PATH)
launcher = importlib.util.module_from_spec(spec)
sys.argv = [str(PATH)]
spec.loader.exec_module(launcher)


class Fsr4CardTests(unittest.TestCase):
    def test_the_cards_of_the_beta_list(self):
        for name in ("AMD Radeon RX 7900 XTX", "AMD Radeon RX 6600", "AMD Radeon RX 9070 XT",
                     "AMD Radeon 780M Graphics", "AMD Radeon 8060S Graphics"):
            self.assertTrue(launcher.fsr4_card(name), name)

    def test_other_cards(self):
        for name in ("AMD Radeon RX 5700 XT", "AMD Radeon(TM) Graphics", "NVIDIA GeForce RTX 4070",
                     "Intel(R) Arc(TM) A770 Graphics", ""):
            self.assertFalse(launcher.fsr4_card(name), name)


class NvProfileAnswerTests(unittest.TestCase):
    def fake(self, code):
        return lambda *a, **k: subprocess.CompletedProcess(a, code, "", "")

    def test_exit_codes_and_no_runtime(self):
        if not launcher.WINDOWS:
            self.skipTest("Windows only")
        import tempfile, os
        with tempfile.TemporaryDirectory() as repo:
            self.assertIsNone(launcher.nv_profile_answer(repo, "--cache", run=self.fake(0)))
            exe = Path(repo, "d3d12", "target", "diag")
            exe.mkdir(parents=True)
            (exe / "leonida.exe").write_bytes(b"")
            for code in (0, 1, 2):
                self.assertEqual(launcher.nv_profile_answer(repo, "--cache", run=self.fake(code)), code)
            self.assertIsNone(launcher.nv_profile_answer(repo, "--cache", run=self.fake(3)))

    def test_cache_row_words(self):
        self.assertEqual(launcher.nv_cache_status(0)[1], "ok")
        self.assertEqual(launcher.nv_cache_status(1)[1], "warn")
        self.assertEqual(launcher.nv_cache_status(None)[1], "muted")


if __name__ == "__main__":
    unittest.main()
