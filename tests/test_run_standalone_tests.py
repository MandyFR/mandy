"""CPU-only tests of the CI standalone-file runner."""
import contextlib
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
RUNNER = ROOT / "scripts" / "run_standalone_tests.py"
sys.path.insert(0, str(RUNNER.parent))
import run_standalone_tests as runner  # noqa: E402


_SAVED_OLD_PYTHON = os.environ.get("LEONIDA_ALLOW_OLD_PYTHON")


def setUpModule():
    os.environ["LEONIDA_ALLOW_OLD_PYTHON"] = "1"


def tearDownModule():
    if _SAVED_OLD_PYTHON is None:
        os.environ.pop("LEONIDA_ALLOW_OLD_PYTHON", None)
    else:
        os.environ["LEONIDA_ALLOW_OLD_PYTHON"] = _SAVED_OLD_PYTHON


class StandaloneRunnerTest(unittest.TestCase):
    def run_cli(self, cwd, paths, jobs, timeout=None):
        command = [sys.executable, "-I", str(RUNNER), "-j", str(jobs)]
        if timeout is not None:
            command += ["--timeout", str(timeout)]
        return subprocess.run(command, cwd=cwd, input="\n".join(paths) + "\n", text=True,
                              capture_output=True, timeout=30)

    def test_subprocesses_are_isolated_and_all_files_reported(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paths = ["test a.py", "test_b.py", "test_c.py"]
            for i, path in enumerate(paths):
                (root / path).write_text(
                    "import os, sys\n"
                    "assert sys.flags.isolated\n"
                    "assert os.path.isfile('test a.py')\n"
                    "assert sys.stdin.read() == ''\n"
                    f"print('stdout-{i}', flush=True)\n"
                    f"print('stderr-{i}', file=sys.stderr, flush=True)\n"
                    f"sys.exit({int(i != 1)})\n",
                    encoding="utf-8", newline="\n")
            for jobs in (1, 2):
                with self.subTest(jobs=jobs):
                    result = self.run_cli(tmp, paths, jobs)
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    for i, path in enumerate(paths):
                        self.assertIn(f"== {path}\nstdout-{i}\nstderr-{i}\n", result.stdout)
                    annotations = [line for line in result.stdout.splitlines() if line.startswith("::error")]
                    self.assertEqual(annotations, [f"::error file={p}::{p} failed (exit 1)" for p in (paths[0], paths[2])])
                    self.assertIn("3 files, 2 files failed", result.stdout)

            result = self.run_cli(tmp, [paths[1]], 2)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("1 files, 0 files failed", result.stdout)

    def test_redirected_annotations_preserve_utf8_paths(self):
        # Model redirected Windows stdout even when this test runs on a UTF-8 host.
        start = ("import runpy, sys; sys.stdout.reconfigure(encoding='cp1252'); "
                 "sys.argv = sys.argv[1:]; runpy.run_path(sys.argv[0], run_name='__main__')")
        name = "test_λ.py"
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / name).write_bytes(b"raise SystemExit(1)\n")
            result = subprocess.run([sys.executable, "-I", "-c", start, str(RUNNER), "-j", "2"],
                                    cwd=tmp, input=(name + "\n").encode(), capture_output=True, timeout=30)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(f"== {name}".encode(), result.stdout.splitlines())
        self.assertIn(f"::error file={name}::{name} failed (exit 1)".encode(), result.stdout.splitlines())

    def test_only_newlines_separate_test_paths(self):
        names = ["test_before\u2028after.py", "test_before\u0085after.py"]
        with tempfile.TemporaryDirectory() as tmp:
            for index, name in enumerate(names):
                (Path(tmp) / name).write_bytes(f"print('child {index} ran')\n".encode())
            for separator in ("\n", "\r\n"):
                with self.subTest(separator=separator):
                    result = subprocess.run(
                        [sys.executable, "-I", str(RUNNER), "-j", "2"],
                        cwd=tmp, input=separator.join(names).encode("utf-8"),
                        capture_output=True, timeout=30,
                    )
                    output = result.stdout.decode("utf-8").replace("\r\n", "\n")
                    self.assertEqual(result.returncode, 0, output + result.stderr.decode("utf-8"))
                    for index, name in enumerate(names):
                        self.assertIn(f"== {name}\nchild {index} ran\n", output)
                    self.assertIn("2 files, 0 files failed", output)

    def test_bounds_concurrency_without_timing_assumptions(self):
        lock = threading.Lock()
        rendezvous = threading.Barrier(2)
        active = peak = 0
        seen = []

        def worker(path, timeout=None):
            nonlocal active, peak
            with lock:
                active += 1
                peak = max(peak, active)
                seen.append(path)
            rendezvous.wait(timeout=10)
            with lock:
                active -= 1
            return 0, "", 0.1, None

        paths = [f"test_{i}.py" for i in range(4)]
        with mock.patch.object(runner, "run_file", side_effect=worker), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(runner.run_tests(paths, 2), 0)
        self.assertEqual(peak, 2)
        self.assertCountEqual(seen, paths)

    def test_empty_selection_and_invalid_job_counts_fail(self):
        with tempfile.TemporaryDirectory() as tmp:
            result = self.run_cli(tmp, [], 2)
            self.assertEqual(result.returncode, 1)
            self.assertIn("No standalone test files selected", result.stderr)
            for jobs in (0, -1, "nope"):
                with self.subTest(jobs=jobs):
                    result = self.run_cli(tmp, [], jobs)
                    self.assertEqual(result.returncode, 2)

    def test_shards_cover_the_list_exactly_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            paths = [f"test_{i}.py" for i in range(7)]
            for path in paths:
                Path(tmp, path).write_text("print('ran')\n", encoding="utf-8")
            ran = []
            for shard in ("0/3", "1/3", "2/3"):
                result = subprocess.run([sys.executable, "-I", str(RUNNER), "--shard", shard], cwd=tmp,
                                        input="\n".join(paths) + "\n", text=True, capture_output=True, timeout=30)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                ran += [line[3:] for line in result.stdout.splitlines() if line.startswith("== ")]
            self.assertCountEqual(ran, paths)
            for bad in ("3/3", "-1/3", "0/0", "x", "1"):
                result = subprocess.run([sys.executable, "-I", str(RUNNER), "--shard", bad], cwd=tmp, input="",
                                        text=True, capture_output=True, timeout=30)
                self.assertEqual(result.returncode, 2, bad)

    def test_a_hung_file_times_out_and_is_named(self):
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "test_slow.py").write_text("import time\ntime.sleep(5)\n", encoding="utf-8")
            result = self.run_cli(tmp, ["test_slow.py"], 1, timeout=1)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("test_slow.py timed out after 1 s", result.stdout)
        self.assertIn("1 files, 1 files failed", result.stdout)

    @unittest.skipUnless(sys.version_info < (3, 12), "needs an unsupported Python")
    def test_unsupported_python_is_refused(self):
        env = dict(os.environ)
        env.pop("LEONIDA_ALLOW_OLD_PYTHON", None)
        result = subprocess.run([sys.executable, "-I", str(RUNNER)], input="", text=True,
                                capture_output=True, env=env, timeout=30)
        self.assertEqual(result.returncode, 3)
        self.assertIn("Python 3.12 or newer is required", result.stderr)

    def test_python_support_decision(self):
        self.assertTrue(runner.supported_python((3, 12, 0), False))
        self.assertFalse(runner.supported_python((3, 11, 0), False))
        self.assertTrue(runner.supported_python((3, 10, 0), True))

    def test_launch_failure_does_not_hide_other_tests(self):
        with mock.patch.object(runner.subprocess, "run", side_effect=OSError("unavailable")):
            with contextlib.redirect_stdout(io.StringIO()) as out:
                self.assertEqual(runner.run_tests(["test_a.py", "test_b.py"], 2), 1)
        for path in ("test_a.py", "test_b.py"):
            self.assertIn(f"== {path}\nCould not start test: unavailable", out.getvalue())
            self.assertIn(f"::error file={path}::{path} could not start", out.getvalue())


    def test_windows_status_is_printed_in_hex_only_on_windows(self):
        with mock.patch.object(runner.os, "name", "nt"):
            self.assertEqual(runner.exit_status(0x80070057), "0x80070057")
            self.assertEqual(runner.exit_status(-1073741819), "0xC0000005")
            self.assertEqual(runner.exit_status(1), "1")
        with mock.patch.object(runner.os, "name", "posix"):
            self.assertEqual(runner.exit_status(-9), "-9")
            self.assertEqual(runner.exit_status(1), "1")


if __name__ == "__main__":
    unittest.main()
