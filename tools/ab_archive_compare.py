"""Compare the recorded inputs and completion evidence of two Mandy A/B ZIPs."""

import argparse
from dataclasses import dataclass, field
import datetime as dt
import hashlib
import io
import json
import math
from pathlib import Path, PureWindowsPath
import sys
import re
import zipfile
import zlib


RECEIPT = "comparison-evidence.json"
RUN = "run.json"
TAPE = "controller-input.tape"
INDEX = ".mandy-checksums.tsv"
MEMBERS = (RECEIPT, RUN, TAPE)
MAX_JSON_SIZE = 1024 * 1024
MISSING = object()

TREE_INPUTS = ("Checkpoint", "CheckpointSettings", "PsoCompanions", "Dxil", "Images",
               "DecodedDiskCache", "PreparedTtpf")
GRAPHICS_OPTIONS = ("Mode", "NativeDlaa", "Dlss1080p", "Borderless", "TextureDetail",
                    "CameraReversalsAt", "StopAfterDlaaSeconds", "StopAfterDlssSeconds")
GRAPHICS_SETTINGS = {
    "LEONIDA_ADAPTER", "LEONIDA_OUTPUT", "LEONIDA_RENDER_SCALE", "LEONIDA_DLSS_QUALITY",
    "LEONIDA_UPSCALE", "LEONIDA_FRAME_GEN", "LEONIDA_FSR_FRAMEGEN", "LEONIDA_FPS_CAP",
}
# Compare these inputs by the receipt's evidence instead of their local locations.
INPUT_LOCATORS = {
    "LEONIDA_CACHE_DIR", "LEONIDA_DATA_DIR", "LEONIDA_INPUT_REPLAY",
    "LEONIDA_DSTORAGE_DECODED_CACHE", "LEONIDA_DSTORAGE_TTPF_CACHE", "LEONIDA_DSTORAGE_ZSTD_DLL",
    "LEONIDA_BCPACK_CACHE_MIB",
}
# These settings select output destinations. Compare enablement for these only.
TRACE_DESTINATIONS = {
    "LEONIDA_FRAME_TIMES", "LEONIDA_PSO_TRACE", "LEONIDA_RPF_TRACE", "LEONIDA_TEXTURE_PASS_TRACE",
    "LEONIDA_TEXTURE_READ_TRACE", "LEONIDA_INPUT_RECORD", "LEONIDA_AUDIO_CAPTURE",
    "LEONIDA_DSTORAGE_LOG", "LEONIDA_TIMELINE", "LEONIDA_CAMERA_SAMPLES", "LEONIDA_SHARED_LIFETIME",
}
SETTING_FILES = {
    "LEONIDA_MENU_FILE": "menu-settings.txt",
    "LEONIDA_KEYS_FILE": "input.txt",
    "LEONIDA_RPF_TARGETS": "rpf-targets.tsv",
    "LEONIDA_PSO_PRIORITY": "pso-priority.txt",
    "LEONIDA_PSO_PRELOAD_FILE": "pso-preload.txt",
}
INPUT_FIELDS = (
    "Revision", "Build", "Runner", "ControllerTape", "PsoLibrary", *TREE_INPUTS, "ZstdDecoder",
    "BcPackMemoryCacheMiB", "Graphics", "RuntimeSettings", "Adapter", "GraphicsDriver",
    "DriverCacheState", "DriverCacheDirectories",
)
STATUS_EXIT = {"Match": 0, "Different": 1, "Incomplete": 2}
ARCHIVE_READ_ERRORS = (OSError, ValueError, RuntimeError, EOFError, zipfile.BadZipFile, zlib.error)
try:
    from lzma import LZMAError
except ImportError:
    pass
else:
    ARCHIVE_READ_ERRORS += (LZMAError,)
TIMELINE_SECONDS = re.compile(r"-?(?:(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:e-?[0-9]+)?|inf(?:inity)?|nan)", re.I)


class InvalidArchive(ValueError):
    """The selected members cannot establish the archived evidence."""


