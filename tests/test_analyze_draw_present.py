"""Synthetic tests for the offline draw-to-Present report."""

import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from zipfile import ZipFile


SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
EXAMPLE = Path(__file__).resolve().parent / "fixtures" / "draw_present"
sys.path.insert(0, str(SCRIPTS))
from analyze_draw_present import SCHEMA, analyze_trace, attribute, audit_archive, frame_times, read_trace


def prepared(name, generation=0, attempt=1):
    return {"list": name, "generation": generation, "preparation": attempt}


def drop(item, reason="TableFull", kind="Draw", ordinal=1):
    return {"type": "drop", **item, "reason": reason, "kind": kind, "ordinal": ordinal}


def submit(seq, *lists, queue="gfx"):
    return {"type": "submit", "seq": seq, "queue": queue, "lists": list(lists)}


def present(seq, frame, token=10, accepted=True):
    return {"type": "present", "seq": seq, "queue": "gfx",
            "frame": frame, "token": token, "accepted": accepted}


def signal(seq, value=8, queue="copy", fence="fence:1"):
    return {"type": "signal", "seq": seq, "queue": queue, "fence": fence, "value": value}


def wait(seq, signal_seq, queue="gfx", fence="fence:1"):
    return {"type": "wait-resolved", "seq": seq, "queue": queue, "fence": fence,
            "value": 7, "signal_seq": signal_seq}


def checkpoint(frame, seq, rows):
    return {"type": "checkpoint", "frame": frame, "last_seq": seq, "rows": rows, "lost": 0, "relay": True}


def jsonl(*rows):
    return "".join(json.dumps(row) + "\n" for row in rows)


def capture_header():
    return {"type": "capture", "schema": SCHEMA, "first_seq": 1, "lane": "async", "dynamic_wait": True}


def trace(events, lost=0):
    last = max((event.get("seq", 0) for event in events), default=0)
    end = {"type": "end", "lost": lost, "rows": len(events), "last_seq": last}
    return io.StringIO(jsonl(capture_header(), *events, end))


def analyze(*events, frames=None):
    timeline, draws, recovered, _ = read_trace(trace(events))
    return attribute(timeline, draws, recovered, frames if frames is not None else {101: 1000, 102: 2000, 103: 3000})


def run_cli(directory, *arguments):
    return subprocess.run(
        [sys.executable, "-B", "-I", str(SCRIPTS / "analyze_draw_present.py"), *arguments],
        cwd=directory,
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=15,
    )


