"""Records and reads the video-memory demotions of a run (VRAM -> RAM), 10 s at a time.

On a small card, once the video memory goes over budget Windows moves allocations out of VRAM into system memory
without an error: the picture slows down and nothing says why, as the published Windows memory notes describe. Windows
reports it in its own ETW traces (the video memory manager's provider, Microsoft-Windows-DxgKrnl / VidMm), which WPA
displays. This tool does the two halves for our runs with the tools Windows and the Windows ADK already provide; it
never downloads anything.

    python -I scripts/vidmm_trace.py start [--profile GPU]
    python -I scripts/vidmm_trace.py stop [--out "%TEMP%\\vidmm-20261208-101500.etl"]
    python -I scripts/vidmm_trace.py report <trace.etl> [--process leonida.exe | --pid N] [--bucket 10]

start / stop
    `start` runs `wpr.exe -start <profile> -filemode`; `stop` runs `wpr.exe -stop <file>`. The default `GPU` profile
    records the graphics and memory activity (DxgKrnl); pass `--profile path.wprp!Name` for a custom WPR profile that
    collects Microsoft-Windows-DxgKrnl. Both need `wpr.exe` (Windows Performance Recorder, shipped with Windows 10/11;
    otherwise part of the Windows ADK) and, on almost every PC, an elevated terminal: the script says so and does not
    try to get the rights itself. Nothing is captured unless you run `start`; do not run either command while a
    measured game run is going. Without `--out`, `stop` writes the trace to the system temp folder: a `.etl` can carry
    game paths and names, so it must never land in the repository (`*.etl` is also git-ignored).

report
    `report` turns the trace into a CSV of events, finds the eviction and demotion events of the game process and
    prints the count per 10 s window plus the bytes those events report as moved. The CSV comes from `tracerpt.exe`
    (ships with Windows) when it is there, else from `wpaexporter.exe` with `--wpa-profile` (Windows ADK), else the
    script says what to install. A `.csv` export can be given directly, which is how the test runs without the ADK.

    The output is numbers only: no path, no resource name, nothing from the game. Column names are matched loosely
    (a column whose header holds "timestamp", "event", "process"/"image", "bytes"/"size"/"length"), so an export from
    WPA or tracerpt works as long as it carries a time, an event name and a process (or a process id with `--pid`).
    `tracerpt` does not export the image name; when only a process id is present, pass the game's `--pid`. The table
    ends with a `dropped_rows` count: event rows for the process whose time could not be read are counted there, so a
    window of zeros is never mistaken for an export that was silently ignored.

Standard library only (`python -I`). All text this tool writes names newline="\\n".
"""
from __future__ import annotations

import argparse
import csv
import datetime as dt
import io
import os
import shutil
import subprocess
import sys
import tempfile
from collections import namedtuple

BUCKET_SECONDS = 10
DEFAULT_PROCESS = "leonida.exe"

# One export's result: the 10 s buckets, and the event rows for the process whose time could not be read.
Analysis = namedtuple("Analysis", ["buckets", "dropped"])

# WPR/WPT live beside Windows or in the Windows ADK's Windows Performance Toolkit.
ADK_DIRS = (
    os.path.join("Windows Kits", "10", "Windows Performance Toolkit"),
    os.path.join("Program Files (x86)", "Windows Kits", "10", "Windows Performance Toolkit"),
    os.path.join("Program Files", "Windows Kits", "10", "Windows Performance Toolkit"),
)


def tool_dirs():
    """Folders to look in after PATH: System32, then the ADK's Windows Performance Toolkit."""
    dirs = []
    system_root = os.environ.get("SystemRoot") or os.environ.get("windir")
    if system_root:
        dirs.append(os.path.join(system_root, "System32"))
    for drive in ("C:", "D:"):
        for tail in ADK_DIRS:
            dirs.append(os.path.join(drive + os.sep, tail))
    return dirs


def find_tool(name):
    """Full path of `name`.exe from PATH, System32 or the ADK, or None."""
    exe = name if name.lower().endswith(".exe") else name + ".exe"
    path = shutil.which(exe)
    if path:
        return path
    for folder in tool_dirs():
        candidate = os.path.join(folder, exe)
        if os.path.isfile(candidate):
            return candidate
    return None


class ToolMissing(Exception):
    """A Windows tool the command needs is not installed."""


