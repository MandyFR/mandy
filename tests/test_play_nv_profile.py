"""d3d12/scripts/play-nvidia.ps1, the NVIDIA shader heap block: every start asks (through Windows' administrator
prompt) to raise NVIDIA's shader heap when `leonida nv-profile --check` says it is not raised, with ray tracing or
without, and never takes the profile away again. The block is run alone in Windows PowerShell
with a stand-in for leonida.exe and for the elevated call, in temporary folders: no driver setting of this PC is
read or changed."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "d3d12" / "scripts" / "play-nvidia.ps1"
BEGIN = "# Begin of the NVIDIA shader heap block."
END = "# End of the NVIDIA shader heap block."


def block() -> str:
    text = SCRIPT.read_text(encoding="utf-8-sig")
    return text[text.index(BEGIN):text.index(END)]


def ps(value: str) -> str:
    return "'" + value.replace("'", "''") + "'"


@unittest.skipUnless(os.name == "nt", "Windows PowerShell launcher")
class NvProfileBlockTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.mark = self.root / "Leonida" / "nv-profile-set.txt"

    def tearDown(self):
        self.tmp.cleanup()

    def start(self, rt: bool, check: int = 1, elevated: int | None = 0, vram_gb: int = 8, off: bool = False,
              ask_off: bool = False) -> dict:
        fake = self.root / "fake-leonida.ps1"
        fake.write_text(f"exit {check}\n", encoding="utf-8-sig")
        answer = "$null" if elevated is None else str(elevated)
        driver = self.root / "driver.ps1"
        driver.write_text(
            "$ErrorActionPreference = 'Stop'\n"
            f"$env:LOCALAPPDATA = {ps(str(self.root))}\n"
            f"$env:LEONIDA_NV_PROFILE = {ps('0' if off else '')}\n"
            f"$env:LEONIDA_NV_HEAP_ASK = {ps('0' if ask_off else '')}\n"
            f"$leonida = {ps(str(fake))}\n"
            "$DryRun = $false\n"
            f"$vram = [uint64]{vram_gb} * 1GB\n"
            "$settings = [ordered]@{}\n"
            + ("$settings['LEONIDA_BVH_BUILDER'] = '1'\n" if rt else "")
            + "$asked = [System.Collections.Generic.List[string]]::new()\n"
            f"$nvElevate = {{ param([string[]]$nvArgs) $asked.Add(($nvArgs -join ' ')); {answer} }}\n"
            + block()
            + "\n[pscustomobject]@{ asked = @($asked) } | ConvertTo-Json -Compress\n",
            encoding="utf-8-sig",
        )
        res = subprocess.run(
            ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", str(driver)],
            capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=60,
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        out = res.stdout.strip().splitlines()
        ran = json.loads(out[-1])
        ran["asked"] = ran["asked"] if isinstance(ran["asked"], list) else [ran["asked"]]
        ran["said"] = "\n".join(out[:-1])
        return ran

    def test_ray_tracing_on_asks_to_raise_the_heap_and_remembers_it(self):
        ran = self.start(rt=True, check=1, vram_gb=8)
        self.assertEqual(ran["asked"], ["nv-profile --mb 1024"])
        self.assertEqual(self.mark.read_text(encoding="ascii").strip(), "1024")

    def test_bigger_cards_get_2_gib(self):
        ran = self.start(rt=True, check=1, vram_gb=16)
        self.assertEqual(ran["asked"], ["nv-profile --mb 2048"])

    def test_nothing_is_asked_when_the_heap_is_raised_already(self):
        ran = self.start(rt=True, check=0)
        self.assertEqual(ran["asked"], [])
        self.assertFalse(self.mark.exists())

    def test_nothing_is_asked_without_an_nvidia_driver(self):
        ran = self.start(rt=True, check=2)
        self.assertEqual(ran["asked"], [])

    def test_a_declined_prompt_leaves_no_mark(self):
        ran = self.start(rt=True, check=1, elevated=None)
        self.assertEqual(ran["asked"], ["nv-profile --mb 1024"])
        self.assertFalse(self.mark.exists())
        self.assertIn("Not raised", ran["said"])

    def test_a_declined_prompt_is_not_asked_again(self):
        self.start(rt=False, check=1, elevated=None)
        self.assertTrue((self.root / "Leonida" / "nv-heap-declined.txt").exists())
        ran = self.start(rt=False, check=1)
        self.assertEqual(ran["asked"], [])

    def test_a_refused_write_is_asked_again(self):
        self.start(rt=False, check=1, elevated=5)
        self.assertFalse((self.root / "Leonida" / "nv-heap-declined.txt").exists())

    def test_the_launchers_no_skips_this_start(self):
        ran = self.start(rt=False, check=1, ask_off=True)
        self.assertEqual(ran["asked"], [])

    def test_without_ray_tracing_it_asks_too(self):
        ran = self.start(rt=False, check=1, vram_gb=8)
        self.assertEqual(ran["asked"], ["nv-profile --mb 1024"])
        self.assertEqual(self.mark.read_text(encoding="ascii").strip(), "1024")

    def test_without_ray_tracing_the_profile_stays(self):
        self.mark.parent.mkdir(parents=True)
        self.mark.write_text("1024", encoding="ascii")
        ran = self.start(rt=False, check=0)
        self.assertEqual(ran["asked"], [])
        self.assertTrue(self.mark.exists())

    def test_without_ray_tracing_nothing_is_asked_on_other_cards(self):
        ran = self.start(rt=False, check=2)
        self.assertEqual(ran["asked"], [])

    def test_the_switch_turns_it_off(self):
        ran = self.start(rt=True, check=1, off=True)
        self.assertEqual(ran["asked"], [])


class CacheSizeBlockTests(unittest.TestCase):
    """The NVIDIA shader cache size block: a warning when `leonida nv-profile --cache` says it is not Unlimited."""

    def run_block(self, code: int, said: str) -> str:
        text = SCRIPT.read_text(encoding="utf-8-sig")
        part = text[text.index("# Begin of the NVIDIA shader cache size block."):text.index("# End of the NVIDIA shader cache size block.")]
        with tempfile.TemporaryDirectory() as tmp:
            fake = Path(tmp) / "fake-leonida.ps1"
            fake.write_text(f"Write-Output {ps(said)}\nexit {code}\n", encoding="utf-8-sig")
            driver = Path(tmp) / "driver.ps1"
            driver.write_text(
                "$ErrorActionPreference = 'Stop'\n$env:LEONIDA_NV_PROFILE = ''\n"
                f"$leonida = {ps(str(fake))}\n$DryRun = $false\n" + part,
                encoding="utf-8-sig",
            )
            res = subprocess.run(
                ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", str(driver)],
                capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=60,
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            return res.stdout + res.stderr

    @unittest.skipUnless(os.name == "nt", "Windows PowerShell launcher")
    def test_a_limited_cache_is_warned_about(self):
        out = self.run_block(1, "NVIDIA shader cache size: the driver's default (limited)")
        self.assertIn("not Unlimited (the driver's default (limited))", out)

    @unittest.skipUnless(os.name == "nt", "Windows PowerShell launcher")
    def test_unlimited_and_no_nvidia_say_nothing(self):
        self.assertNotIn("not Unlimited", self.run_block(0, "NVIDIA shader cache size: Unlimited"))
        self.assertNotIn("not Unlimited", self.run_block(2, "no answer: nvapi64.dll is not on this PC"))


if __name__ == "__main__":
    unittest.main()
