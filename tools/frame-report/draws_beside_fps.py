"""Frames a second with the draws a frame beside them, slice by slice, for two logs or more of the same run.

A run that shows more frames a second is faster only if it draws as much: a world that has not come in yet, or fewer
cars, makes the same numbers. Where the logs of one slice draw apart by more than --apart (5 %), the slice is marked and
its frames a second are not to be compared.

    python -I draws_beside_fps.py first.log second.log
    python -I draws_beside_fps.py --last 172 --slice 42 first.log second.log
    python -I draws_beside_fps.py --after "the flyover starts" --for 172 first.log second.log

Reads the line a runtime of this family writes every few seconds: "<n> fps, <ms> ms/frame (...), <n> draws/frame".
"""

import argparse
import datetime
import math
import re
import sys

COLOUR = re.compile(r"\x1b\[[0-9;]*m")
TIME = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(?:\.(\d+))?Z")
FRAMES = re.compile(r"(?<![\d.])([\d.]+) fps, ([\d.]+) ms/frame.*?(\d+) draws/frame")


def reports(lines, after=None):
    """(seconds, fps, draws) of each report, the seconds from the first line said to begin (or the first report)."""
    found, began = [], after is None
    start = None
    for line in lines:
        line = COLOUR.sub("", line)
        time = TIME.match(line)
        if not time:
            continue
        whole = datetime.datetime.fromisoformat(time.group(1))
        at = whole.timestamp() + float("0." + (time.group(2) or "0"))
        if not began and after in line:
            began, start = True, at
        frames = FRAMES.search(line)
        if began and frames:
            start = at if start is None else start
            found.append((at - start, float(frames.group(1)), int(frames.group(3))))
    return found


def window(found, last=None, length=None):
    """The reports of the last `last` seconds, or of the first `length`, their seconds counted from its beginning."""
    if last is not None and found:
        begin = found[-1][0] - last
        found = [(at - begin, fps, draws) for at, fps, draws in found if at >= begin]
    return [r for r in found if length is None or r[0] <= length]


def mean(found):
    """Frames a second and draws a frame of `found`, each report weighing the frames it stands for."""
    frames = sum(fps for _, fps, _ in found)
    if not frames:
        return None
    return frames / len(found), sum(fps * draws for _, fps, draws in found) / frames


def slices(runs, size):
    """[(from, [mean of each run])], and the whole at the end (from None)."""
    end = max((r[-1][0] for r in runs if r), default=0)
    out = []
    if size:
        rows = max(1, math.ceil(end / size))
        for n in range(rows):
            # (The very last report ends the last row and has none of its own.)
            until = end + 1 if n == rows - 1 else (n + 1) * size
            row = [mean([r for r in run if n * size <= r[0] < until]) for run in runs]
            if any(row):
                out.append((n * size, row))
    out.append((None, [mean(run) for run in runs]))
    return out


def apart(row):
    """How far apart the draws of a row are, as a share of the most."""
    draws = [m[1] for m in row if m]
    return (max(draws) - min(draws)) / max(draws) if len(draws) > 1 and max(draws) else 0.0


def table(names, rows, limit):
    width = max([20] + [len(n) for n in names])
    out = ["%8s  " % "from" + "  ".join(n.rjust(width) for n in names)]
    for begin, row in rows:
        cells = ["%.1f fps %6.0f draws" % m if m else "-" for m in row]
        mark = "  <- draws %.0f %% apart: not to be compared" % (100 * apart(row)) if apart(row) > limit else ""
        out.append("%8s  " % ("all" if begin is None else "%g s" % begin) + "  ".join(c.rjust(width) for c in cells) + mark)
    return "\n".join(out)


def main(args=None):
    ask = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ask.add_argument("logs", nargs="+")
    ask.add_argument("--after", metavar="TEXT", help="begin at the first line with this text")
    ask.add_argument("--for", dest="length", type=float, metavar="SECONDS", help="from there, this long")
    ask.add_argument("--last", type=float, metavar="SECONDS", help="the last seconds of each log")
    ask.add_argument("--slice", type=float, default=30, metavar="SECONDS", help="a row for each so many (30; 0: the whole alone)")
    ask.add_argument("--apart", type=float, default=5, metavar="PERCENT", help="mark the rows whose draws are further apart (5)")
    args = ask.parse_args(args)
    runs = []
    for log in args.logs:
        with open(log, encoding="utf-8", errors="replace") as lines:
            runs.append(window(reports(lines, args.after), args.last, args.length))
        if not runs[-1]:
            print("%s: no report with frames a second and draws there" % log, file=sys.stderr)
            return 1
    names = [log.replace("\\", "/").rsplit("/", 1)[-1] for log in args.logs]
    if len(set(names)) < len(names):
        names = ["/".join(log.replace("\\", "/").split("/")[-3:]) for log in args.logs]
    rows = slices(runs, args.slice)
    print(table(names, rows, args.apart / 100))
    return 0


if __name__ == "__main__":
    sys.exit(main())
