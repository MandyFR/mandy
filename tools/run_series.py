"""Verify a run-series plan or accept a completed capture ZIP (standard library only)."""

import argparse
from datetime import datetime, timedelta, timezone
import hashlib
import json
import lzma
from pathlib import Path
import re
import stat
import struct
import sys
import tempfile
import zipfile
import zlib

sys.path.insert(0, str(Path(__file__).resolve().parent))  # sibling imports under python -I
from game_gate import archive_digest
from report_paths import find_report_path_collision

MANIFEST = ".mandy-checksums.tsv"
MAX_METADATA = 1024 * 1024
EXCLUSIONS = {"cache/", "cache/images/", "cache/shaders/"}
DIMENSION = r"[1-9][0-9]{0,4}x[1-9][0-9]{0,4}"
ID = r"[a-zA-Z0-9][a-zA-Z0-9-]{0,31}"
SETTINGS = {
    "Output": ("LEONIDA_OUTPUT", DIMENSION),
    "Upscale": ("LEONIDA_UPSCALE", "dlss"),
    "Quality": ("LEONIDA_DLSS_QUALITY", "5"),
    "RenderScale": ("LEONIDA_RENDER_SCALE", r"[0-9]{1,4}(?:\.[0-9]{1,5})?"),
    "TextureDetail": ("LEONIDA_TEXTURE_DETAIL", r"saved|[124]k|auto[24]k|off"),
    "FsrFrameGen": ("LEONIDA_FSR_FRAMEGEN", r"0|off"),
}
MODES = {"ReplayWindow", "ReplayWindowWithCamera"}
REPLAY_MEMBERS = {"comparison-evidence.json", "run.json", "short-stop.json",
                  "controller-input.tape", "stderr.log", "frames.txt"}
CAMERA_HEADER = b"cam1\x20\x12"
CAMERA_BYTES = 32 * 18 * 3


class Invalid(ValueError):
    """A fixed diagnostic code safe to print in a queue journal."""


def require(condition, reason):
    if not condition:
        raise Invalid(reason)


def matches(value, pattern):
    return isinstance(value, str) and re.fullmatch(pattern, value, re.ASCII) is not None


def digest(value, digits=64):
    require(matches(value, fr"[0-9a-fA-F]{{{digits}}}"), "InvalidDigest")
    return value.lower()


def digest_file(path):
    with path.open("rb") as stream:
        return archive_digest(stream)


def object_pairs(pairs):
    record = dict(pairs)
    require(len(record) == len(pairs), "DuplicateJsonKey")
    return record


def record(value):
    require(isinstance(value, dict), "InvalidObject")
    return value


def read_json(data):
    def reject_constant(_value):
        raise Invalid("InvalidJsonNumber")

    return record(json.loads(data.decode("utf-8-sig"), object_pairs_hook=object_pairs,
                             parse_constant=reject_constant))


def canonical(value):
    return (json.dumps(value, sort_keys=True, indent=2, allow_nan=False) + "\n").encode("utf-8")


def step_plan(row):
    row = record(row)
    require(matches(row.get("Id"), ID) and row.get("CaptureArm") in ("A", "B"), "InvalidStep")
    require(row.get("Mode") == "PsoTrial" and row.get("Window") == "DLAA" and row.get("Input") == "Replay"
            and isinstance(row.get("AutoAcceptance"), str) and row["AutoAcceptance"] in MODES
            and type(row.get("Seconds")) is int and row["Seconds"] > 0, "UnsupportedAutoAcceptance")
    settings = dict(record(row.get("Settings")))
    require(matches(settings.get("Output"), DIMENSION) and settings.get("Upscale") == "dlss", "InvalidSettings")
    for key, value in settings.items():
        require(key in SETTINGS and (value is None or matches(value, SETTINGS[key][1])), "InvalidSettings")
    if "FsrFrameGen" in settings:
        require(settings["FsrFrameGen"] in ("off", "0"), "InvalidSettings")
        settings["FsrFrameGen"] = "0"
    if "ExpectedRender" in row:
        expected = record(row["ExpectedRender"])
        supported = {"Internal": settings["Output"], "Output": settings["Output"], "Upscaler": "DLAA",
                     "RT": "Off", "FG": "Off"}
        require(all(key in supported and isinstance(value, str) and value.lower() == supported[key].lower()
                    for key, value in expected.items()), "UnsupportedExpectedRender")
    files = row.get("Files")
    require(isinstance(files, list) and files, "MissingFiles")
    build = digest(row.get("BuildSHA256"))
    runtime = []
    tape = []
    roles = set()
    for item in map(record, files):
        role = item.get("Role")
        require(role in ("Runtime", "Profile", "Save", "Input", "Cache", "Shader")
                and isinstance(item.get("Path"), str) and item["Path"].strip(), "InvalidInputEntry")
        sha = digest(item.get("SHA256"))
        roles.add(role)
        if role == "Runtime":
            runtime.append(sha)
        elif role == "Input":
            tape.append(sha)
    require(runtime == [build] and tape, "MissingRuntimeOrReplayInput")
    for field, default, prepared, role in (("Save", "Fresh", "Prepared", "Save"), ("Cache", "Cold", "Seeded", "Cache"),
                                           ("Shaders", "Stock", "Replacement", "Shader")):
        mode = row.get(field, default)
        require(mode in (default, prepared), "InvalidInputMode")
        require(mode != prepared or role in roles, "MissingPlannedInput")
    return {"Step": row["Id"], "CaptureArm": row["CaptureArm"], "AutoAcceptance": row["AutoAcceptance"],
            "Mode": row["Mode"], "Window": row["Window"], "Seconds": row["Seconds"],
            "Revision": digest(row.get("Revision"), 40),
            "BuildSHA256": build, "Settings": settings}, tape