class DrawPresentTests(unittest.TestCase):
    def test_submit_order_wins_over_recording_and_trace_line_order(self):
        early, late = prepared("early"), prepared("late")
        result = analyze(drop(late), drop(early), present(4, 102, token=22),
                         submit(3, late), present(2, 101, token=21), submit(1, early))
        self.assertEqual([(row["list"], row["presentToken"], row["hostFrame"], row["presentUtcUs"])
                          for row in result["Attributions"]],
                         [("early", 21, 101, 1000), ("late", 22, 102, 2000)])

    def test_fence_is_transitive_and_covers_only_the_producer_signal_snapshot(self):
        early, late = prepared("before-signal"), prepared("after-signal")
        result = analyze(drop(early), drop(late, "TableApart"), submit(1, early, queue="copy"),
                         signal(2), submit(3, late, queue="copy"), wait(4, 2, queue="relay"),
                         signal(5, queue="relay", fence="relay-fence:1"),
                         wait(6, 5, fence="relay-fence:1"), present(7, 101))
        self.assertEqual([row["list"] for row in result["Attributions"]], ["before-signal"])
        self.assertEqual([row["list"] for row in result["Unresolved"]], ["after-signal"])

    def test_forced_or_unmatched_wait_leaves_cross_queue_drop_unresolved(self):
        item = prepared("held")
        for kind, field in (("wait-forced", "ForcedWaits"), ("wait-unmatched", "UnmatchedWaits")):
            with self.subTest(wait=kind):
                result = analyze(drop(item), submit(1, item, queue="copy"), signal(2),
                                 {"type": kind, "seq": 3, "queue": "gfx"}, present(4, 101))
                self.assertEqual(result["AttributedDrawOmissions"], 0)
                self.assertEqual(result[field], 1)
                self.assertEqual(result["UnresolvedCases"], {"no-ordered-present": 1})

    def test_one_logical_submit_with_zero_gpu_commands_is_kept(self):
        item = prepared("empty-prepared")
        result = analyze(drop(item), {**submit(1, item), "host_commands": 0}, present(2, 101))
        self.assertEqual(result["AttributedDrawOmissions"], 1)

    def test_replay_preparation_and_command_list_generation_are_independent(self):
        stale = prepared("reused", generation=3)
        first = prepared("reused", generation=4)
        replay = prepared("reused", generation=4, attempt=2)
        result = analyze(drop(stale), drop(first), submit(1, replay), present(2, 101),
                         submit(3, first), present(4, 102))
        self.assertEqual([(row["preparation"], row["hostFrame"]) for row in result["Attributions"]], [(1, 102)])
        self.assertEqual(result["UnresolvedCases"], {"not-submitted": 1})
        self.assertEqual(result["Unresolved"][0]["generation"], 3)

    def test_same_prepared_list_reused_on_two_submissions_counts_twice(self):
        item = prepared("same")
        result = analyze(drop(item, "TableShortcut"), submit(1, item), present(2, 101),
                         submit(3, item), present(4, 102))
        self.assertEqual(result["RecordedTableDrawDrops"], 1)
        self.assertEqual(result["TableDrawOmissionsByReason"], {"TableShortcut": 2})

    def test_recoveries_dispatches_indirect_and_other_draw_causes_are_excluded(self):
        item = prepared("other")
        result = analyze(drop(item, kind="Dispatch"), drop(item, kind="Indirect", ordinal=2),
                         drop(item, "Pipeline", ordinal=3), {"type": "slots-recovered", "method": "reaped"},
                         {"type": "slots-recovered", "method": "waited"}, submit(1, item), present(2, 101))
        self.assertEqual(result["Status"], "NoTableDrawDrops")
        self.assertEqual(result["SlotRecoveries"], {"reaped": 1, "waited": 1})

    def test_uncorroborated_present_cannot_credit_drop_to_later_frame(self):
        item = prepared("bad-present")
        for bad, label in ((present(2, 101, accepted=False), "present-rejected"),
                           (present(2, 101, token=0), "present-token-missing"),
                           (present(2, 104), "present-frame-missing")):
            with self.subTest(label=label):
                result = analyze(drop(item), submit(1, item), bad, present(3, 102))
                self.assertEqual(result["AttributedDrawOmissions"], 0)
                self.assertEqual(result["UnresolvedCases"], {label: 1})

    def test_invalid_fence_evidence_is_rejected(self):
        for broken in (wait(2, 1, fence="fence:2"), wait(2, 2), wait(2, 1)):
            with self.subTest(wait=broken):
                with self.assertRaisesRegex(ValueError, "no matching preceding signal"):
                    analyze(signal(1, value=6), broken, present(3, 101))

    def test_incomplete_or_duplicate_records_are_rejected(self):
        row = drop(prepared("a"))
        for source in (trace([present(1, 101)], lost=1), trace([present(2, 101)]),
                       trace([row, row]), trace([present(1, 101), present(1, 102)]),
                       io.StringIO('{"type":"capture"}\n')):
            with self.subTest(trace=source.getvalue()):
                with self.assertRaises(ValueError):
                    read_trace(source)
        with self.assertRaisesRegex(ValueError, "out-of-order"):
            frame_times(io.StringIO("101 1000\n101 2000\n"))

    def test_checkpoints_are_bound_to_the_preceding_present(self):
        first, second = prepared("first"), prepared("second")
        rows = (capture_header(), drop(first), submit(1, first), present(2, 101),
                checkpoint(101, 2, 3), drop(second), submit(3, second), present(4, 102),
                checkpoint(102, 4, 6))
        result = analyze_trace(io.StringIO(jsonl(*rows)), io.StringIO("101 1000\n102 2000\n"))
        self.assertEqual([row["hostFrame"] for row in result["Attributions"]], [101, 102])
        self.assertEqual(result["TraceBoundary"], {
            "Kind": "checkpoint", "FirstSequence": 1, "LastSequence": 4,
            "EventRows": 6, "HostFrame": 102, "UnsealedTailDiscarded": False,
        })

    def test_invalid_checkpoint_is_rejected_even_when_a_later_end_is_complete(self):
        begin, shown = capture_header(), present(1, 101)
        end = {"type": "end", "last_seq": 1, "rows": 1, "lost": 0}
        for field, value in (("frame", 102), ("last_seq", 2), ("rows", 2), ("lost", 1)):
            with self.subTest(field=field):
                broken = {**checkpoint(101, 1, 1), field: value}
                with self.assertRaises(ValueError):
                    read_trace(io.StringIO(jsonl(begin, shown, broken, end)), allow_unsealed_tail=True)

    def test_complete_end_includes_events_after_earlier_checkpoint(self):
        item = prepared("after-checkpoint")
        events = (capture_header(), present(1, 101), checkpoint(101, 1, 1),
                  drop(item), submit(2, item), present(3, 102))
        end = {"type": "end", "last_seq": 3, "rows": 4, "lost": 0}
        result = analyze_trace(io.StringIO(jsonl(*events, end)), io.StringIO("101 1000\n102 2000\n"),
                               allow_unsealed_tail=True)
        self.assertEqual(result["TraceBoundary"]["Kind"], "end")
        self.assertFalse(result["TraceBoundary"]["UnsealedTailDiscarded"])
        self.assertEqual(result["Attributions"][0]["hostFrame"], 102)

    def test_unsealed_tail_requires_opt_in_and_never_credits_a_later_present(self):
        first, tail = prepared("sealed"), prepared("tail")
        text = jsonl(capture_header(), drop(first), submit(1, first), present(2, 101),
                     checkpoint(101, 2, 3), drop(tail), submit(3, tail), present(4, 102))
        with self.assertRaisesRegex(ValueError, "unsealed records"):
            read_trace(io.StringIO(text))
        result = analyze_trace(io.StringIO(text + '{"type":'), io.StringIO("101 1000\n102 2000\n"),
                               allow_unsealed_tail=True)
        self.assertEqual(result["TraceBoundary"]["LastSequence"], 2)
        self.assertTrue(result["TraceBoundary"]["UnsealedTailDiscarded"])
        self.assertEqual([row["list"] for row in result["Attributions"]], ["sealed"])
        self.assertEqual(result["RecordedTableDrawDrops"], 1)

    def test_cli_rejects_late_drop_for_covered_preparation(self):
        item = prepared("covered")
        rows = (capture_header(), submit(1, item), present(2, 101),
                checkpoint(101, 2, 2), drop(item))
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)
            (path / "trace.jsonl").write_text(jsonl(*rows), encoding="utf-8", newline="\n")
            (path / "frames.txt").write_text("101 1000\n", encoding="utf-8", newline="\n")
            run = run_cli(path, "--trace", "trace.jsonl", "--frames", "frames.txt", "--allow-unsealed-tail")
        self.assertEqual(run.returncode, 2, run.stdout or run.stderr)
        self.assertEqual(run.stdout, "")
        self.assertIn("drop record follows a checkpoint covering its preparation", run.stderr)

    def test_later_end_cannot_revalidate_a_contradicted_checkpoint(self):
        item = prepared("covered")
        prefix = (capture_header(), submit(1, item), present(2, 101), checkpoint(101, 2, 2))
        end = {"type": "end", "last_seq": 2, "rows": 3, "lost": 0}
        recovery = {"type": "slots-recovered", "method": "waited", **item}
        for outcome in (drop(item), recovery):
            with self.subTest(kind=outcome["type"]):
                with self.assertRaisesRegex(ValueError, "record follows a checkpoint covering its preparation"):
                    read_trace(io.StringIO(jsonl(*prefix, outcome, end)), allow_unsealed_tail=True)

    def test_checkpoint_seals_one_preparation_and_allows_tail_from_another(self):
        item = prepared("shared-list", generation=3)
        replay = prepared("shared-list", generation=3, attempt=2)
        recovery = {"type": "slots-recovered", "method": "waited", **item}
        rows = (capture_header(), submit(1, item), drop(item), recovery, present(2, 101),
                checkpoint(101, 2, 4), drop(replay))
        result = analyze_trace(io.StringIO(jsonl(*rows)), io.StringIO("101 1000\n"),
                               allow_unsealed_tail=True)
        self.assertTrue(result["TraceBoundary"]["UnsealedTailDiscarded"])
        self.assertEqual(result["RecordedTableDrawDrops"], 1)
        self.assertEqual(result["Attributions"][0]["preparation"], 1)
        self.assertEqual(result["SlotRecoveries"], {"waited": 1})

    def test_open_tail_without_checkpoint_or_with_a_corrupt_full_line_is_rejected(self):
        begin = capture_header()
        shown = present(1, 101)
        for data, error in ((jsonl(begin, shown), "no verified end marker or checkpoint"),
                            (jsonl(begin, shown, checkpoint(101, 1, 1)) + "{broken}\n", "invalid JSON")):
            with self.subTest(error=error):
                with self.assertRaisesRegex(ValueError, error):
                    read_trace(io.StringIO(data), allow_unsealed_tail=True)

    def test_duplicate_json_keys_and_records_after_end_are_rejected(self):
        begin = jsonl(capture_header())
        duplicate = '{"type":"present","type":"submit"}\n'
        with self.assertRaisesRegex(ValueError, "duplicate JSON field"):
            read_trace(io.StringIO(begin + duplicate))
        closed = trace([present(1, 101)]).getvalue()
        with self.assertRaisesRegex(ValueError, "records after its end marker"):
            read_trace(io.StringIO(closed + jsonl(present(2, 102))), allow_unsealed_tail=True)

    def test_cli_with_bom_crlf_and_relative_inputs(self):
        item = prepared("synthetic-list")
        events = (drop(item), submit(1, item, queue="copy"), signal(2),
                  wait(3, 2), present(4, 101, token=17))
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)
            (path / "trace sample.jsonl").write_text(
                trace(events).getvalue(), encoding="utf-8-sig", newline="\r\n")
            (path / "frames sample.txt").write_text("101 1000\n", encoding="utf-8-sig", newline="\r\n")
            run = run_cli(path, "--trace", "trace sample.jsonl", "--frames", "frames sample.txt")
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(run.stderr, "")
        self.assertNotIn(str(path), run.stdout)
        row, = json.loads(run.stdout)["Attributions"]
        self.assertEqual((row["submitSequence"], row["presentSequence"], row["hostFrame"], row["presentToken"]),
                         (1, 4, 101, 17))

    def test_cli_documented_example(self):
        run = run_cli(EXAMPLE, "--trace", "draw-present.jsonl", "--frames", "frames.txt")
        self.assertEqual(run.returncode, 0, run.stderr)
        report = json.loads(run.stdout)
        self.assertEqual(report["RecordedTableDrawDrops"], 2)
        self.assertEqual(report["AttributedDrawOmissions"], 1)
        attribution, = report["Attributions"]
        self.assertEqual((attribution["list"], attribution["hostFrame"]), ("synthetic-early", 101))
        self.assertEqual(report["UnresolvedCases"], {"no-ordered-present": 1})
        self.assertEqual(report["TraceBoundary"]["Kind"], "checkpoint")
        self.assertFalse(report["TraceBoundary"]["UnsealedTailDiscarded"])

    def test_legacy_recording_markers_are_not_attributed(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "legacy.zip"
            with ZipFile(path, "w") as archive:
                archive.writestr("capture/frame-10-ops.txt", "0: DRAW\n0: DRAW DROPPED\n")
                archive.writestr("capture/frames.txt", "10 1000\n")
                archive.writestr("capture/stderr.log", "table: ring full\n")
            result = audit_archive(path)
        self.assertEqual(result["Status"], "NoOrderedTrace")
        self.assertEqual(result["RecordingFrameDroppedMarkers"], {"10": 1})
        self.assertEqual(result["AggregateLogMentions"]["table: ring full"], 1)
        self.assertIsNone(result["AttributedDrawOmissions"])
        self.assertNotIn("Archive", result)

    def test_cli_reports_corrupt_zip_without_echoing_input_name(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "input label.zip"
            path.write_bytes(b"synthetic invalid ZIP")
            run = run_cli(path.parent, "--audit-archive", str(path))
        self.assertEqual(run.returncode, 2)
        self.assertEqual(run.stdout, "")
        self.assertIn("could not read ZIP archive", run.stderr)
        self.assertNotIn("input label.zip", run.stderr)
        self.assertNotIn("Traceback", run.stderr)


if __name__ == "__main__":
    unittest.main()
