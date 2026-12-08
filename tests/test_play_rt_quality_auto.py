"""d3d12/scripts/play-nvidia.ps1: LEONIDA_RT_QUALITY=auto is off on cards of 8.5 GB or less (and when the card's
memory is unknown) and medium above. The block is run alone in Windows PowerShell with a given card size."""

import os
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "d3d12" / "scripts" / "play-nvidia.ps1"
BEGIN = "# Begin of the ray tracing quality auto block."
END = "# End of the ray tracing quality auto block."


def block() -> str:
    text = SCRIPT.read_text(encoding="utf-8-sig")
    return text[text.index(BEGIN):text.index(END)]


@unittest.skipUnless(os.name == "nt", "Windows PowerShell launcher")
class RtQualityAutoTests(unittest.TestCase):
    def resolve(self, vram_bytes: int) -> tuple[str, str]:
        script = (
            "$ErrorActionPreference = 'Stop'\n"
            f"$vram = [uint64]{vram_bytes}\n"
            "$settings = @{ LEONIDA_RT_QUALITY = 'auto' }\n"
            "$rtQuality = 'auto'\n"
            + block()
            + "\nWrite-Output \"RESULT=$rtQuality|$($settings.ContainsKey('LEONIDA_RT_QUALITY'))\"\n"
        )
        done = subprocess.run(
            ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", "-"],
            input=script, capture_output=True, text=True, timeout=60,
        )
        line = next(l for l in done.stdout.splitlines() if l.startswith("RESULT="))
        quality, kept = line[len("RESULT="):].split("|")
        return quality, kept

    def test_an_8_gb_card_is_off_and_the_variable_goes(self) -> None:
        self.assertEqual(self.resolve(8 * 2**30), ("off", "False"))

    def test_the_threshold_is_8_and_a_half_gb(self) -> None:
        self.assertEqual(self.resolve(int(8.5 * 2**30)), ("off", "False"))
        self.assertEqual(self.resolve(int(8.5 * 2**30) + 1), ("medium", "True"))

    def test_a_12_gb_card_is_medium(self) -> None:
        self.assertEqual(self.resolve(12 * 2**30), ("medium", "True"))

    def test_an_unknown_card_is_off(self) -> None:
        self.assertEqual(self.resolve(0), ("off", "False"))


if __name__ == "__main__":
    unittest.main()