def load_plan(path, *, check_files=False):
    with path.open("rb") as source:
        data = source.read(MAX_METADATA + 1)
    require(len(data) <= MAX_METADATA, "PlanTooLarge")
    plan = read_json(data)
    require(plan.get("Schema") == "mandy-run-plan/1" and matches(plan.get("Series"), ID)
            and isinstance(plan.get("Runs"), list) and plan["Runs"], "InvalidPlan")
    seen = set()
    digests = {}
    steps = {}
    for row in plan["Runs"]:
        step, tape = step_plan(row)
        key = step["Step"].lower()
        require(key not in seen, "DuplicateStep")
        seen.add(key)
        steps[step["Step"]] = (step, tape)
        if check_files:
            for item in row["Files"]:
                source = (path.parent / item["Path"]).resolve()
                if source not in digests:
                    digests[source] = digest_file(source)
                require(digests[source] == digest(item["SHA256"]), "InputDigestMismatch")
    return plan["Series"], hashlib.sha256(data).hexdigest(), steps


def member_bytes(bundle, name):
    member = bundle.getinfo(name)
    require(member.file_size <= MAX_METADATA, "MetadataTooLarge")
    return bundle.read(member)


def valid_member(name):
    return not any(x in name for x in ('\\', ':', '\x00', '\t', '\n', '\r')) and all(
        part and not part.endswith((".", " ")) for part in name.split("/")
    )


def verify_members(bundle):
    items = bundle.infolist()
    names = {item.filename: item for item in items}
    require(all(item.orig_filename == item.filename and valid_member(item.filename) and not item.is_dir()
                for item in items)
            and len({name.casefold() for name in names}) == len(items), "InvalidArchiveMembers")
    records = {}
    excluded = set()
    for line in member_bytes(bundle, MANIFEST).decode("utf-8").splitlines():
        fields = line.split("\t")
        if len(fields) == 2 and fields[0] == "# excluded":
            require(fields[1] in EXCLUSIONS and fields[1] not in excluded, "InvalidArchiveManifest")
            excluded.add(fields[1])
            continue
        require(len(fields) == 3, "InvalidArchiveManifest")
        name, size, sha = fields
        require(name != MANIFEST and name not in records and name in names
                and matches(size, r"[0-9]{1,19}") and int(size) == names[name].file_size,
                "InvalidArchiveManifest")
        records[name] = digest(sha)
    require(set(names) == {MANIFEST, *records} and
            not any(name.casefold().startswith(tuple(excluded)) for name in records), "ArchiveManifestMismatch")
    for name, sha in records.items():
        with bundle.open(names[name]) as stream:
            require(archive_digest(stream) == sha, "ArchiveMemberDigestMismatch")
    return records


def capture_time(value):
    require(isinstance(value, str) and re.search(r"(?:Z|[+-][0-9]{2}:[0-9]{2})\Z", value),
            "InvalidTimestamp")
    value = datetime.fromisoformat(value.replace("Z", "+00:00"))
    require(value.tzinfo is not None, "InvalidTimestamp")
    return value


