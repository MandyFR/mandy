"""Attribute descriptor-table draw omissions using recorded submission and Present order."""

import argparse
from collections import Counter, defaultdict, deque
from hashlib import file_digest
import json
from lzma import LZMAError
from pathlib import Path
import re
import sys
from zipfile import BadZipFile, ZipFile
from zlib import error as ZlibError


SCHEMA = "mandy-draw-present/1"
TABLE_REASONS = {"TableFull", "TableApart", "TableShortcut", "TableOther"}
ORDERED = {"submit", "signal", "wait-resolved", "wait-forced", "wait-unmatched", "present"}
OPERATIONS_FILE = re.compile(r"frame-([0-9]+)-ops\.txt")
PREPARATION_FIELDS = ("list", "generation", "preparation")


def integer(value, label, minimum=0):
    if type(value) is not int or value < minimum:
        raise ValueError(f"{label} must be an integer >= {minimum}")
    return value


def identifier(value, label):
    if not isinstance(value, str) or not value:
        raise ValueError(f"{label} must be a nonempty string")
    return value


def prepared_list(row):
    if not isinstance(row, dict):
        raise ValueError("prepared list must be an object")
    return (
        identifier(row["list"], "list"),
        integer(row["generation"], "generation"),
        integer(row["preparation"], "preparation", 1),
    )


def submitted_lists(row):
    lists = row["lists"]
    if not isinstance(lists, list) or not lists:
        raise ValueError("logical submit needs at least one prepared list")
    keys = [prepared_list(item) for item in lists]
    if len(keys) != len(set(keys)):
        raise ValueError("one prepared list occurs twice in the same logical submit")
    return keys


def recovery_preparation(row):
    if any(field in row for field in PREPARATION_FIELDS):
        return prepared_list(row)
    return None


def frame_times(stream):
    frames = {}
    previous_frame, previous_time = -1, -1
    for line_number, line in enumerate(stream, 1):
        if not line.strip():
            continue
        try:
            frame, time = map(int, line.split())
        except ValueError:
            raise ValueError(f"invalid frame timestamp at line {line_number}") from None
        if frame <= previous_frame or time <= previous_time:
            raise ValueError("frames.txt has duplicate or out-of-order entries")
        frames[frame] = time
        previous_frame, previous_time = frame, time
    if not frames:
        raise ValueError("frames.txt has no entries")
    return frames


def unique_fields(pairs):
    result = {}
    for name, value in pairs:
        if name in result:
            raise ValueError("trace record contains a duplicate JSON field")
        result[name] = value
    return result


def checked_boundary(row, event_rows, first_seq, highest_seq, ordered_count):
    if integer(row["lost"], "lost event count"):
        raise ValueError("capture reports dropped trace records")
    if integer(row["rows"], "captured row count") != event_rows:
        raise ValueError("capture row count does not match its boundary")
    last_seq = integer(row["last_seq"], "last sequence")
    if last_seq != highest_seq or last_seq != first_seq + ordered_count - 1:
        raise ValueError("dispatch sequence has a gap, overlap, or missing boundary")
    return {"Kind": row["type"], "FirstSequence": first_seq, "LastSequence": last_seq,
            "EventRows": event_rows}


def bounded_records(stream, allow_unsealed_tail):
    records, sequences = [], set()
    first_seq, highest_seq = None, 0
    checkpoint, end = None, None
    covered_preparations = set()
    partial_line = False

    for line_number, line in enumerate(stream, 1):
        if not line.strip():
            continue
        if end is not None:
            raise ValueError("trace contains records after its end marker")
        try:
            row = json.loads(line, object_pairs_hook=unique_fields)
        except json.JSONDecodeError:
            if allow_unsealed_tail and checkpoint is not None and not line.endswith("\n"):
                partial_line = True
                break
            raise ValueError(f"invalid JSON trace record at line {line_number}") from None
        except RecursionError:
            raise ValueError(f"trace record nesting is too deep at line {line_number}") from None
        if not isinstance(row, dict):
            raise ValueError("trace records must be JSON objects")
        kind = identifier(row.get("type"), "record type")
        if first_seq is None:
            if kind != "capture" or row.get("schema") != SCHEMA:
                raise ValueError("missing a supported capture header")
            first_seq = integer(row["first_seq"], "first sequence", 1)
            highest_seq = first_seq - 1
        elif kind == "end":
            end = checked_boundary(row, len(records), first_seq, highest_seq, len(sequences))
        elif kind == "checkpoint":
            boundary = checked_boundary(row, len(records), first_seq, highest_seq, len(sequences))
            frame = integer(row["frame"], "checkpoint host frame", 1)
            last = records[-1] if records else {}
            if (last.get("type") != "present" or last.get("frame") != frame
                    or last.get("seq") != boundary["LastSequence"]
                    or (checkpoint is not None and checkpoint["EventRows"] == len(records))):
                raise ValueError("checkpoint does not follow its matching Present record")
            # The producer seals the outcomes of every preparation submitted in this prefix.
            first_uncovered = checkpoint["EventRows"] if checkpoint is not None else 0
            for index in range(first_uncovered, len(records)):
                event = records[index]
                if event["type"] == "submit":
                    covered_preparations.update(submitted_lists(event))
            boundary["HostFrame"] = frame
            checkpoint = boundary
        else:
            if kind in {"drop", "slots-recovered"}:
                preparation = prepared_list(row) if kind == "drop" else recovery_preparation(row)
                if preparation in covered_preparations:
                    raise ValueError(f"{kind} record follows a checkpoint covering its preparation")
            if kind in ORDERED:
                seq = integer(row["seq"], "dispatch sequence", first_seq)
                if seq in sequences:
                    raise ValueError("duplicate dispatch sequence")
                sequences.add(seq)
                highest_seq = max(highest_seq, seq)
            records.append(row)

    boundary = end or checkpoint
    if boundary is None:
        raise ValueError("trace has no verified end marker or checkpoint")
    tail = len(records) > boundary["EventRows"] or partial_line
    if tail:
        if not allow_unsealed_tail:
            raise ValueError("unsealed records follow the last checkpoint")
        del records[boundary["EventRows"]:]
    boundary["UnsealedTailDiscarded"] = tail
    return records, boundary


