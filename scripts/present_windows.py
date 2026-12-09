"""Summarize intervals in named windows of an offline LEONIDA_FRAME_TIMES capture."""

import argparse
from bisect import bisect_left, bisect_right
import json
from pathlib import Path
import re
import statistics
import sys


FRAME_ROW = re.compile(r"(\d+) (\d+)")
WINDOW_NAME = re.compile(r"[A-Za-z0-9_-]+")
# The runtime exporter writes a u64 frame number and a u128 timestamp.
MAX_FRAME = (1 << 64) - 1
MAX_TIMESTAMP = (1 << 128) - 1


def parse_frames(lines):
    """Read increasing frame numbers and UTC microseconds in capture order."""
    ids, times = [], []
    for line in lines:
        match = FRAME_ROW.fullmatch(line.strip())
        if not match:
            raise ValueError("malformed frames.txt row")
        frame, time = map(int, match.groups())
        if frame > MAX_FRAME or time > MAX_TIMESTAMP:
            raise ValueError("frames.txt numbers exceed the capture format")
        if frame < 1 or time < 1 or (ids and (frame <= ids[-1] or time <= times[-1])):
            raise ValueError("frames.txt frame numbers and UTC timestamps must strictly increase")
        ids.append(frame)
        times.append(time)
    if len(ids) < 2:
        raise ValueError("frames.txt needs at least two timestamps to bound a Present")
    return ids, times


def interval_stats(samples_us):
    """Compute median and nearest-rank P99 from interval lengths in microseconds."""
    samples = sorted(samples_us)
    count = len(samples)
    rank = (99 * count + 99) // 100
    return {
        "intervals": count,
        "median_ms": statistics.median(samples) / 1000 if count else None,
        "p99_ms": samples[rank - 1] / 1000 if count else None,
        "over250": sum(sample > 250_000 for sample in samples),
    }


def measure_window(ids, times, start, end):
    # A missing frame can hide inside the window even if its gap crosses one boundary.
    before = bisect_right(times, start) - 1
    after = bisect_left(times, end)
    if before < 0 or after == len(times):
        return {"status": "unbounded"}
    if ids[after] - ids[before] != after - before:
        return {"status": "missing_frame"}

    first = bisect_left(times, start)
    last = bisect_right(times, end) - 1
    if first >= last:
        return {"status": "no_full_intervals"}
    samples = (times[i] - times[i - 1] for i in range(first + 1, last + 1))
    return {"status": "complete", **interval_stats(samples)}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("frames", type=Path, help="timing file from LEONIDA_FRAME_TIMES")
    parser.add_argument("--window", nargs=3, action="append", required=True, metavar=("NAME", "START_US", "END_US"),
                        help="window on the trace's UTC microsecond clock (repeatable)")
    args = parser.parse_args(argv)
    windows = {}
    for name, lower, upper in args.window:
        if not WINDOW_NAME.fullmatch(name) or name in windows:
            parser.error("window names must be distinct and use only ASCII letters, digits, underscores or hyphens")
        try:
            start, end = int(lower), int(upper)
        except ValueError:
            parser.error("window bounds must be UTC microseconds expressed as integers")
        if not 0 < start < end <= MAX_TIMESTAMP:
            parser.error("each window needs positive, increasing bounds within the capture timestamp range")
        windows[name] = (start, end)

    try:
        with args.frames.open("r", encoding="utf-8-sig", newline="\n") as file:
            # The runtime writes complete newline-terminated rows in batches.
            ids, times = parse_frames(line for line in file if line.endswith("\n"))
    except (OSError, UnicodeError):
        parser.exit(2, "present_windows: could not read the timing file\n")
    except ValueError as exc:
        parser.exit(2, f"present_windows: {exc}\n")

    results = [{"name": name, **measure_window(ids, times, start, end)} for name, (start, end) in windows.items()]
    print(json.dumps({"windows": results}, indent=2))
    return 0 if all(row["status"] == "complete" for row in results) else 1


if __name__ == "__main__":
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(errors="replace")
    raise SystemExit(main())
