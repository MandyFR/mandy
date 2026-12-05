"""Compares two builds of the D3D12 runtime in game, on the PC that plays it: gate runs in ABBA order, one table.

    python -I scripts/bench_compare.py --a <checkout or exe A> --b <checkout or exe B> --runs 4 --world-seconds 420
        --run-root <folder> --game <game folder> --data-template <template>
        (--data <folder> | --data-a <a> --data-b <b>)
        [--more "LEONIDA_X=1;..."] [--more-a "..."] [--more-b "..."] [--switch LEONIDA_X] [--play-args=-NoFrameGen]
        [--warmup-seconds 120] [--max-minutes 45] [--dry-run]
    python -I scripts/bench_compare.py --reread <session folder>     # the table again from runs already made

Each run is one `scripts/game-gate.ps1 run` (docs/game_gate.md) of the arm's own checkout, through `pwsh`: the gate
only starts `<checkout>/d3d12/target/diag/leonida.exe`, so an exe given to --a/--b must sit there. Both arms get the
same -PlayArgs, -WorldSeconds and -More (--more, then the arm's --more-a/--more-b), and each run its own
LEONIDA_FRAME_TIMES file (`frame-times.txt` in the run folder). Two checkouts need a data folder each: their pipeline
caches differ.

Order: one short warm-up per arm (--warmup-seconds in the world, not measured), then --runs runs per arm in ABBA
order (A B B A A B B A ...); measured runs pair up as (1, 2), (3, 4), ... A warm-up whose gate does not PASS, or that
does not show a --switch, stops everything before the measured runs.

--play-args is pasted as it is into the gate's launch.ps1, so it runs as PowerShell code: give only switches you
typed yourself, never a value from elsewhere.

Refused before any run, with the reason: leonida.exe, leonida_sm.exe, darner.exe or cargo.exe running (tasklist),
less than 5 GB free on the run root's disk, an exe or a checkout's gate script not found, no pwsh, a run root inside
a checkout or holding `;`, LEONIDA_FRAME_TIMES in a --more, two checkouts sharing one data folder, and two arms with
the same exe and the same settings, a --switch already in the environment. Before each later run the running
programs and the free space are checked again.

--switch NAME (repeatable) is a setting under test; refused when NAME is already in this shell's environment (the
gate passes the environment on, so both arms would run with it). A run of an arm whose settings set NAME (else, of
arm B) counts only when its leonida.log shows NAME:
  - when the runtime's settings line (`N LEONIDA_ settings: ...`, tools/game_gate.py parse_settings) names it, it
    decides alone: the value the arm gave, hidden (`<hidden, N chars>`) or cut to what it shows counts; another
    value is "INVALID: setting not seen", whatever other lines say. It proves the process got the setting, not
    that the code reads it;
  - when it does not, any other line of the log naming NAME as a whole name (not a prefix of a longer one): the
    runtime's own words about it, such as an `A/B phase ... on [NAME]` line or a counter line. Their number is
    reported.
A run of the other arm whose settings line names NAME is invalid too (the setting leaked into it). An invalid run
does not count. Log lines are never printed.

A measured run counts when its summary.json reads, its verdict is PASS, it has a median frame rate, its exe is its
arm's, and no --switch was missed. Per arm: median and mean of the runs' fps median, p5 (fps), frame p95 (ms), frames
over 100 ms and freezes over 1 s (from the frame-times file, from 60 s in the world to the stop request, as the
summary's fps), the most video memory and private bytes, PASS/FAIL/ERROR counts. B - A: the mean of the pairs'
differences (both runs counted) with a 95 % percentile bootstrap interval over the pairs (fixed seed, standard
library `random`), "out of the noise" when the interval leaves 0 out, else "in the noise", and "too few pairs"
(no verdict) under 4 pairs. Warnings: a gap over 2 s
with no frame from the world on, a FAIL or ERROR, an invalid run, the gate driver mod's GATE FAIL or failed teleport.

Writes <run root>/bench-<time>/bench.json and bench.md after each run, so a stop leaves what was done. Standard
library only. Exit code: 0 with a comparison, 1 without one (too few pairs), 2 refused or an error.
"""

from __future__ import annotations

import argparse
import csv
import datetime as dt
import hashlib
import io
import json
import os
import random
import re
import shutil
import statistics
import subprocess
import sys
from dataclasses import asdict, dataclass, field
from typing import Callable, Iterable, Sequence

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "tools"))
from game_gate import AFTER_WORLD_S, parse_settings, when  # noqa: E402

