"""The autopilot benchmark and its ABBA with a program that only writes logs in leonida.exe's place: no game, no card.

    python -I tools/autopilot-bench/test_autopilot_bench.py

Every line of those logs is invented, in the words of the code that writes the real ones (`native/crates/leonida-native-pc/src/session.rs`
and `apps/leonida/src/native.rs` for the native engine, `crates/leonida-gpu/src/host.rs` for the usual one). Windows only: the bench is
PowerShell. All runs are made at once, for each waits five seconds.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
SETTING = "come back only after the card was full"

# What stands in leonida.exe's place. FAKE_KIND says what goes wrong; LEONIDA_X=1 is the measured setting: each frame is 5 ms shorter.
FAKE = r'''
import os, pathlib, re, sys
pathlib.Path(__file__).with_name("started").write_text("")
kind, on = os.environ["FAKE_KIND"], os.environ.get("LEONIDA_X") == "1"
native = os.environ.get("LEONIDA_NATIVE") == "1"
NAME = "leonida_native_gpu::host" if native else "leonida_gpu::host"
at = lambda second, target, text: f"2026-01-01T10:00:{second:09.6f}Z  INFO {target}: {text}\n"
def figures(second, ms, used, seconds=5):
    fps = f"{1000 / ms:.1f} fps, {ms:.1f} ms/frame"
    times = f"times between presents over {seconds * 1000 / ms:.0f} frames: shortest 9.0 ms, median {ms:.1f}, 95th percentile {ms + 5:.1f}, 99th {ms + 9:.1f}, longest {ms + 50:.1f}"
    if not native:
        return at(second, NAME, times) + at(second, NAME, f"{fps} (7.5 ms preparing: copies 1.0 ms 2.0 MB)")
    memory = f"card memory: the card's own in use {used} MB of a budget of 7189 MB, the PC's shared with the card in use {used - 3000} MB"
    return at(second, NAME, times) + at(second, NAME, f"{fps}, 5000 draws/frame") + at(second, NAME, memory)
ms = 35.0 if on else 40.0
log = ""
if on and kind != "inactive":
    log += at(1, "leonida_native_pc::render", "PC renderer: textures come back only after the card was full (LEONIDA_X)")
log += figures(5, 500.0, 6999)  # the menus: not of the laps
log += at(10, "lua", "AUTOPILOT Benchmark start: at 1.0 2.0 3.0, the start is 1.0 2.0 3.0 (0.0 m apart)")
log += figures(12, 500.0, 6999)  # said in the lap, but three of its five seconds were before it
if kind != "nothing":
    # (The last one is longer, as after a long frame: the mean of the windows is not that of the frames.)
    log += figures(17, ms, 5000) + figures(22, ms, 5010) + figures(28, ms * 2, 5100, 6)
if kind != "unfinished":
    log += at(30, "lua", "AUTOPILOT Benchmark: lap 1 in 20.0 s, 25.0 fps")
log += figures(33, 500.0, 6999)  # begun in the lap, and gone on after it
if kind in ("fractions", "whole seconds"):
    # The first window began in the loading by what the rounding hides: 102 frames of 49.0 ms are 4.998 s, and up to 5.003 s;
    # 100 of 50.0 ms up to 5.005 s. The last but one is said 50 ms before the lap is over.
    first, end = (10.999, 31.95) if kind == "fractions" else (10, 30)
    log = at(first, "lua", "AUTOPILOT Benchmark start: at 1.0 2.0 3.0")
    log += figures(16, 49.0, 6999, 4.998) if kind == "fractions" else figures(16, 50.0, 6999)
    log += figures(21.9, 35.0, 5000) + figures(26.9, 35.0, 5010) + figures(end - 0.05, 35.0, 5100)
    log += at(end, "lua", "AUTOPILOT Benchmark: lap 1 in 20.0 s, 25.0 fps") + figures(36, 500.0, 6999)
if kind == "begun anew":
    # (Another start and its lap, after the first's. What was at 33 s is none of the second's.)
    log += at(34, "lua", "AUTOPILOT Benchmark start: at 1.0 2.0 3.0") + figures(40, 40.0, 5000) + figures(45, 40.0, 5010)
    log += at(50, "lua", "AUTOPILOT Benchmark: lap 1 in 16.0 s, 25.0 fps")
if kind == "begun again":
    # (The drive is in the second log of the run; native.log has only the line of a start that the player saves.)
    pathlib.Path(os.environ["LEONIDA_NATIVE_LOG_FILE"]).with_name("native-again2.log").write_text(log, encoding="utf-8")
    log = at(3, "lua", "AUTOPILOT Benchmark start: 1 2 3, heading 90")
if kind == "whole seconds":
    log = re.sub(r"(?m)^(\S+)\.\d+Z", r"\1Z", log)
print("leonida        build test (a development build, not a release), commit 0123456789ab")
if native:
    print("native engine  asked for (LEONIDA_NATIVE=1)")
if kind == "usual":
    print("native engine  not used: no card for it. The usual engine starts (LEONIDA_NATIVE)")
elif native:
    pathlib.Path(os.environ["LEONIDA_NATIVE_LOG_FILE"]).write_text(log, encoding="utf-8")
if kind == "usual" or not native:
    native, NAME = False, "leonida_gpu::host"
    sys.stderr.write(log if kind != "usual" else at(10, "lua", "Benchmark start:") + figures(15, ms, 0) + at(30, "lua", "Benchmark: lap 1 in 20.0 s"))
if kind != "unfinished":
    mod = pathlib.Path(os.environ["LEONIDA_MODS"], "autopilot", "benchmark-report.txt")
    mod.write_text("lap        seconds   frames  avg fps\n1             20.0      500     25.0\n", encoding="utf-8")
'''


class Run:
    """One start of a script of the bench, in a folder of its own."""

    def __init__(self, script: str, kind: str, *args: str, out: str = "", data: str | None = "data", before=None, marked: bool = True, shell: str = "", **env: str):
        self.folder = tempfile.TemporaryDirectory(prefix="leonida-bench-test-")
        self.at = Path(self.folder.name).resolve()
        (self.at / "fake.py").write_text(FAKE, encoding="utf-8")
        (self.at / "leonida.cmd").write_text(f'@"{sys.executable}" -I "%~dp0fake.py"\n', encoding="utf-8")
        (self.at / "game.exe").write_bytes(b"")
        self.out = Path(out) if out else self.at / "out"
        if before:
            before(self.at)
        if data and marked:
            (self.at / data).mkdir(parents=True, exist_ok=True)
            (self.at / data / "bench-folder.txt").touch()
        leonida = self.at / ("leonida.exe" if (self.at / "leonida.exe").exists() else "leonida.cmd")
        ini = f"game = {self.at / 'game.exe'}\nleonida = {leonida}\nout = {self.out}\nlaps = 1\nvehicle = sultan\nexit = true\nmax_minutes = 1\n"
        (self.at / "bench.ini").write_text(ini, encoding="utf-8")
        own = {name: value for name, value in os.environ.items() if not name.upper().startswith("LEONIDA_")}
        command = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(HERE / script), "-Ini", str(self.at / "bench.ini"), *(word.replace("$at", str(self.at)) for word in args)]
        if script.endswith("Abba.ps1"):
            command += ["-Out", str(self.out), "-Pairs", "1"]
        if shell:
            # In a shell that goes on afterwards, whatever becomes of the script. ($0: the script with its words.)
            asked = " ".join(word if word.startswith("-") else f"'{word}'" for word in command[5:])
            command = [*command[:4], "-Command", shell.replace("$at", str(self.at)).replace("$0", f"try {{ & {asked} }} catch {{ \"$_\" }}")]
        # (The folders of this PC's player are none of a test's business: it has a player of its own.)
        own |= {"APPDATA": str(self.at / "roaming"), "LOCALAPPDATA": str(self.at / "local")}
        own |= {} if data is None else {"LEONIDA_DATA_DIR": str(self.at / data)}
        env = {name: value.replace("$at", str(self.at)) for name, value in env.items()}
        done = subprocess.run(command, env=own | env | {"FAKE_KIND": kind}, capture_output=True, stdin=subprocess.DEVNULL, timeout=300)
        # (The console's own code page, and it breaks the lines of an error where the window would end.)
        self.code, self.said = done.returncode, re.sub(r"\s+", " ", (done.stdout + done.stderr).decode("utf-8", "replace"))

    def text(self, name: str) -> str:
        """The files of that name, the first run's first."""
        return "\n".join(file.read_text(encoding="utf-8-sig") for file in sorted(self.out.rglob(name)))