def read_trace(stream, *, allow_unsealed_tail=False):
    rows, boundary = bounded_records(stream, allow_unsealed_tail)
    timeline = []
    draws = defaultdict(list)
    recovered = Counter()
    seen = set()
    for row in rows:
        event = row["type"]
        if event in ORDERED:
            timeline.append(row)
        elif event == "drop":
            key = prepared_list(row)
            ordinal = integer(row["ordinal"], "draw ordinal", 1)
            if (key, ordinal) in seen:
                raise ValueError("a final drop was recorded twice for one prepared list operation")
            seen.add((key, ordinal))
            kind = identifier(row["kind"], "dropped operation kind")
            if kind not in {"Draw", "Dispatch", "Indirect"}:
                raise ValueError("unknown dropped operation kind")
            reason = identifier(row["reason"], "drop reason")
            if kind == "Draw" and reason in TABLE_REASONS:
                draws[key].append((ordinal, reason))
        elif event == "slots-recovered":
            method = identifier(row["method"], "slot recovery method")
            if method not in {"reaped", "waited"}:
                raise ValueError("unknown slot recovery method")
            recovered[method] += 1
        else:
            raise ValueError("unknown trace record type")

    timeline.sort(key=lambda row: row["seq"])
    return timeline, draws, recovered, boundary


def attribute(timeline, draws, recovered, frames):
    # A queue knows how far its work is ordered after submissions of each queue.
    frontiers = defaultdict(dict)
    signals = {}
    pending = defaultdict(deque)
    submitted = set()
    attributed, unresolved = [], []
    waits_without_dependency = Counter()

    def append(destination, reason, items, submission=None, presentation=None):
        for key, ordinal, why in items:
            destination.append({
                "list": key[0], "generation": key[1], "preparation": key[2], "ordinal": ordinal,
                "reason": why, "attribution": reason, "submitSequence": submission,
                "presentSequence": presentation and presentation["seq"],
                "presentToken": presentation and presentation["token"],
                "hostFrame": presentation and presentation["frame"],
                "presentUtcUs": presentation and frames.get(presentation["frame"]),
            })

    present_frames = set()
    for row in timeline:
        kind, seq, queue = row["type"], row["seq"], identifier(row["queue"], "queue")
        frontier = frontiers[queue]
        if kind == "submit":
            keys = submitted_lists(row)
            submitted.update(keys)
            items = [(key, ordinal, why) for key in keys for ordinal, why in draws.get(key, ())]
            if items:
                pending[queue].append((seq, items))
            frontier[queue] = seq
        elif kind == "signal":
            fence = identifier(row["fence"], "fence generation")
            signals[seq] = (fence, integer(row["value"], "signalled value"), frontier.copy())
        elif kind == "wait-resolved":
            fence = identifier(row["fence"], "fence generation")
            value = integer(row["value"], "wait value")
            signal = signals.get(integer(row["signal_seq"], "matched signal sequence", 1))
            if signal is None or signal[0] != fence or signal[1] < value:
                raise ValueError("resolved wait has no matching preceding signal on this fence generation")
            for source, limit in signal[2].items():
                frontier[source] = max(frontier.get(source, 0), limit)
        elif kind in {"wait-forced", "wait-unmatched"}:
            waits_without_dependency[kind] += 1
        elif kind == "present":
            token = integer(row["token"], "title Present token")
            frame = integer(row["frame"], "host frame", 1)
            if frame in present_frames or type(row["accepted"]) is not bool:
                raise ValueError("duplicate host frame or missing Present acceptance status")
            present_frames.add(frame)
            if not row["accepted"]:
                destination, attribution = unresolved, "present-rejected"
            elif token == 0:
                destination, attribution = unresolved, "present-token-missing"
            elif frame not in frames:
                destination, attribution = unresolved, "present-frame-missing"
            else:
                destination, attribution = attributed, "ordered-present"
            for source, limit in frontier.items():
                queue_pending = pending[source]
                while queue_pending and queue_pending[0][0] <= limit:
                    submission, items = queue_pending.popleft()
                    append(destination, attribution, items, submission, row)

    for queue_pending in pending.values():
        for submission, items in queue_pending:
            append(unresolved, "no-ordered-present", items, submission)
    for key, items in draws.items():
        if key not in submitted:
            append(unresolved, "not-submitted", [(key, ordinal, why) for ordinal, why in items])
    return {
        "Status": "Unresolved" if unresolved else "Attributed" if attributed else "NoTableDrawDrops",
        "RecordedTableDrawDrops": sum(map(len, draws.values())),
        "AttributedDrawOmissions": len(attributed),
        "TableDrawOmissionsByReason": dict(sorted(Counter(row["reason"] for row in attributed).items())),
        "UnresolvedCases": dict(sorted(Counter(row["attribution"] for row in unresolved).items())),
        "SlotRecoveries": dict(sorted(recovered.items())),
        "ForcedWaits": waits_without_dependency["wait-forced"],
        "UnmatchedWaits": waits_without_dependency["wait-unmatched"],
        "Attributions": attributed,
        "Unresolved": unresolved,
    }


