"""d3d12/scripts/play-nvidia.ps1: with frame generation on from the start, DLSS's as FSR 3's, the texture queue is
left a fifth of the card's budget (LEONIDA_TEXTURE_ROOM_PERCENT=80) unless a share is set; the runtime's
LEONIDA_ROOM_LINE_FG (on by default) is left to it, and one set by hand stays. The block is run alone in Windows
PowerShell."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "d3d12" / "scripts" / "play-nvidia.ps1"
BEGIN = "# Begin of the frame generation room block."
END = "# End of the frame generation room block."


def block() -> str:
    text = SCRIPT.read_text(encoding="utf-8-sig")
    return text[text.index(BEGIN):text.index(END)]


@unittest.skipUnless(os.name == "nt", "Windows PowerShell launcher")
class FrameGenRoomTests(unittest.TestCase):
    def settings(self, given: dict) -> dict:
        """The launcher's settings after the block, from `given`."""
        pairs = "; ".join(f"{k} = '{v}'" for k, v in given.items())
        with tempfile.TemporaryDirectory() as tmp:
            driver = Path(tmp) / "driver.ps1"
            driver.write_text(
                "$ErrorActionPreference = 'Stop'\n"
                f"$settings = @{{ {pairs} }}\n"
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

    def test_dlss_frame_generation_gets_the_room(self):
        for amount in ("2", "3", "4"):
            got = self.settings({"LEONIDA_FRAME_GEN": amount})
            self.assertEqual(got.get("LEONIDA_TEXTURE_ROOM_PERCENT"), "80", amount)
            self.assertNotIn("LEONIDA_ROOM_LINE_FG", got, amount)

    def test_fsr_frame_generation_gets_the_room(self):
        for kind in ("1", "4", "auto"):
            got = self.settings({"LEONIDA_FSR_FRAMEGEN": kind})
            self.assertEqual(got.get("LEONIDA_TEXTURE_ROOM_PERCENT"), "80", kind)
            self.assertNotIn("LEONIDA_ROOM_LINE_FG", got, kind)

    def test_no_frame_generation_at_the_start_keeps_the_default(self):
        # LEONIDA_FRAME_GEN 1 (and 0) is off: the runtime's amount less one.
        for given in ({}, {"LEONIDA_FRAME_GEN": "1"}, {"LEONIDA_FRAME_GEN": "0"}, {"LEONIDA_FSR_FRAMEGEN": "0"}):
            got = self.settings(given)
            self.assertNotIn("LEONIDA_TEXTURE_ROOM_PERCENT", got, given)
            self.assertNotIn("LEONIDA_ROOM_LINE_FG", got, given)

    def test_a_share_set_by_hand_stays_alone(self):
        got = self.settings({"LEONIDA_FRAME_GEN": "2", "LEONIDA_TEXTURE_ROOM_PERCENT": "90"})
        self.assertEqual(got.get("LEONIDA_TEXTURE_ROOM_PERCENT"), "90")

    def test_the_line_rule_set_by_hand_stays(self):
        got = self.settings({"LEONIDA_FRAME_GEN": "2", "LEONIDA_ROOM_LINE_FG": "0"})
        self.assertEqual(got.get("LEONIDA_TEXTURE_ROOM_PERCENT"), "80")
        self.assertEqual(got.get("LEONIDA_ROOM_LINE_FG"), "0")

    def test_the_block_follows_the_frame_generation_checks(self):
        # After DLSS's is dropped without Streamline or for FSR 3's, and before the environment is filled.
        text = SCRIPT.read_text(encoding="utf-8-sig")
        self.assertLess(text.index("FSR 3 frame generation asked for: DLSS frame generation is left off"), text.index(BEGIN))
        self.assertLess(text.index("Frame generation needs the Streamline files"), text.index(BEGIN))
        self.assertLess(text.index(END), text.index("foreach ($k in $settings.Keys) { Set-Item"))


if __name__ == "__main__":
    unittest.main()
