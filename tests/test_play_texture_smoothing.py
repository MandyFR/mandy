"""d3d12/scripts/play-nvidia.ps1's play set caps the texture passes as Darner's launcher does: 24 ms a pass
(LEONIDA_TEXTURE_STAGE_MS, 250 in the runtime when unset) and 8 ms a frame for all of them (LEONIDA_TEXTURE_FRAME_MS,
#3291, off when unset). Read from the script's text; no game and no PowerShell needed."""

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "d3d12" / "scripts" / "play-nvidia.ps1"
DRAW = ROOT / "d3d12" / "crates" / "leonida-gpu" / "src" / "draw.rs"


def play_set() -> str:
    text = SCRIPT.read_text(encoding="utf-8-sig")
    start = text.index("$settings = @{")
    return text[start:text.index("\n}", start)]


class TextureSmoothingTests(unittest.TestCase):
    def test_the_play_set_caps_a_pass_at_24_ms(self):
        self.assertRegex(play_set(), r"LEONIDA_TEXTURE_STAGE_MS = '24'")

    def test_the_play_set_caps_a_frame_at_8_ms(self):
        self.assertRegex(play_set(), r"LEONIDA_TEXTURE_FRAME_MS = '8'")

    def test_the_runtime_still_reads_both_switches(self):
        draw = DRAW.read_text(encoding="utf-8")
        self.assertIn('"LEONIDA_TEXTURE_STAGE_MS"', draw)
        self.assertIn('"LEONIDA_TEXTURE_FRAME_MS"', draw)
        # The frame ceiling takes 1 to 1000 ms; 8 is inside.
        self.assertTrue(re.search(r"filter\(\|&ms\| ms > 0\)\.map\(\|ms\| ms\.min\(1000\)\)", draw))


if __name__ == "__main__":
    unittest.main()
