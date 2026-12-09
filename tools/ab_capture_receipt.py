"""Build a Mandy A/B receipt ZIP from one capture and its supervisor's evidence."""

import argparse
import datetime as dt
import hashlib
import json
import math
import os
from pathlib import Path, PureWindowsPath
import re
import stat
import sys
import tempfile
import zipfile
import zlib

sys.path.insert(0, str(Path(__file__).resolve().parent))
from report_paths import same_report_path


RUN = "run.json"
TAPE = "controller-input.tape"
RECEIPT = "comparison-evidence.json"
INDEX = ".mandy-checksums.tsv"
MAX_METADATA = 1024 * 1024
SETTING_FILES = {
    "LEONIDA_MENU_FILE": "menu-settings.txt",
    "LEONIDA_KEYS_FILE": "input.txt",
    "LEONIDA_RPF_TARGETS": "rpf-targets.tsv",
    "LEONIDA_PSO_PRIORITY": "pso-priority.txt",
    "LEONIDA_PSO_PRELOAD_FILE": "pso-preload.txt",
}
TREE_INPUTS = ("Checkpoint", "CheckpointSettings", "PsoCompanions", "Dxil", "Images",
               "DecodedDiskCache", "PreparedTtpf")
DEVICE_LOSS_CODES = {75, 0x887A0005, -2005270523}
INVALID = object()


def object_fields(value, label):
    if not isinstance(value, dict):
        raise ValueError(f"{label} must be a JSON object")
    return value


def unique_fields(items):
    result = {}
    for key, value in items:
        if key in result:
            raise ValueError("metadata contains a duplicate JSON key")
        result[key] = value
    return result


def invalid_constant(_value):
    raise ValueError("metadata must use finite JSON numbers")


def finite_number(value):
    number = float(value)
    if not math.isfinite(number):
        invalid_constant(value)
    return number


def regular_file(path, label):
    info = path.lstat()
    if (not stat.S_ISREG(info.st_mode)
            or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT):
        raise ValueError(f"{label} must be a regular file")


def load_metadata(path, label):
    regular_file(path, label)
    with path.open("rb") as stream:
        data = stream.read(MAX_METADATA + 1)
    if not data or len(data) > MAX_METADATA:
        raise ValueError(f"{label} has an invalid size")
    try:
        value = json.loads(data.decode("utf-8-sig"), object_pairs_hook=unique_fields,
                           parse_constant=invalid_constant, parse_float=finite_number)
    except (UnicodeError, json.JSONDecodeError, RecursionError):
        raise ValueError(f"{label} contains invalid JSON") from None
    return data, object_fields(value, label)


def digest(value, digits=64):
    if isinstance(value, str) and len(value) == digits and re.fullmatch(r"[a-fA-F0-9]+", value):
        return value.lower()
    return None


def required_digest(mapping, name, digits=64):
    sha = digest(mapping.get(name), digits)
    if sha is None:
        raise ValueError(f"{name} must be a {digits}-digit hexadecimal digest")
    return sha


def bound_name(value, name, run_name):
    if not isinstance(value, str):
        return False
    path = PureWindowsPath(value)
    return path.name.casefold() == name and (len(path.parts) == 1 or path.parent.name == run_name)


def selected_inputs(folder, run, run_name):
    settings = object_fields(run.get("Settings"), "run Settings")
    normalized = {key.upper(): value for key, value in settings.items()}
    if len(settings) != len(normalized):
        raise ValueError("run Settings contains duplicate names")
    if (not bound_name(normalized.get("LEONIDA_INPUT_REPLAY"), TAPE, run_name)
            or run.get("ReplayCameraTape", True) is not True):
        raise ValueError("run Settings does not bind the recorded replay tape to this capture")
    result = {TAPE: folder / TAPE}
    for setting, name in SETTING_FILES.items():
        value = normalized.get(setting)
        if value is None or value == "":
            continue
        if not bound_name(value, name, run_name):
            raise ValueError(f"{setting} does not name this capture's setting file")
        path = folder / name
        if name != "menu-settings.txt" or os.path.lexists(path):
            result[name] = path
    for name, path in result.items():
        regular_file(path, name)
    return normalized, result