def report_of(fps="45.0", p95="45.5", p99="49.0") -> str:
    return f"windows 4, fps avg {fps}, fps 10th percentile 31.0, preparing median 7.0 ms\npresent times: 95th percentile median {p95} ms, 99th median {p99} ms, longest 550.0 ms\n"


def session(at: Path, *reports: str):
    """An ABBA's folder, `old`, with these reports of its runs."""
    (at / "old").mkdir()
    (at / "old" / "arms.txt").write_text("LEONIDA_X=0\nLEONIDA_X=1\nLEONIDA_X=0\nLEONIDA_X=1\n", encoding="utf-8")
    runs = "# n arm kind report\n"
    for n, (arm, said) in enumerate(zip("ABBA" * 2, reports), 1):
        (at / "old" / f"{n}.txt").write_text(f"# autopilot benchmark, leonida test\n# settings: LEONIDA_X={int(arm == 'B')}\n{said}", encoding="utf-8")
        runs += f"{n} {arm} measured {at / 'old' / f'{n}.txt'}\n"
    (at / "old" / "runs.txt").write_text(runs, encoding="utf-8")


def launcher_says(at: Path, **folders):
    """The launcher's saved settings, with the player's own folder."""
    config = at / "roaming" / "app.mandy.launcher" / "launcher-config.json"
    config.parent.mkdir(parents=True)
    config.write_text(json.dumps({"paths": {"dataDir": str(at / "mine")}} | folders), encoding="utf-8")