def install_hint(name):
    """Plain message saying which tool is missing and what installs it (no download is ever attempted)."""
    if name == "wpr":
        return ("wpr.exe (Windows Performance Recorder) was not found. It ships with Windows 10/11; otherwise install "
                "the Windows ADK's Windows Performance Toolkit. This script never downloads or installs anything.")
    if name in ("tracerpt", "wpaexporter"):
        return ("Neither tracerpt.exe nor a usable wpaexporter.exe was found. tracerpt.exe ships with Windows; "
                "wpaexporter.exe (with --wpa-profile) is part of the Windows ADK's Windows Performance Toolkit. "
                "This script never downloads or installs anything.")
    return f"{name}.exe was not found. Install the Windows Performance Toolkit (Windows ADK); nothing is downloaded."


def require_tool(name):
    path = find_tool(name)
    if not path:
        raise ToolMissing(install_hint(name))
    return path


def is_admin():
    """True when this process's token is elevated; False on any other OS or on error."""
    if os.name != "nt":
        return False
    try:
        import ctypes

        return bool(ctypes.windll.shell32.IsUserAnAdmin())
    except Exception:
        return False


ADMIN_HINT = ("Recording video-memory events needs administrator rights. Start this command from an elevated "
              "terminal (Run as administrator); the script does not elevate itself.")


def cmd_start(args):
    if os.name != "nt":
        raise ToolMissing("wpr.exe is Windows-only; run this on Windows.")
    wpr = require_tool("wpr")
    if not is_admin():
        print(ADMIN_HINT, file=sys.stderr)
        return 2
    profile = args.profile
    if profile.lower().endswith(".wprp"):
        print("a custom WPR profile needs path.wprp!ProfileName", file=sys.stderr)
        return 2
    return subprocess.run([wpr, "-start", profile, "-filemode"], check=False).returncode


def cmd_stop(args):
    if os.name != "nt":
        raise ToolMissing("wpr.exe is Windows-only; run this on Windows.")
    wpr = require_tool("wpr")
    if not is_admin():
        print(ADMIN_HINT, file=sys.stderr)
        return 2
    out = args.out
    if not out:
        stamp = dt.datetime.now().strftime("%Y%m%d-%H%M%S")
        out = os.path.join(tempfile.gettempdir(), f"vidmm-{stamp}.etl")
    return subprocess.run([wpr, "-stop", out], check=False).returncode


class ExportFormatError(Exception):
    """The CSV export does not have the columns the report needs."""


def _read_text(path):
    """CSV text from `path`, honouring a UTF-16 or UTF-8 BOM (tracerpt writes either)."""
    with open(path, "rb") as f:
        data = f.read()
    if data.startswith((b"\xff\xfe", b"\xfe\xff")):
        return data.decode("utf-16")
    try:
        return data.decode("utf-8-sig")
    except UnicodeDecodeError:
        return data.decode("cp1252", errors="replace")


def _delimiter(text):
    """Tab vs comma, decided on the first non-empty line so a leading blank line does not pick the wrong one."""
    for line in text.splitlines():
        if line.strip():
            return "\t" if line.count("\t") > line.count(",") else ","
    return ","


def _cell(row, index):
    if index is None or index >= len(row):
        return ""
    return row[index]


def _column_map(header):
    """Positions of the time, event, process, pid and byte columns, or None without time and event."""
    low = [h.strip().lower().lstrip("\ufeff") for h in header]

    def find(needles, exclude=()):
        for needle in needles:
            for i, h in enumerate(low):
                if needle in h and not any(e in h for e in exclude):
                    return i
        return None

    time_i = find(("timestamp",))
    if time_i is None:
        time_i = find(("time",), exclude=("timer", "lifetime"))
    event_i = find(("event name", "event", "operation"))
    if time_i is None or event_i is None:
        return None
    return {
        "time": time_i,
        "event": event_i,
        "process": find(("process name", "image name", "process", "image"), exclude=("id",)),
        "pid": find(("process id", "pid")),
        "bytes": find(("bytes", "byte count", "size", "length")),
    }