def observed_setting_digests(facts, files):
    observed = object_fields(facts.get("SettingFileSHA256", {}), "supervisor setting file digests")
    selected = files.keys() - {TAPE}
    if observed.keys() != selected:
        raise ValueError("supervisor setting file digests must match the included setting files")
    return {name: required_digest(observed, name) for name in sorted(selected)}


def as_utc(value):
    if not isinstance(value, str):
        return None
    try:
        stamp = dt.datetime.fromisoformat(value)
        return stamp.astimezone(dt.timezone.utc) if stamp.utcoffset() is not None else None
    except (ValueError, OverflowError):
        return None


def text(value):
    return value if isinstance(value, str) and value.strip() else None


def flag(value):
    return value if type(value) is bool else None


def count(value):
    return value if type(value) is int and value >= 0 else None


def capture_outcome(raw_process, raw_observations):
    """Derive receipt status from the supervisor's observations of its own child."""
    pid = count(raw_process.get("Id"))
    start = as_utc(raw_process.get("StartUtc"))
    stop = as_utc(raw_process.get("StopRequestedUtc"))
    exit_time = as_utc(raw_process.get("ExitUtc"))
    suspended = as_utc(raw_observations.get("TitleSuspendedUtc"))
    forced = flag(raw_process.get("ForcedTermination"))
    marker = flag(raw_observations.get("DeviceLostMarker"))
    reached = flag(raw_observations.get("TargetWindowReached"))
    opened = count(raw_observations.get("TapeOpenMarkers"))
    finished = count(raw_observations.get("TapeEndMarkers"))
    code = raw_process.get("ExitCode")
    verified = bool(pid and start and exit_time and start <= exit_time
                    and raw_process.get("ExitReadError") is None
                    and type(code) is int and -(1 << 31) <= code < 1 << 32)
    code = code if verified else None
    device_lost = marker is True or code in DEVICE_LOSS_CODES
    shutdown = (verified and code == 0 and forced is False and marker is False
                and stop is not None and suspended is not None and start <= stop <= suspended <= exit_time)
    process = {
        "Id": pid,
        "StartUtc": start.isoformat() if start else None,
        "StopRequestedUtc": stop.isoformat() if stop else None,
        "ExitUtc": exit_time.isoformat() if exit_time else None,
        "ExitCodeVerified": verified,
        "ForcedTermination": forced,
        "ExitReadError": None if verified else "ExitUnverified",
    }
    if verified:
        process["ExitCodeHex"] = f"0x{code & 0xFFFFFFFF:08X}"
    adapters = raw_observations.get("AdapterNames")
    observations = {
        "AdapterNames": adapters if isinstance(adapters, list) and all(text(name) for name in adapters) else [],
        "TapeOpenMarkers": opened,
        "TapeEndMarkers": finished,
        "TitleSuspendedUtc": suspended.isoformat() if suspended else None,
        "TargetWindowReached": reached,
        "DeviceLostMarker": marker,
    }
    issues = [name for failed, name in (
        (not verified, "ExitUnverified"),
        (verified and code != 0, "NonzeroExit"),
        (device_lost, "DeviceLost"),
        (marker is None, "DeviceStateUnverified"),
        (forced is True, "ForcedTermination"),
        (forced is None, "TerminationUnverified"),
        (reached is not True, "TargetWindowNotReached"),
        ((opened, finished) != (1, 1), "TapePlaybackUnverified"),
        (not shutdown, "ShutdownUnconfirmed"),
    ) if failed]
    return code, process, observations, shutdown, issues


def tree_fact(value, required=False):
    if not isinstance(value, dict):
        return None
    state, sha = value.get("State"), value.get("SHA256")
    if digest(sha) and (state == "Present" or not required and state == "Empty"):
        return {"State": state, "SHA256": sha.lower()}
    if not required and state in ("Disabled", "Absent") and sha is None:
        return {"State": state, "SHA256": None}
    return None


def memory_cache_size(value):
    if value is None or count(value) is not None:
        return value
    if isinstance(value, str) and re.fullmatch(r"[0-9]+", value):
        try:
            return int(value)
        except ValueError:
            pass
    return INVALID


