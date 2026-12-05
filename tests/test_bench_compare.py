"""scripts/bench_compare.py on made-up run folders (no game, no gate run, no game data).

    python -I tests/test_bench_compare.py
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "scripts"))
import bench_compare as bc  # noqa: E402

START = "2026-12-05T10:00:00.000Z"
START_US = int(bc.when(START) * 1e6)


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


def fake_checkout(root, name):
    checkout = os.path.join(root, name)
    write(os.path.join(checkout, bc.EXE_IN_CHECKOUT), "not an exe " + name)
    write(os.path.join(checkout, bc.GATE_IN_CHECKOUT), "# stand-in\n")
    return checkout


def fake_run(run_dir, *, fps=60.0, p5=50.0, p95=20.0, result="PASS", reasons=(), world=100.0, stop=500.0,
             exe="aaaa", settings_line=None, other_lines=(), frame_ms=None, vram=8000, private=20000):
    """A run folder as the gate leaves it: run.json, summary.json, leonida.log, frame-times.txt."""
    write(os.path.join(run_dir, "run.json"), json.dumps({"started_utc": START, "exe_sha16": exe}))
    summary = {"schema": "leonida-gate-summary/1", "run": {"exe_sha16": exe},
               "times": {"world_at_s": world, "stop_at_s": stop},
               "fps": {"median": fps, "p5": p5, "frame_p95_ms": p95, "longest_present_gap_s": 0.5},
               "memory": {"vram_in_use_max_mb": vram, "private_max_mb": private},
               "verdict": {"result": result, "reasons": list(reasons), "warnings": []}}
    write(os.path.join(run_dir, "summary.json"), json.dumps(summary))
    log = []
    if settings_line is not None:
        log.append(f"2026-12-05T10:00:01.000Z INFO settings: {settings_line}")
    log += [f"2026-12-05T10:00:02.000Z INFO leonida_gpu::ab: {line}" for line in other_lines]
    write(os.path.join(run_dir, "leonida.log"), "\n".join(log) + "\n")
    if frame_ms is not None:
        t = START_US + int(world * 1e6)
        lines = []
        for n, ms in enumerate(frame_ms):
            lines.append(f"{n} {t}")
            t += int(ms * 1000)
        lines.append(f"{len(frame_ms)} {t}")
        write(os.path.join(run_dir, bc.FRAME_TIMES), "\n".join(lines) + "\n")


def arm(name="B", more=None):
    return bc.Arm(name, name, "c", "c/exe", "c/gate", "d", dict(more or {}))


class Order(unittest.TestCase):
    def test_abba_order(self):
        self.assertEqual("".join(bc.abba_order(4)), "ABBAABBA")
        self.assertEqual("".join(bc.abba_order(2)), "ABBA")
        self.assertEqual("".join(bc.abba_order(3)), "ABBAAB")

    def test_plan_has_one_warmup_per_arm_first(self):
        slots = bc.plan(4, 420, 120)
        self.assertEqual([(s.kind, s.arm) for s in slots[:2]], [("warmup", "A"), ("warmup", "B")])
        self.assertEqual("".join(s.arm for s in slots[2:]), "ABBAABBA")
        self.assertEqual({s.world_seconds for s in slots[:2]}, {120})
        self.assertEqual({s.world_seconds for s in slots[2:]}, {420})
        self.assertEqual(slots[3].label, "04-measured-B")

    def test_gate_command_gives_each_run_its_own_frame_times_file(self):
        a = bc.Arm("A", "x", "C:\\a", "C:\\a\\exe", "C:\\a\\scripts\\game-gate.ps1", "D:\\data-a",
                   {"LEONIDA_X": "1"})
        slot = bc.plan(2, 420, 120)[2]
        cmd = bc.gate_command("pwsh", "py", a, slot, "R:\\runs", "G:\\game", "T:\\tpl", "-SeriesS", 45)
        self.assertEqual(cmd[cmd.index("-File") + 1], a.gate)
        self.assertEqual(cmd[cmd.index("-WorldSeconds") + 1], "420")
        more = next(x for x in cmd if x.startswith("-More:"))
        self.assertIn("LEONIDA_X=1", more)
        self.assertIn("LEONIDA_FRAME_TIMES=" + os.path.join("R:\\runs", slot.label, bc.FRAME_TIMES), more)
        self.assertIn("-PlayArgs:-SeriesS", cmd)

    def test_parse_more_reads_like_the_gate(self):
        self.assertEqual(bc.parse_more(" LEONIDA_X = 1 ;junk;LEONIDA_Y=a=b;LEONIDA_X=2"),
                         {"LEONIDA_Y": "a=b", "LEONIDA_X": "2"})

    def test_switch_checked_on_the_arms_that_set_it_else_b(self):
        arms = [arm("A"), arm("B", {"LEONIDA_X": "1"})]
        self.assertEqual(bc.switch_arms(["LEONIDA_X", "LEONIDA_NEW"], arms),
                         {"LEONIDA_X": ["B"], "LEONIDA_NEW": ["B"]})
        arms = [arm("A", {"LEONIDA_X": "0"}), arm("B", {"LEONIDA_X": "1"})]
        self.assertEqual(bc.switch_arms(["LEONIDA_X"], arms), {"LEONIDA_X": ["A", "B"]})


class Guards(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = self.tmp.name
        self.arms = [bc.Arm("A", "a", fake_checkout(root, "a"), "", "", os.path.join(root, "da"), {}),
                     bc.Arm("B", "b", fake_checkout(root, "b"), "", "", os.path.join(root, "db"), {})]
        for a in self.arms:
            a.exe = os.path.join(a.checkout, bc.EXE_IN_CHECKOUT)
            a.gate = os.path.join(a.checkout, bc.GATE_IN_CHECKOUT)
        self.run_root = os.path.join(root, "runs")

    def tearDown(self):
        self.tmp.cleanup()

    def check(self, tasks=(), free=100 * 1024 ** 3, **kw):
        return bc.preflight(self.arms, self.run_root, tasklist=lambda: list(tasks), disk_free=lambda _p: free,
                            exe_hash=bc.sha16, **kw)

    def test_all_clear(self):
        self.assertEqual(self.check(tasks=["explorer.exe", "pwsh.exe"]), [])

    def test_a_running_game_or_build_refuses(self):
        for image in ("leonida.exe", "Darner.exe", "CARGO.EXE"):
            why = self.check(tasks=["explorer.exe", image])
            self.assertEqual(len(why), 1, why)
            self.assertIn(image.lower(), why[0])

    def test_under_5_gb_free_refuses(self):
        why = self.check(free=4 * 1024 ** 3)
        self.assertEqual(len(why), 1)
        self.assertIn("GB free", why[0])
        self.assertEqual(self.check(free=5 * 1024 ** 3), [])

    def test_a_missing_exe_refuses(self):
        os.remove(self.arms[1].exe)
        why = self.check()
        self.assertEqual(len(why), 1)
        self.assertIn("arm B: no exe", why[0])

    def test_run_root_inside_a_checkout_refuses(self):
        self.run_root = os.path.join(self.arms[0].checkout, "runs")
        self.assertTrue(any("inside arm A" in w for w in self.check()))

    def test_same_build_same_settings_refuses(self):
        self.arms[1].checkout, self.arms[1].exe = self.arms[0].checkout, self.arms[0].exe
        self.assertTrue(any("nothing to compare" in w for w in self.check()))
        self.arms[1].more = {"LEONIDA_X": "1"}
        self.assertEqual(self.check(), [])

    def test_two_checkouts_sharing_data_refuse(self):
        self.arms[1].data = self.arms[0].data
        self.assertTrue(any("share one data folder" in w for w in self.check()))

    def test_frame_times_in_more_refuses(self):
        self.arms[0].more = {"LEONIDA_FRAME_TIMES": "x"}
        self.assertTrue(any("LEONIDA_FRAME_TIMES" in w for w in self.check()))

    def test_a_switch_already_in_the_environment_refuses(self):
        why = self.check(switches=["LEONIDA_X"], environ={"LEONIDA_X": "1", "PATH": "x"})
        self.assertEqual(len(why), 1)
        self.assertIn("LEONIDA_X is set in this shell's environment", why[0])
        self.assertEqual(self.check(switches=["LEONIDA_X"], environ={"PATH": "x"}), [])

    def test_no_pwsh_refuses(self):
        self.assertTrue(any("pwsh" in w for w in self.check(pwsh=None)))

    def test_main_refuses_before_any_run(self):
        calls = []
        argv = ["--a", self.arms[0].checkout, "--b", self.arms[1].checkout, "--run-root", self.run_root,
                "--game", "g", "--data-template", "t", "--data-a", "da", "--data-b", "db"]
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            code = bc.main(argv, tasklist=lambda: ["cargo.exe"], disk_free=lambda _p: 100 * 1024 ** 3,
                           runner=lambda *a, **k: calls.append(a), environ={})
        self.assertEqual(code, 2)
        self.assertEqual(calls, [])
        self.assertIn("cargo.exe is running", err.getvalue())
        self.assertFalse(os.path.exists(self.run_root))

    def test_resolve_build_takes_a_checkout_or_its_exe(self):
        checkout = self.arms[0].checkout
        self.assertEqual(bc.resolve_build(checkout), (checkout, self.arms[0].exe))
        self.assertEqual(bc.resolve_build(self.arms[0].exe), (checkout, self.arms[0].exe))
        with self.assertRaises(bc.Refused):
            bc.resolve_build(os.path.join(self.tmp.name, "elsewhere", "leonida.exe"))


class Runs(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()

    def tearDown(self):
        self.tmp.cleanup()

    def slot(self, arm_name="B", kind="measured"):
        return bc.Slot(3, kind, arm_name, f"03-{kind}-{arm_name}", 420)

    def test_reads_the_summary_and_the_frame_times(self):
        d = os.path.join(self.tmp.name, "r")
        # 60 s in the world (not measured), then 3 frames over 100 ms of which one over 1 s, then 30 s more.
        frames = [16.0] * 3750 + [150.0, 120.0, 1500.0] + [16.0] * 1875
        fake_run(d, fps=61.5, p5=48.0, p95=21.0, frame_ms=frames, stop=100.0 + 95.0)
        rec = bc.read_run(d, self.slot(), arm(), [], "aaaa")
        self.assertTrue(rec["counted"])
        self.assertEqual((rec["fps_median"], rec["fps_p5"], rec["frame_p95_ms"]), (61.5, 48.0, 21.0))
        self.assertEqual((rec["over_100ms"], rec["freezes_1s"]), (3, 1))
        self.assertEqual(rec["vram_max_mb"], 8000)
        self.assertAlmostEqual(rec["longest_gap_s"], 1.5)

    def test_frames_before_the_measured_window_do_not_count(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, frame_ms=[500.0] + [16.0] * 5000, stop=100.0 + 80.0)
        rec = bc.read_run(d, self.slot(), arm(), [], None)
        self.assertEqual(rec["over_100ms"], 0)

    def test_a_long_gap_warns(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, frame_ms=[16.0] * 10 + [2500.0] + [16.0] * 10)
        rec = bc.read_run(d, self.slot(), arm(), [], None)
        self.assertTrue(any("gap of 2.5 s" in w for w in rec["warnings"]))

    def test_a_fail_warns_and_is_not_counted(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, result="FAIL", reasons=["present_gap"])
        rec = bc.read_run(d, self.slot(), arm(), [], None)
        self.assertFalse(rec["counted"])
        self.assertIn("gate FAIL: present_gap", rec["warnings"])

    def test_unreadable_summary_is_invalid(self):
        d = os.path.join(self.tmp.name, "r")
        write(os.path.join(d, "summary.json"), "{cut")
        rec = bc.read_run(d, self.slot(), arm(), [], None)
        self.assertEqual(rec["invalid"], "no readable summary.json")
        self.assertFalse(rec["counted"])

    def test_switch_not_seen_is_invalid(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, settings_line="1 LEONIDA_ settings: LEONIDA_OTHER=1")
        rec = bc.read_run(d, self.slot(), arm(more={"LEONIDA_X": "1"}), ["LEONIDA_X"], None)
        self.assertEqual(rec["invalid"], "setting not seen: LEONIDA_X")
        self.assertFalse(rec["counted"])

    def test_a_longer_name_is_not_the_switch(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, settings_line="1 LEONIDA_ settings: LEONIDA_X_MORE=1", other_lines=["LEONIDA_X_MORE on"])
        rec = bc.read_run(d, self.slot(), arm(), ["LEONIDA_X"], None)
        self.assertIsNotNone(rec["invalid"])

    def test_switch_in_settings_line_is_seen(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, settings_line="2 LEONIDA_ settings: LEONIDA_A=0 LEONIDA_X=1")
        rec = bc.read_run(d, self.slot(), arm(more={"LEONIDA_X": "1"}), ["LEONIDA_X"], None)
        self.assertIsNone(rec["invalid"])
        ev = rec["switches"][0]
        self.assertEqual((ev["in_settings_line"], ev["value_matches"], ev["other_lines"]), (True, True, 0))

    def test_switch_with_another_value_is_invalid(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, settings_line="1 LEONIDA_ settings: LEONIDA_X=0")
        rec = bc.read_run(d, self.slot(), arm(more={"LEONIDA_X": "1"}), ["LEONIDA_X"], None)
        self.assertEqual(rec["switches"][0]["why"], "shows another value")
        self.assertIsNotNone(rec["invalid"])

    def test_wrong_value_with_another_line_is_still_invalid(self):
        # The settings line shows 0 where the arm asked for 1: an A/B line naming the setting does not save the run.
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, settings_line="1 LEONIDA_ settings: LEONIDA_X=0",
                 other_lines=["A/B phase 1 bits 1 on [LEONIDA_X]: 100 frames"])
        rec = bc.read_run(d, self.slot(), arm(more={"LEONIDA_X": "1"}), ["LEONIDA_X"], None)
        ev = rec["switches"][0]
        self.assertEqual((ev["in_settings_line"], ev["value_matches"], ev["other_lines"]), (True, False, 1))
        self.assertEqual(ev["why"], "shows another value")
        self.assertEqual(rec["invalid"], "setting not seen: LEONIDA_X")
        self.assertFalse(rec["counted"])

    def test_the_arm_without_the_switch_must_not_have_it(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, settings_line="1 LEONIDA_ settings: LEONIDA_X=1")
        rec = bc.read_run(d, self.slot("A"), arm("A"), {"LEONIDA_X": "absent"}, None)
        self.assertIn("does not set it", rec["invalid"])
        self.assertFalse(rec["counted"])
        clean = os.path.join(self.tmp.name, "clean")
        fake_run(clean, settings_line="1 LEONIDA_ settings: LEONIDA_OTHER=1")
        self.assertTrue(bc.read_run(clean, self.slot("A"), arm("A"), {"LEONIDA_X": "absent"}, None)["counted"])

    def test_switch_checks_cover_both_arms(self):
        arms = [arm("A"), arm("B", {"LEONIDA_X": "1"})]
        self.assertEqual(bc.switch_checks(["LEONIDA_X"], arms),
                         {"A": {"LEONIDA_X": "absent"}, "B": {"LEONIDA_X": "must"}})

    def test_hidden_value_counts_as_shown(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, settings_line="1 LEONIDA_ settings: LEONIDA_X=<hidden, 12 chars>")
        rec = bc.read_run(d, self.slot(), arm(more={"LEONIDA_X": "C:\\x\\y.txt"}), ["LEONIDA_X"], None)
        self.assertIsNone(rec["invalid"])

    def test_switch_in_runtime_lines_is_seen_without_settings_line(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, other_lines=["A/B phase 1 bits 1 on [LEONIDA_X]: 100 frames"])
        rec = bc.read_run(d, self.slot(), arm(), ["LEONIDA_X"], None)
        self.assertIsNone(rec["invalid"])
        self.assertEqual(rec["switches"][0]["other_lines"], 1)

    def test_another_exe_is_invalid(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, exe="bbbb")
        rec = bc.read_run(d, self.slot(), arm(), [], "aaaa")
        self.assertIn("another exe", rec["invalid"])

    def test_gate_driver_failure_warns(self):
        d = os.path.join(self.tmp.name, "r")
        fake_run(d, other_lines=["GATE FAIL no control t=900.0"])
        rec = bc.read_run(d, self.slot(), arm(), [], None)
        self.assertTrue(any("GATE FAIL" in w for w in rec["warnings"]))


def record(position, arm_name, fps, counted=True, invalid=None):
    r = {"position": position, "kind": "measured", "arm": arm_name, "label": f"{position:02d}-measured-{arm_name}",
         "counted": counted, "invalid": invalid, "result": "PASS", "reasons": [], "warnings": [],
         "vram_max_mb": 8000, "private_max_mb": 20000}
    for key, _l, _u in bc.METRICS:
        r[key] = None
    r.update(fps_median=fps, fps_p5=fps - 10, frame_p95_ms=1000.0 / fps, over_100ms=0, freezes_1s=0)
    return r


class Numbers(unittest.TestCase):
    def test_bootstrap_is_deterministic_with_the_seed(self):
        diffs = [1.2, 0.8, 1.5, 0.9, 1.1, 1.4]
        first = bc.bootstrap_ci(diffs, seed=7, resamples=2000)
        self.assertEqual(first, bc.bootstrap_ci(diffs, seed=7, resamples=2000))
        lo, hi = first
        self.assertTrue(min(diffs) <= lo < sum(diffs) / len(diffs) < hi <= max(diffs))
        self.assertEqual(bc.bootstrap_ci([2.0, 2.0, 2.0]), (2.0, 2.0))
        self.assertIsNone(bc.bootstrap_ci([1.0]))

    def test_pairs_follow_the_run_order(self):
        recs = [record(i + 3, a, f) for i, (a, f) in enumerate(zip("ABBAABBA", [60, 62, 63, 61, 60, 62, 62, 60]))]
        ps = bc.pairs(recs)
        self.assertEqual([p["diff"]["fps_median"] for p in ps], [2, 2, 2, 2])
        self.assertEqual([p["a_first"] for p in ps], [True, False, True, False])

    def test_a_clear_gap_is_out_of_the_noise(self):
        recs = [record(i + 3, a, f) for i, (a, f) in enumerate(zip("ABBAABBA", [60, 63, 62.5, 60, 61, 63.2, 63, 60.4]))]
        c = bc.compare(recs)
        e = c["effects"]["fps_median"]
        self.assertEqual(e["pairs"], 4)
        self.assertEqual(e["noise"], "out of the noise")
        self.assertGreater(e["ci95"][0], 0)
        self.assertEqual(c["arms"]["A"]["fps_median"]["median"], 60.2)
        self.assertEqual(c["arms"]["B"]["pass"], 4)

    def test_no_gap_is_in_the_noise(self):
        recs = [record(i + 3, a, f) for i, (a, f) in enumerate(zip("ABBAABBA", [60, 61, 59, 60, 61, 60, 60, 61]))]
        self.assertEqual(bc.compare(recs)["effects"]["fps_median"]["noise"], "in the noise")

    def test_pairs_follow_the_plan_position_when_a_run_is_missing(self):
        recs = [record(i + 3, a, f) for i, (a, f) in enumerate(zip("ABBAABBA", [60, 62, 63, 61, 60, 62, 62, 60]))]
        del recs[1]   # run 4 (B) missing: run 5 must not pair with run 3
        ps = bc.pairs(recs)
        self.assertEqual([p["positions"] for p in ps], [[5, 6], [7, 8], [9, 10]])
        self.assertEqual([p["diff"]["fps_median"] for p in ps], [2, 2, 2])

    def test_under_four_pairs_gives_no_verdict(self):
        recs = [record(i + 3, a, f) for i, (a, f) in enumerate(zip("ABBAAB", [60, 63, 63, 60, 60, 63]))]
        e = bc.compare(recs)["effects"]["fps_median"]
        self.assertEqual(e["pairs"], 3)
        self.assertEqual(e["ci95"], [3.0, 3.0])
        self.assertEqual(e["noise"], "too few pairs")

    def test_an_invalid_run_drops_its_pair_and_warns(self):
        recs = [record(i + 3, a, f) for i, (a, f) in enumerate(zip("ABBAABBA", [60, 63, 62.5, 60, 61, 63.2, 63, 60.4]))]
        recs[1].update(counted=False, invalid="setting not seen: LEONIDA_X")
        c = bc.compare(recs)
        self.assertEqual(c["effects"]["fps_median"]["pairs"], 3)
        self.assertEqual(c["effects"]["fps_median"]["noise"], "too few pairs")
        self.assertIn("run 04-measured-B: INVALID: setting not seen: LEONIDA_X", c["warnings"])
        self.assertTrue(any("unbalanced" in w for w in c["warnings"]))


class EndToEnd(unittest.TestCase):
    # The stand-in gate replaces the game: pwsh need not be installed on the machine that runs the tests.
    def setUp(self):
        which = mock.patch.object(bc.shutil, "which", lambda name: os.path.join("C:\tools", name + ".exe"))
        which.start()
        self.addCleanup(which.stop)

    def test_a_bench_with_a_stand_in_gate(self):
        with tempfile.TemporaryDirectory() as root:
            a, b = fake_checkout(root, "a"), fake_checkout(root, "b")
            run_root = os.path.join(root, "out")
            fps = iter([55, 55, 60, 62, 62.5, 60, 61, 63.2, 63, 60.4])

            def gate(cmd, cwd):
                run_dir = cmd[cmd.index("-RunDir") + 1]
                more = next(x for x in cmd if x.startswith("-More:"))
                line = "1 LEONIDA_ settings: LEONIDA_X=1" if cwd == b else "no LEONIDA_ settings"
                self.assertIn("LEONIDA_FRAME_TIMES=" + os.path.join(run_dir, bc.FRAME_TIMES), more)
                fake_run(run_dir, fps=next(fps), settings_line=line,
                         exe=bc.sha16(os.path.join(cwd, bc.EXE_IN_CHECKOUT)),
                         frame_ms=[16.0] * 20000)
                return type("Done", (), {"returncode": 0})()

            argv = ["--a", a, "--b", b, "--runs", "4", "--run-root", run_root, "--game", "g", "--data-template", "t",
                    "--data-a", os.path.join(root, "da"), "--data-b", os.path.join(root, "db"),
                    "--more-b", "LEONIDA_X=1", "--switch", "LEONIDA_X"]
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                code = bc.main(argv, tasklist=lambda: [], disk_free=lambda _p: 100 * 1024 ** 3, runner=gate, environ={})
            self.assertEqual(code, 0, out.getvalue())
            session = os.path.join(run_root, os.listdir(run_root)[0])
            with open(os.path.join(session, "bench.json"), encoding="utf-8") as f:
                report = json.load(f)
            self.assertEqual([r["label"][3:] for r in report["records"]][:3],
                             ["warmup-A", "warmup-B", "measured-A"])
            self.assertEqual(report["comparison"]["effects"]["fps_median"]["noise"], "out of the noise")
            self.assertEqual(report["checks"], {"A": {"LEONIDA_X": "absent"}, "B": {"LEONIDA_X": "must"}})
            with open(os.path.join(session, "bench.md"), "rb") as f:
                self.assertNotIn(b"\r\n", f.read())
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(bc.main(["--reread", session]), 0)

    def test_a_warmup_without_the_switch_stops_before_the_measured_runs(self):
        with tempfile.TemporaryDirectory() as root:
            a, b = fake_checkout(root, "a"), fake_checkout(root, "b")
            calls = []

            def gate(cmd, cwd):
                calls.append(cmd)
                fake_run(cmd[cmd.index("-RunDir") + 1], settings_line="no LEONIDA_ settings",
                         exe=bc.sha16(os.path.join(cwd, bc.EXE_IN_CHECKOUT)))
                return type("Done", (), {"returncode": 0})()

            argv = ["--a", a, "--b", b, "--run-root", os.path.join(root, "out"), "--game", "g", "--data-template",
                    "t", "--data-a", "da", "--data-b", "db", "--more-b", "LEONIDA_X=1", "--switch", "LEONIDA_X"]
            err = io.StringIO()
            with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
                code = bc.main(argv, tasklist=lambda: [], disk_free=lambda _p: 100 * 1024 ** 3, runner=gate, environ={})
            self.assertEqual(code, 2)
            self.assertEqual(len(calls), 2)
            self.assertIn("setting not seen", err.getvalue())

    def test_free_space_is_checked_again_before_each_run(self):
        with tempfile.TemporaryDirectory() as root:
            a, b = fake_checkout(root, "a"), fake_checkout(root, "b")
            calls = []
            free = iter([100 * 1024 ** 3, 100 * 1024 ** 3, 1024 ** 3])

            def gate(cmd, cwd):
                calls.append(cmd)
                fake_run(cmd[cmd.index("-RunDir") + 1], exe=bc.sha16(os.path.join(cwd, bc.EXE_IN_CHECKOUT)))
                return type("Done", (), {"returncode": 0})()

            argv = ["--a", a, "--b", b, "--run-root", os.path.join(root, "out"), "--game", "g", "--data-template",
                    "t", "--data-a", "da", "--data-b", "db"]
            err = io.StringIO()
            with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
                code = bc.main(argv, tasklist=lambda: [], disk_free=lambda _p: next(free), runner=gate, environ={})
            self.assertEqual(code, 2)
            self.assertEqual(len(calls), 1)
            self.assertIn("GB free", err.getvalue())

    def test_dry_run_starts_nothing(self):
        with tempfile.TemporaryDirectory() as root:
            a, b = fake_checkout(root, "a"), fake_checkout(root, "b")
            run_root = os.path.join(root, "out")
            argv = ["--a", a, "--b", b, "--run-root", run_root, "--game", "g", "--data-template", "t",
                    "--data-a", "da", "--data-b", "db", "--dry-run"]
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                code = bc.main(argv, tasklist=lambda: ["leonida.exe"], disk_free=lambda _p: 1,
                               runner=lambda *x, **k: self.fail("ran"), environ={})
            self.assertEqual(code, 0)
            self.assertIn("measured order: A B B A A B B A", out.getvalue())
            self.assertIn("leonida.exe is running", out.getvalue())
            self.assertFalse(os.path.exists(run_root))


if __name__ == "__main__":
    unittest.main()
