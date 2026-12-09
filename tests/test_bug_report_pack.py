"""The crash part of the bug report: Windows' Application Error events of the runtime, crashes.log and the zip
"Save logs for a bug report" writes (tools/bug_report_info.py, tools/leonida_launcher.py save_bug_pack). Hand-written
samples only, no game data, no event log read.

    python -I tests/test_bug_report_pack.py -v
"""
import calendar
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import bug_report_info as info  # noqa: E402
import leonida_launcher as launcher  # noqa: E402


def event(app, module, version, code, offset, when, record):
    """One event as wevtutil qe /f:xml writes it (the fields an Application Error event 1000 has)."""
    return (
        "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System>"
        "<Provider Name='Application Error' Guid='{a0e9b465-b939-57d7-b27d-95d8e925ff57}'/><EventID>1000</EventID>"
        f"<TimeCreated SystemTime='{when}'/><EventRecordID>{record}</EventRecordID><Channel>Application</Channel>"
        "<Computer>PC</Computer></System><EventData>"
        f"<Data Name='AppName'>{app}</Data><Data Name='AppVersion'>0.0.0.0</Data>"
        f"<Data Name='ModuleName'>{module}</Data><Data Name='ModuleVersion'>{version}</Data>"
        f"<Data Name='ExceptionCode'>{code}</Data><Data Name='FaultingOffset'>{offset}</Data>"
        "<Data Name='AppPath'>D:\\Mandy\\d3d12\\target\\release\\leonida.exe</Data></EventData></Event>")


SAMPLE = (
    event("leonida.exe", "ucrtbase.dll", "10.0.26100.1", "c0000409", "000000000009f2ee", "2026-12-08T20:30:00.1Z", 3)
    + event("Other.exe", "Other.exe", "1.0.0.1", "c0000005", "0000000000001000", "2026-12-08T21:00:00.0Z", 4)
    + event("Leonida.EXE", "leonida.exe", "0.1.0.0", "c0000005", "0000000000123456", "2026-12-07T10:00:00.0Z", 2))
NOW = calendar.timegm((2026, 12, 8, 22, 0, 0, 0, 0, 0))


class EventTests(unittest.TestCase):
    def test_parse_reads_every_field_and_the_time(self):
        events = info.parse_app_error_events(SAMPLE)
        self.assertEqual([e["AppName"] for e in events], ["leonida.exe", "Other.exe", "Leonida.EXE"])
        first = events[0]
        self.assertEqual(first["ModuleName"], "ucrtbase.dll")
        self.assertEqual(first["ExceptionCode"], "c0000409")
        self.assertEqual(first["record"], "3")
        self.assertEqual(first["time"], calendar.timegm((2026, 12, 8, 20, 30, 0, 0, 0, 0)))

    def test_parse_skips_what_is_not_an_event(self):
        self.assertEqual(info.parse_app_error_events(""), [])
        self.assertEqual(info.parse_app_error_events("<Event xmlns='x'><broken></Event>"), [])

    def test_only_the_runtime_newest_first(self):
        crashes = info.runtime_crashes(info.parse_app_error_events(SAMPLE))
        self.assertEqual([e["record"] for e in crashes], ["3", "2"])

    def test_recent_crash_is_the_newest_runtime_one_of_the_day(self):
        events = info.parse_app_error_events(SAMPLE)
        self.assertEqual(info.recent_crash(events, now=NOW)["record"], "3")
        # A day later neither is recent, unless the newest play log started before it.
        later = NOW + 2 * 86400
        self.assertIsNone(info.recent_crash(events, now=later))
        self.assertEqual(info.recent_crash(events, since=NOW - 3600 * 2, now=later)["record"], "3")
        self.assertIsNone(info.recent_crash(info.runtime_crashes([]), now=NOW))

    def test_crash_line(self):
        crash = info.parse_app_error_events(SAMPLE)[0]
        when = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(crash["time"]))
        self.assertEqual(info.crash_line(crash),
                         f"Last crash: ucrtbase.dll 10.0.26100.1, code 0xc0000409, offset 0x000000000009f2ee, {when}")

    def test_crash_line_drops_a_module_that_is_not_a_name(self):
        line = info.crash_line({"ModuleName": "C:\\Users\\bob\\x.dll", "ModuleVersion": "abc", "ExceptionCode": "zz",
                                "FaultingOffset": "", "time": None})
        self.assertNotIn("bob", line)
        self.assertEqual(line, "Last crash: <removed>, code ?, offset ?, time unknown")

    def test_event_text_names_every_field(self):
        text = info.event_text(info.runtime_crashes(info.parse_app_error_events(SAMPLE))[:1])
        self.assertIn("Event 1 (Application Error, id 1000), logged 2026-12-08 20:30:00 UTC", text)
        self.assertIn("  ModuleName: ucrtbase.dll", text)
        self.assertIn("  FaultingOffset: 000000000009f2ee", text)

    def test_event_text_hides_the_home_folder(self):
        # A player's AppPath is C:\Users\<name>\...; the sample's D:\Mandy never holds the home folder, so the field
        # went in whole. Every value keeps its text but the name, which becomes %USERPROFILE%.
        text = info.event_text([{"AppName": "leonida.exe",
                                 "AppPath": r"C:\Users\bob\AppData\Local\Programs\Mandy\leonida.exe",
                                 "ExceptionCode": "c0000409", "time": NOW}])
        self.assertNotIn("bob", text)
        self.assertIn(r"AppPath: %USERPROFILE%\AppData\Local\Programs\Mandy\leonida.exe", text)

    def test_reader_fails_quietly(self):
        def refused(*a, **k):
            raise OSError("no wevtutil")
        self.assertEqual(info.read_app_error_events(run=refused), "")


