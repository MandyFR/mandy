"""Synthetic archive production and interoperability tests for Mandy A/B receipts."""

import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import zipfile


TOOLS = Path(__file__).resolve().parents[1] / "tools"
sys.path.insert(0, str(TOOLS))
import ab_capture_receipt as producer


CHECKER = Path(os.environ.get("MANDY_AB_TEST_CHECKER", TOOLS / "ab_archive_compare.py"))
TAPE = b"generated replay fixture\n"
CHILD = """
import datetime
import sys
import time

mode = sys.argv[1]
if mode == "early":
    sys.exit(0)
if mode == "forced":
    time.sleep(20)
    sys.exit(0)
print("target", "tape-open", "tape-end", sep="\\n", flush=True)
sys.stdin.readline()
if mode == "device-lost":
    print("device-lost", flush=True)
    sys.exit(75)
print("suspended " + datetime.datetime.now(datetime.timezone.utc).isoformat(), flush=True)
"""


def sha(value):
    return hashlib.sha256(value).hexdigest()


def observed_child(mode):
    start = dt.datetime.now(dt.timezone.utc).isoformat()
    with subprocess.Popen(
        [sys.executable, "-B", "-I", "-c", CHILD, mode],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8",
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    ) as child:
        stop = None if mode == "early" else dt.datetime.now(dt.timezone.utc).isoformat()
        if mode == "forced":
            child.kill()
        try:
            stdout, stderr = child.communicate("stop\n", timeout=10)
        except subprocess.TimeoutExpired:
            child.kill()
            child.communicate()
            raise
        end = dt.datetime.now(dt.timezone.utc).isoformat()
        code = child.returncode
        pid = child.pid
    if stderr:
        raise AssertionError("generated child wrote unexpected stderr")
    lines = stdout.splitlines()
    return ({
        "Id": pid, "StartUtc": start, "StopRequestedUtc": stop, "ExitUtc": end,
        "ExitCode": code, "ForcedTermination": mode == "forced",
    }, {
        "AdapterNames": ["Generated adapter"],
        "TapeOpenMarkers": lines.count("tape-open"), "TapeEndMarkers": lines.count("tape-end"),
        "TitleSuspendedUtc": next((line.removeprefix("suspended ") for line in lines if line.startswith("suspended ")), None),
        "TargetWindowReached": "target" in lines, "DeviceLostMarker": "device-lost" in lines,
    })


def record_json(path, data):
    path.write_text(json.dumps(data) + "\n", encoding="utf-8", newline="\n")


def fixture(root, arm, name, *, mode="ok", prepared=False, menu=False):
    capture = root / name
    capture.mkdir()
    tape = capture / producer.TAPE
    tape.write_bytes(TAPE)
    (capture / "input.txt").write_bytes(b"synthetic control bindings\n")
    settings_sha = {"input.txt": sha((capture / "input.txt").read_bytes())}
    if menu:
        menu_path = capture / "menu-settings.txt"
        menu_path.write_bytes(b"synthetic menu settings\n")
        settings_sha[menu_path.name] = sha(menu_path.read_bytes())
    (capture / "ignored.log").write_bytes(b"synthetic console output\n")
    run = {
        "Mode": "Fixture", "BaseRevision": "1" * 40, "BuildSHA256": sha(b"generated build"),
        "ControllerTapeSHA256": sha(TAPE), "ReplayCameraTape": True,
        "Settings": {
            "LEONIDA_INPUT_REPLAY": f"{name}/controller-input.tape",
            "LEONIDA_KEYS_FILE": "input.txt",
            "LEONIDA_MENU_FILE": "menu-settings.txt",
            "LEONIDA_TIMELINE": "1+2,300,generated-timeline.csv",
        },
    }
    inputs = {key: {"State": "Disabled", "SHA256": None} for key in producer.TREE_INPUTS}
    for key in ("Checkpoint", "CheckpointSettings"):
        inputs[key] = {"State": "Present", "SHA256": sha(key.encode("ascii"))}
    if prepared:
        inputs["PreparedTtpf"] = {"State": "Present", "SHA256": sha(b"generated prepared-cache content")}
        run["Settings"]["LEONIDA_DSTORAGE_TTPF_CACHE"] = "generated-prepared"
    loaded = sha(b"generated pipeline library")
    inputs["PsoLibrary"] = {"SHA256": loaded, "DeferredSHA256": None}
    inputs.update(DriverCacheDirectories={}, ZstdDecoderSHA256=None, BcPackMemoryCacheMiB=None)
    process, observations = observed_child(mode)
    facts = {
        "Arm": arm, "PlanSHA256": sha(b"generated pair plan"), "RunnerSHA256": sha(CHILD.encode("ascii")),
        "GraphicsDriver": "1.2.3", "DriverCacheState": "Fixture",
        "PsoLibrarySHA256": loaded, "Inputs": inputs, "Process": process, "Observations": observations,
        "SettingFileSHA256": settings_sha,
    }
    evidence = capture / "observations.json"
    run_path = capture / producer.RUN
    record_json(run_path, run)
    facts.update(Run=name, RunSHA256=sha(run_path.read_bytes()))
    record_json(evidence, facts)
    return capture, evidence, root / f"{name}.zip"