@dataclass
class Arm:
    plan: str | None = None
    run: str | None = None
    inputs: dict = field(default_factory=dict)
    exit_code: int | None = None
    issues: list = field(default_factory=list)

    def report(self):
        return {"complete": not self.issues, "exit_code": self.exit_code, "issues": self.issues,
                "missing_inputs": sorted(name for name, value in self.inputs.items() if value is MISSING)}


def obj(value):
    return value if isinstance(value, dict) else {}


def digest(value, digits=64):
    if isinstance(value, str) and len(value) == digits and re.fullmatch(r"[a-fA-F0-9]+", value):
        return value.lower()
    return MISSING


def integer(value):
    return type(value) is int


def text(value):
    return value.strip() if isinstance(value, str) and value.strip() else MISSING


def optional_digest(mapping, name):
    return None if name in mapping and mapping[name] is None else digest(mapping.get(name))


def unique_fields(items):
    values = dict(items)
    if len(values) != len(items):
        raise InvalidArchive("InvalidJson")
    return values


def finite_number(value):
    number = float(value)
    if not math.isfinite(number):
        raise InvalidArchive("InvalidJson")
    return number


def invalid_constant(_value):
    raise InvalidArchive("InvalidJson")


def selected_entries(bundle):
    entries = {}
    required = {*MEMBERS, INDEX}
    wanted = required | set(SETTING_FILES.values())
    for info in bundle.infolist():
        name = info.filename.casefold()
        if name in wanted:
            if name in entries:
                raise InvalidArchive("AmbiguousMember")
            entries[name] = info
    if required - entries.keys():
        raise InvalidArchive("MissingEvidenceMember")
    return entries


def checksums(bundle, entry, wanted):
    rows = {}
    with io.TextIOWrapper(bundle.open(entry), encoding="utf-8-sig") as file:
        for line in file:
            name, *fields = line.rstrip("\r\n").split("\t")
            name = name.casefold()
            if name not in wanted:
                continue
            if (name in rows or len(fields) != 2 or not re.fullmatch(r"[0-9]+", fields[0])
                    or digest(fields[1]) is MISSING):
                raise InvalidArchive("InvalidChecksumIndex")
            rows[name] = (int(fields[0]), digest(fields[1]))
    if rows.keys() != wanted:
        raise InvalidArchive("InvalidChecksumIndex")
    return rows


def checked_json(bundle, entry, expected):
    size, sha = expected
    if not 0 < size == entry.file_size <= MAX_JSON_SIZE:
        raise InvalidArchive("InvalidMetadataSize")
    data = bundle.read(entry)
    if len(data) != size or hashlib.sha256(data).hexdigest() != sha:
        raise InvalidArchive("ChecksumMismatch")
    data = json.loads(data.decode("utf-8-sig"), object_pairs_hook=unique_fields,
                      parse_float=finite_number, parse_constant=invalid_constant)
    if not isinstance(data, dict):
        raise InvalidArchive("InvalidJson")
    return data


def checked_digest(bundle, entry, expected):
    size, sha = expected
    if size != entry.file_size:
        raise InvalidArchive("ChecksumMismatch")
    hashed = hashlib.sha256()
    count = 0
    with bundle.open(entry) as file:
        while chunk := file.read(256 * 1024):
            count += len(chunk)
            hashed.update(chunk)
    if count != size or hashed.hexdigest() != sha:
        raise InvalidArchive("ChecksumMismatch")
    return sha


def read_archive(path):
    with zipfile.ZipFile(path) as bundle:
        entries = selected_entries(bundle)
        rows = checksums(bundle, entries[INDEX], entries.keys() - {INDEX})
        receipt = checked_json(bundle, entries[RECEIPT], rows[RECEIPT])
        run = checked_json(bundle, entries[RUN], rows[RUN])
        if not rows[TAPE][0]:
            raise InvalidArchive("EmptyControllerTape")
        tape = checked_digest(bundle, entries[TAPE], rows[TAPE])
        setting_files = {name: checked_digest(bundle, entries[name], rows[name])
                         for name in entries.keys() - {INDEX, *MEMBERS}}
    return receipt, run, tape, setting_files


