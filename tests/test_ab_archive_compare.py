"""Synthetic tests for the offline A/B capture receipt comparison."""

import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import zipfile


TOOLS = Path(__file__).resolve().parents[1] / "tools"
sys.path.insert(0, str(TOOLS))
import ab_archive_compare as compare


REVISION = "1" * 40
TAPE = b"generated input fixture\n"


def sha(value):
    return hashlib.sha256(value).hexdigest()


def tree(name):
    return {"State": "Present", "SHA256": sha(name.encode()), "Files": 1}


def disabled():
    return {"State": "Disabled", "SHA256": None, "Formats": [], "Files": 0}


def arm(label, run_name):
    loaded = sha(b"pipeline seed")
    build = sha(b"fixture build")
    tape = sha(TAPE)
    inputs = {
        "Checkpoint": tree("checkpoint"),
        "CheckpointSettings": tree("settings"),
        "PsoLibrary": {"SHA256": loaded, "DeferredSHA256": None, "Bytes": 13},
        "PsoCompanions": tree("pipeline companions"),
        "Dxil": tree("shader fixture"),
        "Images": {"State": "Absent", "SHA256": None, "Files": 0},
        "DecodedDiskCache": tree("decoded fixture"),
        "PreparedTtpf": disabled(),
        "ZstdDecoderSHA256": None,
        "BcPackMemoryCacheMiB": None,
        "DriverCacheDirectories": {"fixture default": tree("driver cache")},
    }
    receipt = {
        "Schema": "mandy-ab-capture/1",
        "Run": run_name,
        "Arm": label,
        "BaseRevision": REVISION,
        "BuildSHA256": build,
        "PlanSHA256": sha(b"both arms"),
        "RunnerSHA256": sha(b"fixture runner"),
        "CheckpointSHA256": inputs["Checkpoint"]["SHA256"],
        "DxilSHA256": inputs["Dxil"]["SHA256"],
        "ControllerTapeSHA256": tape,
        "PsoLibrarySHA256": loaded,
        "GraphicsDriver": "1.2.3",
        "DriverCacheState": "Fixture state",
        "Status": "Complete",
        "Issues": [],
        "ExitCode": 0,
        "ShutdownCompleted": True,
        "Inputs": inputs,
        "Process": {
            "Id": 4321,
            "StartUtc": "2000-01-01T00:00:00Z",
            "StopRequestedUtc": "2000-01-01T00:01:00Z",
            "ExitUtc": "2000-01-01T00:01:02Z",
            "ExitCodeVerified": True,
            "ExitCodeHex": "0x00000000",
            "ForcedTermination": False,
            "ExitReadError": None,
        },
        "Observations": {
            "AdapterNames": ["Generated adapter"],
            "TapeOpenMarkers": 1,
            "TapeEndMarkers": 1,
            "TitleSuspendedUtc": "2000-01-01T00:01:01Z",
            "TargetWindowReached": True,
            "DeviceLostMarker": False,
        },
    }
    run = {
        "Mode": "PsoTrial",
        "BaseRevision": REVISION,
        "BuildSHA256": build,
        "ControllerTapeSHA256": tape,
        "NativeDlaa": True,
        "StopAfterDlaaSeconds": 60,
        "Settings": {
            "LEONIDA_RENDER_SCALE": "1",
            "LEONIDA_OUTPUT": "automatic",
            "LEONIDA_CACHE_DIR": f"generated-cache/{label}",
            "LEONIDA_DATA_DIR": f"generated-data/{label}",
            "LEONIDA_DSTORAGE_DECODED_CACHE": f"generated-decoded/{label}",
            "LEONIDA_FRAME_TIMES": f"generated-output/{label}/frames.txt",
            "LEONIDA_INPUT_REPLAY": f"generated-output/{run_name}/controller-input.tape",
            "LEONIDA_MENU_FILE": f"generated-output/{run_name}/menu-settings.txt",
            "TEMP": f"generated-output/{label}/temporary",
            "TMP": f"generated-output/{label}/temporary",
        },
    }
    return receipt, run


def prepared_cache(receipt, run):
    receipt["Inputs"]["PreparedTtpf"] = tree("prepared cache fixture")
    run["Settings"]["LEONIDA_DSTORAGE_TTPF_CACHE"] = "generated-prepared/reference"