def producer_cli(capture, evidence, output):
    return subprocess.run(
        [sys.executable, "-B", "-I", str(TOOLS / "ab_capture_receipt.py"),
         "--capture", str(capture), "--evidence", str(evidence), "--output", str(output)],
        capture_output=True, text=True, encoding="utf-8", timeout=15,
    )


class ReceiptProducerTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)

    def produce(self, arm, name, **options):
        paths = fixture(self.root, arm, name, **options)
        result = producer_cli(*paths)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr, "")
        self.assertNotIn(str(self.root), result.stdout)
        return paths[-1], json.loads(result.stdout)

    def compare(self, a, b, *options):
        result = subprocess.run(
            [sys.executable, "-B", "-I", str(CHECKER), str(a), str(b), *options],
            capture_output=True, text=True, encoding="utf-8", timeout=15,
        )
        self.assertEqual(result.stderr, "")
        self.assertNotIn(str(self.root), result.stdout)
        return result.returncode, json.loads(result.stdout)

    def test_receipt_zip_binds_staged_members_and_excludes_unrelated_files(self):
        output, summary = self.produce("A", "generated-a")
        self.assertEqual(summary, {"Status": "Complete", "Issues": [], "ExitCode": 0})
        with zipfile.ZipFile(output) as archive:
            names = {producer.RUN, producer.TAPE, producer.RECEIPT, "input.txt"}
            self.assertCountEqual(archive.namelist(), {*names, producer.INDEX})
            lines = archive.read(producer.INDEX).decode("utf-8").splitlines()
            index = {name: (int(size), digest) for name, size, digest in (line.split("\t") for line in lines)}
            self.assertEqual(set(index), names)
            for name in names:
                body = archive.read(name)
                self.assertEqual(index[name], (len(body), sha(body)))
            receipt = json.loads(archive.read(producer.RECEIPT))
            self.assertEqual(receipt["Schema"], "mandy-ab-capture/1")
            self.assertEqual(receipt["Run"], "generated-a")
            self.assertTrue(receipt["Process"]["ExitCodeVerified"])
            self.assertEqual(receipt["ControllerTapeSHA256"], sha(archive.read(producer.TAPE)))
            self.assertTrue(receipt["ShutdownCompleted"])

    @unittest.skipUnless(CHECKER.is_file(), "#3502 checker is unavailable")
    def test_generated_receipts_compare_with_the_public_checker(self):
        a, _ = self.produce("A", "generated-a")
        b, _ = self.produce("B", "generated-b", prepared=True)
        code, result = self.compare(a, b, "--expect", "PreparedTtpf")
        self.assertEqual((code, result["status"], result["differences"]), (0, "Match", ["PreparedTtpf"]))
        code, result = self.compare(a, b)
        self.assertEqual((code, result["status"], result["unexpected_differences"]), (1, "Different", ["PreparedTtpf"]))

        with self.subTest("modified ZIP member"):
            damaged = self.root / "damaged" / a.name
            damaged.parent.mkdir()
            # Repack with a valid ZIP CRC and the original checksum index.
            with zipfile.ZipFile(a) as source, zipfile.ZipFile(damaged, "w") as archive:
                for name in source.namelist():
                    data = source.read(name)
                    if name == "input.txt":
                        data = bytes([data[0] ^ 1]) + data[1:]
                    archive.writestr(name, data)
            with zipfile.ZipFile(damaged) as archive:
                self.assertIsNone(archive.testzip())
            code, result = self.compare(damaged, b, "--expect", "PreparedTtpf")
            self.assertEqual((code, result["status"]), (2, "Incomplete"))
            self.assertEqual(result["arms"]["A"]["issues"], ["ChecksumMismatch"])
            self.assertTrue(result["arms"]["B"]["complete"])

    @unittest.skipUnless(CHECKER.is_file(), "#3502 checker is unavailable")
    def test_generated_incomplete_captures_keep_observed_exit_evidence(self):
        b, _ = self.produce("B", "generated-b")
        for mode, reason in (("device-lost", "DeviceLost"), ("forced", "ForcedTermination"),
                             ("early", "TargetWindowNotReached")):
            with self.subTest(mode=mode):
                a, summary = self.produce("A", f"generated-{mode}", mode=mode)
                self.assertEqual(summary["Status"], "Incomplete")
                self.assertIn(reason, summary["Issues"])
                code, result = self.compare(a, b)
                self.assertEqual((code, result["status"]), (2, "Incomplete"))
                self.assertIn(reason, result["arms"]["A"]["issues"])
                self.assertIsNotNone(result["arms"]["A"]["exit_code"])
                if mode == "device-lost":
                    self.assertEqual(result["arms"]["A"]["exit_code"], 75)
                if mode == "early":
                    self.assertEqual(result["arms"]["A"]["exit_code"], 0)
                self.assertTrue(result["arms"]["B"]["complete"])

    def test_zero_without_observed_exit_cannot_complete_capture(self):
        capture, evidence, output = fixture(self.root, "A", "generated-a")
        facts = json.loads(evidence.read_text(encoding="utf-8"))
        facts["Process"]["ExitUtc"] = None
        record_json(evidence, facts)
        receipt = producer.write_capture(capture, evidence, output)
        self.assertEqual(receipt["Status"], "Incomplete")
        self.assertIsNone(receipt["ExitCode"])
        self.assertFalse(receipt["Process"]["ExitCodeVerified"])
        self.assertIn("ShutdownUnconfirmed", receipt["Issues"])

    def test_tape_change_leaves_previous_zip_intact(self):
        capture, evidence, output = fixture(self.root, "A", "generated-a")
        producer.write_capture(capture, evidence, output)
        previous = output.read_bytes()
        (capture / producer.TAPE).write_bytes(b"!" + TAPE[1:])
        result = producer_cli(capture, evidence, output)
        self.assertEqual(result.returncode, 2)
        self.assertIn("controller tape differs from the recorded SHA-256", result.stderr)
        self.assertEqual(output.read_bytes(), previous)
        self.assertEqual(list(self.root.glob("*.partial")), [])

    def test_equal_capture_names_do_not_bind_a_different_settings_file(self):
        capture, evidence, output = fixture(self.root, "A", "generated-same")
        producer.write_capture(capture, evidence, output)
        previous = output.read_bytes()
        other = self.root / "other" / capture.name
        shutil.copytree(capture, other)
        different = other / "input.txt"
        different.write_bytes(b"!" + different.read_bytes()[1:])
        self.assertEqual((other / producer.RUN).read_bytes(), (capture / producer.RUN).read_bytes())

        result = producer_cli(other, evidence, output)
        self.assertEqual(result.returncode, 2, result.stdout or result.stderr)
        self.assertIn("input.txt differs from the supervisor's recorded SHA-256", result.stderr)
        self.assertNotIn(str(self.root), result.stderr)
        self.assertEqual(output.read_bytes(), previous)
        self.assertEqual(list(self.root.glob("*.partial")), [])

    def test_setting_change_leaves_previous_zip_intact(self):
        capture, evidence, output = fixture(self.root, "A", "generated-a", menu=True)
        original = capture / "menu-settings.txt"
        producer.write_capture(capture, evidence, output)
        previous = output.read_bytes()
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(archive.read(original.name), original.read_bytes())
        original.write_bytes(b"!" + original.read_bytes()[1:])

        result = producer_cli(capture, evidence, output)
        self.assertEqual(result.returncode, 2, result.stdout or result.stderr)
        self.assertIn("menu-settings.txt differs from the supervisor's recorded SHA-256", result.stderr)
        self.assertNotIn(str(self.root), result.stderr)
        self.assertEqual(output.read_bytes(), previous)
        self.assertEqual(list(self.root.glob("*.partial")), [])

    def test_setting_digest_evidence_must_match_the_selected_members(self):
        capture, evidence, output = fixture(self.root, "A", "generated-a")
        facts = json.loads(evidence.read_text(encoding="utf-8"))
        for digests in ({}, {"input.txt": "invalid"}, {
            **facts["SettingFileSHA256"], "menu-settings.txt": sha(b"not present"),
        }):
            with self.subTest(digests=digests):
                record_json(evidence, {**facts, "SettingFileSHA256": digests})
                result = producer_cli(capture, evidence, output)
                self.assertEqual(result.returncode, 2, result.stdout or result.stderr)
                self.assertNotIn(str(self.root), result.stderr)
                self.assertFalse(output.exists())

    def test_unverified_staged_zip_leaves_previous_zip_intact(self):
        capture, evidence, output = fixture(self.root, "A", "generated-a")
        producer.write_capture(capture, evidence, output)
        previous = output.read_bytes()
        with mock.patch.object(producer, "verify_archive", side_effect=ValueError("verification failed")):
            with self.assertRaisesRegex(ValueError, "verification failed"):
                producer.write_capture(capture, evidence, output)
        self.assertEqual(output.read_bytes(), previous)
        self.assertEqual(list(self.root.glob("*.partial")), [])

    def test_run_metadata_must_bind_the_tape_and_setting_file(self):
        capture, evidence, output = fixture(self.root, "A", "generated-a")
        run_path = capture / producer.RUN
        run = json.loads(run_path.read_text(encoding="utf-8"))
        facts = json.loads(evidence.read_text(encoding="utf-8"))
        for setting, wrong in (("LEONIDA_INPUT_REPLAY", "other-run/controller-input.tape"),
                               ("LEONIDA_KEYS_FILE", "other-run/input.txt")):
            with self.subTest(setting=setting):
                changed = {**run, "Settings": {**run["Settings"], setting: wrong}}
                record_json(run_path, changed)
                record_json(evidence, {**facts, "RunSHA256": sha(run_path.read_bytes())})
                result = producer_cli(capture, evidence, output)
                self.assertEqual(result.returncode, 2)
                self.assertIn("does not", result.stderr)
                self.assertNotIn(str(self.root), result.stderr)
                self.assertFalse(output.exists())

    def test_crossed_supervisor_observations_cannot_attest_another_capture(self):
        _, clean, _ = fixture(self.root, "A", "generated-clean")
        capture, _, output = fixture(self.root, "A", "generated-failed", mode="early")
        result = producer_cli(capture, clean, output)
        self.assertEqual(result.returncode, 2, result.stdout or result.stderr)
        self.assertIn("recorded run names", result.stderr)
        self.assertFalse(output.exists())

        # A stale observer record relabeled with the current run still cannot attest its run.json.
        facts = json.loads(clean.read_text(encoding="utf-8"))
        facts["Run"] = capture.name
        record_json(clean, facts)
        result = producer_cli(capture, clean, output)
        self.assertEqual(result.returncode, 2, result.stdout or result.stderr)
        self.assertIn("run metadata differs from the supervisor's recorded SHA-256", result.stderr)
        self.assertFalse(output.exists())

    def test_bare_setting_names_do_not_allow_renaming_a_capture(self):
        capture, evidence, _ = fixture(self.root, "A", "generated-a")
        run_path = capture / producer.RUN
        run = json.loads(run_path.read_text(encoding="utf-8"))
        run["Settings"]["LEONIDA_INPUT_REPLAY"] = producer.TAPE
        record_json(run_path, run)
        facts = json.loads(evidence.read_text(encoding="utf-8"))
        record_json(evidence, {**facts, "RunSHA256": sha(run_path.read_bytes())})
        output = self.root / "different-capture.zip"
        result = producer_cli(capture, evidence, output)
        self.assertEqual(result.returncode, 2, result.stdout or result.stderr)
        self.assertFalse(output.exists())

    def test_invalid_or_ambiguous_metadata_is_rejected(self):
        capture, evidence, output = fixture(self.root, "A", "generated-a")
        for data in ('{"Arm":"A","Arm":"B"}', '{"NeverFinite":1e9999}'):
            with self.subTest(data=data):
                evidence.write_text(data + "\n", encoding="utf-8", newline="\n")
                result = producer_cli(capture, evidence, output)
                self.assertEqual(result.returncode, 2)
                self.assertNotIn(str(self.root), result.stderr)
                self.assertNotIn("Traceback", result.stderr)
                self.assertFalse(output.exists())

    def test_output_must_not_alias_a_capture_input(self):
        capture, evidence, _ = fixture(self.root, "A", "generated-a")
        # A caller may give the metadata file any extension.
        original = json.loads(evidence.read_text(encoding="utf-8"))
        output = self.root / "generated-a.zip"
        record_json(output, original)
        expected = output.read_bytes()
        with self.assertRaisesRegex(ValueError, "output aliases a capture input"):
            producer.write_capture(capture, output, output)
        self.assertEqual(output.read_bytes(), expected)


if __name__ == "__main__":
    unittest.main()