def linked(at: Path):
    """`link` is another name of the folder the launcher has."""
    launcher_says(at)
    (at / "mine" / "7952987A").mkdir(parents=True)
    subprocess.run(["cmd", "/c", "mklink", "/J", str(at / "link"), str(at / "mine")], check=True, capture_output=True)


def stand_in(at: Path):
    """A leonida.exe that only waits, and ends by itself. What it is started with first is the name of its file with its number."""
    (at / "wait.cs").write_text(
        "class Wait { static void Main(string[] a) { System.IO.File.WriteAllText(System.IO.Path.Combine(System.AppDomain.CurrentDomain.BaseDirectory, a[0] + \".pid\"), "
        "System.Diagnostics.Process.GetCurrentProcess().Id.ToString()); System.Threading.Thread.Sleep(90000); } }", encoding="utf-8")
    csc = Path(os.environ["WINDIR"], "Microsoft.NET", "Framework64", "v4.0.30319", "csc.exe")
    subprocess.run([csc, "/nologo", f"/out:{at / 'leonida.exe'}", str(at / "wait.cs")], check=True, capture_output=True)


# A shell where the player starts a leonida.exe of that path (Play), and that says which of the two is there afterwards. It ends what is left of them, and
# nothing else. Each wait of the script is a second and counts as one minute, so that the bench's limit comes soon.
PLAYER = """$later = 0
function Start-Sleep { $global:later += 60; Microsoft.PowerShell.Utility\\Start-Sleep 1 }
function Get-Date { if ($args) { Microsoft.PowerShell.Utility\\Get-Date @args } else { (Microsoft.PowerShell.Utility\\Get-Date).AddSeconds($later) } }
function Play { $global:player = Start-Process '$at\\leonida.exe' player -WindowStyle Hidden -PassThru; while (-not (Test-Path '$at\\player.pid')) { [Threading.Thread]::Sleep(50) } }
function Left($file) { if (Test-Path $file) { Get-Process -Id (Get-Content $file) -ErrorAction SilentlyContinue | Where-Object { $_.Path -like '$at\\*' } } }
WHEN
$0
$run = Left '$at\\run.pid'
"the player's=[$(-not $player.HasExited)] the bench's=[$(if (Test-Path '$at\\run.pid') { [bool]$run } else { 'never began' })]"
@($player) + $run | Where-Object { $_ -and -not $_.HasExited } | Microsoft.PowerShell.Management\\Stop-Process -Force"""
# Windows' own answer where a process cannot be stopped: as it is ending at that very moment (END: it does), or for good.
NO_STOP = "function Stop-Process { [CmdletBinding()] param([Parameter(ValueFromPipeline)]$InputObject, [switch]$Force) process { END; Write-Error 'Access is denied' } }"
GOES_ON = NO_STOP.replace("END; ", "") + "; function Wait-Process { }"
# (The leonida.exe of the other arm, in `b`.)
OTHER = """
$other = Left '$at\\b\\run.pid'
"the other arm's=[$(if (Test-Path '$at\\b\\run.pid') { [bool]$other } else { 'never began' })]"
$other | Microsoft.PowerShell.Management\\Stop-Process -Force"""


def two_stand_ins(at: Path):
    stand_in(at)
    (at / "b").mkdir()
    shutil.copy(at / "leonida.exe", at / "b")


def other_name(at: Path):
    """A leonida-A.exe that does no harm: Windows' own hostname.exe, which ends at once."""
    shutil.copy(Path(os.environ["WINDIR"], "System32", "hostname.exe"), at / "leonida-A.exe")


# A Windows where each run begins in the same second, and the folder of another run of that second.
SECOND = "function Get-Date { if ($args) { '20260101-100000' } else { Microsoft.PowerShell.Utility\\Get-Date } }; $0"
another_run = lambda at: (at / "out" / "20260101-100000").mkdir(parents=True)