def input_facts(raw, loaded):
    result = {key: tree_fact(raw.get(key), key in ("Checkpoint", "CheckpointSettings")) for key in TREE_INPUTS}
    raw_library = raw.get("PsoLibrary")
    library = raw_library if isinstance(raw_library, dict) else {}
    staged = digest(library.get("SHA256"))
    raw_deferred = library.get("DeferredSHA256")
    deferred = digest(raw_deferred)
    result["PsoLibrary"] = {"SHA256": staged, "DeferredSHA256": deferred}
    raw_driver = raw.get("DriverCacheDirectories")
    driver = {key: tree_fact(value) for key, value in raw_driver.items()} if isinstance(raw_driver, dict) else None
    result["DriverCacheDirectories"] = driver
    decoder = raw.get("ZstdDecoderSHA256")
    result["ZstdDecoderSHA256"] = digest(decoder)
    cache_mib = memory_cache_size(raw.get("BcPackMemoryCacheMiB"))
    result["BcPackMemoryCacheMiB"] = None if cache_mib is INVALID else cache_mib
    complete = (all(result[key] is not None for key in TREE_INPUTS)
                and staged is not None and loaded is not None and loaded in (staged, deferred)
                and (raw_deferred is None or deferred is not None)
                and driver is not None and all(value is not None for value in driver.values())
                and "ZstdDecoderSHA256" in raw and (decoder is None or result["ZstdDecoderSHA256"] is not None)
                and "BcPackMemoryCacheMiB" in raw and cache_mib is not INVALID)
    return result, complete


def capture_receipt(run, settings, facts, run_name, tape_sha):
    arm = facts.get("Arm")
    if arm not in ("A", "B"):
        raise ValueError("capture evidence Arm must be A or B")
    if not text(run.get("Mode")):
        raise ValueError("run metadata must record the capture mode")
    if required_digest(run, "ControllerTapeSHA256") != tape_sha:
        raise ValueError("controller tape differs from the recorded SHA-256")
    code, process, observations, shutdown, issues = capture_outcome(
        object_fields(facts.get("Process"), "process evidence"),
        object_fields(facts.get("Observations"), "capture observations"),
    )
    loaded = digest(facts.get("PsoLibrarySHA256"))
    inputs, inputs_complete = input_facts(object_fields(facts.get("Inputs"), "prepared input evidence"), loaded)
    for knob, key in (("LEONIDA_DSTORAGE_DECODED_CACHE", "DecodedDiskCache"),
                      ("LEONIDA_DSTORAGE_TTPF_CACHE", "PreparedTtpf")):
        record = inputs[key]
        if record is not None and bool(settings.get(knob)) != (record["State"] == "Present"):
            inputs_complete = False
    if bool(settings.get("LEONIDA_DSTORAGE_ZSTD_DLL")) != bool(inputs["ZstdDecoderSHA256"]):
        inputs_complete = False
    if memory_cache_size(settings.get("LEONIDA_BCPACK_CACHE_MIB")) != inputs["BcPackMemoryCacheMiB"]:
        inputs_complete = False
    driver = text(facts.get("GraphicsDriver"))
    cache_state = text(facts.get("DriverCacheState"))
    if not inputs_complete or not driver or not cache_state or len(observations["AdapterNames"]) != 1:
        issues.append("InputEvidenceIncomplete")
    return {
        "Schema": "mandy-ab-capture/1", "Run": run_name, "Arm": arm,
        "BaseRevision": required_digest(run, "BaseRevision", 40), "BuildSHA256": required_digest(run, "BuildSHA256"),
        "PlanSHA256": required_digest(facts, "PlanSHA256"), "RunnerSHA256": required_digest(facts, "RunnerSHA256"),
        "ControllerTapeSHA256": tape_sha, "PsoLibrarySHA256": loaded,
        "GraphicsDriver": driver, "DriverCacheState": cache_state, "Inputs": inputs,
        "Process": process, "Observations": observations, "ExitCode": code,
        "ShutdownCompleted": shutdown, "Issues": issues, "Status": "Incomplete" if issues else "Complete",
    }