class BlockTests(unittest.TestCase):
    def build(self, **changes):
        return info.build_report("abc1234 2026-12-08", "Windows 11", "series-x", [], {}, None, None, **changes)

    def test_crash_lines_in_the_block(self):
        line = "Last crash: ucrtbase.dll 10.0.26100.1, code 0xc0000409, offset 0x9f2ee, 2026-12-08 21:30:00"
        lines = self.build(crash=line, crash_log=12).splitlines()
        self.assertIn(line, lines)
        self.assertIn("Crash log: crashes.log present (12 lines)", lines)
        self.assertLess(lines.index(line), lines.index("Crash log: crashes.log present (12 lines)"))

    def test_no_crash_no_line(self):
        text = self.build()
        self.assertNotIn("Last crash", text)
        self.assertNotIn("Crash log", text)


class FileTests(unittest.TestCase):
    def test_newest_crashes_log_and_its_lines(self):
        with tempfile.TemporaryDirectory() as tmp:
            old = Path(tmp, "a", "0000ABCD")
            new = Path(tmp, "b", "0000ABCD")
            for folder in (old, new):
                folder.mkdir(parents=True)
                Path(folder, "temp").mkdir()
            Path(old, "crashes.log").write_bytes(b"x\n")
            Path(new, "crashes.log").write_bytes(b"one\ntwo\nthree")
            os.utime(Path(old, "crashes.log"), (NOW - 100, NOW - 100))
            os.utime(Path(new, "crashes.log"), (NOW, NOW))
            found = info.newest_crashes_log([str(Path(tmp, "a")), str(Path(tmp, "b")), str(Path(tmp, "none"))])
            self.assertEqual(found, str(Path(new, "crashes.log")))
            self.assertEqual(info.count_lines(found), 3)
        self.assertIsNone(info.newest_crashes_log([]))
        self.assertIsNone(info.count_lines(None))

    def test_zip_holds_exactly_the_four_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp, "play-20261208-213000.log")
            log.write_bytes(b"line\r\nERROR boom\n")
            crashes = Path(tmp, "crashes.log")
            crashes.write_bytes(b"crash 1\n")
            Path(tmp, "pipelines.bin").write_bytes(b"not for the zip")
            path = info.write_bug_pack(os.path.join(tmp, "out"), "Leonida bug report info\r\nX\n", str(log),
                                       str(crashes), "Event 1\n", now=NOW)
            self.assertEqual(os.path.basename(path), info.bug_pack_name(NOW))
            self.assertRegex(os.path.basename(path), r"^mandy-bug-report-\d{8}-\d{6}\.zip$")
            with zipfile.ZipFile(path) as z:
                self.assertEqual(sorted(z.namelist()), ["application-error.txt", "crashes.log", "info.txt",
                                                        "play-20261208-213000.log"])
                self.assertEqual(z.read("play-20261208-213000.log"), b"line\r\nERROR boom\n")   # bytes as they are
                self.assertEqual(z.read("info.txt"), b"Leonida bug report info\nX\n")

    def test_zip_without_crash_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = info.write_bug_pack(tmp, "info\n", None, None, "", now=NOW)
            with zipfile.ZipFile(path) as z:
                self.assertEqual(z.namelist(), ["info.txt"])

    def test_folder_is_downloads_else_desktop(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(info.bug_pack_folder(tmp), tmp)
            Path(tmp, "Desktop").mkdir()
            self.assertEqual(info.bug_pack_folder(tmp), os.path.join(tmp, "Desktop"))
            Path(tmp, "Downloads").mkdir()
            self.assertEqual(info.bug_pack_folder(tmp), os.path.join(tmp, "Downloads"))


class LauncherTests(unittest.TestCase):
    def test_save_bug_pack(self):
        with tempfile.TemporaryDirectory() as tmp:
            logs = Path(tmp, "logs")
            logs.mkdir()
            Path(logs, "play-a.log").write_bytes(b"ERROR boom\n")
            Path(logs, "unrelated.txt").write_bytes(b"no")
            crashes = Path(tmp, "data", "0000ABCD", "crashes.log")
            crashes.parent.mkdir(parents=True)
            crashes.write_bytes(b"one\ntwo\n")
            events = info.parse_app_error_events(SAMPLE)
            path = launcher.save_bug_pack(dict(launcher.DEFAULTS), folder=os.path.join(tmp, "out"), logs=str(logs),
                                          windows=False, crash=(events, str(crashes)), now=time.time())
            with zipfile.ZipFile(path) as z:
                self.assertEqual(sorted(z.namelist()), ["application-error.txt", "crashes.log", "info.txt",
                                                        "play-a.log"])
                text = z.read("info.txt").decode("utf-8")
                errors = z.read("application-error.txt").decode("utf-8")
        self.assertIn("Crash log: crashes.log present (2 lines)", text)
        self.assertIn("ERROR boom", text)
        self.assertNotIn("Other.exe", errors)
        self.assertIn("ucrtbase.dll", errors)


if __name__ == "__main__":
    unittest.main()