# What the shell had before, and what it has after ($0: the script). A name it did not have is not there, not even empty.
SHELL = "$env:LEONIDA_MODS = 'my mods'; $0; foreach ($n in 'GAME_ACTIONS', 'MODS', 'NATIVE_LOG_FILE', 'X', 'BENCH_OUT') { \"$n=[$(if (Test-Path env:LEONIDA_$n) { (Get-Item env:LEONIDA_$n).Value } else { 'none' })]\" }"
AFTER = "GAME_ACTIONS=[none] MODS=[my mods] NATIVE_LOG_FILE=[none] X=[none] BENCH_OUT=[none]"
# A Windows that writes 42,5.
FRENCH = "[Threading.Thread]::CurrentThread.CurrentCulture = 'fr-FR'; $0"
NATIVE = {"LEONIDA_NATIVE": "1"}
ARMS = ["-A", "LEONIDA_X=0", "-B", "LEONIDA_X=1"]
BENCH, ABBA = "Run-AutopilotBench.ps1", "Run-AutopilotAbba.ps1"
FRENCH_ONE, ENGLISH_ONE = report_of("42,5", "45,5", "49,0"), report_of("45.0", "1,045.5", "1,049.0")
reread = lambda *reports: Run(ABBA, "good", "-Reread", "$at/old", shell=FRENCH, before=lambda at: session(at, *reports))
CASES = {
    "native": lambda: Run(BENCH, "good", "-Proof", SETTING, LEONIDA_X="1", **NATIVE),
    "native fractions": lambda: Run(BENCH, "fractions", **NATIVE),
    "native whole seconds": lambda: Run(BENCH, "whole seconds", **NATIVE),
    "native begun anew": lambda: Run(BENCH, "begun anew", **NATIVE),
    "native begun again": lambda: Run(BENCH, "begun again", **NATIVE),
    "native begun anew, two laps": lambda: Run(BENCH, "begun anew", LEONIDA_BENCH_LAPS="2", **NATIVE),
    "native unasked": lambda: Run(BENCH, "good", **NATIVE),
    "native nothing": lambda: Run(BENCH, "nothing", **NATIVE),
    "native unfinished": lambda: Run(BENCH, "unfinished", **NATIVE),
    "native inactive": lambda: Run(BENCH, "inactive", "-Proof", SETTING, LEONIDA_X="1", **NATIVE),
    "native too much": lambda: Run(BENCH, "good", "-Without", SETTING, LEONIDA_X="1", **NATIVE),
    "native not used": lambda: Run(BENCH, "usual", **NATIVE),
    "native in the repository": lambda: Run(BENCH, "good", out=str(HERE / "bench-out"), **NATIVE),
    "native no folder": lambda: Run(BENCH, "good", data=None, **NATIVE),
    "native usual folder": lambda: Run(BENCH, "good", data="local/x/../LEONIDA/data", **NATIVE),
    "native launcher's folder": lambda: Run(BENCH, "good", data="link", before=linked, **NATIVE),
    "native folder of before": lambda: Run(BENCH, "good", data="old", before=lambda at: launcher_says(at, dataDirsUsed=[str(at / "old")]), **NATIVE),
    "native package's folder": lambda: Run(BENCH, "good", before=lambda at: (at / "data" / "7952987A").mkdir(parents=True), **NATIVE),
    "native unread launcher": lambda: Run(BENCH, "good", before=lambda at: (launcher_says(at), (at / "roaming/app.mandy.launcher/launcher-config.json").write_text("{")), **NATIVE),
    "native unmarked folder": lambda: Run(BENCH, "good", data="elsewhere", before=lambda at: (at / "elsewhere" / "7952987A").mkdir(parents=True), marked=False, **NATIVE),
    "native own folder": lambda: Run(BENCH, "good", before=launcher_says, **NATIVE),
    "native shell": lambda: Run(BENCH, "good", shell=SHELL, **NATIVE),
    "native shell no start": lambda: Run(BENCH, "good", shell=SHELL, before=lambda at: (at / "leonida.cmd").rename(at / "gone.cmd"), **NATIVE),
    "abba native shell": lambda: Run(ABBA, "nothing", *ARMS, "-ProofB", SETTING, shell=SHELL, **NATIVE),
    "player plays": lambda: Run(BENCH, "good", before=stand_in, shell=PLAYER.replace("WHEN", "Play")),
    # (Between the bench's look and its own start, as it copies the mod.)
    "player begins": lambda: Run(BENCH, "good", before=stand_in, shell=PLAYER.replace("WHEN", "function Copy-Item { Play; Microsoft.PowerShell.Management\\Copy-Item @args }")),
    "bench's ends by itself": lambda: Run(BENCH, "good", before=stand_in, shell=PLAYER.replace("WHEN", NO_STOP.replace("END", "$InputObject.Kill(); $InputObject.WaitForExit()"))),
    "bench's goes on": lambda: Run(BENCH, "good", before=stand_in, shell=PLAYER.replace("WHEN", GOES_ON)),
    # (Arm A's is the one of bench.ini.)
    "abba beside the other arm's": lambda: Run(ABBA, "good", "-LeonidaB", "$at/b/leonida.exe", "-Warmup", "0", before=two_stand_ins, shell=PLAYER.replace("WHEN", GOES_ON) + OTHER),
    "other name": lambda: Run(BENCH, "good", before=other_name, LEONIDA_BENCH_LEONIDA="$at/leonida-A.exe"),
    "abba other name": lambda: Run(ABBA, "good", "-LeonidaB", "$at/leonida-A.exe", before=other_name),
    "same second": lambda: Run(BENCH, "good", before=another_run, shell=SECOND),
    "usual no folder": lambda: Run(BENCH, "good", data=None),
    "usual unmarked folder": lambda: Run(BENCH, "good", marked=False),
    "usual": lambda: Run(BENCH, "good", shell=FRENCH),
    "abba native": lambda: Run(ABBA, "good", *ARMS, "-ProofB", SETTING, **NATIVE),
    "abba native nothing": lambda: Run(ABBA, "nothing", *ARMS, "-ProofB", SETTING, **NATIVE),
    "abba native inactive": lambda: Run(ABBA, "inactive", *ARMS, "-ProofB", SETTING, **NATIVE),
    "abba native unproved": lambda: Run(ABBA, "good", *ARMS, **NATIVE),
    "abba native same proof": lambda: Run(ABBA, "good", *ARMS, "-ProofA", SETTING, "-ProofB", SETTING, **NATIVE),
    "abba both engines": lambda: Run(ABBA, "good", "-A", "LEONIDA_NATIVE=0", "-B", "LEONIDA_NATIVE=1"),
    "abba usual": lambda: Run(ABBA, "good", *ARMS, shell=FRENCH),
    "abba native french": lambda: Run(ABBA, "good", *ARMS, "-ProofB", SETTING, shell=FRENCH, **NATIVE),
    "abba of before": lambda: reread(FRENCH_ONE, ENGLISH_ONE, ENGLISH_ONE, FRENCH_ONE),
    # (A plain space, one that does not break, and a narrow one: what the thousands are parted with depends on the PowerShell.)
    "abba spaces": lambda: reread(FRENCH_ONE, report_of("45,0", "1\u00a0045,5", "1 049,0"), report_of("45,0", "1\u202f045,5", "1\u00a0049,0"), FRENCH_ONE),
    "abba lacking": lambda: reread(*[report_of()] * 7, report_of().split("present")[0]),
    "abba unread": lambda: reread(*[report_of(p95="45;5")] * 4),
}