SCHEMA = "leonida-bench-compare/1"
BUSY_IMAGES = ("leonida.exe", "leonida_sm.exe", "darner.exe", "cargo.exe")
MIN_FREE_BYTES = 5 * 1024 ** 3
EXE_IN_CHECKOUT = os.path.join("d3d12", "target", "diag", "leonida.exe")
GATE_IN_CHECKOUT = os.path.join("scripts", "game-gate.ps1")
FRAME_TIMES = "frame-times.txt"
LONG_FRAME_MS = 100.0
FREEZE_S = 1.0
GAP_WARN_S = 2.0
SEED = 20261205
RESAMPLES = 10000
# Under this many pairs a bootstrap interval can fall on one point (whole counters, few pairs): no verdict.
MIN_PAIRS = 4
# (key, label, unit) of the per-run numbers compared between the arms.
METRICS = (
    ("fps_median", "fps median", "fps"),
    ("fps_p5", "fps p5", "fps"),
    ("frame_p95_ms", "frame p95", "ms"),
    ("over_100ms", "frames > 100 ms", "frames"),
    ("freezes_1s", "freezes > 1 s", "freezes"),
)
SETTING_NAME = re.compile(r"LEONIDA_[A-Z0-9_]+")


class Refused(Exception):
    """The bench cannot start or go on; the message says why."""


# ---------------------------------------------------------------- the arms


@dataclass
class Arm:
    name: str                 # "A" or "B"
    given: str                # what --a/--b said
    checkout: str
    exe: str
    gate: str
    data: str
    more: dict[str, str] = field(default_factory=dict)   # common --more, then the arm's own


def resolve_build(given: str) -> tuple[str, str]:
    """(checkout, exe) of a --a/--b value: a checkout folder, or the leonida.exe inside one."""
    path = os.path.abspath(given)
    if os.path.isdir(path):
        return path, os.path.join(path, EXE_IN_CHECKOUT)
    tail = os.path.normcase(EXE_IN_CHECKOUT)
    if os.path.normcase(path).endswith(os.sep + tail):
        return path[: -len(tail) - 1], path
    raise Refused(f"{given}: neither a checkout folder nor <checkout>\\{EXE_IN_CHECKOUT} (the gate only starts "
                  "the exe of its own checkout)")


def parse_more(text: str) -> dict[str, str]:
    """NAME=value items as scripts/game-gate.ps1 reads -More: split at ';', items without '=' dropped, trimmed, the
    last value of a name kept."""
    out: dict[str, str] = {}
    for item in (text or "").split(";"):
        if "=" not in item:
            continue
        name, value = item.split("=", 1)
        out.pop(name.strip(), None)
        out[name.strip()] = value.strip()
    return out


def more_text(settings: dict[str, str]) -> str:
    return ";".join(f"{k}={v}" for k, v in settings.items())


# ---------------------------------------------------------------- the plan


def abba_order(runs: int) -> list[str]:
    """`runs` per arm in ABBA order: A B B A A B B A ..."""
    order: list[str] = []
    for pair in range(runs):
        order += ["A", "B"] if pair % 2 == 0 else ["B", "A"]
    return order


@dataclass
class Slot:
    position: int
    kind: str                 # "warmup" or "measured"
    arm: str
    label: str
    world_seconds: int


def plan(runs: int, world_seconds: int, warmup_seconds: int) -> list[Slot]:
    arms = ["A", "B"] + abba_order(runs)
    slots = []
    for i, arm in enumerate(arms, 1):
        kind = "warmup" if i <= 2 else "measured"
        slots.append(Slot(i, kind, arm, f"{i:02d}-{kind}-{arm}", warmup_seconds if kind == "warmup" else world_seconds))
    return slots


def run_settings(arm: Arm, run_dir: str) -> dict[str, str]:
    settings = dict(arm.more)
    settings["LEONIDA_FRAME_TIMES"] = os.path.join(run_dir, FRAME_TIMES)
    return settings


def gate_command(pwsh: str, python: str, arm: Arm, slot: Slot, runs_dir: str, game: str, template: str,
                 play_args: str, max_minutes: int) -> list[str]:
    run_dir = os.path.join(runs_dir, slot.label)
    cmd = [pwsh, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", arm.gate, "run",
           "-Game", game, "-Data", arm.data, "-DataTemplate", template, "-Name", slot.label,
           "-RunRoot", runs_dir, "-RunDir", run_dir, "-WorldSeconds", str(slot.world_seconds),
           "-MaxMinutes", str(max_minutes), "-Python", python,
           # NAME:value, one argument: a value that starts with '-' (-SeriesS) is not read as a parameter's name.
           "-More:" + more_text(run_settings(arm, run_dir))]
    if play_args:
        cmd.append("-PlayArgs:" + play_args)
    return cmd


def switch_arms(switches: Sequence[str], arms: Sequence[Arm]) -> dict[str, list[str]]:
    """{switch: arms whose runs must show it}: the arms that set it, else B (the build under test)."""
    return {s: [a.name for a in arms if s in a.more] or ["B"] for s in switches}