def tree_identity(value, *, required=False):
    record = obj(value)
    state = record.get("State")
    sha = optional_digest(record, "SHA256")
    if state == "Present" and sha not in (MISSING, None):
        return state, sha
    if not required:
        if state in ("Disabled", "Absent") and sha is None:
            return state, None
        if state == "Empty" and sha not in (MISSING, None):
            return state, sha
    return MISSING


def pso_identity(receipt, record):
    loaded = digest(receipt.get("PsoLibrarySHA256"))
    staged = digest(record.get("SHA256"))
    deferred = optional_digest(record, "DeferredSHA256")
    if MISSING in (loaded, staged, deferred) or loaded not in (staged, deferred):
        return MISSING
    return loaded, staged, deferred


def driver_directories(value):
    if not isinstance(value, dict):
        return MISSING
    identities = {name: tree_identity(record) for name, record in value.items()}
    return identities if MISSING not in identities.values() else MISSING


def memory_cache_size(value):
    if value is None:
        return None
    if integer(value) and value >= 0:
        return value
    if isinstance(value, str) and re.fullmatch(r"[0-9]+", value):
        return int(value)
    return MISSING


def setting_file_identity(value, name, run_name, optional):
    if not isinstance(value, str) or not isinstance(run_name, str):
        return MISSING
    path = PureWindowsPath(value)
    if path.name.casefold() != name or (len(path.parts) > 1 and path.parent.name != run_name):
        return MISSING
    return optional.get(name, MISSING)


def inline_timeline_schedule(settings):
    value = settings.get("LEONIDA_TIMELINE")
    if not isinstance(value, str) or settings.get("LEONIDA_TIMELINE_STALL_MS") is not None:
        return None
    parts = value.split(",", 2)
    if len(parts) != 3:
        return None

    # Timed mode treats a numeric prefix as the schedule and permits commas
    # in the filename. A plain path, including a comma-containing one, has
    # no inline schedule. Stall mode uses only a plain path.
    starts = [part.strip() for part in parts[0].split("+")]
    frames = parts[1].strip()
    if not all(TIMELINE_SECONDS.fullmatch(start) for start in starts) or not re.fullmatch(r"\+?[0-9]+", frames):
        return None
    digits = frames.lstrip("+").lstrip("0") or "0"
    if len(digits) > 20 or int(digits) >= 1 << 64:
        return None
    return starts, int(digits)


def settings_evidence(run, inputs, run_name, setting_files):
    if not isinstance(run.get("Settings"), dict) or text(run.get("Mode")) is MISSING:
        return MISSING, MISSING
    settings = {name.upper(): value for name, value in run["Settings"].items()}
    if len(settings) != len(run["Settings"]):
        return MISSING, MISSING

    if (setting_file_identity(settings.get("LEONIDA_INPUT_REPLAY"), TAPE, run_name,
                              {TAPE: inputs["ControllerTape"]}) is MISSING
            or "ReplayCameraTape" in run and run["ReplayCameraTape"] is not True):
        inputs["ControllerTape"] = MISSING

    for knob, fact in (("LEONIDA_DSTORAGE_DECODED_CACHE", "DecodedDiskCache"),
                       ("LEONIDA_DSTORAGE_TTPF_CACHE", "PreparedTtpf")):
        identity = inputs[fact]
        if identity is not MISSING and bool(settings.get(knob)) != (identity[0] == "Present"):
            inputs[fact] = MISSING
    if inputs["ZstdDecoder"] is not MISSING and bool(settings.get("LEONIDA_DSTORAGE_ZSTD_DLL")) != (
            inputs["ZstdDecoder"] is not None):
        inputs["ZstdDecoder"] = MISSING
    if memory_cache_size(settings.get("LEONIDA_BCPACK_CACHE_MIB")) != inputs["BcPackMemoryCacheMiB"]:
        inputs["BcPackMemoryCacheMiB"] = MISSING

    graphics = [{name: run.get(name) for name in GRAPHICS_OPTIONS},
                {name: settings.get(name) for name in GRAPHICS_SETTINGS}]
    runtime = {name: value for name, value in settings.items()
               if name not in INPUT_LOCATORS | GRAPHICS_SETTINGS | TRACE_DESTINATIONS
               and name not in ("TEMP", "TMP") and name not in SETTING_FILES}
    trace_enabled = sorted(name for name in TRACE_DESTINATIONS if settings.get(name))
    timeline_schedule = inline_timeline_schedule(settings)
    if timeline_schedule is not None:
        runtime["LEONIDA_TIMELINE"] = timeline_schedule
    file_inputs = {}
    for key, name in SETTING_FILES.items():
        value = settings.get(key)
        if value is None or value == "":
            continue
        # The launcher gives each fresh run a default menu slot. Its absence
        # can represent defaults, while any archived menu is compared by content.
        optional = ({"menu-settings.txt": None} | setting_files) if key == "LEONIDA_MENU_FILE" else setting_files
        identity = setting_file_identity(value, name, run_name, optional)
        if identity is MISSING:
            return json.dumps(graphics, sort_keys=True), MISSING
        file_inputs[key] = identity
    return (json.dumps(graphics, sort_keys=True),
            json.dumps([runtime, trace_enabled, file_inputs], sort_keys=True))