def archived_window(bundle, step, receipt):
    window = read_json(member_bytes(bundle, "short-stop.json"))
    require("DlssUtc" not in window, "WrongWindow")
    start, end, closed = (capture_time(window.get(key)) for key in ("DlaaUtc", "EndRequestedUtc", "CloseUtc"))
    process = record(receipt.get("Process"))
    opened, stopped, exited = (capture_time(process.get(key)) for key in ("StartUtc", "StopRequestedUtc", "ExitUtc"))
    require(end - start == timedelta(seconds=step["Seconds"]) and opened <= start <= end <= closed <= stopped <= exited,
            "IncompleteArchivedWindow")
    return start, end, closed


FEATURE = re.compile(r"leonida_gpu::dlss: DLSS: feature made input=\(([0-9]+), ([0-9]+)\)"
                     r" output=\(([0-9]+), ([0-9]+)\).*\bquality=([0-5])\b")
PROBE = re.compile(r"leonida_hle::modules::ffx: upscale probe\b.*\brender=\[([0-9]+), ([0-9]+)\]"
                   r".*\bupscale=\[([0-9]+), ([0-9]+)\]")
FALLBACK = re.compile(r"DLSS: (?:the SDK did not start|no capability parameters|super sampling is not available"
                      r"|no feature for these sizes|an evaluation failed)|upscale dispatch not stretched"
                      r"|hardware DXR 1\.1 RT manager initialized"
                      r"|frame generation: (?:Streamline started|the swap chain is FidelityFX|first frame prepared)")
RT_OFF = "ray-tracing structure builder, which is off"
TAPE_START = "input replay: wait over"
TAPE_END = "input replay: played out, its last readings stay"


def read_probe(bundle, start, end, size):
    feature = False
    rt_off = False
    samples = 0
    replay_start = []
    replay_end = []
    with bundle.open("stderr.log") as stream:
        for raw in stream:
            line = raw.decode("utf-8-sig")
            require(not FALLBACK.search(line), "RuntimeFallback")
            made, probe = FEATURE.search(line), PROBE.search(line)
            if not (made or probe or RT_OFF in line or TAPE_START in line or TAPE_END in line):
                continue
            at = capture_time(line.split(maxsplit=1)[0])
            if not start <= at <= end:
                continue
            if made or probe:
                dims = (made or probe).groups()
                require("x".join(dims[:2]) == size == "x".join(dims[2:4]), "ProbeDimensionsMismatch")
            if made:
                require(made[5] == "5", "WrongUpscaleFeature")
                feature |= at == start
            if probe:
                samples += 1
            rt_off |= RT_OFF in line
            if TAPE_START in line:
                replay_start.append(at)
            if TAPE_END in line:
                replay_end.append(at)
    require(feature and samples and rt_off, "MissingRenderEvidence")
    require(len(replay_start) == len(replay_end) == 1 and replay_start[0] < replay_end[0],
            "IncompleteReplay")
    return samples, replay_start[0], replay_end[0]


def frame_times(bundle, start, end):
    frames = {}
    epoch = datetime(1970, 1, 1, tzinfo=timezone.utc)
    last_frame = last_us = 0
    with bundle.open("frames.txt") as stream:
        for raw in stream:
            match = re.fullmatch(rb"([0-9]{1,20}) ([0-9]{1,16})\r?\n?", raw)
            require(match is not None, "InvalidPresent")
            frame, at_us = (int(value) for value in match.groups())
            require(frame > last_frame and at_us > last_us, "InvalidPresentOrder")
            last_frame, last_us = frame, at_us
            at = epoch + timedelta(microseconds=at_us)
            if start <= at <= end:
                frames[frame] = at
    return frames


def require_bracket(presents, before, after, reason):
    require(any(at < before for at in presents) and any(at > after for at in presents), reason)


def camera_times(bundle, frames):
    with bundle.open("camera.bin") as stream:
        require(stream.read(len(CAMERA_HEADER)) == CAMERA_HEADER, "InvalidCameraSamples")
        while frame := stream.read(8):
            require(len(frame) == 8 and len(stream.read(CAMERA_BYTES)) == CAMERA_BYTES, "InvalidCameraSamples")
            at = frames.get(struct.unpack("<Q", frame)[0])
            if at is not None:
                yield at