def write_archive(path, receipt, run, *, corrupt=None, omit=None, duplicate_index=False, extra_members=None,
                  raw_receipt=None, setting_files=None, compression=zipfile.ZIP_STORED):
    members = {
        compare.RECEIPT: raw_receipt if raw_receipt is not None else json.dumps(receipt).encode(),
        compare.RUN: json.dumps(run).encode(),
        compare.TAPE: TAPE,
    }
    members.update(setting_files or {})
    checksums = [f"{name}\t{len(value)}\t{sha(value).upper()}\n" for name, value in members.items()]
    if duplicate_index:
        checksums.append(checksums[0].upper())
    with zipfile.ZipFile(path, "w", compression=compression) as archive:
        for name, value in members.items():
            if name != omit:
                if name == corrupt:
                    value = b"x" * len(value) if name == compare.TAPE else b"changed"
                archive.writestr(name, value)
        archive.writestr(compare.INDEX, "# excluded\tstaging\n" + "".join(checksums))
        for name, data in (extra_members or {}).items():
            archive.writestr(name, data)
    return path


class ArchiveCompareTest(unittest.TestCase):
    def setUp(self):
        scope = tempfile.TemporaryDirectory()
        self.addCleanup(scope.cleanup)
        self.root = Path(scope.name)
        self.a = self.root / "fixture-a.zip"
        self.b = self.root / "fixture-b.zip"
        self.first = arm("A", self.a.stem)
        self.second = arm("B", self.b.stem)
        write_archive(self.a, *self.first)

    def cli(self, *args):
        return subprocess.run(
            [sys.executable, "-B", "-I", str(TOOLS / "ab_archive_compare.py"), str(self.a), str(self.b), *args],
            text=True, encoding="utf-8", capture_output=True, check=False,
        )

    def result(self, *expected, **archive_args):
        write_archive(self.b, *self.second, **archive_args)
        return compare.compare(self.a, self.b, set(expected))

    def test_equal_recorded_inputs_with_different_capture_locations_match(self):
        report = self.result()
        self.assertEqual(report["status"], "Match")
        self.assertTrue(report["same_plan"])
        self.assertEqual(report["differences"], [])
        self.assertTrue(all(arm["complete"] for arm in report["arms"].values()))

    def test_declared_prepared_cache_change_matches(self):
        prepared_cache(*self.second)
        report = self.result("PreparedTtpf")
        self.assertEqual(report["status"], "Match")
        self.assertEqual(report["differences"], ["PreparedTtpf"])

    def test_undeclared_cache_change_and_missing_expected_change_differ(self):
        prepared_cache(*self.second)
        report = self.result("DecodedDiskCache")
        self.assertEqual(report["status"], "Different")
        self.assertEqual(report["unexpected_differences"], ["PreparedTtpf"])
        self.assertEqual(report["missing_expected_differences"], ["DecodedDiskCache"])

    def test_corrupt_lzma_receipt_returns_a_redacted_incomplete_report(self):
        try:
            import lzma  # noqa: F401
        except ImportError:
            self.skipTest("LZMA is unavailable")
        write_archive(self.b, *self.second, compression=zipfile.ZIP_LZMA)
        with zipfile.ZipFile(self.b) as archive:
            receipt = archive.getinfo(compare.RECEIPT)
        data = bytearray(self.b.read_bytes())
        payload = receipt.header_offset + 30 + len(receipt.filename) + len(receipt.extra)
        data[payload + 4] = 0xFF  # The LZMA properties follow its four-byte header.
        self.b.write_bytes(data)
        result = self.cli()
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stderr, "")
        report = json.loads(result.stdout)
        self.assertEqual(report["status"], "Incomplete")
        self.assertEqual(report["arms"]["B"]["issues"], ["UnreadableEvidence"])

    def test_streamed_tape_size_must_match_the_record_even_if_the_hash_matches(self):
        declared = len(TAPE) + 100
        entry = zipfile.ZipInfo(compare.TAPE)
        entry.file_size = declared

        class SyntheticBundle:
            def open(self, _entry):
                return io.BytesIO(TAPE)

        with self.assertRaisesRegex(compare.InvalidArchive, "ChecksumMismatch"):
            compare.checked_digest(SyntheticBundle(), entry, (declared, sha(TAPE)))

    def test_missing_replay_locator_leaves_the_tape_unverified(self):
        for _, run in (self.first, self.second):
            run["Settings"].pop("LEONIDA_INPUT_REPLAY")
        write_archive(self.a, *self.first)
        report = self.result()
        self.assertEqual(report["status"], "Incomplete")
        self.assertIn("ControllerTape", report["unverified_fields"])

    def test_plan_must_agree_even_when_inputs_match(self):
        self.second[0]["PlanSHA256"] = sha(b"another plan")
        report = self.result()
        self.assertEqual(report["status"], "Different")
        self.assertFalse(report["same_plan"])

    def test_distinct_arms_require_distinct_recorded_runs(self):
        other = self.root / "other"
        other.mkdir()
        self.b = other / self.a.name
        self.second[0]["Run"] = self.a.stem
        self.second[1]["Settings"]["LEONIDA_MENU_FILE"] = self.first[1]["Settings"]["LEONIDA_MENU_FILE"]
        self.second[1]["Settings"]["LEONIDA_INPUT_REPLAY"] = self.first[1]["Settings"]["LEONIDA_INPUT_REPLAY"]
        report = self.result()
        self.assertTrue(report["same_run"])
        self.assertEqual(report["status"], "Incomplete")

    def test_unrelated_graphics_and_runtime_changes_are_visible(self):
        self.second[1]["StopAfterDlaaSeconds"] = 90
        self.second[1]["Settings"]["LEONIDA_PIPELINE_WAIT_MS"] = "20"
        report = self.result()
        self.assertEqual(report["status"], "Different")
        self.assertEqual(report["unexpected_differences"], ["Graphics", "RuntimeSettings"])

    def test_trace_enablement_is_compared_without_comparing_its_destination(self):
        self.second[1]["Settings"]["LEONIDA_FRAME_TIMES"] = None
        report = self.result()
        self.assertEqual(report["unexpected_differences"], ["RuntimeSettings"])

    def test_inline_timeline_schedule_is_compared_without_comparing_the_path(self):
        self.first[1]["Settings"]["LEONIDA_TIMELINE"] = "5+12.5,2,generated-a,trace.json"
        write_archive(self.a, *self.first)
        settings = self.second[1]["Settings"]
        settings["LEONIDA_TIMELINE"] = "5+12.5,2,generated-b,trace.json"
        self.assertEqual(self.result()["status"], "Match")
        for changed in ("30+12.5,2,generated-b,trace.json", "5+12.5,8,generated-b,trace.json"):
            with self.subTest(schedule=changed):
                settings["LEONIDA_TIMELINE"] = changed
                self.assertEqual(self.result()["unexpected_differences"], ["RuntimeSettings"])

    def test_plain_timeline_paths_with_commas_are_not_timing_settings(self):
        for settings, value in (
            (self.first[1]["Settings"], "output-a,detail,trace.json"),
            (self.second[1]["Settings"], "output-b,more,trace.json"),
        ):
            settings["LEONIDA_TIMELINE"] = value
        write_archive(self.a, *self.first)
        self.assertEqual(self.result()["status"], "Match")

    def test_stall_timeline_treats_the_value_as_a_plain_path(self):
        for settings, value in (
            (self.first[1]["Settings"], "5,2,generated-a.json"),
            (self.second[1]["Settings"], "30,8,generated-b.json"),
        ):
            settings["LEONIDA_TIMELINE"] = value
            settings["LEONIDA_TIMELINE_STALL_MS"] = "250"
        write_archive(self.a, *self.first)
        self.assertEqual(self.result()["status"], "Match")

    def test_tracing_flags_and_output_destinations_differ_in_meaning(self):
        self.first[1]["Settings"]["LEONIDA_TRACE_CRITICAL_PATH"] = "0"
        self.first[1]["Settings"]["LEONIDA_DSTORAGE_LOG"] = None
        write_archive(self.a, *self.first)
        self.second[1]["Settings"]["LEONIDA_TRACE_CRITICAL_PATH"] = "0"
        self.assertEqual(self.result()["status"], "Match")
        self.second[1]["Settings"]["LEONIDA_TRACE_CRITICAL_PATH"] = "1"
        self.assertEqual(self.result()["unexpected_differences"], ["RuntimeSettings"])

    def test_capture_sidecar_content_matters_even_at_distinct_run_paths(self):
        write_archive(self.a, *self.first, setting_files={"menu-settings.txt": b"same\n"})
        self.assertEqual(self.result(setting_files={"menu-settings.txt": b"same\n"})["status"], "Match")
        report = self.result(setting_files={"menu-settings.txt": b"different\n"})
        self.assertEqual(report["unexpected_differences"], ["RuntimeSettings"])

    def test_an_active_setting_file_needs_archive_evidence(self):
        self.second[1]["Settings"]["LEONIDA_PSO_PRIORITY"] = f"{self.b.stem}/pso-priority.txt"
        report = self.result()
        self.assertEqual(report["status"], "Incomplete")
        self.assertIn("RuntimeSettings", report["unverified_fields"])

    def test_trace_enablement_and_setting_types_are_compared(self):
        self.first[1]["Settings"]["LEONIDA_TEST_SETTING"] = True
        write_archive(self.a, *self.first)
        self.second[1]["Settings"]["LEONIDA_TEST_SETTING"] = 1
        self.assertEqual(self.result()["unexpected_differences"], ["RuntimeSettings"])

    def test_a_cache_location_and_receipt_state_must_agree(self):
        self.second[1]["Settings"]["LEONIDA_DSTORAGE_TTPF_CACHE"] = "fixture-cache"
        report = self.result("PreparedTtpf")
        self.assertEqual(report["status"], "Incomplete")
        self.assertIn("PreparedTtpf", report["unverified_fields"])
        self.assertNotIn("PreparedTtpf", report["missing_expected_differences"])

    def test_a_missing_fingerprint_does_not_count_as_equal(self):
        for receipt in (self.first[0], self.second[0]):
            del receipt["Inputs"]["PreparedTtpf"]
        write_archive(self.a, *self.first)
        report = self.result()
        self.assertEqual(report["status"], "Incomplete")
        self.assertEqual(report["unverified_fields"], ["PreparedTtpf"])

    def test_the_loaded_pso_library_must_be_one_of_the_staged_identities(self):
        self.second[0]["PsoLibrarySHA256"] = sha(b"unstaged library")
        report = self.result()
        self.assertEqual(report["status"], "Incomplete")
        self.assertIn("PsoLibrary", report["unverified_fields"])

    def test_fingerprints_and_setting_keys_are_compared_without_case_artifacts(self):
        self.second[0]["BuildSHA256"] = self.second[0]["BuildSHA256"].upper()
        self.second[0]["Inputs"]["DecodedDiskCache"]["SHA256"] = self.second[0]["Inputs"]["DecodedDiskCache"]["SHA256"].upper()
        settings = self.second[1]["Settings"]
        settings["leonida_render_scale"] = settings.pop("LEONIDA_RENDER_SCALE")
        self.assertEqual(self.result()["status"], "Match")

    def test_conflicting_setting_spellings_are_incomplete(self):
        self.second[1]["Settings"]["leonida_render_scale"] = "2"
        self.assertIn("RuntimeSettings", self.result()["unverified_fields"])

    def test_completion_cannot_be_inferred_from_zero_or_a_boolean(self):
        receipt = self.second[0]
        receipt["ExitCode"] = False
        code = self.result()["arms"]["B"]
        self.assertIsNone(code["exit_code"])
        self.assertIn("ExitUnverified", code["issues"])
        receipt["ExitCode"] = 0
        receipt["Process"]["ExitCodeVerified"] = "true"
        self.assertEqual(self.result()["status"], "Incomplete")

    def test_windows_child_exit_75_and_early_exit_remain_distinct(self):
        for exit_code, issue in ((75, "DeviceLost"), (0, "TargetWindowNotReached")):
            with self.subTest(exit=exit_code):
                observed = subprocess.run([sys.executable, "-c", f"raise SystemExit({exit_code})"], timeout=10)
                receipt = self.second[0]
                receipt["ExitCode"] = observed.returncode
                receipt["Process"]["ExitCodeHex"] = f"0x{observed.returncode:08X}"
                receipt["Observations"]["TargetWindowReached"] = exit_code != 0
                report = self.result()
                self.assertEqual(report["status"], "Incomplete")
                self.assertEqual(report["arms"]["B"]["exit_code"], exit_code)
                self.assertIn(issue, report["arms"]["B"]["issues"])

    def test_forced_termination_blocks_comparison_even_with_a_zero_exit(self):
        self.second[0]["Process"]["ForcedTermination"] = True
        report = self.result()
        self.assertEqual(report["status"], "Incomplete")
        self.assertIn("ForcedTermination", report["arms"]["B"]["issues"])

    def test_exit_number_and_hex_must_describe_the_same_observation(self):
        for hex_code in ("0x0000004b", "0x887A0005", None):
            with self.subTest(hex_code=hex_code):
                self.second[0]["Process"]["ExitCodeHex"] = hex_code
                report = self.result()
                self.assertEqual(report["status"], "Incomplete")
                self.assertIsNone(report["arms"]["B"]["exit_code"])
                self.assertIn("ExitCodeMismatch", report["arms"]["B"]["issues"])

    def test_device_marker_and_shutdown_order_are_checked_independently(self):
        obs = self.second[0]["Observations"]
        obs["DeviceLostMarker"] = True
        obs["TitleSuspendedUtc"] = "2000-01-01T00:00:15Z"
        report = self.result()
        self.assertEqual(report["status"], "Incomplete")
        self.assertEqual(report["arms"]["B"]["issues"], ["DeviceLost", "ShutdownUnconfirmed"])

    def test_tape_playback_markers_are_required(self):
        self.second[0]["Observations"]["TapeEndMarkers"] = 0
        self.assertIn("TapePlaybackUnverified", self.result()["arms"]["B"]["issues"])

    def test_an_explicit_replay_location_must_name_this_runs_controller_tape(self):
        self.second[1]["Settings"]["LEONIDA_INPUT_REPLAY"] = f"{self.a.stem}/controller-input.tape"
        self.assertIn("ControllerTape", self.result()["unverified_fields"])
        self.second[1]["Settings"]["LEONIDA_INPUT_REPLAY"] = f"{self.b.stem}/controller-input.tape"
        self.second[1]["ReplayCameraTape"] = False
        self.assertIn("ControllerTape", self.result()["unverified_fields"])

    def test_contradictory_digest_aliases_are_incomplete(self):
        for key, field in (("CheckpointSHA256", "Checkpoint"), ("DxilSHA256", "Dxil"),
                           ("ZlibCacheSHA256", "DecodedDiskCache")):
            with self.subTest(key=key):
                self.second = arm("B", self.b.stem)
                self.second[0][key] = "0" * 64
                report = self.result()
                self.assertEqual(report["status"], "Incomplete")
                self.assertIn(field, report["unverified_fields"])

    def test_archive_members_are_bound_to_the_run_and_arm(self):
        for key in ("Arm", "Run", "BaseRevision", "BuildSHA256", "ControllerTapeSHA256"):
            with self.subTest(field=key):
                self.second = arm("B", self.b.stem)
                self.second[0][key] = "A" if key == "Arm" else "0" * (40 if key == "BaseRevision" else 64)
                self.assertIn("ReceiptDoesNotMatchRun", self.result()["arms"]["B"]["issues"])

    def test_archive_checks_tape_content_and_does_not_read_unrelated_payloads(self):
        report = self.result(extra_members={"private-capture.log": b"synthetic extra payload"})
        self.assertEqual(report["status"], "Match")
        report = self.result(corrupt=compare.TAPE)
        self.assertEqual(report["arms"]["B"]["issues"], ["ChecksumMismatch"])

    def test_missing_and_modified_members_are_incomplete(self):
        self.assertEqual(self.result(omit=compare.RECEIPT)["arms"]["B"]["issues"], ["MissingEvidenceMember"])
        self.assertEqual(self.result(corrupt=compare.RECEIPT)["arms"]["B"]["issues"], ["InvalidMetadataSize"])

    def test_duplicate_manifest_rows_or_zip_members_are_ambiguous(self):
        report = self.result(duplicate_index=True)
        self.assertEqual(report["arms"]["B"]["issues"], ["InvalidChecksumIndex"])
        report = self.result(extra_members={"RUN.JSON": b"{}"})
        self.assertEqual(report["arms"]["B"]["issues"], ["AmbiguousMember"])

    def test_duplicate_json_keys_and_nonfinite_values_are_refused(self):
        raw = json.dumps(self.second[0]).encode()
        for value in (b'{"ExitCode":0,' + raw[1:], b'{"float":1e9999,' + raw[1:]):
            with self.subTest(raw=value[:22]):
                report = self.result(raw_receipt=value)
                self.assertEqual(report["arms"]["B"]["issues"], ["InvalidJson"])

    def test_cli_status_exit_and_redaction(self):
        prepared_cache(*self.second)
        write_archive(self.b, *self.second)
        allowed = self.cli("--expect", "PreparedTtpf")
        different = self.cli()
        self.assertEqual((allowed.returncode, different.returncode), (0, 1))
        self.assertEqual(json.loads(allowed.stdout)["status"], "Match")
        self.assertEqual(json.loads(different.stdout)["status"], "Different")
        self.second[0]["Issues"] = ["fixture-note with private/archive copy"]
        write_archive(self.b, *self.second)
        incomplete = self.cli("--expect", "PreparedTtpf")
        self.assertEqual(incomplete.returncode, 2)
        self.assertEqual(json.loads(incomplete.stdout)["status"], "Incomplete")
        for private in (self.a.name, self.b.name, sha(TAPE), "Generated adapter", "1.2.3", "4321", "fixture-note",
                        "fixture default"):
            self.assertNotIn(private, incomplete.stdout)


if __name__ == "__main__":
    unittest.main()