@unittest.skipUnless(sys.platform == "win32", "the bench is PowerShell on Windows")
class AutopilotBench(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with ThreadPoolExecutor(len(CASES)) as pool:
            runs = {name: pool.submit(case) for name, case in CASES.items()}
        cls.runs = {name: run.result() for name, run in runs.items()}

    @classmethod
    def tearDownClass(cls):
        for run in cls.runs.values():
            run.folder.cleanup()

    def refused(self, name: str, why: str):
        """It says why, ends as failed, and the run it is about (an ABBA's last one) has no figure; nor is there a table."""
        run = self.runs[name]
        self.assertIn(why, run.said)
        self.assertEqual(run.code, 1, run.said)
        self.assertEqual(run.text("abba.txt"), "")
        last = [file.read_text(encoding="utf-8-sig") for file in sorted(run.out.rglob("report.txt"))][-1:]
        for word in ("fps avg", "present times", "card memory: in use", "avg fps", "median A"):
            self.assertNotIn(word, "".join([run.said, *last]))

    def test_native_has_its_frame_times_and_the_card_s_memory(self):
        run = self.runs["native"]
        report = run.text("report.txt")
        self.assertEqual(run.code, 0, run.said)
        # (143, 143 and 86 frames in 5.005, 5.005 and 6.02 s; the mean of 28.6, 28.6 and 14.3 fps would be 23.8. The two windows that
        # are only partly in the lap are none of them.)
        self.assertIn("windows 3, fps avg 23.2, fps 10th percentile 14.3, ms/frame median 35.0; dropped 2 (not wholly inside the laps)\n", report)
        self.assertIn("present times: 95th percentile median 40.0 ms, 99th median 44.0 ms, longest 120.0 ms\n", report)
        self.assertIn("card memory: in use median 5010 MB, most 5100 MB, budget at least 7189 MB; the PC's shared with the card median 2010 MB, most 2100 MB\n", report)
        self.assertRegex(report, rf"(?m)^# proof: 2026-01-01T10:00:01\S+ +INFO .*{SETTING}")
        self.assertIn("avg fps", report)
        self.assertEqual(len(list(run.out.rglob("native.log"))), 1)

    def test_native_counts_no_window_that_only_rounding_puts_inside(self):
        """Nor does it leave out one that the log's fractions of a second show to be inside."""
        for name, line in {
            "native fractions": "windows 3, fps avg 28.6, fps 10th percentile 28.6, ms/frame median 35.0; dropped 2 (",
            "native whole seconds": "windows 3, fps avg 28.6, fps 10th percentile 28.6, ms/frame median 35.0; dropped 1 (",
        }.items():
            with self.subTest(name):
                self.assertIn(line, self.runs[name].text("report.txt"))

    def test_native_counts_the_laps_after_the_last_start(self):
        with self.subTest("one lap asked: the second drive's figures"):
            run = self.runs["native begun anew"]
            self.assertEqual(run.code, 0, run.said)
            self.assertIn("windows 2, fps avg 25.0, fps 10th percentile 25.0, ms/frame median 40.0; dropped 0 (", run.text("report.txt"))
        with self.subTest("two laps asked: one of each drive is not two"):
            self.refused("native begun anew, two laps", "no measurement: 1 of 2 laps were driven to the end")

    def test_native_reads_the_log_that_has_the_start(self):
        run = self.runs["native begun again"]
        self.assertEqual(run.code, 0, run.said)
        # (No setting asked: 40 ms a frame, 325 frames in 16 s.)
        self.assertIn("windows 3, fps avg 20.3,", run.text("report.txt"))

    def test_a_program_of_another_name_is_refused(self):
        """Windows would not show it among the leonidas, so nothing would wait for it or stop it."""
        for name in ("other name", "abba other name"):
            with self.subTest(name):
                self.refused(name, "the bench only sees a program named leonida.exe")
                self.assertEqual(list(self.runs[name].out.rglob("leonida.log")), [], "it began")

    def test_a_run_takes_no_folder_of_another(self):
        run = self.runs["same second"]
        self.assertIn("the run's own folder could not be made", run.said)
        self.assertFalse((run.at / "started").exists(), "it began")
        self.assertEqual(list((run.out / "20260101-100000").iterdir()), [])

    def test_native_says_when_no_setting_was_asked_about(self):
        run = self.runs["native unasked"]
        self.assertEqual(run.code, 0, run.said)
        self.assertIn("# proof: not asked for", run.text("report.txt"))

    def test_native_without_a_measurement_says_so_and_gives_no_number(self):
        self.refused("native nothing", "no measurement: the log has no frame times")
        self.refused("native unfinished", "no measurement: 0 of 1 laps")
        self.refused("abba native nothing", "the warm-up run 1 wrote no measures: the log has no frame times")

    def test_a_setting_that_was_never_active_stops_it(self):
        self.refused("native inactive", f'no measurement: no line of the log matches "{SETTING}"')
        self.refused("native too much", "no measurement: the log has a line that must not be there")
        self.refused("abba native inactive", f'the warm-up run 2 wrote no measures: no line of the log matches "{SETTING}"')
        self.refused("abba native unproved", "-ProofA or -ProofB")
        self.refused("abba native same proof", "-ProofA or -ProofB")

    def test_the_usual_engine_s_figures_are_never_given_for_native(self):
        self.refused("native not used", "no measurement: the native engine did not play: no card for it")
        self.refused("abba both engines", "one arm is the native engine and the other is not")

    def test_native_never_plays_with_the_player_s_own_saves(self):
        for name, why in {
            "native no folder": "LEONIDA_DATA_DIR is not set",
            "native usual folder": "is the player's own",
            "native launcher's folder": "is the player's own",
            "native folder of before": "is the player's own",
            "native package's folder": "is the player's own",
            "native unread launcher": "could not be read",
            "native unmarked folder": "has no bench-folder.txt",
        }.items():
            with self.subTest(name):
                self.refused(name, why)
                self.assertFalse((self.runs[name].at / "started").exists(), "it began")
        self.assertEqual(self.runs["native own folder"].code, 0, self.runs["native own folder"].said)

    def test_the_usual_engine_plays_with_them_and_says_so(self):
        for name, why in {"usual no folder": "LEONIDA_DATA_DIR is not set", "usual unmarked folder": "has no bench-folder.txt"}.items():
            with self.subTest(name):
                run = self.runs[name]
                self.assertEqual(run.code, 0, run.said)
                self.assertIn(why, run.said)
                self.assertIn("windows 4", run.text("report.txt"))
        self.assertNotIn("LEONIDA_DATA_DIR", self.runs["usual"].said)

    def test_a_leonida_of_the_player_s_is_never_stopped(self):
        plays, begins = self.runs["player plays"], self.runs["player begins"]
        with self.subTest("before the bench: it does not start"):
            self.assertIn("the player's=[True] the bench's=[never began]", plays.said)
            self.assertIn("is already running", plays.said)
            self.assertFalse(plays.out.exists())
        with self.subTest("before the bench's own: only that one is stopped"):
            self.assertIn("the player's=[True] the bench's=[False]", begins.said)
            self.assertIn("stopped after 1 min", begins.said)

    def test_the_report_is_written_whatever_becomes_of_the_stop(self):
        ends, goes_on = self.runs["bench's ends by itself"], self.runs["bench's goes on"]
        with self.subTest("it ends by itself meanwhile"):
            self.assertIn("the bench's=[False]", ends.said)
            self.assertIn("no window between", ends.text("report.txt"))
            self.assertNotIn("still runs", ends.said)
        with self.subTest("it goes on"):
            self.assertIn("the bench's=[True]", goes_on.said)
            self.assertIn("no window between", goes_on.text("report.txt"))
            self.assertRegex(goes_on.said, r"still runs \(process \d+\)")
        self.assertNotIn("still runs", self.runs["player begins"].said)

    def test_an_abba_starts_no_run_beside_the_other_arm_s_leonida(self):
        run = self.runs["abba beside the other arm's"]
        self.assertIn("the bench's=[True]", run.said)
        self.assertIn("the other arm's=[never began]", run.said)
        self.assertRegex(run.said, r"run 2 \(arm B\) does not start: .*leonida\.exe still runs \(process \d+\)")
        self.assertEqual(len(list(run.out.glob("0*"))), 1)

    def test_a_shell_has_its_variables_back(self):
        for name in ("native shell", "native shell no start", "abba native shell"):
            with self.subTest(name):
                self.assertIn(AFTER, self.runs[name].said)
        self.assertIn("LEONIDA_GAME_ACTIONS=1", self.runs["native shell"].text("report.txt"))

    def test_native_writes_no_log_into_the_repository(self):
        self.refused("native in the repository", "is inside the source tree")

    def test_abba_compares_native_runs(self):
        run = self.runs["abba native"]
        table = run.text("abba.txt")
        self.assertEqual(run.code, 0, run.said)
        self.assertIn("pairs: 1 (A B B A each), runs measured: 4, warm-up runs left out: 2", table)
        self.assertIn(f'proof A: no line matches "{SETTING}"', table)
        self.assertRegex(table, rf"(?m)^proof B: 2026.*{SETTING}")
        self.assertIn("ms/frame: median A 40.00 B 35.00; B-A -5.00", table)
        self.assertIn("present 95th ms: median A 45.00 B 40.00; B-A -5.00", table)
        self.assertIn("card memory MB: median A 5,010.00 B 5,010.00; B-A 0.00", table)
        self.assertIn("shared memory MB: median A 2,010.00 B 2,010.00; B-A 0.00", table)
        self.assertEqual(len(list(run.out.rglob("native.log"))), 6)

    def test_the_usual_engine_is_as_it_was(self):
        run = self.runs["usual"]
        self.assertEqual(run.code, 0, run.said)
        report = run.text("report.txt")
        # (Every window said in the lap, and the mean of theirs.)
        self.assertIn("windows 4, fps avg 16.1, fps 10th percentile 2.0, preparing median 7.5 ms\n", report)
        self.assertIn("present times: 95th percentile median 45.0 ms, 99th median 49.0 ms, longest 550.0 ms\n", report)
        self.assertNotIn("proof", report)
        abba = self.runs["abba usual"]
        self.assertEqual(abba.code, 0, abba.said)
        self.assertNotIn("proof", abba.text("abba.txt"))

    def test_a_french_windows_has_the_same_figures(self):
        """42,5 is not 425: in a report, in the table made of it, and in the reports of before."""
        usual, native = self.runs["abba usual"].text("abba.txt"), self.runs["abba native french"].text("abba.txt")
        for line in ("fps avg: median A 16.10 B 18.40; B-A +2.30", "preparing ms: median A 7.50 B 7.50; B-A 0.00", "present 95th ms: median A 45.00 B 40.00; B-A -5.00"):
            with self.subTest(line):
                self.assertIn(line, usual)
        with self.subTest("native"):
            self.assertIn("ms/frame: median A 40.00 B 35.00; B-A -5.00", native)
        before = self.runs["abba of before"]
        for line in ("fps avg: median A 42.50 B 45.00; B-A +2.50", "present 95th ms: median A 45.50 B 1,045.50; B-A +1000.00"):
            with self.subTest("before: " + line):
                self.assertIn(line, before.said)
        for line in ("present 95th ms: median A 45.50 B 1,045.50; B-A +1000.00", "present 99th ms: median A 49.00 B 1,049.00; B-A +1000.00"):
            with self.subTest("spaces: " + line):
                self.assertIn(line, self.runs["abba spaces"].said)

    def test_a_run_that_lacks_a_measure_is_left_out_and_says_why(self):
        said = self.runs["abba lacking"].said
        self.assertIn("run 8 (A) left out with its pair: no present 95th ms, present 99th ms in its report, which other runs have", said)
        self.assertIn("pairs: 1 (A B B A each), runs measured: 8", said)
        self.assertIn("present 95th ms: median A 45.50 B 45.50", said)

    def test_a_line_that_is_not_read_is_no_measure_less(self):
        """Not even when no run's is."""
        said = self.runs["abba unread"].said
        self.assertIn("run 1 (A) left out with its pair: a line of its report is not read: present times: 95th percentile median 45;5 ms", said)
        self.assertIn("no whole pair: nothing to compare", said)
        self.assertNotIn("median A", said)


@unittest.skipUnless(sys.platform == "win32", "the bench is PowerShell on Windows")
class LapLighting(unittest.TestCase):
    START = "AUTOPILOT Benchmark start: at 1.0 2.0 3.0"
    END = "AUTOPILOT Benchmark: lap 1 in 20.0 s, 25.0 fps"
    LAMPS = "street lamps: at the most 80 distant ones at once so far, beside 90 other lights, of 384"

    def report(self, *entries, native=True, native_log=True):
        # Run the production report section alone, without starting an executable
        # or building the bench's Windows process and folder fixtures.
        command = r"""
$ErrorActionPreference = 'Stop'
$run = $env:LIGHT_TEST_RUN
$native = $env:LIGHT_TEST_NATIVE -eq '1'
$log = Join-Path $run 'leonida.log'
$report = Join-Path $run 'benchmark-report.txt'
$cfg = @{ laps = '1' }
$Proof = ''; $Without = ''
$script = Get-Content $env:LIGHT_TEST_SCRIPT -Raw -Encoding UTF8
& ([scriptblock]::Create($script.Substring($script.IndexOf('# The report: the renderer'))))
"""
        log = "".join(f"2026-01-01T10:00:{second:09.6f}Z  INFO title: {line}\n" for second, line in entries)
        with tempfile.TemporaryDirectory(prefix="leonida-light-test-") as folder:
            run = Path(folder)
            (run / "leonida.log").write_text(log if not native else "", encoding="utf-8")
            if native and native_log:
                (run / "native.log").write_text(log, encoding="utf-8")
            env = os.environ | {"LIGHT_TEST_RUN": folder, "LIGHT_TEST_NATIVE": str(int(native)), "LIGHT_TEST_SCRIPT": str(HERE / BENCH)}
            done = subprocess.run(["powershell", "-NoProfile", "-Command", command], env=env, capture_output=True, timeout=30)
            self.assertTrue((run / "report.txt").exists(), done.stderr.decode(errors="replace"))
            return (run / "report.txt").read_text(encoding="utf-8-sig")

    def test_probable_day_ignores_startup_and_lamps_outside_last_drive(self):
        report = self.report((1, "street lamps: the distant ones light the road too (LEONIDA_STREET_LAMPS)"),
                             (2, self.START), (5, self.LAMPS), (9, self.END),
                             (10, self.START), (30, self.END), (30, self.LAMPS))
        self.assertIn("# lighting: probably day\n", report)

    def test_night_seen_during_laps(self):
        report = self.report((10, self.START), (20, self.LAMPS), (30, self.END))
        self.assertIn("# lighting: night seen\n", report)

    def test_unknown_for_stable(self):
        report = self.report((10, self.START), (20, self.LAMPS), (30, self.END), native=False)
        self.assertIn("# lighting: unknown\n", report)

    def test_unknown_without_native_log(self):
        self.assertIn("# lighting: unknown\n", self.report(native_log=False))

    def test_unknown_without_a_finished_lap(self):
        self.assertIn("# lighting: unknown\n", self.report((10, self.START), (20, self.LAMPS)))

    def test_fixed_day_is_opt_in(self):
        command = r"""
$ErrorActionPreference = 'Stop'
$script = Get-Content $env:LIGHT_TEST_SCRIPT -Raw -Encoding UTF8
$ini = $env:LIGHT_TEST_INI
$modDir = $env:LIGHT_TEST_RUN
$first = $script.IndexOf('# bench.ini, then')
$last = $script.IndexOf('$leonida = $cfg')
. ([scriptblock]::Create($script.Substring($first, $last - $first)))
$first = $script.IndexOf('$set = [ordered]')
$last = $script.IndexOf('function Set-Env')
. ([scriptblock]::Create($script.Substring($first, $last - $first)))
$first = $script.IndexOf('$vars = Get-ChildItem')
$last = $script.IndexOf('$p = Start-Process')
. ([scriptblock]::Create($script.Substring($first, $last - $first)))
$vars
"""
        config = HERE.parents[1] / "mods" / "autopilot" / "config.txt"
        with tempfile.TemporaryDirectory(prefix="leonida-light-test-") as folder:
            bare = Path(folder) / "bare.ini"
            bare.write_text("laps = 1\n", encoding="utf-8")
            shipped = HERE / "bench.ini"
            for ini, override, wanted in ((shipped, "", "false"), (shipped, "1", "true"), (bare, "", "false"), (bare, "1", "true")):
                with self.subTest(ini=ini.name, override=override):
                    target = Path(folder) / "config.txt"
                    shutil.copyfile(config, target)
                    env = os.environ | {"LIGHT_TEST_RUN": folder, "LIGHT_TEST_SCRIPT": str(HERE / BENCH),
                                        "LIGHT_TEST_INI": str(ini), "LEONIDA_BENCH_FIXED_DAY": override}
                    done = subprocess.run(["powershell", "-NoProfile", "-Command", command], env=env, capture_output=True, check=True, timeout=30)
                    if override:
                        # (The ABBA looks for each arm's setting in the report's settings line, made of these.)
                        self.assertIn(f"LEONIDA_BENCH_FIXED_DAY={override}", done.stdout.decode("utf-8", "replace").split())
                    self.assertIn(f"benchmark_fixed_day = {wanted}\n", target.read_text(encoding="utf-8-sig"))

    def test_abba_warns_only_for_mixed_labels(self):
        day = "# lighting: probably day\n" + report_of()
        night = "# lighting: night seen\n" + report_of()
        for other, warning in ((night, "night seen, probably day"), (report_of(), "probably day, unknown"), (day, "")):
            with self.subTest(warning=warning):
                run = reread(day, other, other, day)
                try:
                    self.assertEqual(run.code, 0, run.said)
                    table = (run.at / "old" / "abba.txt").read_text(encoding="utf-8-sig")
                    if warning:
                        self.assertIn(f"warning: lighting differs between compared runs ({warning})", table)
                    else:
                        self.assertNotIn("warning: lighting", table)
                finally:
                    run.folder.cleanup()


if __name__ == "__main__":
    unittest.main()
