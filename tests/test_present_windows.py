"""Exercise the Present window CLI with generated timing files."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "present_windows.py"
TRACE = b"10 1000000\n11 1050000\n12 1300000\n13 1550001\n14 1600001\n15 1680001\n"


class PresentWindows(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.frames = Path(scratch.name) / "generated-frames.txt"

    def invoke(self, trace, *windows):
        if trace is not None:
            self.frames.write_bytes(trace)
        command = [sys.executable, "-I", str(SCRIPT), str(self.frames)]
        for name, start, end in windows:
            command.extend(("--window", name, str(start), str(end)))
        return subprocess.run(command, capture_output=True, encoding="utf-8")

    def expect_windows(self, result, code=0):
        self.assertEqual(result.returncode, code, result.stderr)
        self.assertEqual(result.stderr, "")
        return json.loads(result.stdout)["windows"]

    def test_adjacent_windows_share_a_boundary_and_use_a_strict_threshold(self):
        result = self.invoke(TRACE, ("a", 1000000, 1550001), ("b", 1550001, 1680001))
        self.assertEqual(self.expect_windows(result), [
            {"name": "a", "status": "complete", "intervals": 3,
             "median_ms": 250.0, "p99_ms": 250.001, "over250": 1},
            {"name": "b", "status": "complete", "intervals": 2,
             "median_ms": 65.0, "p99_ms": 80.0, "over250": 0},
        ])
        self.assertNotIn(str(self.frames), result.stdout)
        self.assertNotIn("1550001", result.stdout)

    def test_intervals_crossing_a_boundary_are_excluded(self):
        trace = b"1 1000000\n2 1300000\n3 1320000\n4 1650000\n"
        result = self.invoke(trace, ("inner", 1100000, 1640000))
        self.assertEqual(self.expect_windows(result), [
            {"name": "inner", "status": "complete", "intervals": 1,
             "median_ms": 20.0, "p99_ms": 20.0, "over250": 0},
        ])

    def test_missing_frame_does_not_create_a_long_interval_or_hide_other_windows(self):
        trace = b"10 1000000\n11 1080000\n13 1680000\n14 1700000\n"
        result = self.invoke(trace, ("gap", 1000000, 1680000), ("after-gap", 1680000, 1700000))
        self.assertEqual(self.expect_windows(result, code=1), [
            {"name": "gap", "status": "missing_frame"},
            {"name": "after-gap", "status": "complete", "intervals": 1,
             "median_ms": 20.0, "p99_ms": 20.0, "over250": 0},
        ])

    def test_a_missing_frame_between_a_boundary_and_its_bracket_is_unconfirmed(self):
        trace = b"1 1000000\n3 1300000\n4 1320000\n6 1650000\n"
        result = self.invoke(trace, ("left", 1100000, 1320000), ("right", 1300000, 1600000))
        self.assertEqual(self.expect_windows(result, code=1), [
            {"name": "left", "status": "missing_frame"},
            {"name": "right", "status": "missing_frame"},
        ])

    def test_unterminated_row_does_not_cover_end_and_empty_window_has_no_metrics(self):
        trace = b"\xef\xbb\xbf1 1000000\r\n2 1100000\r\n3 1200000\r\n4 1300000\r"
        result = self.invoke(trace, ("early", 900000, 1100000), ("tail", 1100000, 1250000),
                             ("empty", 1010000, 1090000))
        self.assertEqual(self.expect_windows(result, code=1), [
            {"name": "early", "status": "unbounded"},
            {"name": "tail", "status": "unbounded"},
            {"name": "empty", "status": "no_full_intervals"},
        ])

    def test_p99_uses_nearest_rank(self):
        times = [1000000 + 1000 * i for i in range(99)] + [1100000, 1500000]
        trace = "".join(f"{i} {time}\n" for i, time in enumerate(times, 1)).encode("ascii")
        result = self.invoke(trace, ("percentile", times[0], times[-1]))
        row, = self.expect_windows(result)
        self.assertEqual((row["intervals"], row["p99_ms"], row["over250"]), (100, 2.0, 1))

    def test_rejects_malformed_or_non_increasing_timing_rows(self):
        for row in (b"example-marker\n", b"2 1200000\n", b"3 1100000\n", b"3 1099999\n", b"\xff\n"):
            with self.subTest(row=row):
                result = self.invoke(b"1 1000000\n2 1100000\n" + row, ("test", 1000000, 1100000))
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, "")
                self.assertNotIn("example-marker", result.stderr)
                self.assertNotIn(str(self.frames), result.stderr)

    def test_rejects_values_outside_the_capture_format(self):
        for row in (f"{1 << 64} 1200000\n", f"3 {1 << 128}\n"):
            result = self.invoke(b"1 1000000\n2 1100000\n" + row.encode("ascii"), ("test", 1000000, 1100000))
            self.assertEqual(result.returncode, 2)
            self.assertEqual(result.stdout, "")
            self.assertNotIn(str(self.frames), result.stderr)

        oversized_time = 10 ** 320
        trace = f"1 1\n2 {oversized_time}\n".encode("ascii")
        result = self.invoke(trace, ("oversized", 1, oversized_time))
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, "")
        self.assertNotIn("Traceback", result.stderr)
        self.assertNotIn(str(self.frames), result.stderr)

    def test_rejects_invalid_or_duplicate_windows(self):
        for windows in ((("x", 1200000, 1100000),), (("x", 0, 1100000),), (("x", "invalid", 1100000),),
                        (("bad name", 1000000, 1100000),),
                        (("x", 1000000, 1100000), ("x", 1100000, 1300000))):
            with self.subTest(windows=windows):
                result = self.invoke(TRACE, *windows)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, "")

    def test_missing_input_error_does_not_echo_its_path(self):
        result = self.invoke(None, ("test", 1000000, 1100000))
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, "")
        self.assertNotIn(self.frames.name, result.stderr)


if __name__ == "__main__":
    unittest.main()