def switch_checks(switches: Sequence[str], arms: Sequence[Arm]) -> dict[str, dict[str, str]]:
    """{arm: {switch: "must" or "absent"}}: an arm of switch_arms must show it; every other arm must not have it in
    its settings line (an environment inherited from the shell would give it to that arm too)."""
    must = switch_arms(switches, arms)
    return {a.name: {s: "must" if a.name in must[s] else "absent" for s in switches} for a in arms}


# ---------------------------------------------------------------- the guards


def running_images() -> list[str]:
    """Image names of the running processes, from `tasklist /FO CSV /NH`."""
    try:
        out = subprocess.run(["tasklist", "/FO", "CSV", "/NH"], capture_output=True, text=True, errors="replace",
                             check=True).stdout
    except (OSError, subprocess.CalledProcessError) as e:
        raise Refused(f"tasklist did not run ({e.__class__.__name__}): cannot tell whether the game or a build runs")
    return [row[0] for row in csv.reader(io.StringIO(out)) if row]


def free_bytes(path: str) -> int:
    """Free bytes on the disk of `path`, or of its nearest folder that exists."""
    probe = os.path.abspath(path)
    while not os.path.exists(probe):
        parent = os.path.dirname(probe)
        if parent == probe:
            break
        probe = parent
    return shutil.disk_usage(probe).free


def busy_reasons(tasklist: Callable[[], Iterable[str]]) -> list[str]:
    running = {name.lower() for name in tasklist()}
    return [f"{image} is running: close it first (a build or another run skews the numbers)"
            for image in BUSY_IMAGES if image in running]


def within(inner: str, outer: str) -> bool:
    inner, outer = os.path.normcase(os.path.abspath(inner)), os.path.normcase(os.path.abspath(outer))
    return inner == outer or inner.startswith(outer.rstrip(os.sep) + os.sep)


def preflight(arms: Sequence[Arm], run_root: str, *, tasklist: Callable[[], Iterable[str]] = running_images,
              disk_free: Callable[[str], int] = free_bytes, exe_hash: Callable[[str], str] | None = None,
              pwsh: str | None = "pwsh", switches: Sequence[str] = (),
              environ: dict[str, str] | None = None) -> list[str]:
    """Every reason not to start; empty when the bench may start."""
    why = busy_reasons(tasklist)
    environ = os.environ if environ is None else environ
    for name in switches:
        if name in environ:
            why.append(f"{name} is set in this shell's environment: the gate passes it on to both arms "
                       "(remove it, and give it with --more-a/--more-b)")
    free = disk_free(run_root)
    if free < MIN_FREE_BYTES:
        why.append(f"{free / 1024 ** 3:.1f} GB free on the run root's disk, under {MIN_FREE_BYTES // 1024 ** 3} GB: "
                   "a run writes gigabytes of log")
    for arm in arms:
        if not os.path.isfile(arm.exe):
            why.append(f"arm {arm.name}: no exe at {arm.exe} (build it first: d3d12\\scripts\\build-nvidia.ps1)")
        if not os.path.isfile(arm.gate):
            why.append(f"arm {arm.name}: no {GATE_IN_CHECKOUT} in {arm.checkout}")
        if within(run_root, arm.checkout):
            why.append(f"the run root is inside arm {arm.name}'s checkout: a run writes gigabytes there")
    if ";" in run_root:
        why.append("the run root holds ';', which would cut the -More text the gate reads")
    for arm in arms:
        if "LEONIDA_FRAME_TIMES" in arm.more:
            why.append(f"arm {arm.name} sets LEONIDA_FRAME_TIMES: the bench gives each run its own file")
        bad = [k for k in arm.more if not SETTING_NAME.fullmatch(k)]
        if bad:
            why.append(f"arm {arm.name}: {', '.join(bad)} is not a LEONIDA_ name in capitals, digits and _")
    a, b = arms
    same_checkout = os.path.normcase(a.checkout) == os.path.normcase(b.checkout)
    if not same_checkout and os.path.normcase(os.path.abspath(a.data)) == os.path.normcase(os.path.abspath(b.data)):
        why.append("two checkouts share one data folder: their pipeline caches differ (give --data-a and --data-b)")
    if a.more == b.more:
        if same_checkout:
            why.append("both arms are one checkout with the same settings: there is nothing to compare")
        elif exe_hash and os.path.isfile(a.exe) and os.path.isfile(b.exe) and exe_hash(a.exe) == exe_hash(b.exe):
            why.append("both exes are the same file content with the same settings: there is nothing to compare")
    if pwsh is None:
        why.append("no pwsh (PowerShell 7) on PATH: the gate needs it")
    return why


