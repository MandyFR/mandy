"""Exercise the native LLVM builder's job-count choice without compiling LLVM."""
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "build_llvm_mc.ps1"


@unittest.skipUnless(os.name == "nt", "requires Windows PowerShell")
class BuildJobsTest(unittest.TestCase):
    def run_jobs(self, requested):
        text = SCRIPT.read_text(encoding="utf-8-sig")
        match = re.search(r"(?ms)^function Get-BuildJobs[^\n]*\{.*?^\}", text)
        self.assertIsNotNone(match, "Get-BuildJobs is missing")
        with tempfile.TemporaryDirectory(prefix="leonida & jobs ") as directory:
            driver = Path(directory) / "jobs.ps1"
            driver.write_text(
                match.group(0) + f"\nGet-BuildJobs -Requested {requested}\n",
                encoding="utf-8", newline="\n",
            )
            return subprocess.run(
                ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                 "-File", str(driver)],
                capture_output=True, text=True, timeout=30,
            )

    def test_explicit_job_count_is_used(self):
        result = self.run_jobs(2)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(result.stdout.strip(), "2")

    def test_zero_uses_a_positive_default(self):
        result = self.run_jobs(0)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertGreater(int(result.stdout.strip()), 0)

    def test_zero_matches_the_powershell_default(self):
        text = SCRIPT.read_text(encoding="utf-8-sig")
        match = re.search(r"(?ms)^function Get-BuildJobs[^\n]*\{.*?^\}", text)
        self.assertIsNotNone(match, "Get-BuildJobs is missing")
        with tempfile.TemporaryDirectory(prefix="leonida & jobs ") as directory:
            driver = Path(directory) / "default.ps1"
            driver.write_text(
                match.group(0)
                + "\n$chosen = Get-BuildJobs -Requested 0\n"
                + "$default = [Math]::Max(1, [int]([Environment]::ProcessorCount / 2))\n"
                + "if ($chosen -ne $default) { throw \"$chosen is not $default\" }\n"
                + "$chosen\n",
                encoding="utf-8", newline="\n",
            )
            result = subprocess.run(
                ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                 "-File", str(driver)],
                capture_output=True, text=True, timeout=30,
            )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertGreater(int(result.stdout.strip()), 0)

    def test_negative_is_refused(self):
        result = self.run_jobs(-1)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("0 or positive", result.stderr)

    def test_script_refuses_negative_before_setup(self):
        result = subprocess.run(
            ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
             "-File", str(SCRIPT), "-BuildJobs", "-1"],
            cwd=SCRIPT.parents[1], capture_output=True, text=True, timeout=30,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("BuildJobs", result.stderr)


if __name__ == "__main__":
    unittest.main()