def analyze_trace(trace, frames, *, allow_unsealed_tail=False):
    timeline, draws, recovered, boundary = read_trace(trace, allow_unsealed_tail=allow_unsealed_tail)
    result = attribute(timeline, draws, recovered, frame_times(frames))
    result["TraceBoundary"] = boundary
    return result


def audit_archive(path):
    operations_files, ordered_files = 0, 0
    markers = Counter()
    phrases = ("table: ring full", "table: free slots apart", "table: shortcut",
               "table: other", "tables without slots at first")
    encoded_phrases = {phrase: phrase.encode("ascii") for phrase in phrases}
    sightings = Counter(dict.fromkeys(phrases, 0))
    with path.open("rb") as stream:
        digest = file_digest(stream, "sha256").hexdigest().upper()
        with ZipFile(stream) as archive:
            for entry in archive.infolist():
                if entry.is_dir():
                    continue
                name = entry.filename.rsplit("/", 1)[-1]
                if match := OPERATIONS_FILE.fullmatch(name):
                    operations_files += 1
                    with archive.open(entry) as operations:
                        count = sum(b"DROPPED" in line for line in operations)
                    if count:
                        markers[match[1]] += count
                elif name == "draw-present.jsonl":
                    ordered_files += 1
                elif name in {"stderr.log", "stdout.log"}:
                    with archive.open(entry) as log:
                        for line in log:
                            for phrase, needle in encoded_phrases.items():
                                sightings[phrase] += line.count(needle)
    return {
        "Status": "OrderedTracePresent" if ordered_files else "NoOrderedTrace",
        "SHA256": digest,
        "OperationsFiles": operations_files,
        "OrderedTraceFiles": ordered_files,
        "RecordingFrameDroppedMarkers": dict(markers),
        "DroppedMarkers": sum(markers.values()),
        "AggregateLogMentions": dict(sightings),
        "AttributedDrawOmissions": None,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--trace", type=Path)
    source.add_argument("--audit-archive", type=Path)
    parser.add_argument("--frames", type=Path)
    parser.add_argument("--allow-unsealed-tail", action="store_true",
                        help="report the verified prefix through the last checkpoint if the capture has an open tail")
    args = parser.parse_args(argv)
    if args.trace and not args.frames:
        parser.error("--trace requires --frames")
    if args.audit_archive and (args.frames or args.allow_unsealed_tail):
        parser.error("--frames and --allow-unsealed-tail apply only to --trace")
    try:
        if args.audit_archive:
            try:
                result = audit_archive(args.audit_archive)
            except (BadZipFile, EOFError, LZMAError, ZlibError, NotImplementedError, RuntimeError):
                parser.error("could not read ZIP archive")
        else:
            with args.trace.open(encoding="utf-8-sig") as trace, args.frames.open(encoding="utf-8-sig") as timing:
                result = analyze_trace(trace, timing, allow_unsealed_tail=args.allow_unsealed_tail)
    except UnicodeError:
        parser.error("trace and frame times must be UTF-8")
    except OSError:
        parser.error("could not read input files")
    except KeyError:
        parser.error("input record is missing a required field")
    except ValueError as error:
        parser.error(str(error))
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(errors="replace")
    main()