def input_evidence(receipt, run, tape, setting_files):
    source = obj(receipt.get("Inputs"))
    adapters = obj(receipt.get("Observations")).get("AdapterNames")
    fields = {
        "Revision": digest(receipt.get("BaseRevision"), 40),
        "Build": digest(receipt.get("BuildSHA256")),
        "Runner": digest(receipt.get("RunnerSHA256")),
        "ControllerTape": tape,
        "PsoLibrary": pso_identity(receipt, obj(source.get("PsoLibrary"))),
        "ZstdDecoder": optional_digest(source, "ZstdDecoderSHA256"),
        "BcPackMemoryCacheMiB": (memory_cache_size(source["BcPackMemoryCacheMiB"])
                                 if "BcPackMemoryCacheMiB" in source else MISSING),
        "Adapter": text(adapters[0]) if isinstance(adapters, list) and len(adapters) == 1 else MISSING,
        "GraphicsDriver": text(receipt.get("GraphicsDriver")),
        "DriverCacheState": text(receipt.get("DriverCacheState")),
        "DriverCacheDirectories": driver_directories(source.get("DriverCacheDirectories")),
    }
    for key in TREE_INPUTS:
        fields[key] = tree_identity(source.get(key), required=key in ("Checkpoint", "CheckpointSettings"))
    for name, alias in (("Checkpoint", "CheckpointSHA256"), ("Dxil", "DxilSHA256"),
                        ("DecodedDiskCache", "ZlibCacheSHA256")):
        if alias not in receipt or (alias == "ZlibCacheSHA256" and receipt[alias] is None):
            continue
        if fields[name] is not MISSING and optional_digest(receipt, alias) != fields[name][1]:
            fields[name] = MISSING
    fields["Graphics"], fields["RuntimeSettings"] = settings_evidence(
        run, fields, receipt.get("Run"), setting_files
    )
    return fields


def as_utc(value):
    if not isinstance(value, str):
        return None
    try:
        time = dt.datetime.fromisoformat(value.removesuffix("Z") + "+00:00" if value.endswith("Z") else value)
        return time.astimezone(dt.timezone.utc) if time.utcoffset() is not None else None
    except (ValueError, OverflowError):
        return None