def check_effective_settings(meta, planned):
    settings = dict(record(meta.get("Settings")))
    if settings.get("LEONIDA_FSR_FRAMEGEN") == "off":
        settings["LEONIDA_FSR_FRAMEGEN"] = "0"
    require(all(settings.get(SETTINGS[key][0]) == value for key, value in planned.items()), "SettingMismatch")
    require(meta.get("NativeDlaa") is True and meta.get("ReplayCameraTape") is True
            and settings.get("LEONIDA_UPSCALE_PROBE") == "1"
            and settings.get("LEONIDA_FSR_FRAMEGEN") == "0"
            and all(key in settings and settings[key] in (None, "", "0") for key in
                    ("LEONIDA_HW_RT", "LEONIDA_BVH_BUILDER", "LEONIDA_FRAME_GEN")),
            "UnsupportedRuntimeProfile")
    return {key: settings[SETTINGS[key][0]] for key in planned if SETTINGS[key][0] in settings}


def observe(bundle, members, args, series, plan_sha, step, tapes, archive_sha):
    required = REPLAY_MEMBERS
    if step["AutoAcceptance"] == "ReplayWindowWithCamera":
        required = required | {"camera.bin"}
    require(required <= members.keys(), "MissingCaptureEvidence")
    receipt = read_json(member_bytes(bundle, "comparison-evidence.json"))
    meta = read_json(member_bytes(bundle, "run.json"))
    require(receipt.get("Schema") == "mandy-ab-capture/1" and receipt.get("Run") == args.archive.stem
            and receipt.get("Arm") == step["CaptureArm"]
            and digest(receipt.get("PlanSHA256")) == digest(args.capture_plan_sha256)
            and digest(receipt.get("RunnerSHA256")) == digest(args.runner_sha256), "CaptureReceiptMismatch")
    for item in (meta, receipt):
        require(digest(item.get("BaseRevision"), 40) == step["Revision"]
                and digest(item.get("BuildSHA256")) == step["BuildSHA256"], "RuntimeMismatch")
    process = record(receipt.get("Process"))
    observations = record(receipt.get("Observations"))
    require(receipt.get("Status") == "Complete" and receipt.get("ShutdownCompleted") is True
            and type(receipt.get("ExitCode")) is int and receipt["ExitCode"] == 0
            and process.get("ExitCodeVerified") is True and process.get("ForcedTermination") is False
            and observations.get("DeviceLostMarker") is False and observations.get("TargetWindowReached") is True
            and all(type(observations.get(key)) is int and observations[key] == 1 for key in
                    ("TapeOpenMarkers", "TapeEndMarkers")), "IncompleteCapture")
    if "exit.json" in members:
        status = read_json(member_bytes(bundle, "exit.json"))
        require(type(status.get("ExitCode")) is int and status["ExitCode"] == 0
                and status.get("ForcedTermination", False) is False, "ConflictingExitRecord")
    tape = members.get("controller-input.tape")
    require(tape in tapes and all(digest(item.get("ControllerTapeSHA256")) == tape for item in (meta, receipt)),
            "ReplayTapeMismatch")
    require(bundle.getinfo("controller-input.tape").file_size > 0, "EmptyReplayTape")
    require(meta.get("Mode") == step["Mode"], "RuntimeMismatch")
    settings = check_effective_settings(meta, step["Settings"])
    adapters = observations.get("AdapterNames")
    driver = receipt.get("GraphicsDriver")
    require(isinstance(adapters, list) and len(adapters) == 1
            and matches(adapters[0], r"(?:NVIDIA (?:GeForce|RTX|Quadro|TITAN|Tesla)|AMD Radeon|"
                         r"Intel(?:\(R\))? (?:Arc|UHD|Iris|Graphics))(?: [A-Za-z0-9+().-]+)*|WARP")
            and len(adapters[0]) <= 80 and matches(driver, r"[0-9]{1,8}(?:\.[0-9]{1,8}){1,3}"), "InvalidAdapter")
    start, end, closed = archived_window(bundle, step, receipt)
    size = step["Settings"]["Output"]
    samples, replay_start, replay_end = read_probe(bundle, start, end, size)
    frames = frame_times(bundle, start, end)
    require_bracket(frames.values(), replay_start, replay_end, "PresentsDoNotBracketReplay")
    if step["AutoAcceptance"] == "ReplayWindowWithCamera":
        require_bracket(tuple(camera_times(bundle, frames)), replay_start, replay_end, "CameraDoesNotBracketReplay")
    observed = {"Schema": "mandy-run-observation/1", "Series": series, "Step": step["Step"],
                "PlanSHA256": plan_sha, "ArchiveSHA256": archive_sha, "ExitCode": 0, "ForcedTermination": False,
                "AcceptancePassed": True, "MeasuredSeconds": (closed - start).total_seconds(),
                "LaunchSettings": settings,
                "GPU": {"Model": adapters[0], "Driver": driver},
                "Render": {"Internal": size, "Output": size, "Upscaler": "DLAA", "RT": "Off", "FG": "Off"},
                "Evidence": {"Criterion": step["AutoAcceptance"], "UpscaleSamples": samples,
                             "InWindowPresents": len(frames)}}
    return observed


