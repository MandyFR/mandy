"""d3d12/scripts/play-nvidia.ps1, the kept mip levels block: above 12 GB of video memory a start sets
LEONIDA_KEPT_MIPS_MB=2048 (the runtime's own cap, 512 MiB at most, costs frames there with event memory); at 12 GB or
less, or when the size is unknown, nothing is set; a value the start already has (-More or the launcher's Advanced
mode, the F1 menu's file) is kept. The block is run alone in Windows PowerShell."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "d3d12" / "scripts" / "play-nvidia.ps1"
BEGIN = "# Kept mip levels on cards above 12 GB."
END = "# End of the kept mip levels block."
KEY = "LEONIDA_KEPT_MIPS_MB"


def block() -> str:
    text = SCRIPT.read_text(encoding="utf-8-sig")
    return text[text.index(BEGIN):text.index(END)]


def ps(value: str) -> str:
    return "'" + value.replace("'", "''") + "'"


@unittest.skipUnless(os.name == "nt", "Windows PowerShell launcher")
class KeptMipsBigCardTests(unittest.TestCase):
    def start(self, vram: int, settings: dict | None = None) -> dict:
        table = "; ".join(f"{ps(k)} = {ps(v)}" for k, v in (settings or {}).items())
        with tempfile.TemporaryDirectory() as tmp:
            driver = Path(tmp) / "driver.ps1"
            driver.write_text(
                "$ErrorActionPreference = 'Stop'\n"
                f"$vram = [uint64]{vram}\n"
                f"$settings = @{{ {table} }}\n"
                + block()
                + "\n$settings | ConvertTo-Json -Compress\n",
                encoding="utf-8-sig",
            )
            res = subprocess.run(
                ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", str(driver)],
                capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=60,
            )
        self.assertEqual(res.returncode, 0, res.stderr)
        return json.loads(res.stdout.strip().splitlines()[-1])

    def test_8_gb_sets_nothing(self):
        self.assertNotIn(KEY, self.start(8 * 1024 ** 3))

    def test_12_gb_sets_nothing(self):
        self.assertNotIn(KEY, self.start(12 * 1024 ** 3))

    def test_16_and_24_gb_get_2048(self):
        self.assertEqual(self.start(16 * 1024 ** 3)[KEY], "2048")
        self.assertEqual(self.start(24 * 1024 ** 3)[KEY], "2048")

    def test_unknown_size_sets_nothing(self):
        self.assertNotIn(KEY, self.start(0))

    def test_the_players_value_is_kept(self):
        self.assertEqual(self.start(24 * 1024 ** 3, {KEY: "1024"})[KEY], "1024")
        self.assertEqual(self.start(16 * 1024 ** 3, {KEY: "0"})[KEY], "0")

    def test_the_block_runs_after_the_players_values_are_in(self):
        # -More (the launcher's Advanced mode) and the F1 menu's file are applied to $settings before the block.
        text = SCRIPT.read_text(encoding="utf-8-sig")
        self.assertLess(text.index("foreach ($k in $More.Keys) { if (-not ($MenuRestart"), text.index(BEGIN))
        self.assertLess(text.index("if ($v) { $settings[$k] = $v } else { $settings.Remove($k) }"), text.index(BEGIN))


if __name__ == "__main__":
    unittest.main()
