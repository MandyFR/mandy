"""The gate and the play script start the build they are told to, and the run names it (GATE-BUILD-RELEASE).

`scripts/game-gate.ps1 -Build diag|release` picks `d3d12\\target\\<build>\\leonida.exe`, hashes that exe, passes
`-Build` on to `scripts/play-d3d12.ps1`, which hands it to `d3d12/scripts/play-nvidia.ps1`. Before, the gate always
hashed and started the diag exe, so a release gate could not run and a summary could name the wrong exe.

    python -I tests/test_game_gate_build.py

The PowerShell parts need pwsh (what the gate runs) and are skipped without it; nothing is started, built or
downloaded. No game files.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
GATE = ROOT / "scripts" / "game-gate.ps1"
PLAY = ROOT / "scripts" / "play-d3d12.ps1"
PWSH = shutil.which("pwsh")

sys.path.insert(0, str(ROOT / "tests"))
import test_game_gate  # noqa: E402  (its Fake run folder and the tools/ path)


def pwsh(command, **env):
    res = subprocess.run([PWSH, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", command],
                         env={**os.environ, **env}, capture_output=True, encoding="utf-8", errors="replace",
                         timeout=120)
    return res.returncode, res.stdout.strip(), res.stderr.strip()


class SummaryNamesTheBuild(unittest.TestCase):
    def test_the_summary_keeps_the_build_and_the_exe_of_the_run(self):
        f = test_game_gate.passing()
        f.meta.update(build="release", exe="d3d12\\target\\release\\leonida.exe", built_with="mimalloc")
        run = f.summarize()["run"]
        self.assertEqual((run["build"], run["exe"], run["built_with"]),
                         ("release", "d3d12\\target\\release\\leonida.exe", "mimalloc"))
        # The exe is a path under the checkout, never a drive path (the summary holds no path of the PC).
        self.assertNotRegex(json.dumps(run), r"[A-Za-z]:\\\\")

    def test_a_run_from_a_gate_before_build_reads_as_unknown(self):
        run = test_game_gate.passing().summarize()["run"]
        self.assertIsNone(run["build"])
        self.assertIsNone(run["exe"])


class ScriptText(unittest.TestCase):
    """What the gate writes for the run, read from its text (no PowerShell needed)."""

    def setUp(self):
        self.gate = GATE.read_text(encoding="utf-8-sig")
        self.play = PLAY.read_text(encoding="utf-8-sig")

    def test_the_gate_hashes_and_notes_the_exe_of_its_build(self):
        self.assertIn("$exeName = \"d3d12\\target\\$Build\\leonida.exe\"", self.gate)
        self.assertIn("$exe = Join-Path $repo $exeName", self.gate)
        self.assertIn("$builtWith = Join-Path $repo \"d3d12\\target\\$Build\\built-with.txt\"", self.gate)
        self.assertNotIn("target\\diag\\leonida.exe'", self.gate)
        for field in ("build            = $Build", "exe              = $exeName"):
            self.assertIn(field, self.gate)

    def test_the_launch_line_and_the_detached_start_pass_build_on(self):
        launch = re.search(r"^& \$\(ConvertTo-Quoted \$play\).*$", self.gate, re.M)
        self.assertIsNotNone(launch, "game-gate.ps1: the launch.ps1 line was not found")
        self.assertIn("-Build $Build $PlayArgs", launch.group(0))
        self.assertIn("'-Build'; $Build;", self.gate)

    def test_the_play_script_hands_its_build_to_play_nvidia(self):
        self.assertIn("$exe = Join-Path $runtime \"target\\$Build\\leonida.exe\"", self.play)
        self.assertIn("$launch = @{ Exe = $title; Build = $Build;", self.play)
        # build-nvidia.ps1 makes the diag build: a release start never builds.
        self.assertRegex(self.play, r"if \(-not \$DryRun -and \$Build -eq 'diag' -and \(\$Rebuild")


@unittest.skipUnless(PWSH, "pwsh (PowerShell 7), what the gate runs")
class PowerShellBinding(unittest.TestCase):
    def play_build(self, arguments):
        """$Build as play-d3d12.ps1's param block binds it, without running the script."""
        command = (
            "$ErrorActionPreference = 'Stop'\n"
            "$params = [System.Management.Automation.Language.Parser]::ParseFile($env:TEST_PLAY, [ref]$null, [ref]$null).ParamBlock.Extent.Text\n"
            "$probe = [scriptblock]::Create(\"$params`n`$Build\")\n"
            f"& $probe -Game x -Data x {arguments}\n"
        )
        return pwsh(command, TEST_PLAY=str(PLAY))

    def test_the_play_script_takes_diag_or_release_and_defaults_to_diag(self):
        self.assertEqual(self.play_build("")[1], "diag")
        self.assertEqual(self.play_build("-Build release")[1], "release")
        code, out, _ = self.play_build("-Build debug")
        self.assertNotEqual(code, 0, f"-Build debug was bound: {out}")

    def gate_function(self, name):
        tree = re.search(rf"^function {name}\(.*?^\}}\n", GATE.read_text(encoding="utf-8-sig").replace("\r\n", "\n"),
                         re.M | re.S)
        self.assertIsNotNone(tree, f"game-gate.ps1: {name} was not found")
        return tree.group(0)

    def test_the_gate_refuses_a_second_build_in_play_args(self):
        body = self.gate_function("Test-BuildBound")
        command = body + "\nTest-BuildBound $env:TEST_PLAY $env:TEST_ARGS\n"
        for args, want in (("-SeriesS -NoFrameGen", "False"), ("-SeriesS -Build release", "True"),
                           ("-Build:release", "True"), ("-Build debug", "True"),
                           ("-Adapter 'a -Build release b'", "False"), ("-Rebuild", "False")):
            code, out, err = pwsh(command, TEST_PLAY=str(PLAY), TEST_ARGS=args)
            self.assertEqual((code, out), (0, want), f"{args!r}: {out} {err}")

    def test_the_gate_takes_diag_or_release_only(self):
        params = re.search(r"^param\((.*?)^\)\n", GATE.read_text(encoding="utf-8-sig").replace("\r\n", "\n"),
                           re.M | re.S)
        self.assertIsNotNone(params)
        command = (
            "$ErrorActionPreference = 'Stop'\n"
            f"$probe = {{ param({params.group(1)}) $Build }}\n"
            "& $probe run -Build release\n"
            "& $probe run\n"
            "try { & $probe run -Build debug; 'bound' } catch { 'refused' }\n"
        )
        code, out, err = pwsh(command)
        self.assertEqual((code, out.split()), (0, ["release", "diag", "refused"]), err)


if __name__ == "__main__":
    unittest.main(verbosity=2)