def completion(receipt):
    process = obj(receipt.get("Process"))
    observations = obj(receipt.get("Observations"))
    code = receipt.get("ExitCode")
    verified = (process.get("ExitCodeVerified") is True and integer(process.get("Id")) and process["Id"] > 0
                and process.get("ExitReadError") is None)
    if not (verified and integer(code) and -(1 << 31) <= code < 1 << 32):
        code = None
    issues = []
    if code is not None and "ExitCodeHex" in process:
        rendered = process["ExitCodeHex"]
        if (not isinstance(rendered, str) or not re.fullmatch(r"0x[0-9a-f]{8}", rendered, re.IGNORECASE)
                or int(rendered, 16) != (code & 0xFFFFFFFF)):
            issues.append("ExitCodeMismatch")
            code = None
    if receipt.get("Status") != "Complete" or receipt.get("Issues") != []:
        issues.append("CaptureIncomplete")
    if code is None:
        issues.append("ExitUnverified")
    elif code != 0:
        issues.append("NonzeroExit")
    if code in (75, 0x887A0005, -2005270523) or observations.get("DeviceLostMarker") is True:
        issues.append("DeviceLost")
    elif observations.get("DeviceLostMarker") is not False:
        issues.append("DeviceStateUnverified")
    if process.get("ForcedTermination") is True:
        issues.append("ForcedTermination")
    elif process.get("ForcedTermination") is not False:
        issues.append("TerminationUnverified")
    if observations.get("TargetWindowReached") is not True:
        issues.append("TargetWindowNotReached")
    tape_counts = [observations.get(name) for name in ("TapeOpenMarkers", "TapeEndMarkers")]
    if not all(integer(value) and value == 1 for value in tape_counts):
        issues.append("TapePlaybackUnverified")
    times = [as_utc(value) for value in (process.get("StartUtc"), process.get("StopRequestedUtc"),
                                        observations.get("TitleSuspendedUtc"), process.get("ExitUtc"))]
    if (receipt.get("ShutdownCompleted") is not True or None in times
            or not all(a <= b for a, b in zip(times, times[1:]))):
        issues.append("ShutdownUnconfirmed")
    return code, issues


def read_arm(path, label):
    try:
        receipt, run, tape, setting_files = read_archive(path)
        fields = input_evidence(receipt, run, tape, setting_files)
        code, issues = completion(receipt)
    except InvalidArchive as exc:
        return Arm(issues=[str(exc)])
    except ARCHIVE_READ_ERRORS:
        return Arm(issues=["UnreadableEvidence"])

    plan = digest(receipt.get("PlanSHA256"))
    if plan is MISSING:
        issues.append("PlanUnverified")
    run_name = receipt.get("Run")
    if (receipt.get("Schema") != "mandy-ab-capture/1" or receipt.get("Arm") != label
            or run_name != path.stem
            or fields["Build"] is MISSING or fields["Build"] != digest(run.get("BuildSHA256"))
            or fields["Revision"] is MISSING or fields["Revision"] != digest(run.get("BaseRevision"), 40)
            or tape != digest(receipt.get("ControllerTapeSHA256")) or tape != digest(run.get("ControllerTapeSHA256"))):
        issues.append("ReceiptDoesNotMatchRun")
    if MISSING in fields.values():
        issues.append("InputEvidenceIncomplete")
    return Arm(plan if plan is not MISSING else None, run_name if isinstance(run_name, str) else None,
               fields, code, issues)


def compare(first, second, expected):
    a, b = read_arm(first, "A"), read_arm(second, "B")
    comparable = {key for key in INPUT_FIELDS if a.inputs.get(key, MISSING) is not MISSING
                  and b.inputs.get(key, MISSING) is not MISSING}
    different = {key for key in comparable if a.inputs[key] != b.inputs[key]}
    unexpected = different - expected
    unchanged = (expected & comparable) - different
    same_plan = a.plan == b.plan if a.plan is not None and b.plan is not None else None
    same_run = a.run is not None and a.run == b.run

    if a.issues or b.issues or same_run:
        status = "Incomplete"
    elif not same_plan or unexpected or unchanged:
        status = "Different"
    else:
        status = "Match"
    return {"schema": "mandy-ab-archive-comparison/1", "status": status, "same_plan": same_plan,
            "same_run": same_run, "differences": sorted(different), "unexpected_differences": sorted(unexpected),
            "missing_expected_differences": sorted(unchanged),
            "unverified_fields": sorted(set(INPUT_FIELDS) - comparable), "arms": {"A": a.report(), "B": b.report()}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive_a", type=Path, help="ZIP for arm A")
    parser.add_argument("archive_b", type=Path, help="ZIP for arm B")
    parser.add_argument("--expect", action="append", choices=INPUT_FIELDS, default=[],
                        help="input that must differ (repeat for additional fields)")
    args = parser.parse_args()
    report = compare(args.archive_a, args.archive_b, set(args.expect))
    print(json.dumps(report, indent=2))
    return STATUS_EXIT[report["status"]]


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError, OSError):
        pass
    raise SystemExit(main())
