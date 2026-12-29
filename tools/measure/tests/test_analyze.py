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

    def test_a_hung_card_is_device_removal(self):
        # DXGI_ERROR_DEVICE_HUNG is 0x887A0006, -2005270522. -2005270524 is 0x887A0004, DXGI_ERROR_UNSUPPORTED.
        code, report, _, _ = self.run_case(summary=support.make_summary(title_exit_code=-2005270522))
        self.assertEqual(code, 1)
        self.assertIn("device_removed", report["flags"])
        log = support.GOOD_LOG.replace("title exited with 0", "title exited with -2005270522")
        code, report, _, _ = self.run_case(log_text=log)
        self.assertEqual(code, 1)
        self.assertIn("device_removed", report["flags"])
        code, report, _, _ = self.run_case(summary=support.make_summary(title_exit_code=-2005270524))
        self.assertNotIn("device_removed", report["flags"])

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

    def test_presentmon_version_redacts_paths_and_ipv6(self):
        # --presentmon-version and summary.presentmon_version are version fields,
        # but can carry a Windows path or an IPv6 address; neither may reach the report.
        dirty = r"C:\Users\Alice\secret.ini 2001:db8::1"
        for source in ("flag", "summary"):
            with self.subTest(source=source):
                summary = support.make_summary(presentmon_version=dirty if source == "summary" else None)
                args = ["--presentmon-version", dirty] if source == "flag" else []
                code, report, md, paths = self.run_case(summary=summary, args=args)
                self.assertEqual(code, 0)
                self.assertEqual(report["status"], "pass")
                self.assertEqual(report["identity"]["presentmon_version"], "<USER>")
                text = paths["report"].read_text(encoding="utf-8") + "\n" + md
                for leak in ("Alice", "secret.ini", "2001:db8::1", "C:\\\\"):
                    self.assertNotIn(leak, text)

    def test_version_keys_keep_dotted_versions_but_redact_paths_and_ipv6(self):
        # Every _VERSION_KEYS value gets path/user/UNC/IPv6 redaction; ordinary
        # dotted version strings, including four-part ones, remain verbatim.
        dirty = {
            "driver": r"D:\private\driver 2001:db8::2",
            "windows_build": "10.0.19041",
            "presentmon_version": "2.6.1 2001:db8::1",
            "game_version": "1.2.3.4",
            "leonida_version": "TARGET_IP_1",
        }
        clean = analyze._sanitize(dirty)
        self.assertEqual(clean["driver"], "<PATH>")
        self.assertEqual(clean["presentmon_version"], "2.6.1 <IP>")
        self.assertEqual(clean["windows_build"], "10.0.19041")
        self.assertEqual(clean["game_version"], "1.2.3.4")
        self.assertEqual(clean["leonida_version"], "TARGET_IP_1")
        self.assertEqual(
            analyze._sanitize({"presentmon_version": r"\\fileserver\share\secret"})["presentmon_version"],
            "<UNC>",
        )

    def test_host_version_fields_are_redacted_in_report(self):
        from unittest import mock
        dirty_host = {
            "driver": r"D:\drivers\private 2001:db8::2",
            "windows_build": "10.0.19041 2001:db8::3",
        }
        paths = support.write_run(self.dir)
        with mock.patch.dict(support.FAKE_HOST, dirty_host):
            code, report, md = support.run_analyze(
                paths, args=["--presentmon-version", "2.6.1 2001:db8::1"]
            )
        self.assertEqual(code, 0)
        self.assertEqual(report["status"], "pass")
        self.assertEqual(report["identity"]["presentmon_version"], "2.6.1 <IP>")
        self.assertEqual(report["host"]["driver"], "<PATH>")
        self.assertEqual(report["host"]["windows_build"], "10.0.19041 <IP>")
        text = paths["report"].read_text(encoding="utf-8") + "\n" + md
        for leak in ("Alice", "secret.ini", "private", "2001:db8", "C:\\\\", "D:\\\\"):
            self.assertNotIn(leak, text)

    def test_ipv6_is_found_beside_punctuation_and_words_are_left_alone(self):
        for text, clean in {
            "peer 2001:db8::1.": "peer <IP>.",
            "ip:2001:db8::1": "ip:<IP>",
            "addr=2001:db8::1:": "addr=<IP>:",
            "[2001:db8::1]:7788": "<IP>:7788",
            "fe80::1%eth0 up": "<IP> up",
            "(2001:db8:0:0:0:0:0:1)": "(<IP>)",
            "::1": "<IP>",
            "::ffff:192.168.1.5": "<IP>",
        }.items():
            self.assertEqual(analyze._redact_ipv6(text), clean, text)
        for text in (
            "std::vector", "leonida_gpu::overlay::oncard", "a :: b", "05:38:17", "v2.9.0.0",
            "32.0.16.2140", "mods::fade", "10:20", "::", "deadbeef",
        ):
            self.assertEqual(analyze._redact_ipv6(text), text)

    def test_sha256_keys_only_exempt_64_hex_digests(self):
        # Any env key ending _sha256 must not become a bypass for paths or IPv6;
        # only an actual 64-hex-character digest survives verbatim.
        digest = "abcdef0123456789" * 4
        summary = support.make_summary(env={
            "custom_sha256": digest,
            "custom_upper_sha256": digest.upper(),
            "custom_bad_sha256": r"C:\Users\Alice\secret.ini 2001:db8::1",
            "custom_ipv6_sha256": "2.6.1 2001:db8::2",
        })
        code, report, md, paths = self.run_case(summary=summary)
        self.assertEqual(code, 0)
        self.assertEqual(report["env"]["custom_sha256"], digest)
        self.assertEqual(report["env"]["custom_upper_sha256"], digest.upper())
        self.assertEqual(report["env"]["custom_bad_sha256"], "<USER>")
        self.assertEqual(report["env"]["custom_ipv6_sha256"], "2.6.1 <IP>")
        text = paths["report"].read_text(encoding="utf-8") + "\n" + md
        for leak in ("Alice", "secret.ini", "2001:db8", "C:\\\\"):
            self.assertNotIn(leak, text)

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

    def test_device_and_namespace_paths_are_redacted(self):
        # \\?\, \\.\ and \??\ in front of a UNC, a drive or a device path, and the NT \Device\ and
        # \GLOBALROOT\Device\ forms, hold neither a drive letter nor the plain UNC's double backslash,
        # so none of them was a path to the old rules; nor was a path rooted at the current drive's
        # root (\Users\...) or a UNC written with forward slashes.
        cases = {
            r"\\?\UNC\srv1\share\alice\f.log": "<UNC>",
            r"\\.\UNC\srv1\share\alice\f.log": "<UNC>",
            r"\??\UNC\srv1\share\alice\f.log": "<UNC>",
            r"\\?\UNC\srv1\share with space\f.log": "<UNC>",
            r"\\?\C:\Users\alice\f.log": "<USER>",
            r"\\.\C:\Users\alice\f.log": "<USER>",
            r"\??\C:\Users\alice\f.log": "<USER>",
            r"\\?\D:\private\capture.csv": "<PATH>",
            r"\??\D:\private\capture.csv": "<PATH>",
            r"\\?\HarddiskVolume3\Users\alice\f.log": "<PATH>",
            r"\\?\Volume{e23b18c8-1e2f-4c1a-9a5d-2f6b8e0d1a2c}\Users\alice\f.log": "<PATH>",
            r"\Device\HarddiskVolume3\Users\alice\f.log": "<PATH>",
            r"\Device\HarddiskVolume3\Users\alice smith\f.log": "<PATH>",
            r"\GLOBALROOT\Device\HarddiskVolume3\Users\alice\f.log": "<PATH>",
            r"open \Users\alice\f.log": "open <USER>",
            r"open=\Users\alice\f.log": "open=<USER>",
            r"open \Users\alice smith\f.log --next": "open <USER> --next",
            r"\Documents and Settings\alice\f.log": "<USER>",
            r"\\wsl$\Ubuntu\home\alice\f.log": "<UNC>",
            r"\\?\UNC\wsl$\Ubuntu\home\alice\f.log": "<UNC>",
            "//wsl$/Ubuntu/home/alice/f.log": "<UNC>",
            "//srv1/share/alice/f.log": "<UNC>",
            "//srv1/share with space/alice/f.log": "<UNC>",
            r"--share=\\?\UNC\srv1\share\alice\f.log": "--share=<UNC>",
            "path=//srv1/share/alice/f.log": "path=<UNC>",
            r'see "\Device\HarddiskVolume3\Users\alice\f.log"': 'see "<PATH>"',
            r"see (//srv1/share/alice/f.log)": "see (<UNC>",  # brackets belong to the path, as ever
        }
        for text, want in cases.items():
            out = analyze.redact(text)
            self.assertEqual(out, want, text)
            for part in ("srv1", "alice", "smith", "share with space", "HarddiskVolume3",
                         "private", "capture.csv", "f.log"):
                self.assertNotIn(part, out, text)

    def test_json_escaped_device_paths_are_redacted(self):
        # A value can reach redact() still JSON-escaped, its backslashes doubled: a string that was
        # itself serialized holds every separator of these forms twice. The device and rooted rules
        # run before the plain UNC one, so the doubled forms get the same tokens as the plain ones.
        cases = {
            r"\\\\?\\UNC\\srv1\\share\\alice\\f.log": "<UNC>",
            r"\\??\\UNC\\srv1\\share\\alice\\f.log": "<UNC>",
            r"\\\\.\\C:\\Users\\alice\\f.log": "<USER>",
            r"\\??\\C:\\Users\\alice\\f.log": "<USER>",
            r"\\\\?\\HarddiskVolume3\\Users\\alice\\f.log": "<PATH>",
            r"\\\\?\\Volume{e23b18c8-1e2f-4c1a-9a5d-2f6b8e0d1a2c}\\Users\\alice\\f.log": "<PATH>",
            r"\\Device\\HarddiskVolume3\\Users\\alice\\f.log": "<PATH>",
            r"\\GLOBALROOT\\Device\\HarddiskVolume3\\Users\\alice\\f.log": "<PATH>",
            r"open \\Users\\alice\\f.log": "open <USER>",
            r"\\Documents and Settings\\alice\\f.log": "<USER>",
        }
        for text, want in cases.items():
            self.assertEqual(analyze.redact(text), want, text)

    def test_device_paths_in_env_and_args_are_redacted_in_the_report(self):
        summary = support.make_summary(
            env={
                "LEONIDA_SHARE": r"\\?\UNC\srv1\share\alice\data",
                "LEONIDA_DEVICE": r"\Device\HarddiskVolume3\Users\alice\data",
                "LEONIDA_ROOTED": r"\Users\alice\data",
            },
            extra_args=r"--share //srv1/share/alice/data --root \Users\alice\cache",
        )
        code, report, md, paths = self.run_case(summary=summary)
        self.assertEqual(code, 0)
        text = paths["report"].read_text(encoding="utf-8") + "\n" + (md or "")
        for leak in ("srv1", "alice", "HarddiskVolume3"):
            self.assertNotIn(leak, text)
        self.assertEqual(report["env"]["LEONIDA_SHARE"], "<UNC>")
        self.assertEqual(report["env"]["LEONIDA_DEVICE"], "<PATH>")
        self.assertEqual(report["env"]["LEONIDA_ROOTED"], "<USER>")

    def test_device_path_rules_keep_comments_urls_and_escapes(self):
        for text in (
            "https://git.leonida.now/leonida/mandy/issues/663",
            "// a plain comment, no server name behind the slashes",
            "tools/measure", r"tools\measure", r"D3D12\Device\x", r"crate\Users\x", "1/2 rate", "./out/main-1", "~/leonida",
            "keep the escapes \\d+ and \\n",
            "abcdef0123456789" * 4,
        ):
            self.assertEqual(analyze.redact(text), text, text)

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
