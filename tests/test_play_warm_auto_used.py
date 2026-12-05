"""d3d12/scripts/play-nvidia.ps1: -PrecompileAll given by hand turns LEONIDA_WARM_AUTO_USED off for the start. The
value must be in $settings (what is copied to the environment after the LEONIDA_* variables are cleared): an
`$env:` assignment before that is erased. The block is run alone in Windows PowerShell."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "d3d12" / "scripts" / "play-nvidia.ps1"
BEGIN = "# Begin of the warm auto-used block."
END = "# End of the warm auto-used block."


def block() -> str:
    text = SCRIPT.read_text(encoding="utf-8-sig")
    return text[text.index(BEGIN):text.index(END)]


@unittest.skipUnless(os.name == "nt", "Windows PowerShell launcher")
class WarmAutoUsedTests(unittest.TestCase):
    def start(self, bound: dict, auto: str) -> str:
        """The value the environment gets, as the script's own clear-then-copy lines would give it."""
        params = "".join(f"$PSBoundParameters['{k}'] = ${str(v).lower()}\n" for k, v in bound.items())
        pa = "$PrecompileAll = $%s\n" % str(bound.get("PrecompileAll", False)).lower()
        with tempfile.TemporaryDirectory() as tmp:
            driver = Path(tmp) / "driver.ps1"
            driver.write_text(
                "$ErrorActionPreference = 'Stop'\n"
                f"$settings = @{{ LEONIDA_WARM_AUTO_USED = '{auto}' }}\n"
                + params + pa + block()
                # What the script does after it: the variables are cleared, then $settings is copied over.
                + "\nGet-ChildItem Env:LEONIDA_* | ForEach-Object { Remove-Item \"Env:$($_.Name)\" }\n"
                "foreach ($k in $settings.Keys) { Set-Item \"Env:$k\" $settings[$k] }\n"
                "$env:LEONIDA_WARM_AUTO_USED\n",
                encoding="utf-8-sig",
            )
            res = subprocess.run(
                ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", str(driver)],
                capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=60,
            )
        self.assertEqual(res.returncode, 0, res.stderr)
        return res.stdout.strip().splitlines()[-1]

    def test_precompile_all_by_hand_turns_it_off(self):
        self.assertEqual(self.start({"PrecompileAll": True}, "1"), "0")

    def test_left_alone_otherwise(self):
        self.assertEqual(self.start({}, "1"), "1")
        self.assertEqual(self.start({"PrecompileAll": False}, "1"), "1")

    def test_the_block_sits_before_the_environment_is_filled(self):
        text = SCRIPT.read_text(encoding="utf-8-sig")
        self.assertLess(text.index(END), text.index("foreach ($k in $settings.Keys) { Set-Item"))
        self.assertNotIn("$env:LEONIDA_WARM_AUTO_USED = '0'", text)


if __name__ == "__main__":
    unittest.main()
