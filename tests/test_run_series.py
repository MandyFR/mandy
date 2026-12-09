"""Synthetic end-to-end checks for the PowerShell queue and archive verifier."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[1]
SHELL = os.environ.get("MANDY_TEST_PWSH") or shutil.which("pwsh")
REVISION = "1" * 40
RUNNER = "2" * 64
RUNTIME = b"synthetic runtime\n"
TAPE = b"wait\nsynthetic controller reading\n"
OUTPUT = "1920x1080"
START = "2000-01-01T00:00:00Z"
END = "2000-01-01T00:00:12Z"
MANIFEST_SHA = ".mandy-checksums.tsv"

CAPTURE = r"""
param(
    [string]$ProjectRoot, [string]$Plan, [string]$Arm,
    [switch]$CaptureP5Probe, [switch]$CheckRuntime, [switch]$Start, [switch]$EmitReceipt
)
$ErrorActionPreference = 'Stop'
if (!$CaptureP5Probe -or $Arm -cnotin 'A','B') { throw 'FixtureProbeWasNotEnabled' }
$fixture = Get-Content -Raw -LiteralPath $Plan | ConvertFrom-Json
if ($CheckRuntime) {
    $planSHA = (Get-FileHash -LiteralPath $Plan).Hash
    if ($fixture.Fault -ceq 'late-profile') {
        [IO.File]::AppendAllText((Join-Path $ProjectRoot 'profile.sample'), 'changed')
    }
    if ($fixture.Fault -ceq 'late-native-plan') { [IO.File]::AppendAllText($Plan, ' ') }
    if ($fixture.Fault -ceq 'late-supervisor') {
        [IO.File]::AppendAllText($PSCommandPath, "`n# changed after preflight started`n")
    }
    if ($fixture.Fault -ceq 'late-summary') {
        $stale = Join-Path $ProjectRoot 'captures/proof-capture-first/summary.json'
        if ([IO.File]::Exists($stale)) { [IO.File]::AppendAllText($stale, 'changed') }
    }
    $runtime = [pscustomobject]@{
        Revision=('1' * 40); SHA256=$fixture.BuildSHA256
        Output='1920x1080'; Upscale='dlss'; TextureDetail='2k'
    }
    if ($fixture.Fault -ceq 'fsr-off-alias') {
        Add-Member -InputObject $runtime -NotePropertyName FsrFrameGen -NotePropertyValue 'off'
    }
    if ($fixture.Fault -ceq 'bad-quality') {
        Add-Member -InputObject $runtime -NotePropertyName Quality -NotePropertyValue '2'
    }
    [pscustomobject]@{
        Arm=$Arm; Status='Validated'; PlanSHA256=$planSHA
        RunnerSHA256=('2' * 64)
        Runtime=$runtime
    }
    return
}
if (!$Start -or !$EmitReceipt) { throw 'UnexpectedFixtureInvocation' }
if ($fixture.Fault -ceq 'stale-archive') {
    $archive = Join-Path $ProjectRoot "captures/capture-$($fixture.Series).zip"
    [pscustomobject]@{
        Schema='mandy-series-arm/1'; Arm=$Arm; Archive=$archive; SHA256=(Get-FileHash -LiteralPath $archive).Hash
    }
} else {
    $handle = [IO.File]::Open((Join-Path $ProjectRoot 'slot.lock'), 'Open', 'ReadWrite', 'None')
    try {
        Add-Content -LiteralPath (Join-Path $ProjectRoot 'started.txt') -Value $fixture.Series
        $proof = & $fixture.Python -I -B $fixture.Builder produce $Plan $ProjectRoot $Arm
        if ($LASTEXITCODE -ne 0) { throw 'SyntheticCaptureFailed' }
        ConvertFrom-Json -InputObject $proof
    } finally { $handle.Dispose() }
}
"""


def sha(data):
    return hashlib.sha256(data).hexdigest()


def json_bytes(value):
    return (json.dumps(value, sort_keys=True) + "\n").encode("utf-8")


def produce(plan_file, folder, arm):
    config = json.loads(plan_file.read_bytes())
    fault = config["Fault"]
    suffix = "" if arm == "A" else "-b"
    archive = folder / "captures" / f"capture-{config['Series']}{suffix}.zip"
    tape = b"" if fault == "empty-tape" else TAPE
    common = {"BaseRevision": REVISION, "BuildSHA256": sha(RUNTIME), "ControllerTapeSHA256": sha(tape)}
    receipt = {**common, "Schema": "mandy-ab-capture/1", "Arm": arm, "Run": archive.stem,
               "PlanSHA256": sha(plan_file.read_bytes()), "RunnerSHA256": RUNNER,
               "Status": "Complete", "ShutdownCompleted": True, "ExitCode": 0, "GraphicsDriver": "0.00",
               "Process": {"ExitCodeVerified": True, "ForcedTermination": False,
                           "StartUtc": "1999-12-31T23:59:58Z", "StopRequestedUtc": "2000-01-01T00:00:12.500Z",
                           "ExitUtc": "2000-01-01T00:00:13Z"},
               "Observations": {"TargetWindowReached": True, "DeviceLostMarker": False, "TapeOpenMarkers": 1,
                                "TapeEndMarkers": 1, "AdapterNames": ["NVIDIA RTX Synthetic"]}}
    if fault == "wrong-runner":
        receipt["RunnerSHA256"] = "3" * 64
    meta = {**common, "Mode": "PsoTrial", "NativeDlaa": True, "ReplayCameraTape": True,
            "Settings": {"LEONIDA_OUTPUT": OUTPUT, "LEONIDA_UPSCALE": "dlss", "LEONIDA_UPSCALE_PROBE": "1",
                         "LEONIDA_TEXTURE_DETAIL": "2k",
                         "LEONIDA_FRAME_GEN": None, "LEONIDA_FSR_FRAMEGEN": "0",
                         "LEONIDA_HW_RT": None, "LEONIDA_BVH_BUILDER": "0"}}
    log = [
        "2000-01-01T00:00:00Z INFO leonida_gpu::dlss: DLSS: feature made input=(1920, 1080) "
        "output=(1920, 1080) quality=5 colour_format=10",
        "2000-01-01T00:00:02Z INFO input replay: wait over ms=2000",
        "2000-01-01T00:00:08Z INFO input replay: played out, its last readings stay ms=8000",
        "2000-01-01T00:00:09Z INFO a stage of the ray-tracing structure builder, which is off",
    ]
    if fault != "no-probe":
        log += ["2000-01-01T00:00:03Z INFO leonida_hle::modules::ffx: upscale probe "
                "render=[1920, 1080] upscale=[1920, 1080]"]
    if fault == "fallback":
        log += ["2000-01-01T00:00:04Z WARN DLSS: an evaluation failed; that upscale is a stretch"]
    frame_ids = (1, 2) if fault == "camera" else (1, 3)
    camera = b"cam1\x20\x12" + b"".join(struct.pack("<Q", n) + bytes(32 * 18 * 3) for n in frame_ids)
    entries = {
        "comparison-evidence.json": json_bytes(receipt), "run.json": json_bytes(meta),
        "short-stop.json": json_bytes({"DlaaUtc": START, "EndRequestedUtc": END,
                                       "CloseUtc": "2000-01-01T00:00:12.2500000Z"}),
        "controller-input.tape": tape, "stderr.log": ("\n".join(sorted(log)) + "\n").encode("ascii"),
        "frames.txt": b"1 946684801000000\n2 946684805000000\n3 946684809000000\n",
        "camera.bin": camera,
    }
    if fault == "exit":
        entries["exit.json"] = json_bytes({"ExitCode": 75})
    if fault == "bad-quality":
        meta["Settings"]["LEONIDA_DLSS_QUALITY"] = "2"
        entries["run.json"] = json_bytes(meta)
    if fault == "missing-window":
        del entries["short-stop.json"]
    if fault == "unordered-presents":
        frames = entries["frames.txt"].splitlines(keepends=True)
        entries["frames.txt"] = b"".join((frames[1], frames[0], frames[2]))
    manifest = "".join(f"{name}\t{len(value)}\t{sha(value)}\n" for name, value in entries.items())
    if fault == "member":
        entries["frames.txt"] = entries["frames.txt"].replace(b"946684801", b"946684811")
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as bundle:
        for name, value in entries.items():
            member = zipfile.ZipInfo(name)
            if fault == "nul-member" and name == "frames.txt":
                member.filename += "\x00hidden"
            bundle.writestr(member, value)
        bundle.writestr(zipfile.ZipInfo(MANIFEST_SHA), manifest)
    if fault == "bad-zip":
        archive.write_bytes(b"synthetic non-ZIP")
    if fault == "foreign-summary":
        proof = archive.with_name(f"proof-{archive.stem}")
        proof.mkdir()
        (proof / "observed.json").write_bytes(b"foreign observation\n")
        (proof / "summary.json").write_bytes(b"foreign summary\n")
    if fault == "proof-junction":
        from _winapi import CreateJunction
        target = folder / "junction target"
        target.mkdir()
        CreateJunction(str(target), str(archive.with_name(f"proof-{archive.stem}")))
    return {"Schema": "mandy-series-arm/1", "Arm": arm, "Archive": str(archive),
            "SHA256": "0" * 64 if fault == "outer" else sha(archive.read_bytes())}


@unittest.skipUnless(SHELL, "requires PowerShell 7")
class Queue(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="run series ")
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)
        self.archive = self.base / "captures"
        self.archive.mkdir()
        self.ledger = self.base / "queue.jsonl"
        (self.base / "slot.lock").touch()
        (self.base / "fixture runner.ps1").write_text(CAPTURE, encoding="utf-8", newline="\n")
        (self.base / "runtime.sample").write_bytes(RUNTIME)
        (self.base / "profile.sample").write_bytes(b"synthetic profile")

    def write_manifest(self, first_order):
        manifest = """@{ Series = @(
  @{ Id='first'; Owner='operator'; Status='Ready'; Order='A'; Plan='first.capture.json'; P5Plan='first.plan.json' }
  @{ Id='second'; Owner='operator'; Status='Ready'; Order='A'; Plan='second.capture.json'; P5Plan='second.plan.json' }
) }
"""
        (self.base / "queue.psd1").write_text(manifest.replace("Order='A'", f"Order='{first_order}'", 1),
                                              encoding="utf-8", newline="\n")

    def write_plan(self, series, fault, criterion, order):
        tape_name = f"{series}.tape"
        tape = b"" if fault == "empty-tape" else TAPE
        if fault != "missing-input":
            (self.base / tape_name).write_bytes(tape)
        config = {"Series": series, "Fault": fault, "BuildSHA256": sha(RUNTIME),
                  "Python": sys.executable, "Builder": str(Path(__file__).resolve())}
        (self.base / f"{series}.capture.json").write_bytes(json_bytes(config))
        step = {"AutoAcceptance": criterion, "Mode": "PsoTrial", "Window": "DLAA", "Seconds": 12,
                "Input": "Replay", "Revision": REVISION, "BuildSHA256": sha(RUNTIME),
                "Settings": {"Output": OUTPUT, "Upscale": "dlss", "TextureDetail": "2k"},
                "Files": [{"Role": "Runtime", "Path": "runtime.sample", "SHA256": sha(RUNTIME)},
                          {"Role": "Input", "Path": tape_name, "SHA256": sha(tape)},
                          {"Role": "Profile", "Path": "profile.sample", "SHA256": sha(b"synthetic profile")}]}
        if fault == "fsr-off-alias":
            step["Settings"]["FsrFrameGen"] = "off"
        if fault == "bad-quality":
            step["Settings"]["Quality"] = "2"
        runs = [{**step, "Id": f"{arm.lower()}-{i}", "CaptureArm": arm} for i, arm in enumerate(order, 1)]
        (self.base / f"{series}.plan.json").write_bytes(
            json_bytes({"Schema": "mandy-run-plan/1", "Series": series, "Runs": runs})
        )
        if fault == "stale-archive":
            produce(self.base / f"{series}.capture.json", self.base, "A")

    def run_queue(self, fault="", *, next_fault="", start=True, first_order="A"):
        self.write_manifest(first_order)
        self.write_plan("first", fault, "ReplayWindowWithCamera", first_order)
        self.write_plan("second", next_fault, "ReplayWindow", "A")
        cmd = [SHELL, "-NoProfile", "-File", str(ROOT / "scripts" / "run-series.ps1"),
               "-Manifest", str(self.base / "queue.psd1"), "-CaptureRunner", str(self.base / "fixture runner.ps1"),
               "-ProjectRoot", str(self.base), "-ArchiveRoot", str(self.archive), "-SlotLock",
               str(self.base / "slot.lock"), "-Ledger", str(self.ledger), "-Python", sys.executable]
        result = subprocess.run(cmd + (["-Start"] if start else []), capture_output=True, text=True, timeout=60)
        self.assertFalse(result.stderr, result.stderr)
        return result.returncode, [json.loads(line) for line in result.stdout.splitlines()]

    def assert_rejected(self, fault, reason):
        code, rows = self.run_queue(fault)
        self.assertEqual(code, 1)
        self.assertEqual([(row["Series"], row["State"]) for row in rows],
                         [("first", "Ready"), ("first", "Started"), ("first", "Failed")])
        self.assertEqual(rows[-1]["Details"]["Error"], reason)
        self.assertEqual((self.base / "started.txt").read_text(encoding="utf-8").splitlines(), ["first"])

    def test_verified_series_complete_before_next_starts(self):
        code, rows = self.run_queue()
        self.assertEqual(code, 0)
        states = ("Ready", "Started", "Captured", "Complete")
        self.assertEqual([(row["Series"], row["State"]) for row in rows],
                         [(series, state) for series in ("first", "second") for state in states])
        self.assertEqual([json.loads(line) for line in self.ledger.read_bytes().splitlines()], rows)
        self.assertNotIn(b"\r", self.ledger.read_bytes())
        for row in (rows[2], rows[6]):
            detail = row["Details"]
            archive = self.archive / detail["Archive"]
            output = self.archive / f"proof-{archive.stem}"
            observed = (output / "observed.json").read_bytes()
            summary = (output / "summary.json").read_bytes()
            summary_values = json.loads(summary)
            self.assertEqual(detail["Verification"]["ObservationSHA256"], sha(observed))
            self.assertEqual(detail["Verification"]["SummarySHA256"], sha(summary))
            self.assertEqual(detail["Verification"]["ArchiveSHA256"], sha(archive.read_bytes()))
            self.assertEqual(summary_values["ObservationSHA256"], sha(observed))
            self.assertEqual(summary_values["RunMode"], "PsoTrial")
            self.assertEqual(summary_values["Window"], "DLAA")
            self.assertEqual(summary_values["LaunchSettings"], {"Output": OUTPUT, "Upscale": "dlss", "TextureDetail": "2k"})
            self.assertEqual(json.loads(observed)["MeasuredSeconds"], 12.25)
            self.assertEqual(json.loads(observed)["Render"]["Internal"], OUTPUT)

    def test_both_arms_complete_before_next_series_starts(self):
        code, rows = self.run_queue(first_order="AB")
        self.assertEqual(code, 0)
        self.assertEqual([(row["Series"], row["Details"]["Arm"]) for row in rows if row["State"] == "Started"],
                         [("first", "A"), ("first", "B"), ("second", "A")])
        self.assertEqual([row["State"] for row in rows],
                         ["Ready", "Started", "Captured", "Started", "Captured", "Complete",
                          "Ready", "Started", "Captured", "Complete"])

    def test_verify_only_rechecks_generated_proof(self):
        code, rows = self.run_queue()
        self.assertEqual(code, 0)
        proof = rows[2]["Details"]["Verification"]
        argv = [sys.executable, "-I", "-B", str(ROOT / "tools" / "run_series.py"), "accept",
                str(self.base / "first.plan.json"), str(self.archive / "capture-first.zip"),
                str(self.archive / "proof-capture-first"), "--step", "a-1",
                "--plan-sha256", sha((self.base / "first.plan.json").read_bytes()),
                "--capture-plan-sha256", sha((self.base / "first.capture.json").read_bytes()),
                "--runner-sha256", RUNNER, "--archive-sha256", proof["ArchiveSHA256"], "--verify-only"]
        result = subprocess.run(argv, capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout), proof)

    def test_dry_run_does_not_invoke_capture(self):
        code, rows = self.run_queue(start=False)
        self.assertEqual(code, 0)
        self.assertEqual([row["State"] for row in rows], ["Ready", "Ready"])
        self.assertFalse(self.ledger.exists())
        self.assertFalse((self.base / "started.txt").exists())

    def test_bad_archive_sha_stops_before_second(self):
        self.assert_rejected("outer", "ArchiveDigestMismatch")

    def test_bad_member_sha_stops_before_second(self):
        self.assert_rejected("member", "ArchiveMemberDigestMismatch")

    def test_malformed_zip_stops_before_second(self):
        self.assert_rejected("bad-zip", "UnreadableRunEvidence")

    def test_hidden_zip_member_suffix_is_rejected(self):
        self.assert_rejected("nul-member", "InvalidArchiveMembers")

    def test_empty_replay_tape_is_rejected(self):
        self.assert_rejected("empty-tape", "EmptyReplayTape")

    @unittest.skipUnless(os.name == "nt", "requires Windows junctions")
    def test_proof_junction_is_rejected(self):
        self.assert_rejected("proof-junction", "ProofLink")
        self.assertEqual(list((self.base / "junction target").iterdir()), [])

    def test_foreign_proof_is_preserved(self):
        self.assert_rejected("foreign-summary", "StoredProofMismatch")
        proof = self.archive / "proof-capture-first"
        self.assertEqual((proof / "summary.json").read_bytes(), b"foreign summary\n")

    def test_render_probe_is_required(self):
        self.assert_rejected("no-probe", "MissingRenderEvidence")

    def test_fallback_is_rejected(self):
        self.assert_rejected("fallback", "RuntimeFallback")

    def test_camera_samples_must_bracket_replay(self):
        self.assert_rejected("camera", "CameraDoesNotBracketReplay")

    def test_runner_fingerprint_matches_preflight(self):
        self.assert_rejected("wrong-runner", "CaptureReceiptMismatch")

    def test_conflicting_archived_exit_is_rejected(self):
        self.assert_rejected("exit", "ConflictingExitRecord")

    def test_prior_proof_is_checked_again_after_next_preflight(self):
        code, rows = self.run_queue(next_fault="late-summary")
        self.assertEqual(code, 1)
        self.assertEqual([row["State"] for row in rows],
                         ["Ready", "Started", "Captured", "Complete", "Ready", "Failed"])
        self.assertEqual(rows[-1]["Details"]["Error"], "VerifiedProofChanged")
        self.assertEqual((self.base / "started.txt").read_text(encoding="utf-8").splitlines(), ["first"])

    def test_missing_input_keeps_unstarted_series_waiting(self):
        code, rows = self.run_queue("missing-input")
        self.assertEqual(code, 2)
        self.assertEqual([(row["Series"], row["State"]) for row in rows], [("first", "Waiting")])
        self.assertFalse((self.base / "started.txt").exists())

    def test_profile_changed_during_preflight_prevents_start(self):
        code, rows = self.run_queue("late-profile")
        self.assertEqual(code, 1)
        self.assertEqual([row["State"] for row in rows], ["Ready", "Failed"])
        self.assertEqual(rows[-1]["Details"]["Error"], "InputDigestMismatch")
        self.assertFalse((self.base / "started.txt").exists())

    def test_native_plan_changed_during_preflight_prevents_start(self):
        code, rows = self.run_queue("late-native-plan")
        self.assertEqual(code, 1)
        self.assertEqual([row["State"] for row in rows], ["Ready", "Failed"])
        self.assertEqual(rows[-1]["Details"]["Error"], "CapturePlanChangedSincePreflight")
        self.assertFalse((self.base / "started.txt").exists())

    def test_old_archive_cannot_complete_a_new_run(self):
        code, rows = self.run_queue("stale-archive")
        self.assertEqual(code, 1)
        self.assertEqual([row["State"] for row in rows], ["Ready", "Started", "Failed"])
        self.assertEqual(rows[-1]["Details"]["Error"], "ExistingCaptureArchive")
        self.assertFalse((self.base / "started.txt").exists())

    def test_fsr_off_alias_matches_canonical_archive_value(self):
        code, rows = self.run_queue("fsr-off-alias")
        self.assertEqual(code, 0)
        self.assertEqual([row["Series"] for row in rows if row["State"] == "Complete"], ["first", "second"])
        summary = json.loads((self.archive / "proof-capture-first" / "summary.json").read_bytes())
        self.assertEqual(summary["LaunchSettings"]["FsrFrameGen"], "0")

    def test_explicit_non_dlaa_quality_stops_before_dispatch(self):
        code, rows = self.run_queue("bad-quality")
        self.assertEqual(code, 2)
        self.assertEqual([(row["State"], row["Details"]["Error"]) for row in rows], [("Waiting", "InvalidSettings")])
        self.assertFalse((self.base / "started.txt").exists())

    def test_supervisor_changed_during_preflight_prevents_dispatch(self):
        code, rows = self.run_queue("late-supervisor")
        self.assertEqual(code, 1)
        self.assertEqual([row["State"] for row in rows], ["Ready", "Failed"])
        self.assertEqual(rows[-1]["Details"]["Error"], "SupervisorChangedSincePreflight")
        self.assertFalse((self.base / "started.txt").exists())

    def test_unordered_presents_do_not_prove_a_window(self):
        self.assert_rejected("unordered-presents", "InvalidPresentOrder")

    def test_incomplete_capture_archive_is_reported_explicitly(self):
        self.assert_rejected("missing-window", "MissingCaptureEvidence")


if __name__ == "__main__":
    if len(sys.argv) == 5 and sys.argv[1] == "produce":
        print(json.dumps(produce(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4])))
    else:
        unittest.main()