def _parse_time(value):
    s = value.strip()
    if not s:
        return None
    # A timestamp may carry a date first ("12/08/2026 15:04:05.123"); the time is the last whitespace field.
    token = s.rsplit(None, 1)[-1]
    if ":" in token:
        parts = token.split(":")
        if len(parts) != 3:
            return None
        try:
            return int(parts[0]) * 3600 + int(parts[1]) * 60 + float(parts[2].replace(",", "."))
        except ValueError:
            return None
    try:
        return float(token.replace(",", "."))
    except ValueError:
        return None


def _parse_int(value):
    s = value.strip().replace(",", "").replace(" ", "")
    if not s:
        return 0
    try:
        return int(s, 0)
    except ValueError:
        try:
            return int(float(s))
        except ValueError:
            return 0


def _same_image(name, wanted):
    name = os.path.basename(name.strip()).lower()
    wanted = os.path.basename(wanted.strip()).lower()
    if not name or not wanted:
        return False
    return name == wanted or name + ".exe" == wanted or name == wanted + ".exe"


def _category(event):
    name = event.lower()
    if "demot" in name:
        return "demote"
    if "evict" in name or "discard" in name or "trim" in name:
        return "evict"
    return None


def _empty_bucket():
    return {"evictions": 0, "demotions": 0, "bytes": 0}


