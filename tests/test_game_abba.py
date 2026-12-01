"""scripts/game-abba.ps1: its plan and gate commands (-DryRun, no game), its refusals, and a PowerShell name trap."""
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "scripts", "game-abba.ps1")
PWSH = shutil.which("pwsh")


class Script(unittest.TestCase):
    def test_it_needs_powershell_7(self):
        # Windows PowerShell 5.1 would fail on it without a clear word: it says so before running anything.
        with open(SCRIPT, encoding="utf-8") as f:
            self.assertEqual(f.readline().strip(), "#Requires -Version 7.0")

    def test_no_variable_takes_a_parameters_name_in_another_case(self):
        # PowerShell names ignore case: a variable `$out` would be the `[string]$Out` parameter.
        with open(SCRIPT, encoding="utf-8") as f:
            text = f.read()
        block = text[text.index("param("):text.index("\n)\n")]
        params = re.findall(r"\$(\w+)", block)
        self.assertIn("Out", params)
        for name in params:
            others = {m for m in re.findall(r"\$(\w+)\b", text) if m.lower() == name.lower() and m != name}
            self.assertFalse(others, f"${name} is also written {sorted(others)}")


@unittest.skipUnless(os.name == "nt" and PWSH, "needs Windows and pwsh")
class DryRun(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="abba-test-", ignore_cleanup_errors=True)
        self.addCleanup(self.tmp.cleanup)
        self.dir = self.tmp.name

    def run_script(self, *args):
        r = subprocess.run([PWSH, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", SCRIPT, "-Game", "G",
                            "-DataTemplate", "T", "-Out", os.path.join(self.dir, "out"), "-Python", sys.executable,
                            "-DryRun", *args], capture_output=True, text=True, timeout=120)
        return r.returncode, r.stdout, r.stderr

    def slots(self, out):
        return [re.match(r"(\d+) (\S+) ([AB]): (.*)$", line).groups() for line in out.splitlines()
                if re.match(r"\d+ ", line)]

    def test_one_exe_two_settings(self):
        code, out, err = self.run_script("-Data", os.path.join(self.dir, "data"), "-MoreA", "LEONIDA_X=0",
                                         "-MoreB", "LEONIDA_X=1", "-More", "LEONIDA_Y=2", "-Pairs", "4")
        self.assertEqual(code, 0, err)
        self.assertIn("mode: one exe, two settings; 11 runs, 4 pairs", out)
        slots = self.slots(out)
        self.assertEqual([(k, a) for _, k, a, _ in slots],
                         [("warm-up", "A"), ("warm-up", "B"), ("discarded", "A")] +
                         [("measured", a) for a in "ABBAABBA"])
        for _, _, arm, command in slots:
            self.assertIn(f"-More 'LEONIDA_Y=2;LEONIDA_X={'0' if arm == 'A' else '1'}'", command)
        then = [line for line in out.splitlines() if line.startswith("then: ")]
        self.assertEqual(len(then), 1)
        self.assertEqual(re.findall(r" ([AB]):", then[0]), list("ABBAABBA"))

    def test_two_builds_run_their_own_gate_and_data(self):
        a, b = os.path.join(self.dir, "a"), os.path.join(self.dir, "b")
        os.makedirs(os.path.join(a, "scripts"))
        os.makedirs(os.path.join(b, "scripts"))
        code, out, err = self.run_script("-CheckoutA", a, "-DataA", os.path.join(self.dir, "da"),
                                         "-CheckoutB", b, "-DataB", os.path.join(self.dir, "db"), "-Pairs", "2")
        self.assertEqual(code, 0, err)
        slots = self.slots(out)
        self.assertEqual([(k, arm) for _, k, arm, _ in slots],
                         [("warm-up", "A"), ("warm-up", "B"), ("discarded", "B"), ("discarded", "A")] +
                         [("measured", arm) for arm in "ABBA"])
        for _, _, arm, command in slots:
            checkout, data = (a, "da") if arm == "A" else (b, "db")
            self.assertTrue(command.startswith(os.path.join(checkout, "scripts", "game-gate.ps1")), command)
            self.assertIn(os.path.join(self.dir, data), command)

    def test_refusals(self):
        same = os.path.join(self.dir, "d")
        a, b = os.path.join(self.dir, "a"), os.path.join(self.dir, "b")
        os.makedirs(a)
        os.makedirs(b)
        cases = {
            "share their caches": ("-CheckoutA", a, "-CheckoutB", b, "-DataA", same, "-DataB", same),
            "need -DataA and -DataB": ("-CheckoutA", a, "-CheckoutB", b),
            "the arms would be the same": ("-Data", same),
            "-Pairs is 2 or more": ("-Data", same, "-MoreB", "LEONIDA_X=1", "-Pairs", "1"),
        }
        for message, args in cases.items():
            code, _out, err = self.run_script(*args)
            self.assertNotEqual(code, 0, message)
            self.assertIn(message, err)

    def test_the_output_is_not_in_a_checkout(self):
        r = subprocess.run([PWSH, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", SCRIPT, "-Game", "G",
                            "-DataTemplate", "T", "-Out", os.path.join(ROOT, "abba-out"), "-Data", "D",
                            "-MoreB", "LEONIDA_X=1", "-Python", sys.executable, "-DryRun"],
                           capture_output=True, text=True, timeout=120)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("-Out is inside a checkout", r.stderr)


if __name__ == "__main__":
    unittest.main()