def stream_checksum(stream, destination=None):
    hashed = hashlib.sha256()
    size = 0
    while block := stream.read(256 * 1024):
        hashed.update(block)
        size += len(block)
        if destination is not None:
            destination.write(block)
    return size, hashed.hexdigest()


def bytes_checksum(data):
    return len(data), hashlib.sha256(data).hexdigest()


def verify_archive(path, members, index):
    with zipfile.ZipFile(path) as archive:
        if sorted(archive.namelist()) != sorted((*members, INDEX)) or archive.read(INDEX) != index:
            raise ValueError("staged ZIP member index differs")
        for name, checksum in members.items():
            with archive.open(name) as stream:
                if stream_checksum(stream) != checksum:
                    raise ValueError("staged ZIP member checksum differs")


def write_capture(folder, facts_path, output):
    if output.suffix.casefold() != ".zip":
        raise ValueError("output must be a ZIP named for the capture")
    folder = folder.resolve()
    run_name = folder.name
    run_path = folder / RUN
    run_bytes, run = load_metadata(run_path, "run metadata")
    _, facts = load_metadata(facts_path, "supervisor evidence")
    if (not run_name or output.stem != run_name or facts.get("Run") != run_name
            or run.get("Run", run_name) != run_name):
        raise ValueError("output and recorded run names must match the capture")
    run_checksum = bytes_checksum(run_bytes)
    if required_digest(facts, "RunSHA256") != run_checksum[1]:
        raise ValueError("run metadata differs from the supervisor's recorded SHA-256")
    settings, files = selected_inputs(folder, run, run_name)
    setting_digests = observed_setting_digests(facts, files)
    if any(same_report_path(output, source) for source in (run_path, facts_path, *files.values())):
        raise ValueError("output aliases a capture input")
    with tempfile.NamedTemporaryFile(dir=output.parent, prefix=".ab-capture-", suffix=".partial",
                                     delete=False) as staged:
        path = Path(staged.name)
    try:
        manifest = {RUN: run_checksum}
        with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            archive.writestr(RUN, run_bytes)
            for name, source in files.items():
                with source.open("rb") as stream, archive.open(name, "w", force_zip64=True) as entry:
                    checksum = stream_checksum(stream, entry)
                if name in setting_digests and checksum[1] != setting_digests[name]:
                    raise ValueError(f"{name} differs from the supervisor's recorded SHA-256")
                manifest[name] = checksum
            tape_size, tape_sha = manifest[TAPE]
            if not tape_size:
                raise ValueError("controller tape is empty")
            receipt = capture_receipt(run, settings, facts, run_name, tape_sha)
            receipt_bytes = (json.dumps(receipt, sort_keys=True, indent=2, allow_nan=False) + "\n").encode("utf-8")
            if len(receipt_bytes) > MAX_METADATA:
                raise ValueError("receipt exceeds the metadata size limit")
            manifest[RECEIPT] = bytes_checksum(receipt_bytes)
            archive.writestr(RECEIPT, receipt_bytes)
            index = "".join(f"{name}\t{size}\t{sha}\n"
                            for name, (size, sha) in sorted(manifest.items())).encode("utf-8")
            archive.writestr(INDEX, index)
        verify_archive(path, manifest, index)
        os.replace(path, output)
    finally:
        path.unlink(missing_ok=True)
    return receipt


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", required=True, type=Path, help="directory with the recorded run and its inputs")
    parser.add_argument("--evidence", required=True, type=Path, help="observations recorded by the capture supervisor")
    parser.add_argument("--output", required=True, type=Path, help="ZIP named for the capture")
    args = parser.parse_args(argv)
    try:
        receipt = write_capture(args.capture, args.evidence, args.output)
    except ValueError as error:
        parser.error(str(error))
    except (OSError, EOFError, zipfile.BadZipFile, zlib.error):
        parser.error("could not read capture inputs or write the verified ZIP")
    print(json.dumps({key: receipt[key] for key in ("Status", "Issues", "ExitCode")}))


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError, OSError):
        pass
    main()