def analyze_csv(path, process=DEFAULT_PROCESS, pid=None, bucket_seconds=BUCKET_SECONDS):
    """10 s windows of eviction/demotion counts and bytes for one process, from a CSV export.

    Returns an Analysis: `buckets` keyed by window start, and `dropped`, the number of event rows for the process
    whose time could not be read, so a table of zeros is never confused with an export that was silently ignored.
    """
    if bucket_seconds <= 0:
        raise ValueError("bucket_seconds must be positive")
    text = _read_text(path)
    reader = csv.reader(io.StringIO(text), delimiter=_delimiter(text))
    columns = None
    for _ in range(50):
        try:
            row = next(reader)
        except StopIteration:
            break
        columns = _column_map(row)
        if columns is not None:
            break
    if columns is None:
        raise ExportFormatError("no header row with a Time and an Event column was found; export an event table "
                                "whose columns include a timestamp and an event name")

    if pid is not None:
        if columns["pid"] is None:
            raise ExportFormatError("the export has no process id column; pass a name-based export or use --process")
    elif columns["process"] is not None:
        pass
    elif columns["pid"] is not None:
        raise ExportFormatError("the export has a process id but no image name; pass --pid <game pid>")
    else:
        raise ExportFormatError("the export has no process column; use an export with a process name, or --pid")

    buckets = {}
    dropped = 0
    for row in reader:
        kind = _category(_cell(row, columns["event"]))
        if kind is None:
            continue
        if pid is not None:
            if _parse_int(_cell(row, columns["pid"])) != pid:
                continue
        elif not _same_image(_cell(row, columns["process"]), process):
            continue
        seconds = _parse_time(_cell(row, columns["time"]))
        if seconds is None:
            dropped += 1
            continue
        start = int(seconds // bucket_seconds) * bucket_seconds
        bucket = buckets.setdefault(start, _empty_bucket())
        if kind == "demote":
            bucket["demotions"] += 1
        else:
            bucket["evictions"] += 1
        bucket["bytes"] += _parse_int(_cell(row, columns["bytes"]))
    return Analysis(buckets, dropped)


def merge_buckets(into, more):
    for start, counts in more.items():
        bucket = into.setdefault(start, _empty_bucket())
        bucket["evictions"] += counts["evictions"]
        bucket["demotions"] += counts["demotions"]
        bucket["bytes"] += counts["bytes"]
    return into


def format_table(buckets, bucket_seconds=BUCKET_SECONDS, dropped=0):
    """The numbers-only table: one window per line, a total, and the count of rows dropped for an unreadable time."""
    header = f"{'window_s':>10}{'evictions':>12}{'demotions':>12}{'bytes_moved':>18}"
    if buckets:
        low, high = min(buckets), max(buckets)
        lines = [header]
        total = _empty_bucket()
        for start in range(low, high + bucket_seconds, bucket_seconds):
            bucket = buckets.get(start, _empty_bucket())
            lines.append(f"{start:>10}{bucket['evictions']:>12}{bucket['demotions']:>12}{bucket['bytes']:>18}")
            total["evictions"] += bucket["evictions"]
            total["demotions"] += bucket["demotions"]
            total["bytes"] += bucket["bytes"]
        lines.append(f"{'total':>10}{total['evictions']:>12}{total['demotions']:>12}{total['bytes']:>18}")
    elif dropped:
        lines = [header, "no eviction or demotion event with a readable time for this process"]
    else:
        lines = [header, "no eviction or demotion event for this process in the capture"]
    lines.append(f"{'dropped_rows':>10}{dropped:>12}")
    return "\n".join(lines) + "\n"


def export_etl(trace, wpa_profile=None):
    """CSV files of `trace`, and the temp folder to remove. Uses tracerpt first, then wpaexporter."""
    temp = tempfile.mkdtemp(prefix="vidmm-")
    try:
        tracerpt = find_tool("tracerpt")
        if tracerpt:
            out = os.path.join(temp, "events.csv")
            result = subprocess.run([tracerpt, trace, "-o", out, "-of", "CSV", "-y"], check=False)
            if result.returncode != 0 or not os.path.isfile(out):
                raise OSError(f"tracerpt failed with exit code {result.returncode}")
            return [out], temp
        wpaexporter = find_tool("wpaexporter")
        if wpaexporter and wpa_profile:
            result = subprocess.run([wpaexporter, "-i", trace, "-o", temp, "-profile", wpa_profile], check=False)
            if result.returncode != 0:
                raise OSError(f"wpaexporter failed with exit code {result.returncode}")
            exports = sorted(
                os.path.join(temp, name) for name in os.listdir(temp) if name.lower().endswith(".csv")
            )
            if not exports:
                raise ExportFormatError("wpaexporter wrote no CSV; check --wpa-profile")
            return exports, temp
    except Exception:
        shutil.rmtree(temp, ignore_errors=True)
        raise
    shutil.rmtree(temp, ignore_errors=True)
    raise ToolMissing(install_hint("tracerpt"))


def cmd_report(args):
    trace = args.trace
    cleanup = None
    if os.path.splitext(trace)[1].lower() == ".csv":
        exports = [trace]
    else:
        exports, cleanup = export_etl(trace, args.wpa_profile)
    try:
        buckets = {}
        dropped = 0
        used = 0
        first_error = None
        for export in exports:
            try:
                analysis = analyze_csv(export, args.process, args.pid, args.bucket)
            except ExportFormatError as error:
                first_error = first_error or error
                continue
            merge_buckets(buckets, analysis.buckets)
            dropped += analysis.dropped
            used += 1
        if used == 0 and first_error is not None:
            raise first_error
    finally:
        if cleanup:
            shutil.rmtree(cleanup, ignore_errors=True)
    sys.stdout.write(format_table(buckets, args.bucket, dropped))
    return 0


def build_parser():
    parser = argparse.ArgumentParser(
        description="Record and read video-memory demotions (VRAM -> RAM) from a Windows ETW trace.",
        epilog="Start a capture before a run with `start`, stop it after with `stop`, then read the trace with "
               "`report`. Captures need wpr.exe and usually administrator rights.",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    start = sub.add_parser("start", help="start a lightweight WPR capture (needs wpr.exe and administrator)")
    start.add_argument("--profile", default="GPU",
                       help="WPR built-in profile (default GPU) or path.wprp!ProfileName")
    start.set_defaults(func=cmd_start)

    stop = sub.add_parser("stop", help="stop the capture and write the .etl (needs administrator)")
    stop.add_argument("--out", help="output .etl (default: the temp folder, vidmm-<timestamp>.etl)")
    stop.set_defaults(func=cmd_stop)

    report = sub.add_parser("report", help="print the 10 s eviction/demotion table of an .etl or .csv export")
    report.add_argument("trace", help="the .etl captured earlier, or a CSV event export")
    report.add_argument("--process", default=DEFAULT_PROCESS, help="game image name (default leonida.exe)")
    report.add_argument("--pid", type=int, help="game process id, when the export has no image name")
    report.add_argument("--bucket", type=int, default=BUCKET_SECONDS, help="window length in seconds (default 10)")
    report.add_argument("--wpa-profile", help="WPA export profile for wpaexporter when tracerpt is absent")
    report.set_defaults(func=cmd_report)
    return parser


def main(argv=None):
    args = build_parser().parse_args(argv)
    try:
        return args.func(args)
    except ToolMissing as error:
        print(error, file=sys.stderr)
        return 2
    except (OSError, ExportFormatError, ValueError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