def sha16(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()[:16]


# ---------------------------------------------------------------- reading a run


def read_json(path: str):
    try:
        with open(path, encoding="utf-8-sig") as f:
            value = json.load(f)
    except (OSError, ValueError):
        return None
    return value if isinstance(value, dict) else None


def frame_stats(path: str, world_us: float | None, begin_us: float | None, end_us: float | None) -> dict | None:
    """From a LEONIDA_FRAME_TIMES file (`<frame> <microseconds since 1970>` a line): frames over 100 ms and freezes
    over 1 s between begin and end, and the longest gap from the world on (or over the whole file without times)."""
    if not os.path.isfile(path):
        return None
    times = []
    with open(path, encoding="ascii", errors="replace") as f:
        for line in f:
            parts = line.split()
            if len(parts) == 2 and parts[1].isdigit():
                times.append(int(parts[1]))
    times.sort()
    intervals = list(zip(times, times[1:]))
    measured = [(b - a) / 1000.0 for a, b in intervals
                if (begin_us is None or a >= begin_us) and (end_us is None or b <= end_us)]
    world = [((b - a) / 1e6, a) for a, b in intervals
             if (world_us is None or a >= world_us) and (end_us is None or b <= end_us)]
    longest = max(world, default=(None, None))
    return {"frames": len(measured), "over_100ms": sum(ms > LONG_FRAME_MS for ms in measured),
            "freezes_1s": sum(ms > FREEZE_S * 1000.0 for ms in measured),
            "longest_gap_s": round(longest[0], 3) if longest[0] is not None else None,
            "window": "world+60s to stop" if begin_us is not None and end_us is not None else "whole file"}


def switch_evidence(log_path: str, name: str, value: str | None) -> dict:
    """What leonida.log shows of the setting `name`: the settings line (and the value there), and how many other
    lines name it as a whole name. Never the lines themselves."""
    token = re.compile(r"(?<![A-Z0-9_])" + re.escape(name) + r"(?![A-Z0-9_])")
    in_line, shown, other = False, None, 0
    if os.path.isfile(log_path):
        with open(log_path, encoding="utf-8", errors="replace") as f:
            for line in f:
                if name not in line:
                    continue
                if "LEONIDA_ settings:" in line:
                    got = parse_settings(line.rstrip("\r\n"))
                    if name in got:
                        in_line, shown = True, got[name]
                    continue
                if token.search(line):
                    other += 1
    # A value the line hid counts as shown; one it cut (past 120 characters: "<first 120>... (N chars)", read up to
    # the first space) counts when the arm's value starts with what it shows.
    value_ok = (value is None or shown is None or shown.startswith("<hidden") or shown == value
                or (shown.endswith("...") and value.startswith(shown[:-3])))
    # The settings line decides when it names the setting: another value there is not the arm's setting, whatever
    # other lines say. Without it, a line of the runtime naming the setting is the evidence.
    seen = bool(value_ok) if in_line else other > 0
    why = None
    if not seen:
        why = "shows another value" if in_line else "not in the settings line nor in any other line"
    return {"name": name, "in_settings_line": in_line, "value_matches": value_ok if in_line else None,
            "other_lines": other, "seen": seen, "why": why}


def gate_driver_notes(log_path: str) -> list[str]:
    """Warnings from the gate driver mod's lines (docs/lua-modding.md): its failure, a failed teleport."""
    notes = set()
    if not os.path.isfile(log_path):
        return []
    with open(log_path, encoding="utf-8", errors="replace") as f:
        for line in f:
            if "GATE" not in line:
                continue
            if "GATE FAIL" in line:
                notes.add("gate driver: GATE FAIL (no control or no position)")
            elif "GATE TELEPORT failed" in line:
                notes.add("gate driver: the start teleport failed, the run went on where the player stood")
    return sorted(notes)


def read_run(run_dir: str, slot: Slot, arm: Arm, checks, arm_exe: str | None) -> dict:
    """One run's numbers, whether it counts, and its warnings. `checks` is {switch: "must" or "absent"} (a list:
    all "must")."""
    if not isinstance(checks, dict):
        checks = {name: "must" for name in checks}
    rec = {"position": slot.position, "kind": slot.kind, "arm": slot.arm, "label": slot.label, "result": None,
           "reasons": [], "counted": False, "invalid": None, "exe_sha16": None, "fps_median": None, "fps_p5": None,
           "frame_p95_ms": None, "over_100ms": None, "freezes_1s": None, "longest_gap_s": None, "vram_max_mb": None,
           "private_max_mb": None, "frame_times": None, "switches": [], "warnings": []}
    summary = read_json(os.path.join(run_dir, "summary.json"))
    meta = read_json(os.path.join(run_dir, "run.json")) or {}
    if summary is None:
        rec["invalid"] = "no readable summary.json"
        return rec
    verdict = summary.get("verdict") or {}
    fps = summary.get("fps") or {}
    times = summary.get("times") or {}
    memory = summary.get("memory") or {}
    rec.update(result=verdict.get("result"), reasons=list(verdict.get("reasons") or []),
               exe_sha16=(summary.get("run") or {}).get("exe_sha16"), fps_median=fps.get("median"),
               fps_p5=fps.get("p5"), frame_p95_ms=fps.get("frame_p95_ms"),
               vram_max_mb=memory.get("vram_in_use_max_mb"), private_max_mb=memory.get("private_max_mb"))
    start = None
    try:
        start = when(meta["started_utc"]) if meta.get("started_utc") else None
    except ValueError:
        start = None
    world, stop = times.get("world_at_s"), times.get("stop_at_s")
    us = (lambda s: (start + s) * 1e6) if start is not None else None
    world_us = us(world) if us and world is not None else None
    begin_us = us(world + AFTER_WORLD_S) if us and world is not None else None
    end_us = us(stop) if us and stop is not None else None
    ft = frame_stats(os.path.join(run_dir, FRAME_TIMES), world_us, begin_us, end_us)
    rec["frame_times"] = ft
    gap = fps.get("longest_present_gap_s")
    if ft:
        rec.update(over_100ms=ft["over_100ms"], freezes_1s=ft["freezes_1s"])
        gap = ft["longest_gap_s"] if ft["longest_gap_s"] is not None else gap
    else:
        rec["warnings"].append("no frame-times file: frames over 100 ms and freezes not counted")
    rec["longest_gap_s"] = gap
    if gap is not None and gap > GAP_WARN_S:
        rec["warnings"].append(f"a gap of {gap:.1f} s with no frame, from the world on")
    log = os.path.join(run_dir, "leonida.log")
    for name, mode in checks.items():
        ev = switch_evidence(log, name, arm.more.get(name))
        ev["mode"] = mode
        rec["switches"].append(ev)
    rec["warnings"] += gate_driver_notes(log)
    missed = [ev["name"] for ev in rec["switches"] if ev["mode"] == "must" and not ev["seen"]]
    leaked = [ev["name"] for ev in rec["switches"] if ev["mode"] == "absent" and ev["in_settings_line"]]
    if missed:
        rec["invalid"] = "setting not seen: " + ", ".join(missed)
    elif leaked:
        rec["invalid"] = ("setting present in an arm that does not set it (inherited environment?): "
                          + ", ".join(leaked))
    elif arm_exe and rec["exe_sha16"] and rec["exe_sha16"] != arm_exe:
        rec["invalid"] = "another exe than the arm's (rebuilt during the bench?)"
    if rec["result"] in ("FAIL", "ERROR"):
        rec["warnings"].append(f"gate {rec['result']}: {', '.join(rec['reasons']) or 'no reason given'}")
    rec["counted"] = (slot.kind == "measured" and rec["invalid"] is None and rec["result"] == "PASS"
                      and rec["fps_median"] is not None)
    return rec


# ---------------------------------------------------------------- the numbers


def bootstrap_ci(diffs: Sequence[float], seed: int = SEED, resamples: int = RESAMPLES,
                 level: float = 0.95) -> tuple[float, float] | None:
    """Percentile bootstrap interval of the mean of `diffs` (pairs drawn with replacement); None under two pairs."""
    if len(diffs) < 2:
        return None
    rng = random.Random(seed)
    k = len(diffs)
    means = sorted(statistics.fmean(rng.choices(diffs, k=k)) for _ in range(resamples))
    lo = means[int((1.0 - level) / 2.0 * resamples)]
    hi = means[min(resamples - 1, int((1.0 + level) / 2.0 * resamples))]
    return lo, hi


def pairs(records: Sequence[dict]) -> list[dict]:
    """Measured runs (1, 2), (3, 4), ... of the plan, both counted: B - A of each metric. Paired by their position
    in the plan (two warm-ups first, so pair (position - 3) // 2), not by their rank in `records`: a run folder
    missing from a --reread does not shift the pairs after it."""
    slots: dict[int, list[dict]] = {}
    for r in records:
        if r["kind"] == "measured":
            slots.setdefault((r["position"] - 3) // 2, []).append(r)
    out = []
    for index in sorted(slots):
        two = sorted(slots[index], key=lambda r: r["position"])
        if len(two) != 2:
            continue
        first, second = two
        if first["arm"] == second["arm"] or not (first["counted"] and second["counted"]):
            continue
        a, b = (first, second) if first["arm"] == "A" else (second, first)
        diff = {key: (b[key] - a[key]) if a[key] is not None and b[key] is not None else None
                for key, _l, _u in METRICS}
        out.append({"positions": [first["position"], second["position"]], "a_first": first["arm"] == "A", "diff": diff})
    return out


def arm_stats(records: Sequence[dict], arm: str) -> dict:
    mine = [r for r in records if r["arm"] == arm and r["kind"] == "measured"]
    counted = [r for r in mine if r["counted"]]
    out = {"runs": len(mine), "counted": len(counted),
           "pass": sum(r["result"] == "PASS" for r in mine), "fail": sum(r["result"] == "FAIL" for r in mine),
           "error": sum(r["result"] == "ERROR" for r in mine), "invalid": sum(r["invalid"] is not None for r in mine)}
    for key, _label, _unit in METRICS:
        values = [r[key] for r in counted if r[key] is not None]
        out[key] = {"median": statistics.median(values) if values else None,
                    "mean": statistics.fmean(values) if values else None, "n": len(values)}
    out["vram_max_mb"] = max((r["vram_max_mb"] for r in counted if r["vram_max_mb"] is not None), default=None)
    out["private_max_mb"] = max((r["private_max_mb"] for r in counted if r["private_max_mb"] is not None), default=None)
    return out


def compare(records: Sequence[dict], seed: int = SEED, resamples: int = RESAMPLES) -> dict:
    ps = pairs(records)
    effects = {}
    for key, _label, _unit in METRICS:
        diffs = [p["diff"][key] for p in ps if p["diff"][key] is not None]
        ci = bootstrap_ci(diffs, seed, resamples)
        effects[key] = {"pairs": len(diffs), "mean": statistics.fmean(diffs) if diffs else None,
                        "ci95": list(ci) if ci else None,
                        "noise": (None if ci is None else "too few pairs" if len(diffs) < MIN_PAIRS else
                                  "in the noise" if ci[0] <= 0.0 <= ci[1] else "out of the noise")}
    a_first = sum(p["a_first"] for p in ps)
    warnings = []
    for r in records:
        if r["invalid"]:
            warnings.append(f"run {r['label']}: INVALID: {r['invalid']}")
        warnings += [f"run {r['label']}: {w}" for w in r["warnings"]]
    if ps and a_first * 2 != len(ps):
        warnings.append(f"unbalanced pairs ({a_first} of {len(ps)} with A first): a drift is not cancelled")
    if 0 < len(ps) < 4:
        warnings.append(f"{len(ps)} pairs: a bootstrap over so few pairs gives an interval too narrow to trust, "
                        "so no verdict")
    return {"pairs": ps, "effects": effects, "seed": seed, "resamples": resamples,
            "arms": {arm: arm_stats(records, arm) for arm in ("A", "B")}, "warnings": warnings}


# ---------------------------------------------------------------- the report


def fmt(x, digits=2, sign=False) -> str:
    if x is None:
        return "-"
    if isinstance(x, int) and not sign:
        return str(x)
    return f"{x:+.{digits}f}" if sign else f"{x:.{digits}f}"


def render_markdown(report: dict) -> str:
    c = report["comparison"]
    a, b = c["arms"]["A"], c["arms"]["B"]
    lines = ["# Bench compare", "",
             f"A: `{report['arms']['A']['given']}` (exe {report['arms']['A'].get('exe_sha16') or '-'})",
             f"B: `{report['arms']['B']['given']}` (exe {report['arms']['B'].get('exe_sha16') or '-'})",
             f"{report['runs']} runs per arm, {report['world_seconds']} s in the world, ABBA order after one warm-up "
             f"per arm; bootstrap over the pairs, seed {c['seed']}, {c['resamples']} resamples", "",
             "| Metric | A median | A mean | B median | B mean | B - A (pairs) | 95 % interval | Verdict |",
             "| --- | --- | --- | --- | --- | --- | --- | --- |"]
    for key, label, unit in METRICS:
        e = c["effects"][key]
        ci = e["ci95"]
        lines.append(f"| {label} ({unit}) | {fmt(a[key]['median'])} | {fmt(a[key]['mean'])} | "
                     f"{fmt(b[key]['median'])} | {fmt(b[key]['mean'])} | {fmt(e['mean'], sign=True)} ({e['pairs']}) | "
                     + (f"[{ci[0]:+.2f}, {ci[1]:+.2f}]" if ci else "-") + f" | {e['noise'] or 'not enough pairs'} |")
    lines += ["", "| Arm | Video memory max (MB) | Private bytes max (MB) | PASS | FAIL | ERROR | Invalid | Counted |",
              "| --- | --- | --- | --- | --- | --- | --- | --- |"]
    for name, s in (("A", a), ("B", b)):
        lines.append(f"| {name} | {fmt(s['vram_max_mb'])} | {fmt(s['private_max_mb'])} | {s['pass']} | {s['fail']} | "
                     f"{s['error']} | {s['invalid']} | {s['counted']}/{s['runs']} |")
    lines += ["", "| Run | Gate | fps median | p5 | p95 ms | > 100 ms | > 1 s | Longest gap s | Note |",
              "| --- | --- | --- | --- | --- | --- | --- | --- | --- |"]
    for r in report["records"]:
        note = ("INVALID: " + r["invalid"]) if r["invalid"] else ("counted" if r["counted"] else
                                                                  "warm-up" if r["kind"] == "warmup" else "not counted")
        lines.append(f"| {r['label']} | {r['result'] or '-'} | {fmt(r['fps_median'])} | {fmt(r['fps_p5'])} | "
                     f"{fmt(r['frame_p95_ms'])} | {fmt(r['over_100ms'])} | {fmt(r['freezes_1s'])} | "
                     f"{fmt(r['longest_gap_s'], 1)} | {note} |")
    lines += ["", "## Warnings", ""] + ([f"- {w}" for w in c["warnings"]] or ["- none"])
    return "\n".join(lines) + "\n"


def save_text(path: str, text: str) -> None:
    part = path + ".part"
    with open(part, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    os.replace(part, path)


def write_report(session: str, report: dict) -> None:
    report["comparison"] = compare(report["records"], report.get("seed", SEED), report.get("resamples", RESAMPLES))
    save_text(os.path.join(session, "bench.json"), json.dumps(report, indent=2) + "\n")
    save_text(os.path.join(session, "bench.md"), render_markdown(report))


# ---------------------------------------------------------------- the command


def build_arms(args) -> list[Arm]:
    common = parse_more(args.more)
    arms = []
    for name, given, own, data in (("A", args.a, args.more_a, args.data_a or args.data),
                                   ("B", args.b, args.more_b, args.data_b or args.data)):
        checkout, exe = resolve_build(given)
        if not data:
            raise Refused(f"arm {name} has no data folder: give --data, or --data-a and --data-b")
        merged = dict(common)
        for k, v in parse_more(own).items():
            merged.pop(k, None)
            merged[k] = v
        arms.append(Arm(name, given, checkout, exe, os.path.join(checkout, GATE_IN_CHECKOUT), os.path.abspath(data),
                        merged))
    return arms


def parse_args(argv):
    p = argparse.ArgumentParser(description="Compares two builds in game: gate runs in ABBA order, one table.")
    p.add_argument("--a", help="checkout or <checkout>\\d3d12\\target\\diag\\leonida.exe of arm A")
    p.add_argument("--b", help="the same for arm B")
    p.add_argument("--runs", type=int, default=4, help="measured runs per arm (4)")
    p.add_argument("--world-seconds", type=int, default=420)
    p.add_argument("--warmup-seconds", type=int, default=120, help="world seconds of each arm's warm-up (120)")
    p.add_argument("--max-minutes", type=int, default=45)
    p.add_argument("--run-root", help="folder for the session (outside any checkout)")
    p.add_argument("--game")
    p.add_argument("--data-template")
    p.add_argument("--data", default="", help="data folder of both arms (one checkout)")
    p.add_argument("--data-a", default="")
    p.add_argument("--data-b", default="")
    p.add_argument("--more", default="", help="NAME=val;... for both arms")
    p.add_argument("--more-a", default="")
    p.add_argument("--more-b", default="")
    p.add_argument("--switch", action="append", default=[], help="a setting each run must show (repeatable)")
    p.add_argument("--play-args", default="",
                   help="the play script's switches, as --play-args=\"-SeriesS -NoFrameGen\"")
    p.add_argument("--seed", type=int, default=SEED)
    p.add_argument("--resamples", type=int, default=RESAMPLES)
    p.add_argument("--dry-run", action="store_true")
    p.add_argument("--reread", metavar="SESSION", help="the table again from a session's runs")
    args = p.parse_args(argv)
    if not args.reread:
        missing = [n for n in ("a", "b", "run_root", "game", "data_template") if not getattr(args, n)]
        if missing:
            p.error("needed: " + ", ".join("--" + n.replace("_", "-") for n in missing))
        if args.runs < 2:
            p.error("--runs is 2 or more: one pair has no interval")
    for s in args.switch:
        if not SETTING_NAME.fullmatch(s):
            p.error(f"--switch {s}: not a LEONIDA_ name in capitals, digits and _")
    return args


def reread(session: str) -> int:
    report = read_json(os.path.join(session, "bench.json"))
    if report is None or report.get("schema") != SCHEMA:
        print("no bench.json of this script in that folder", file=sys.stderr)
        return 2
    arms = {name: Arm(**{k: v for k, v in a.items() if k in Arm.__dataclass_fields__})
            for name, a in report["arms"].items()}
    records = []
    for s in report["plan"]:
        slot = Slot(**s)
        run_dir = os.path.join(session, "runs", slot.label)
        if not os.path.isdir(run_dir):
            continue
        records.append(read_run(run_dir, slot, arms[slot.arm], report["checks"].get(slot.arm, []),
                                report["arms"][slot.arm].get("exe_sha16")))
    report["records"] = records
    write_report(session, report)
    print(render_markdown(report), end="")
    return 0 if any(e["noise"] in ("in the noise", "out of the noise") for e in report["comparison"]["effects"].values()) else 1


def main(argv=None, *, tasklist=running_images, disk_free=free_bytes, runner=subprocess.run,
         now=lambda: dt.datetime.now(), environ=None) -> int:
    args = parse_args(argv)
    if args.reread:
        return reread(args.reread)
    try:
        arms = build_arms(args)
    except Refused as e:
        print(f"refused: {e}", file=sys.stderr)
        return 2
    run_root = os.path.abspath(args.run_root)
    session = os.path.join(run_root, "bench-" + now().strftime("%Y%m%d-%H%M%S"))
    runs_dir = os.path.join(session, "runs")
    slots = plan(args.runs, args.world_seconds, args.warmup_seconds)
    checks_by_switch = switch_arms(args.switch, arms)
    checks = switch_checks(args.switch, arms)
    pwsh = shutil.which("pwsh")
    python = sys.executable
    game, template = os.path.abspath(args.game), os.path.abspath(args.data_template)
    by_name = {arm.name: arm for arm in arms}

    why = preflight(arms, run_root, tasklist=tasklist, disk_free=disk_free, exe_hash=sha16, pwsh=pwsh,
                    switches=args.switch, environ=environ)
    if args.dry_run:
        print(f"plan: {len(slots)} runs into {session}")
        for arm in arms:
            print(f"  arm {arm.name}: {arm.checkout} (data {arm.data}); settings: {more_text(arm.more) or 'none'}")
        for name, arm_names in checks_by_switch.items():
            print(f"  {name} must show in the log of arm {' and '.join(arm_names)}'s runs; "
                  "the other arm's settings line must not have it")
        for slot in slots:
            cmd = gate_command(pwsh or "pwsh", python, by_name[slot.arm], slot, runs_dir, game, template,
                               args.play_args, args.max_minutes)
            print(f"{slot.position:2d} {slot.kind:8s} {slot.arm}: {subprocess.list2cmdline(cmd)}")
        print("measured order: " + " ".join(s.arm for s in slots if s.kind == "measured"))
        print("checks now: " + ("; ".join(why) if why else "all clear"))
        return 0
    if why:
        for line in why:
            print(f"refused: {line}", file=sys.stderr)
        return 2

    os.makedirs(runs_dir, exist_ok=False)
    report = {"schema": SCHEMA, "runs": args.runs, "world_seconds": args.world_seconds,
              "warmup_seconds": args.warmup_seconds, "play_args": args.play_args, "seed": args.seed,
              "resamples": args.resamples, "switches": args.switch, "checks": checks,
              "arms": {a.name: dict(asdict(a), exe_sha16=sha16(a.exe)) for a in arms},
              "plan": [asdict(s) for s in slots], "records": []}
    write_report(session, report)
    print(f"session: {session}")
    try:
        for slot in slots:
            busy = busy_reasons(tasklist)
            free = disk_free(run_root)
            if free < MIN_FREE_BYTES:
                busy.append(f"{free / 1024 ** 3:.1f} GB free on the run root's disk, under "
                            f"{MIN_FREE_BYTES // 1024 ** 3} GB")
            if busy:
                raise Refused("before run " + slot.label + ": " + "; ".join(busy))
            arm = by_name[slot.arm]
            cmd = gate_command(pwsh, python, arm, slot, runs_dir, game, template, args.play_args, args.max_minutes)
            print(f"run {slot.position}/{len(slots)} {slot.kind} {slot.arm} ...", flush=True)
            code = runner(cmd, cwd=arm.checkout).returncode
            run_dir = os.path.join(runs_dir, slot.label)
            if not os.path.isfile(os.path.join(run_dir, "run.json")):
                raise Refused(f"the gate did not start {slot.label} (exit {code})")
            rec = read_run(run_dir, slot, arm, checks[arm.name], report["arms"][arm.name]["exe_sha16"])
            rec["gate_exit"] = code
            report["records"].append(rec)
            write_report(session, report)
            if slot.kind == "warmup":
                if rec["result"] != "PASS":
                    raise Refused(f"warm-up {slot.label} did not pass its gate ({rec['result']}: "
                                  f"{', '.join(rec['reasons'])}): the measured runs would fail the same way")
                if rec["invalid"]:
                    raise Refused(f"warm-up {slot.label}: {rec['invalid']}: every measured run of arm {arm.name} "
                                  "would be left out")
    except Refused as e:
        print(f"stopped: {e} (what was done is in {session})", file=sys.stderr)
        return 2
    print(render_markdown(report), end="")
    print(f"written: {os.path.join(session, 'bench.md')} and bench.json")
    return 0 if any(e["noise"] in ("in the noise", "out of the noise") for e in report["comparison"]["effects"].values()) else 1


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError, OSError):
        pass
    sys.exit(main())
