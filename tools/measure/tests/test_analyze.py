"""Tests for tools/measure/analyze.py — synthetic runs only.

No GPU, no PresentMon binary, no game: summaries, CSVs and logs are fabricated
in temp dirs, and the host lookup is patched (see support.py).
"""

from __future__ import annotations

import hashlib
import json
import os
import tempfile
import time
import unittest
from pathlib import Path

import support
from support import analyze


def text_of(path: Path, encoding: str) -> str:
    """The text of a file written with a two-byte byte order mark, without the mark."""
    return path.read_bytes()[2:].decode(encoding)


class AnalyzeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory(prefix="leonida-analyze-test-")
        self.addCleanup(self._tmp.cleanup)
        self.dir = Path(self._tmp.name)

    def run_case(self, args=(), **write_kwargs):
        paths = support.write_run(self.dir, **write_kwargs)
        code, report, md = support.run_analyze(paths, args)
        self.assertIsNotNone(report, "analyze.py did not write a report.json")
        support.assert_valid_report(self, report)
        return code, report, md, paths

    # -- pass ---------------------------------------------------------------

    def test_pass_full_run(self):
        code, report, md, paths = self.run_case(
            args=["--scene-id", "town", "--measure-sec", "300", "--presentmon-exit", "0"],
        )
        self.assertEqual(code, 0)
        self.assertEqual(report["status"], "pass")
        self.assertEqual(report["scene_id"], "town")
        self.assertEqual(report["console"], "series-s")
        self.assertEqual(report["capture"]["seconds"], 300.0)
        self.assertTrue(report["capture"]["valid"])
        self.assertEqual(report["flags"], [])
        self.assertIn("**pass**", md)
        for key, path in (("summary_sha256", paths["summary"]), ("csv_sha256", paths["csv"]), ("log_sha256", paths["log"])):
            self.assertEqual(report["source"][key], hashlib.sha256(path.read_bytes()).hexdigest())
        self.assertNotIn(b"\r\n", paths["report"].read_bytes())

    def test_utf16_files_with_a_byte_order_mark_are_read(self):
        # Windows PowerShell's `>` and Out-File write UTF-16 with a byte order mark.
        for encoding, mark in (("utf-16-le", b"\xff\xfe"), ("utf-16-be", b"\xfe\xff")):
            with self.subTest(encoding=encoding):
                paths = support.write_run(self.dir, tag=encoding)
                for key in ("summary", "csv", "log"):
                    text = paths[key].read_text(encoding="utf-8")
                    paths[key].write_bytes(mark + text.encode(encoding))
                self.assertEqual(analyze.read_text(paths["summary"]), text_of(paths["summary"], encoding))
                code, report, _ = support.run_analyze(paths)
                self.assertEqual(code, 0)
                self.assertEqual(report["status"], "pass")
                self.assertEqual(report["flags"], [])

    def test_na_first_row_is_not_an_error(self):
        # PresentMon writes NA for the first MsBetweenPresents; a real capture
        # must still pass.
        error, intervals, times = analyze.parse_csv_text(support.make_csv([16.7] * 10))
        self.assertIsNone(error)
        self.assertEqual(len(intervals), 10)
        self.assertEqual(len(times), 11)

    def test_metrics_computed_from_csv_when_summary_lacks_them(self):
        summary = support.make_summary()
        for key in ("fps", "median_ms", "p95_ms", "p99_ms", "max_ms",
                    "frames_over_250ms", "frames_over_500ms", "frames_over_1000ms"):
            del summary[key]
        csv_text = support.make_csv([16.7] * 99 + [600.0])
        code, report, _, _ = self.run_case(summary=summary, csv_text=csv_text)
        self.assertEqual(code, 0)
        metrics = report["metrics"]
        self.assertEqual(metrics["median_ms"], 16.7)
        self.assertEqual(metrics["max_ms"], 600.0)
        self.assertEqual(metrics["frames_over_250ms"], 1)
        self.assertEqual(metrics["frames_over_500ms"], 1)
        self.assertEqual(metrics["frames_over_1000ms"], 0)
        # 100 intervals span 2.2533 seconds, including the 600 ms hitch.
        self.assertEqual(metrics["fps"], 44.38)
        self.assertIsNotNone(metrics["p95_ms"])
        self.assertIsNotNone(metrics["p99_ms"])

    def test_seconds_fall_back_to_csv_span(self):
        summary = support.make_summary()
        del summary["seconds"]
        code, report, _, _ = self.run_case(summary=summary, args=["--measure-sec", "300"])
        self.assertEqual(code, 0)
        self.assertAlmostEqual(report["capture"]["seconds"], 300.0, places=3)

    def test_zero_summary_duration_uses_csv_span(self):
        # The old Measure-Scene.ps1 can write seconds=0 on PresentMon 2.x even
        # when the capture is complete. The CSV is the authoritative evidence.
        summary = support.make_summary(seconds=0)
        code, report, _, _ = self.run_case(summary=summary, args=["--measure-sec", "300"])
        self.assertEqual(code, 0)
        self.assertAlmostEqual(report["capture"]["seconds"], 300.0, places=3)
        self.assertIn("summary_duration_replaced", report["flags"])

    def test_summary_measure_sec_used_when_flag_absent(self):
        summary = support.make_summary(measure_sec=300)
        code, report, _, _ = self.run_case(summary=summary)
        self.assertEqual(code, 0)
        self.assertEqual(report["measure_sec"], 300)

    def test_summary_measure_sec_gates_when_flag_absent(self):
        summary = support.make_summary(measure_sec=600)
        code, report, _, _ = self.run_case(summary=summary)
        self.assertEqual(code, 2)
        self.assertIn("incomplete_timing", report["flags"])

    def test_summary_presentmon_version_used(self):
        summary = support.make_summary(presentmon_version="2.6.1")
        code, report, _, _ = self.run_case(summary=summary)
        self.assertEqual(code, 0)
        self.assertEqual(report["identity"]["presentmon_version"], "2.6.1")

    def test_summary_presentmon_exit_used(self):
        summary = support.make_summary(presentmon_exit=0)
        code, report, _, _ = self.run_case(summary=summary)
        self.assertEqual(code, 0)
        self.assertEqual(report["capture"]["presentmon_exit"], 0)

    def test_v2_cpustarttime_axis(self):
        # PresentMon 2.x default CSV: CPUStartTime in ms, no TimeInMs.
        csv_text = support.make_csv([500.0] * 600, header=support.CSV_HEADER_V2)
        error, intervals, times = analyze.parse_csv_text(csv_text)
        self.assertIsNone(error)
        self.assertEqual(len(intervals), 600)
        self.assertAlmostEqual(times[-1] - times[0], 300.0, places=6)
        summary = support.make_summary()
        del summary["seconds"]
        code, report, _, _ = self.run_case(summary=summary, csv_text=csv_text, args=["--measure-sec", "300"])
        self.assertEqual(code, 0)
        self.assertAlmostEqual(report["capture"]["seconds"], 300.0, places=3)

    def test_v2_cpustarttimeinms_axis(self):
        # The real PresentMon 2.6.1 header uses CPUStartTimeInMs (and TimeInMs).
        csv_text = support.make_csv([500.0] * 600, header=support.CSV_HEADER_V2_MS)
        error, intervals, times = analyze.parse_csv_text(csv_text)
        self.assertIsNone(error)
        self.assertAlmostEqual(times[-1] - times[0], 300.0, places=6)

    def test_v1_timeinseconds_axis(self):
        # --v1_metrics CSV: TimeInSeconds.
        csv_text = support.make_csv([500.0] * 600, header=support.CSV_HEADER_V1, time_unit="s")
        error, intervals, times = analyze.parse_csv_text(csv_text)
        self.assertIsNone(error)
        self.assertAlmostEqual(times[-1] - times[0], 300.0, places=6)
        summary = support.make_summary()
        del summary["seconds"]
        code, report, _, _ = self.run_case(summary=summary, csv_text=csv_text, args=["--measure-sec", "300"])
        self.assertEqual(code, 0)
        self.assertAlmostEqual(report["capture"]["seconds"], 300.0, places=3)

    def test_legacy_timeinms_axis(self):
        csv_text = support.make_csv([500.0] * 600, header=support.CSV_HEADER_LEGACY)
        error, _, times = analyze.parse_csv_text(csv_text)
        self.assertIsNone(error)
        self.assertAlmostEqual(times[-1] - times[0], 300.0, places=6)
        summary = support.make_summary()
        del summary["seconds"]
        code, report, _, _ = self.run_case(summary=summary, csv_text=csv_text, args=["--measure-sec", "300"])
        self.assertEqual(code, 0)
        self.assertAlmostEqual(report["capture"]["seconds"], 300.0, places=3)

    def test_no_time_column_duration_from_gaps(self):
        # No time axis at all: duration is the sum of MsBetweenPresents, and
        # percentiles/hitches still come from MsBetweenPresents.
        csv_text = support.make_csv([16.7] * 99 + [600.0], header=support.CSV_HEADER_NO_TIME, with_time=False)
        error, intervals, times = analyze.parse_csv_text(csv_text)
        self.assertIsNone(error)
        self.assertEqual(times, [])
        self.assertEqual(len(intervals), 100)
        summary = support.make_summary(measure_sec=2)
        for key in ("seconds", "fps", "median_ms", "p95_ms", "p99_ms", "max_ms",
                    "frames_over_250ms", "frames_over_500ms", "frames_over_1000ms"):
            del summary[key]
        code, report, _, _ = self.run_case(summary=summary, csv_text=csv_text)
        self.assertEqual(code, 0)
        self.assertAlmostEqual(report["capture"]["seconds"], (99 * 16.7 + 600.0) / 1000.0, places=6)
        self.assertEqual(report["metrics"]["median_ms"], 16.7)
        self.assertEqual(report["metrics"]["max_ms"], 600.0)
        self.assertEqual(report["metrics"]["frames_over_500ms"], 1)

    def test_no_time_column_full_window_passes_measure_sec(self):
        csv_text = support.make_csv([500.0] * 600, header=support.CSV_HEADER_NO_TIME, with_time=False)
        summary = support.make_summary()
        del summary["seconds"]
        code, report, _, _ = self.run_case(summary=summary, csv_text=csv_text, args=["--measure-sec", "300"])
        self.assertEqual(code, 0)
        self.assertAlmostEqual(report["capture"]["seconds"], 300.0, places=6)

    def test_unusable_time_column_falls_back_to_gaps(self):
        lines = [support.CSV_HEADER, "leonida.exe,1234,0x12345678,Hardware,NA,not-a-time"]
        lines += ["leonida.exe,1234,0x12345678,Hardware,500.0,not-a-time"] * 600
        summary = support.make_summary()
        del summary["seconds"]
        code, report, _, _ = self.run_case(summary=summary, csv_text="\n".join(lines) + "\n",
                                           args=["--measure-sec", "300"])
        self.assertEqual(code, 0)
        self.assertAlmostEqual(report["capture"]["seconds"], 300.0, places=6)

    def test_custom_output_paths(self):
        report_path = self.dir / "nested" / "custom-report.json"
        md_path = self.dir / "custom.md"
        paths = support.write_run(self.dir)
        code, _, _ = support.run_analyze(paths, args=["--report", str(report_path), "--summary-md", str(md_path)])
        self.assertEqual(code, 0)
        self.assertTrue(report_path.is_file())
        self.assertTrue(md_path.is_file())
        support.assert_valid_report(self, json.loads(report_path.read_text(encoding="utf-8")))

    # -- fail: crash / device removal ---------------------------------------

    def test_crash_in_log(self):
        log = support.GOOD_LOG + "fatal exception: access violation reading 0x00000000\n"
        code, report, _, _ = self.run_case(log_text=log)
        self.assertEqual(code, 1)
        self.assertEqual(report["status"], "fail")
        self.assertIn("crash", report["flags"])

    def test_crash_exit_code_in_log(self):
        log = support.GOOD_LOG.replace("title exited with 0", "title exited with -1073741819")
        code, report, _, _ = self.run_case(log_text=log)
        self.assertEqual(code, 1)
        self.assertIn("crash", report["flags"])
        self.assertEqual(report["capture"]["title_exit_code"], -1073741819)

    def test_device_removal_in_log(self):
        log = support.GOOD_LOG + "host GPU device removed after a submission of 3 lists; device removed: DXGI_ERROR_DEVICE_REMOVED (0x887A0005)\n"
        code, report, _, _ = self.run_case(log_text=log)
        self.assertEqual(code, 1)
        self.assertEqual(report["status"], "fail")
        self.assertIn("device_removed", report["flags"])

    def test_device_removal_exit_code_in_log(self):
        log = support.GOOD_LOG.replace("title exited with 0", "title exited with -2005270523")
        code, report, _, _ = self.run_case(log_text=log)
        self.assertEqual(code, 1)
        self.assertIn("device_removed", report["flags"])
        self.assertEqual(report["capture"]["title_exit_code"], -2005270523)

    def test_unhandled_exception_is_crash(self):
        log = support.GOOD_LOG + "2026-12-06T12:00:30.000000Z ERROR leonida: unhandled exception 0xe06d7363\n"
        code, report, _, _ = self.run_case(log_text=log)
        self.assertEqual(code, 1)
        self.assertIn("crash", report["flags"])

    def test_first_chance_exception_alone_is_not_fail(self):
        log = support.GOOD_LOG + "2026-12-06T12:00:30.000000Z INFO leonida: first-chance exception 0xc0000005\n"
        code, report, _, _ = self.run_case(log_text=log)
        self.assertEqual(code, 0)
        self.assertNotIn("crash", report["flags"])

    def test_panicked_is_crash(self):
        log = support.GOOD_LOG + "2026-12-06T12:00:30.000000Z ERROR leonida: title main thread panicked\n"
        code, report, _, _ = self.run_case(log_text=log)
        self.assertEqual(code, 1)
        self.assertIn("crash", report["flags"])

    def test_title_exit_code_in_summary_is_crash(self):
        summary = support.make_summary(title_exit_code=-1073741819)
        code, report, _, _ = self.run_case(summary=summary)
        self.assertEqual(code, 1)
        self.assertIn("crash", report["flags"])
        self.assertEqual(report["capture"]["title_exit_code"], -1073741819)

    def test_title_exit_code_in_summary_is_device_removal(self):
        summary = support.make_summary(title_exit_code=-2005270523)
        code, report, _, _ = self.run_case(summary=summary)
        self.assertEqual(code, 1)
        self.assertIn("device_removed", report["flags"])

    # -- inconclusive: summary ------------------------------------------------

    def test_summary_invalid_black_screen(self):
        summary = support.make_summary(
            valid=False,
            reason="a picture in 0 of 20 samples (black, flat, menu or loading)",
            samples_with_picture=0,
        )
        code, report, _, _ = self.run_case(summary=summary)
        self.assertEqual(code, 2)
        self.assertEqual(report["status"], "inconclusive")
        self.assertIn("summary_invalid", report["flags"])
        self.assertIn("black, flat, menu or loading", " ".join(report["evidence"]))

    def test_picture_count_mismatch(self):
        summary = support.make_summary(samples=20, samples_with_picture=5)
        code, report, _, _ = self.run_case(summary=summary)
        self.assertEqual(code, 2)
        self.assertIn("summary_invalid_picture_count", report["flags"])

    def test_malformed_summary(self):
        paths = support.write_run(self.dir, omit=("summary",))
        paths["summary"].write_text("{this is not json", encoding="utf-8")
        code, report, _ = support.run_analyze(paths)
        self.assertEqual(code, 2)
        support.assert_valid_report(self, report)
        self.assertIn("summary_unreadable", report["flags"])

    def test_missing_summary(self):
        paths = support.write_run(self.dir, omit=("summary",))
        code, report, _ = support.run_analyze(paths)
        self.assertEqual(code, 2)
        support.assert_valid_report(self, report)
        self.assertIn("summary_missing", report["flags"])

    # -- inconclusive: CSV ------------------------------------------------------

    def test_missing_csv(self):
        code, report, _, _ = self.run_case(omit=("csv",))
        self.assertEqual(code, 2)
        self.assertIn("csv_missing", report["flags"])
        self.assertIsNone(report["source"]["csv_sha256"])

    def test_empty_csv(self):
        code, report, _, _ = self.run_case(csv_text="")
        self.assertEqual(code, 2)
        self.assertIn("empty", report["flags"])

    def test_missing_frame_time_column(self):
        csv_text = "Application,ProcessID,TimeInMs\nleonida.exe,1234,0.0\nleonida.exe,1234,16.7\n"
        code, report, _, _ = self.run_case(csv_text=csv_text)
        self.assertEqual(code, 2)
        self.assertIn("missing_msbetweenpresents", report["flags"])

    def test_header_only_csv_has_no_frames(self):
        code, report, _, _ = self.run_case(csv_text=support.CSV_HEADER + "\n")
        self.assertEqual(code, 2)
        self.assertIn("no_positive_frames", report["flags"])

    def test_non_numeric_interval(self):
        csv_text = support.make_csv([16.7, 16.7]).replace(",16.7,", ",oops,", 1)
        code, report, _, _ = self.run_case(csv_text=csv_text)
        self.assertEqual(code, 2)
        self.assertIn("non_numeric", report["flags"])

    # -- inconclusive: log ------------------------------------------------------

    def test_missing_log(self):
        code, report, _, _ = self.run_case(omit=("log",))
        self.assertEqual(code, 2)
        self.assertIn("log_missing", report["flags"])
        self.assertIsNone(report["source"]["log_sha256"])

    def test_unknown_log_format(self):
        code, report, _, _ = self.run_case(log_text="just some unrelated text\nnothing recognizable here\n")
        self.assertEqual(code, 2)
        self.assertIn("unknown_log_format", report["flags"])

    def test_stale_log(self):
        paths = support.write_run(self.dir)
        old = time.time() - 2 * 24 * 60 * 60
        os.utime(paths["log"], (old, old))
        code, report, _ = support.run_analyze(paths)
        self.assertEqual(code, 2)
        self.assertIn("stale_log", report["flags"])

    # -- inconclusive: timing / PresentMon ---------------------------------------

    def test_incomplete_timing_vs_measure_sec(self):
        summary = support.make_summary(seconds=10.0)
        code, report, _, _ = self.run_case(summary=summary, args=["--measure-sec", "300"])
        self.assertEqual(code, 2)
        self.assertIn("incomplete_timing", report["flags"])

    def test_missing_measure_sec_is_inconclusive(self):
        summary = support.make_summary()
        del summary["measure_sec"]
        code, report, _, _ = self.run_case(summary=summary)
        self.assertEqual(code, 2)
        self.assertIn("measure_sec_unknown", report["flags"])

    def test_presentmon_nonzero_exit(self):
        code, report, _, _ = self.run_case(args=["--presentmon-exit", "3"])
        self.assertEqual(code, 2)
        self.assertIn("presentmon_nonzero_exit", report["flags"])
        self.assertEqual(report["capture"]["presentmon_exit"], 3)

    # -- redaction and identity ---------------------------------------------------

    def test_redaction_of_paths_emails_usernames_hosts_ips(self):
        summary = support.make_summary(
            leonida=r"C:\Users\Alice\builds\leonida.exe",
            env={
                "LEONIDA_DATA_DIR": r"D:\leonida-measure\data",
                "LEONIDA_CONTACT": "alice@example.com",
                "LEONIDA_SHARE": r"\\fileserver\share\data",
                "LEONIDA_UPSCALER": "dlss",
            },
            extra_args=r"--note 192.168.1.50 TESTHOST C:\Users\Alice\secret",
        )
        code, report, md, paths = self.run_case(summary=summary)
        self.assertEqual(code, 0)
        text = paths["report"].read_text(encoding="utf-8")
        for leak in ("Alice", "example.com", "192.168.1.50", "TESTHOST", "fileserver"):
            self.assertNotIn(leak, text)
            self.assertNotIn(leak, md)
        # The env path is gone (JSON-escaped form); "leonida-measure" alone also
        # occurs in the schema id, so check the full path fragment.
        self.assertNotIn("leonida-measure\\\\data", text)
        self.assertNotIn("C:\\\\", text)  # no absolute drive paths, even JSON-escaped
        self.assertNotIn("\\\\\\\\", text)  # no UNC paths
        self.assertEqual(report["env"]["LEONIDA_DATA_DIR"], "<PATH>")
        self.assertEqual(report["env"]["LEONIDA_CONTACT"], "<EMAIL>")
        self.assertEqual(report["env"]["LEONIDA_SHARE"], "<UNC>")
        self.assertEqual(report["env"]["LEONIDA_UPSCALER"], "dlss")
        self.assertEqual(report["identity"]["leonida_name"], "leonida.exe")
        self.assertIn("<IP>", report["extra_args"])
        self.assertIn("<HOST>", report["extra_args"])
        self.assertIn("<USER>", report["extra_args"])

    def test_hostname_redaction_keeps_hashes_intact(self):
        # A hex-looking hostname must not eat parts of sha256 digests.
        from unittest import mock
        digest = "abcdef0123456789" * 4
        with mock.patch.object(analyze, "_hostname", lambda: "abcdef"):
            self.assertEqual(analyze.redact(digest), digest)
            self.assertEqual(analyze.redact("host abcdef here"), "host <HOST> here")

    def test_posix_paths_are_redacted(self):
        cases = {
            "/home/alice/leonida/data": "<USER>",
            "/Users/alice/Library/leonida": "<USER>",
            "/mnt/c/Users/alice/leonida": "<USER>",
            "/var/home/alice": "<USER>",
            "/root/.cache/leonida": "<USER>",
            "/opt/leonida/bin/leonida": "<PATH>",
            "file:///home/alice/run.log": "<PATH>",
            "--cache /home/alice/cache --x": "--cache <USER> --x",
            "LEONIDA_DATA_DIR=/srv/leonida/data": "LEONIDA_DATA_DIR=<PATH>",
            "/home/alice/a -b/c --flag": "<USER> --flag",
            "--out=/home/alice/x --log /tmp/y": "--out=<USER> --log <PATH>",
        }
        for text, want in cases.items():
            self.assertEqual(analyze.redact(text), want, text)

    def test_profile_folders_with_separators_in_the_name_are_redacted_whole(self):
        for text in (r"C:\Users\Smith,Jane\builds\leonida.exe", r"C:\Users\a;b\x", r"C:\Users\Jane (work)\x",
                     r"C:\Users\[jane]\x", "C:/Users/Smith,Jane/builds/leonida.exe", r"C:\Users\Smith,Jane"):
            out = analyze.redact(text)
            self.assertEqual(out, "<USER>", text)

    def test_absolute_paths_are_redacted_whole(self):
        cases = {
            r"C:\Users\alice\Work\leonida\capture.csv": "<USER>",
            r"--out C:\Users\alice\Work\leonida\capture.csv --next": "--out <USER> --next",
            "C:/Users/alice/Work/leonida/capture.csv": "<USER>",
            r"D:\private\project\capture.csv": "<PATH>",
            r"\\fileserver\share\project\capture.csv": "<UNC>",
        }
        for text, want in cases.items():
            out = analyze.redact(text)
            self.assertEqual(out, want, text)
            for part in ("alice", "Work", "private", "project", "capture.csv", "fileserver"):
                self.assertNotIn(part, out, text)

    def test_no_suffix_of_a_path_survives_punctuation_or_spaces(self):
        summary = support.make_summary(
            env={
                "LEONIDA_DATA_DIR": r"D:\private\project,secret\capture.csv",
                "LEONIDA_CACHE_DIR": r"C:\Users\alice\Work;confidential\capture.csv",
                "LEONIDA_SHADER_REPLACE": "/home/alice/My Documents/leonida/cache",
                "LEONIDA_DLSS_PATH": r"E:\tools (x86)\dlss [old]\nvngx",
            },
            extra_args=r"--out D:\private\project,secret\capture.csv --log /home/alice/My Documents/run.log",
        )
        code, report, md, paths = self.run_case(summary=summary)
        text = paths["report"].read_text(encoding="utf-8") + "\n" + (md or "")
        for leak in ("alice", "private", "secret", "confidential", "capture.csv", "Documents", "cache", "tools (x86)",
                     "dlss [old]", "run.log"):
            self.assertNotIn(leak, text)
        self.assertEqual(report["env"]["LEONIDA_DATA_DIR"], "<PATH>")
        self.assertEqual(report["env"]["LEONIDA_CACHE_DIR"], "<USER>")
        self.assertEqual(report["env"]["LEONIDA_SHADER_REPLACE"], "<USER>")
        self.assertEqual(report["env"]["LEONIDA_DLSS_PATH"], "<PATH>")

    def test_relative_paths_urls_and_ratios_are_kept(self):
        for text in ("tools/measure/out", "https://git.leonida.now/leonida/mandy/issues/663",
                     "1/2 rate", "dlss", "./measure-out/main-1", "~/leonida"):
            self.assertEqual(analyze.redact(text), text)

    def test_posix_paths_in_env_and_args_are_redacted_in_the_report(self):
        summary = support.make_summary(
            leonida="/home/alice/leonida/target/release/leonida",
            env={
                "LEONIDA_DATA_DIR": "/home/alice/.local/share/leonida",
                "LEONIDA_CACHE_DIR": "/Users/alice/Library/Caches/leonida",
                "LEONIDA_SHADER_REPLACE": "/mnt/c/Users/alice/leonida/shader-replace",
                "LEONIDA_UPSCALER": "dlss",
            },
            extra_args="--save /home/alice/saves/slot1 --see https://git.leonida.now/leonida/mandy",
        )
        code, report, md, paths = self.run_case(summary=summary)
        text = paths["report"].read_text(encoding="utf-8") + "\n" + (md or "")
        for leak in ("alice", "/home/", "/Users/", "/mnt/c"):
            self.assertNotIn(leak, text)
        self.assertEqual(report["env"]["LEONIDA_UPSCALER"], "dlss")
        self.assertIn("https://git.leonida.now/leonida/mandy", text)

    def test_forward_slash_paths_are_redacted(self):
        summary = support.make_summary(
            leonida="C:/Users/bob/builds/leonida.exe",
            env={"LEONIDA_DATA_DIR": "C:/Users/bob/data", "LEONIDA_GAME_DIR": "D:/game"},
            extra_args="--cache C:/Users/bob/cache",
        )
        code, report, md, paths = self.run_case(summary=summary)
        self.assertEqual(code, 0)
        text = paths["report"].read_text(encoding="utf-8") + "\n" + (md or "")
        for leak in ("bob", "C:/Users", "D:/game", "C:/Users/bob/cache"):
            self.assertNotIn(leak, text)
        self.assertEqual(report["env"]["LEONIDA_DATA_DIR"], "<USER>")
        self.assertEqual(report["env"]["LEONIDA_GAME_DIR"], "<PATH>")

    # -- other Windows path spellings and IPv6 -------------------------------------

    def test_extended_and_device_namespace_paths_are_redacted_whole(self):
        cases = {
            r"\\?\UNC\fileserver\share\Alice\secret.ini": "<UNC>",
            r"\\?\unc\fileserver\share\Alice\secret.ini": "<UNC>",
            r"\??\UNC\fileserver\share\Alice\secret.ini": "<UNC>",
            r"\??\unc\fileserver\share\Alice\secret.ini": "<UNC>",
            r"--out \\?\UNC\fileserver\share\Alice\secret.ini --next": "--out <UNC> --next",
            r"\\?\UNC\fileserver\share\Smith, Jane\secret.ini": "<UNC>",
            r"\\?\C:\Users\Alice\secret.ini": "<USER>",
            r"\\?\c:\private\secret.ini": "<PATH>",
            r"\\?\C:/Users/Alice/secret.ini": "<USER>",
            r"\\.\C:\private\secret.ini": "<PATH>",
            r"\\.\Pipe\name\Alice": "<PATH>",
            r"\??\C:\Users\Alice\secret.ini": "<USER>",
            r"\\?\Volume{0123}\Users\Alice\secret.ini": "<PATH>",
            r"\\?\GLOBALROOT\Device\HarddiskVolume3\Users\Alice\secret.ini": "<PATH>",
            r"\Device\HarddiskVolume3\Users\Alice\secret.ini": "<PATH>",
            r"--out \Device\HarddiskVolume3\Users\Alice\secret.ini --next": "--out <PATH> --next",
            r"\GLOBALROOT\Device\HarddiskVolume3\Users\Alice\secret.ini": "<PATH>",
            r"\DosDevices\C:\Users\Alice\secret.ini": "<PATH>",
            r"\??\DosDevices\C:\Users\Alice\secret.ini": "<PATH>",
            r"\\[2001:db8::1]\share\Alice\secret.ini": "<UNC>",
            r"\\?\UNC\[2001:db8::1]\share\Alice\secret.ini": "<UNC>",
        }
        for text, want in cases.items():
            with self.subTest(text=text):
                self.assertEqual(analyze.redact(text), want)

    def test_current_drive_rooted_paths_are_redacted_only_for_profile_and_device_roots(self):
        cases = {
            r"\Users\Alice\Work\secret.ini": "<USER>",
            r"--out \Users\Alice\Work\secret.ini --next": "--out <USER> --next",
            r"\Documents and Settings\Alice\secret.ini": "<USER>",
            r"\Users\Smith, Jane\My Files\secret.ini": "<USER>",
            r"\Windows\System32\config\secret.ini": "<PATH>",
            r"\Program Files\Private App\secret.ini": "<PATH>",
            r"\ProgramData\Private App\secret.ini": "<PATH>",
            r"\Device\HarddiskVolume3\Users\Alice\secret.ini": "<PATH>",
            r"\Device\HarddiskVolume3\Users\SMITH, Jane\secret.ini": "<PATH>",
            r"\Users\Alice\Work\secret.ini --log \Device\HarddiskVolume3\private.ini": "<USER> --log <PATH>",
        }
        for text, want in cases.items():
            with self.subTest(text=text):
                out = analyze.redact(text)
                self.assertEqual(out, want)
                for part in ("Alice", "SMITH", "Documents", "HarddiskVolume3", "secret.ini", "private.ini"):
                    self.assertNotIn(part, out)

    def test_forward_slash_unc_is_redacted_but_urls_are_kept(self):
        cases = {
            "//fileserver/share/Alice/secret.ini": "<UNC>",
            "//fileserver/share": "<UNC>",
            "--out //fileserver/share/Alice/secret.ini --next": "--out <UNC> --next",
            "//fileserver/share/Smith, Jane/secret.ini": "<UNC>",
            "//[2001:db8::1]/share/Alice/secret.ini": "<UNC>",
            "https://git.leonida.now/leonida/mandy/issues/663": "https://git.leonida.now/leonida/mandy/issues/663",
            "https://fileserver.example/share/Alice/secret.ini": "https://fileserver.example/share/Alice/secret.ini",
            "http://fileserver/share/Alice": "http://fileserver/share/Alice",
            "file://fileserver/share/Alice/secret.ini": "<PATH>",
            "file:///home/alice/run.log": "<PATH>",
        }
        for text, want in cases.items():
            with self.subTest(text=text):
                self.assertEqual(analyze.redact(text), want)

    def test_relative_paths_and_device_like_text_are_kept(self):
        for text in (
            r"tools\measure\out", r"a\b", r"foo\Users\Alice\secret.ini",
            r"data\Device\HarddiskVolume3\Users\Alice\x", "tools/measure/out", "./measure-out/main-1",
            "a\\Device\\HarddiskVolume3", r"\foo\bar", r"a\Users\Alice\secret.ini",
        ):
            with self.subTest(text=text):
                self.assertEqual(analyze.redact(text), text)

    def test_ipv6_endpoints_are_redacted(self):
        cases = {
            "2001:db8::1": "<IP>",
            "2001:db8::1:7799": "<IP>",
            "fe80::1": "<IP>",
            "::1": "<IP>",
            "2001:DB8::1": "<IP>",
            "[2001:db8::1]": "<IP>",
            "[2001:db8::1]:7799": "<IP>",
            "http://[2001:db8::1]:7799/status": "http://<IP>/status",
            "host 2001:db8::1, port 7799": "host <IP>, port 7799",
            "end 2001:db8::1.": "end <IP>.",
            "end ::1:": "end <IP>:",
            "fe80::1%eth0": "<IP>",
            "fe80::1%25eth0": "<IP>",
            "[fe80::1%eth0]:7799": "<IP>",
            "[fe80::1%25eth0]:7799": "<IP>",
            "::ffff:192.0.2.1": "<IP>",
            "2001:db8::192.0.2.1": "<IP>",
            "2001:db8:0:0:0:0:0:1:7799": "<IP>",
            "peer=2001:db8::1;": "peer=<IP>;",
            "peer 2001:db8::1/64": "peer <IP>/64",
            "addrs 2001:db8::1 and 2001:db8::2": "addrs <IP> and <IP>",
        }
        for text, want in cases.items():
            with self.subTest(text=text):
                self.assertEqual(analyze.redact(text), want)

    def test_ipv6_redaction_keeps_hashes_versions_times_ratios_and_macs(self):
        digest = "abcdef0123456789" * 4
        for text in (
            digest, "", "2.2.0", "10.0.19041", "1:2", "1/2 rate", "2026-12-06T12:00:00.123456Z",
            "12:34:56", "00:11:22:33:44:55", "aa:bb:cc:dd:ee:ff", "[not-an-ip]:80", "2001:db8::g",
            "dead:beef", "https://git.leonida.now/leonida/mandy/issues/663",
        ):
            with self.subTest(text=text):
                self.assertEqual(analyze.redact(text), text)

    def test_ipv6_redaction_can_be_disabled(self):
        text = "IPv4 192.168.1.50 IPv6 2001:db8::1 [fe80::1%eth0]:7799 //fileserver/share/Alice/secret.ini"
        self.assertEqual(
            analyze.redact(text, redact_ip=False),
            "IPv4 192.168.1.50 IPv6 2001:db8::1 [fe80::1%eth0]:7799 <UNC>",
        )
        self.assertEqual(analyze.redact("192.168.1.50:7799"), "<IP>:7799")
        self.assertEqual(analyze.redact("192.168.1.50:7799", redact_ip=False), "192.168.1.50:7799")

    def test_redaction_is_stable_when_applied_twice(self):
        text = (
            r"--data \\?\UNC\fileserver\share\Alice\secret.ini --user \Users\Alice\x "
            r"--share //fileserver/share/Alice/x --peer [2001:db8::1]:7799 --peer2 2001:db8::2"
        )
        once = analyze.redact(text)
        self.assertEqual(
            once, "--data <UNC> --user <USER> --share <UNC> --peer <IP> --peer2 <IP>",
        )
        self.assertEqual(analyze.redact(once), once)

    def test_windows_path_spellings_and_ipv6_in_env_and_args_are_redacted_in_json_and_markdown(self):
        summary = support.make_summary(
            leonida=r"\\?\C:\Users\Alice\Work\builds\leonida.exe",
            env={
                "LEONIDA_DATA_DIR": r"\\?\UNC\fileserver\share\Alice\secret.ini",
                "LEONIDA_CACHE_DIR": r"\\?\unc\fileserver\share\Alice\cache.ini",
                "LEONIDA_GAME_DIR": r"\Device\HarddiskVolume3\Users\Alice\secret.ini",
                "LEONIDA_DLSS_PATH": r"\Users\Alice\Work\dlss",
                "LEONIDA_SAVE_DIR": r"//fileserver/share/Alice/saves",
                "LEONIDA_SHADER_REPLACE": r"\\?\c:\private\shader-replace",
                "LEONIDA_UPSCALER": "dlss",
            },
            extra_args=(
                r"--out \\?\UNC\fileserver\share\Alice\secret.ini --next "
                r"--root \Users\Alice\Work\secret.ini --share //fileserver/share/Alice/log.txt "
                r"--extended \\?\C:\private\secret.ini --device \Device\HarddiskVolume3\Alice\secret.ini "
                r"--peer [2001:db8::1]:7799 --peer2 2001:db8::2 --ip 192.168.1.50"
            ),
        )
        code, report, md, paths = self.run_case(summary=summary)
        self.assertEqual(code, 0)
        self.assertEqual(report["status"], "pass")
        text = paths["report"].read_text(encoding="utf-8")
        self.assertEqual(json.loads(text), report)
        combined = text + "\n" + md
        for leak in (
            "Alice", "fileserver", "secret.ini", "cache.ini", "shader-replace", "dlss-path",
            "HarddiskVolume3", "2001:db8", "192.168.1.50", "\\\\?\\UNC", "\\Users\\",
        ):
            self.assertNotIn(leak, combined)
        self.assertEqual(report["env"]["LEONIDA_DATA_DIR"], "<UNC>")
        self.assertEqual(report["env"]["LEONIDA_CACHE_DIR"], "<UNC>")
        self.assertEqual(report["env"]["LEONIDA_GAME_DIR"], "<PATH>")
        self.assertEqual(report["env"]["LEONIDA_DLSS_PATH"], "<USER>")
        self.assertEqual(report["env"]["LEONIDA_SAVE_DIR"], "<UNC>")
        self.assertEqual(report["env"]["LEONIDA_SHADER_REPLACE"], "<PATH>")
        self.assertEqual(report["env"]["LEONIDA_UPSCALER"], "dlss")
        self.assertEqual(
            report["extra_args"],
            "--out <UNC> --next --root <USER> --share <UNC> --extended <PATH> --device <PATH> "
            "--peer <IP> --peer2 <IP> --ip <IP>",
        )

    def test_redacted_reason_and_tag_reach_markdown_and_json(self):
        summary = support.make_summary(
            tag=r"\\?\UNC\fileserver\share\Alice\SyntheticRunTag",
            valid=False,
            reason=(
                r"capture aborted: --out \\?\UNC\fileserver\share\Alice\secret.ini "
                r"--log //fileserver/share/Alice/log.txt --peer [2001:db8::1]:7799"
            ),
        )
        code, report, md, paths = self.run_case(summary=summary)
        self.assertEqual(code, 2)
        self.assertEqual(report["status"], "inconclusive")
        text = paths["report"].read_text(encoding="utf-8")
        for leak in ("Alice", "fileserver", "secret.ini", "log.txt", "2001:db8", "SyntheticRunTag", "\\\\?\\UNC"):
            self.assertNotIn(leak, text)
            self.assertNotIn(leak, md)
        self.assertEqual(report["tag"], "<UNC>")
        self.assertEqual(
            report["capture"]["reason"],
            "capture aborted: --out <UNC> --log <UNC> --peer <IP>",
        )
        self.assertIn("capture aborted: --out <UNC> --log <UNC> --peer <IP>", md)

    def test_identity_hashes(self):
        files = {}
        for name, data in (("leonida.exe", b"leonida binary"), ("game.exe", b"game binary"),
                           ("save.bin", b"save data"), ("settings.ini", b"[settings]\n"),
                           ("options.ini", b"[options]\n"), ("PresentMon.exe", b"presentmon binary")):
            path = self.dir / name
            path.write_bytes(data)
            files[name] = path
        summary = support.make_summary(leonida=str(files["leonida.exe"]))
        paths = support.write_run(self.dir, summary=summary)
        code, report, _ = support.run_analyze(paths, args=[
            "--game", str(files["game.exe"]),
            "--save", str(files["save.bin"]),
            "--settings", str(files["settings.ini"]),
            "--options", str(files["options.ini"]),
            "--presentmon", str(files["PresentMon.exe"]),
            "--presentmon-version", "1.2.3.4",
        ])
        self.assertEqual(code, 0)
        identity = report["identity"]
        expected = {
            "leonida_sha256": files["leonida.exe"], "game_sha256": files["game.exe"],
            "save_sha256": files["save.bin"], "settings_sha256": files["settings.ini"],
            "options_sha256": files["options.ini"], "presentmon_sha256": files["PresentMon.exe"],
        }
        for key, path in expected.items():
            self.assertEqual(identity[key], hashlib.sha256(path.read_bytes()).hexdigest(), key)
        # A version that looks like an IP is a version field, not an address.
        self.assertEqual(identity["presentmon_version"], "1.2.3.4")
        self.assertEqual(report["host"]["windows_build"], "10.0.19041")
        # No raw absolute paths (the temp dir lives under a user profile).
        text = paths["report"].read_text(encoding="utf-8")
        self.assertNotIn(str(self.dir), text)
        self.assertNotIn(self.dir.name, text)

    def test_missing_identity_files_hash_to_null(self):
        code, report, _, _ = self.run_case(args=["--game", str(self.dir / "absent.exe")])
        self.assertEqual(code, 0)
        self.assertIsNone(report["identity"]["game_sha256"])
        self.assertIsNone(report["identity"]["leonida_sha256"])  # fake path in the default summary

    # -- serialization guard -------------------------------------------------------

    def test_non_finite_summary_falls_back_to_minimal_report(self):
        summary = support.make_summary()
        summary["card_vram_mb"] = {"min": float("nan"), "median": 4200.0, "max": 4500.0}
        paths = support.write_run(self.dir, summary=summary)  # json.dumps writes NaN
        code, report, _ = support.run_analyze(paths)
        self.assertEqual(code, 2)
        support.assert_valid_report(self, report)
        self.assertEqual(report["status"], "inconclusive")
        self.assertIn("report_serialization_failed", report["flags"])
        self.assertIn("title_exit_code", report["capture"])
        self.assertIsNone(report["metrics"]["card_vram_mb"])

    def test_non_finite_metric_with_crash_stays_fail(self):
        summary = support.make_summary()
        summary["card_vram_mb"] = {"min": float("nan"), "median": 4200.0, "max": 4500.0}
        log = support.GOOD_LOG + "2026-12-06T12:00:30.000000Z ERROR leonida: unhandled exception 0xe06d7363\n"
        paths = support.write_run(self.dir, summary=summary, log_text=log)
        code, report, _ = support.run_analyze(paths)
        self.assertEqual(code, 1)
        support.assert_valid_report(self, report)
        self.assertEqual(report["status"], "fail")
        self.assertIn("crash", report["flags"])
        self.assertIn("report_serialization_failed", report["flags"])

    def test_unexpected_exception_is_inconclusive(self):
        from unittest import mock
        with mock.patch.object(analyze, "_run", side_effect=RuntimeError("boom")):
            self.assertEqual(analyze.main(["--summary", "missing.summary.json"]), 2)

    def test_real_jsonschema_if_available(self):
        try:
            import jsonschema
        except ImportError:
            self.skipTest("jsonschema is not installed")
        cases = [
            ("pass", {}),
            ("fail", {"log_text": support.GOOD_LOG + "2026-12-06T12:00:30.000000Z ERROR leonida: unhandled exception 0xe06d7363\n"}),
            ("inconclusive", {"omit": ("csv",)}),
        ]
        schema = support.load_schema()
        validator = jsonschema.Draft202012Validator(schema)
        for name, kwargs in cases:
            with self.subTest(case=name):
                code, report, _, paths = self.run_case(**kwargs)
                validator.validate(json.loads(paths["report"].read_text(encoding="utf-8")))

    def test_cpu_name_reads_cim(self):
        from unittest import mock
        result = mock.Mock(returncode=0, stdout="AMD Ryzen 7 5800X 8-Core Processor\n")
        with mock.patch.object(analyze.subprocess, "run", return_value=result):
            self.assertEqual(analyze._cpu_name(), "AMD Ryzen 7 5800X 8-Core Processor")

    def test_cpu_name_falls_back_on_error(self):
        from unittest import mock
        with mock.patch.object(analyze.subprocess, "run", side_effect=OSError("no powershell")):
            self.assertEqual(analyze._cpu_name(), analyze.platform.processor() or None)

    # -- schema ---------------------------------------------------------------------

    def test_schema_validation_for_all_statuses(self):
        schema = support.load_schema()
        cases = [
            ({}, 0, "pass"),
            ({"log_text": support.GOOD_LOG + "fatal exception: access violation\n"}, 1, "fail"),
            ({"omit": ("csv",)}, 2, "inconclusive"),
        ]
        for write_kwargs, expected_code, expected_status in cases:
            with self.subTest(status=expected_status):
                sub = tempfile.TemporaryDirectory(prefix="leonida-analyze-schema-")
                self.addCleanup(sub.cleanup)
                paths = support.write_run(Path(sub.name), **write_kwargs)
                code, report, _ = support.run_analyze(paths)
                self.assertEqual(code, expected_code)
                self.assertEqual(report["status"], expected_status)
                support.validate(report, schema)


if __name__ == "__main__":
    unittest.main()