def publish_proof(directory, inputs, files, verify_only):
    for path in (directory, *(directory / name for name in files)):
        try:
            info = path.lstat()
        except FileNotFoundError:
            continue
        reparse_point = getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
        require(not (reparse_point or stat.S_ISLNK(info.st_mode)), "ProofLink")
    require(find_report_path_collision(inputs, [directory / name for name in files]) is None, "ProofPathCollision")
    if not directory.exists() and not verify_only:
        with tempfile.TemporaryDirectory(prefix=".run-proof-", dir=directory.parent) as temp:
            staged = Path(temp) / "proof"
            staged.mkdir()
            for name, data in files.items():
                (staged / name).write_bytes(data)
            staged.rename(directory)
    for name, expected in files.items():
        require((directory / name).read_bytes() == expected, "StoredProofMismatch")


def accept(args):
    series, plan_sha, steps = load_plan(args.plan)
    require(plan_sha == digest(args.plan_sha256), "PlanChangedSincePreflight")
    require(args.step in steps, "UnknownStep")
    step, tapes = steps[args.step]
    with args.archive.open("rb") as stream:
        archive_sha = archive_digest(stream)
        require(archive_sha == digest(args.archive_sha256), "ArchiveDigestMismatch")
        stream.seek(0)
        with zipfile.ZipFile(stream) as bundle:
            members = verify_members(bundle)
            observation = observe(bundle, members, args, series, plan_sha, step, tapes, archive_sha)
        stream.seek(0)
        require(archive_digest(stream) == archive_sha, "ArchiveChangedDuringVerification")
    observed = canonical(observation)
    summary = canonical({"Schema": "mandy-run-summary/1", "Series": series, "Step": step["Step"],
                         "ArchiveSHA256": archive_sha, "ObservationSHA256": hashlib.sha256(observed).hexdigest(),
                         "PlanSHA256": plan_sha, "Revision": step["Revision"], "BuildSHA256": step["BuildSHA256"],
                         "RunMode": step["Mode"], "Window": step["Window"],
                         "ArchiveFiles": len(members), "MeasuredSeconds": observation["MeasuredSeconds"],
                         "LaunchSettings": observation["LaunchSettings"],
                         "ExitCode": 0, "GPU": observation["GPU"], "Render": observation["Render"],
                         "RenderSource": "ArchivedRuntimeProbe", "ExitSource": "AbCaptureReceipt"})
    publish_proof(args.proof_dir, (args.plan, args.archive),
                  {"observed.json": observed, "summary.json": summary}, args.verify_only)
    return {"Step": step["Step"], "ObservationSHA256": hashlib.sha256(observed).hexdigest(),
            "SummarySHA256": hashlib.sha256(summary).hexdigest(), "ArchiveSHA256": archive_sha}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    sub.add_parser("plan").add_argument("plan", type=Path)
    args = sub.add_parser("accept")
    args.add_argument("plan", type=Path)
    args.add_argument("archive", type=Path)
    args.add_argument("proof_dir", type=Path)
    for option in ("step", "plan-sha256", "archive-sha256", "capture-plan-sha256", "runner-sha256"):
        args.add_argument("--" + option, required=True)
    args.add_argument("--verify-only", action="store_true")
    args = parser.parse_args(argv)
    try:
        if args.action == "plan":
            series, sha, steps = load_plan(args.plan, check_files=True)
            result = {"Series": series, "PlanSHA256": sha, "Runs": [step for step, _ in steps.values()]}
        else:
            result = accept(args)
        print(json.dumps(result, allow_nan=False))
        return 0
    except Invalid as error:
        print(str(error), file=sys.stderr)
    except (OSError, ValueError, KeyError, RuntimeError, EOFError, OverflowError, zipfile.BadZipFile,
            zlib.error, lzma.LZMAError):
        print("UnreadableRunEvidence", file=sys.stderr)
    return 2


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError, OSError):
        pass
    sys.exit(main())
