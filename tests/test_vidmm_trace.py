"""scripts/vidmm_trace.py reads a hand-made CSV export and says what to install when tools are missing.

    python -I tests/test_vidmm_trace.py

No Windows ADK, no capture and no game file: the export is a few rows written here, and the missing-tool branches
run with `find_tool` patched to None. Standard library only, temporary folder only.
"""
import contextlib
import csv
import importlib.util
import io
import os
import tempfile
import unittest
from unittest import mock

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "scripts", "vidmm_trace.py")


def load_module():
    spec = importlib.util.spec_from_file_location("vidmm_trace", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


vidmm_trace = load_module()


def write_csv(path, header, rows):
    with open(path, "w", encoding="utf-8", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(header)
        writer.writerows(rows)


class AnalyzeTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def path(self, name="events.csv"):
        return os.path.join(self.tmp.name, name)

    def test_buckets_counts_and_bytes_per_ten_seconds(self):
        path = self.path()
        write_csv(
            path,
            ["TimeStamp", "Process", "Event", "Bytes"],
            [
                [0.5, "leonida.exe", "Demote", 1048576],
                [3.2, "leonida.exe", "Evict", 2048],
                [11.0, "leonida.exe", "Demote", 4096],
                [12.0, "other.exe", "Demote", 999999],
                [21.9, "LEONIDA.EXE", "Evict", 7],
                [30.0, "leonida.exe", "Present", 5],
            ],
        )
        analysis = vidmm_trace.analyze_csv(path)
        self.assertEqual(analysis.dropped, 0)
        self.assertEqual(analysis.buckets, {
            0: {"evictions": 1, "demotions": 1, "bytes": 1048576 + 2048},
            10: {"evictions": 0, "demotions": 1, "bytes": 4096},
            20: {"evictions": 1, "demotions": 0, "bytes": 7},
        })

    def test_process_id_filter_when_there_is_no_image_name(self):
        path = self.path("pid.csv")
        write_csv(
            path,
            ["TimeStamp", "Process Id", "Event Name", "Bytes"],
            [
                [1.0, 4242, "Demote", 100],
                [2.0, 99, "Demote", 200],
            ],
        )
        analysis = vidmm_trace.analyze_csv(path, pid=4242)
        self.assertEqual(analysis.buckets, {0: {"evictions": 0, "demotions": 1, "bytes": 100}})

    def test_tab_delimited_export_and_clock_times(self):
        path = self.path("tab.csv")
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write("TimeStamp\tProcess\tEvent Name\tBytes\n")
            f.write("00:00:11.500\tleonida.exe\tDemote\t512\n")
        analysis = vidmm_trace.analyze_csv(path)
        self.assertEqual(analysis.buckets, {10: {"evictions": 0, "demotions": 1, "bytes": 512}})

    def test_tab_delimited_export_after_a_blank_line_is_not_read_as_csv(self):
        path = self.path("tab-blank.csv")
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write("\n")
            f.write("TimeStamp\tProcess\tEvent Name\tBytes\n")
            f.write("1.500\tleonida.exe\tDemote\t512\n")
        self.assertEqual(vidmm_trace._delimiter("\nTimeStamp\tProcess\tEvent\n"), "\t")
        analysis = vidmm_trace.analyze_csv(path)
        self.assertEqual(analysis.buckets, {0: {"evictions": 0, "demotions": 1, "bytes": 512}})

    def test_timestamp_with_a_date_prefix_is_read(self):
        path = self.path("dated.csv")
        write_csv(
            path,
            ["TimeStamp", "Process", "Event", "Bytes"],
            [
                ["12/08/2026 15:04:05.123", "leonida.exe", "Demote", 64],
                ["12/08/2026 00:00:01.000", "leonida.exe", "Evict", 8],
            ],
        )
        analysis = vidmm_trace.analyze_csv(path)
        self.assertEqual(analysis.dropped, 0)
        self.assertEqual(analysis.buckets, {
            0: {"evictions": 1, "demotions": 0, "bytes": 8},
            54240: {"evictions": 0, "demotions": 1, "bytes": 64},
        })

    def test_unreadable_times_are_counted_not_silently_zeroed(self):
        path = self.path("dropped.csv")
        write_csv(
            path,
            ["TimeStamp", "Process", "Event", "Bytes"],
            [
                ["not-a-time", "leonida.exe", "Demote", 10],
                ["4.0", "leonida.exe", "Demote", 20],
            ],
        )
        analysis = vidmm_trace.analyze_csv(path)
        self.assertEqual(analysis.dropped, 1)
        self.assertEqual(analysis.buckets, {0: {"evictions": 0, "demotions": 1, "bytes": 20}})
        table = vidmm_trace.format_table(analysis.buckets, dropped=analysis.dropped)
        self.assertIn("dropped_rows", table)

    def test_export_whose_times_all_fail_says_rows_were_dropped(self):
        path = self.path("all-dropped.csv")
        write_csv(path, ["TimeStamp", "Process", "Event", "Bytes"], [["bad", "leonida.exe", "Evict", 1]])
        analysis = vidmm_trace.analyze_csv(path)
        self.assertEqual(analysis.buckets, {})
        self.assertEqual(analysis.dropped, 1)
        table = vidmm_trace.format_table(analysis.buckets, dropped=analysis.dropped)
        self.assertIn("dropped_rows", table)
        self.assertNotIn("no eviction or demotion event for this process in the capture", table)

    def test_zero_dropped_is_printed_too(self):
        table = vidmm_trace.format_table({})
        self.assertIn("dropped_rows", table)

    def test_table_is_numbers_only(self):
        path = self.path()
        write_csv(path, ["TimeStamp", "Process", "Event", "Bytes"], [[1.0, "leonida.exe", "Demote", 10]])
        analysis = vidmm_trace.analyze_csv(path)
        table = vidmm_trace.format_table(analysis.buckets, dropped=analysis.dropped)
        self.assertIn("window_s", table)
        self.assertIn("total", table)
        self.assertIn("dropped_rows", table)
        self.assertNotIn("leonida", table.lower())
        self.assertNotIn(self.tmp.name, table)

    def test_export_without_time_and_event_columns_is_refused(self):
        path = self.path("bad.csv")
        write_csv(path, ["Process", "Bytes"], [["leonida.exe", 10]])
        with self.assertRaises(vidmm_trace.ExportFormatError):
            vidmm_trace.analyze_csv(path)

    def test_export_without_process_column_is_refused(self):
        path = self.path("noprocess.csv")
        write_csv(path, ["TimeStamp", "Event", "Bytes"], [[1.0, "Demote", 10]])
        with self.assertRaises(vidmm_trace.ExportFormatError) as caught:
            vidmm_trace.analyze_csv(path)
        self.assertIn("--pid", str(caught.exception))


class MissingToolTests(unittest.TestCase):
    def test_require_tool_explains_what_installs_wpr(self):
        with mock.patch.object(vidmm_trace, "find_tool", return_value=None):
            with self.assertRaises(vidmm_trace.ToolMissing) as caught:
                vidmm_trace.require_tool("wpr")
        message = str(caught.exception)
        self.assertIn("wpr.exe", message)
        self.assertIn("Windows ADK", message)
        self.assertIn("never downloads", message)

    def test_report_without_an_export_tool_says_what_to_install(self):
        stderr = io.StringIO()
        with mock.patch.object(vidmm_trace, "find_tool", return_value=None):
            with contextlib.redirect_stderr(stderr):
                code = vidmm_trace.main(["report", "trace.etl"])
        self.assertEqual(code, 2)
        self.assertIn("tracerpt", stderr.getvalue())
        self.assertIn("Windows ADK", stderr.getvalue())


@unittest.skipUnless(os.name == "nt", "start/stop are Windows-only")
class StopOutputTests(unittest.TestCase):
    def test_stop_defaults_to_the_temp_folder_not_the_repository(self):
        captured = {}

        def fake_run(argv, check=False):
            captured["argv"] = argv
            return mock.Mock(returncode=0)

        args = vidmm_trace.build_parser().parse_args(["stop"])
        with mock.patch.object(vidmm_trace, "find_tool", return_value="wpr.exe"), \
                mock.patch.object(vidmm_trace, "is_admin", return_value=True), \
                mock.patch.object(vidmm_trace.subprocess, "run", side_effect=fake_run):
            code = vidmm_trace.cmd_stop(args)
        self.assertEqual(code, 0)
        out = os.path.abspath(captured["argv"][-1])
        self.assertTrue(out.lower().endswith(".etl"))
        temp_root = os.path.abspath(tempfile.gettempdir())
        self.assertEqual(os.path.commonpath([temp_root, out]), temp_root)


class CommandLineTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.path = os.path.join(self.tmp.name, "events.csv")
        write_csv(
            self.path,
            ["TimeStamp", "Process", "Event", "Bytes"],
            [[0.5, "leonida.exe", "Demote", 100], [10.5, "leonida.exe", "Evict", 50]],
        )

    def test_report_reads_a_csv_export(self):
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            code = vidmm_trace.main(["report", self.path])
        self.assertEqual(code, 0)
        table = stdout.getvalue()
        self.assertIn("demotions", table)
        self.assertIn("total", table)
        self.assertNotIn("leonida", table.lower())


if __name__ == "__main__":
    unittest.main()
