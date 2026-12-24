"""Read each listed port's latest published release or first listed tag.

The input is a JSON list of port names and public repository URLs. The output
is a deterministic JSON review file. Standard library only; run with ``python -I``.
"""

from __future__ import annotations

import argparse
import http.client
import json
import math
import os
import re
import sys
import tempfile
import time
from collections import Counter
from dataclasses import dataclass
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
from pathlib import Path
from typing import Callable, Mapping, Sequence, TextIO
from urllib.error import HTTPError, URLError
from urllib.parse import quote, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

SCHEMA = 1
USER_AGENT = "mandy-dot-tracker-versions/1.0"
MAX_RESPONSE_BYTES = 4 * 1024 * 1024
MAX_RETRIES = 5
RETRY_STATUSES = frozenset({408, 429, 500, 502, 503, 504})
REDIRECT_STATUSES = frozenset({301, 302, 303, 307, 308})
_LABEL_RE = re.compile(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\Z")
_TLD_RE = re.compile(r"[a-z][a-z0-9-]{1,62}\Z")
_SEGMENT_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,99}\Z")
_SHA_RE = re.compile(r"[0-9a-fA-F]{40,64}\Z")
_RESERVED_SUFFIXES = ("localhost", "local", "internal", "home.arpa")


class InputError(Exception):
    """The ports file, existing data file, or output path is unusable."""


class ForgeError(Exception):
    """A repository's public API could not supply a trustworthy version."""

    def __init__(self, message: str, *, status: int | None = None) -> None:
        super().__init__(message)
        self.status = status


class _Transient(Exception):
    def __init__(self, message: str, retry_after: float | None = None) -> None:
        super().__init__(message)
        self.retry_after = retry_after


@dataclass(frozen=True)
class Port:
    name: str
    repository: str
    forge: str
    host: str
    owner: str
    repo: str


def _validate_host(host: str) -> None:
    if not host or len(host) > 253 or host.endswith("."):
        raise InputError("repository URL has an invalid host")
    labels = host.split(".")
    if len(labels) < 2 or not all(_LABEL_RE.fullmatch(label) for label in labels):
        raise InputError("repository URL host must be a DNS name, not an IP address")
    if not _TLD_RE.fullmatch(labels[-1]):
        raise InputError("repository URL host must have a public-looking alphabetic TLD")
    if any(host == suffix or host.endswith("." + suffix) for suffix in _RESERVED_SUFFIXES):
        raise InputError("repository URL host is reserved for local or documentation use")


def normalize_repository(raw: object, forge_hint: object = None) -> tuple[str, str, str, str, str]:
    """Return canonical repository URL, forge, host, owner, and repository name."""
    if not isinstance(raw, str) or not raw or len(raw) > 2048:
        raise InputError("repository must be a non-empty URL string")
    if raw != raw.strip() or "\\" in raw or any(ord(char) <= 32 or ord(char) == 127 for char in raw):
        raise InputError("repository URL must not contain whitespace, control characters, or backslashes")
    if "?" in raw or "#" in raw:
        raise InputError("repository URL must be a repository root without query or fragment")
    try:
        parsed = urlsplit(raw)
    except ValueError:
        raise InputError("repository URL cannot be parsed") from None
    if parsed.scheme != "https" or not parsed.netloc:
        raise InputError("repository URL must use https and include a host")
    if "@" in parsed.netloc or parsed.username is not None or parsed.password is not None:
        raise InputError("repository URL must not contain user information")
    host = (parsed.hostname or "").lower()
    if parsed.netloc.lower() != host:
        raise InputError("repository URL must not include a port, brackets, or user information")
    _validate_host(host)
    path = parsed.path
    if path.endswith("/"):
        path = path[:-1]
    parts = path.split("/")
    if len(parts) != 3 or parts[0] != "" or not parts[1] or not parts[2]:
        raise InputError("repository URL must name exactly one owner and repository")
    owner, repo = parts[1], parts[2]
    if repo.endswith(".git") and len(repo) > 4:
        repo = repo[:-4]
    if not _SEGMENT_RE.fullmatch(owner) or not _SEGMENT_RE.fullmatch(repo):
        raise InputError("owner and repository names may contain only ASCII letters, digits, '.', '_', and '-'")
    if forge_hint is None:
        if host == "github.com":
            forge = "github"
        elif host == "codeberg.org":
            forge = "forgejo"
        else:
            raise InputError("self-hosted forges need \"forge\": \"forgejo\" (or \"gitea\") in the ports file")
    elif forge_hint == "github":
        if host != "github.com":
            raise InputError("\"forge\": \"github\" is supported only for github.com")
        forge = "github"
    elif forge_hint in ("forgejo", "gitea"):
        if host == "github.com":
            raise InputError("github.com repositories must use \"forge\": \"github\" or omit forge")
        forge = "forgejo"
    else:
        raise InputError("forge must be \"github\", \"forgejo\", or \"gitea\"")
    return f"https://{host}/{owner}/{repo}", forge, host, owner, repo


def parse_ports(document: object) -> list[Port]:
    """Validate a decoded ports document and reject ambiguous identities."""
    if not isinstance(document, dict) or set(document) != {"ports"}:
        raise InputError("ports file must be an object with only the key \"ports\"")
    entries = document["ports"]
    if not isinstance(entries, list) or not entries:
        raise InputError("ports file must contain a non-empty \"ports\" array")
    ports: list[Port] = []
    names: set[str] = set()
    repositories: set[str] = set()
    for index, entry in enumerate(entries):
        where = f"ports[{index}]"
        if not isinstance(entry, dict):
            raise InputError(f"{where} must be an object")
        unknown = set(entry) - {"name", "repository", "forge"}
        missing = {"name", "repository"} - set(entry)
        if unknown:
            raise InputError(f"{where} has unknown field(s): {', '.join(sorted(unknown))}")
        if missing:
            raise InputError(f"{where} is missing field(s): {', '.join(sorted(missing))}")
        name = entry["name"]
        if not isinstance(name, str):
            raise InputError(f"{where}.name must be a string")
        if len(name) > 100 or any(ord(char) < 32 or ord(char) == 127 for char in name):
            raise InputError(f"{where}.name must be 1-100 printable characters")
        name = name.strip()
        if not name:
            raise InputError(f"{where}.name must be 1-100 printable characters")
        try:
            repository, forge, host, owner, repo = normalize_repository(entry["repository"], entry.get("forge"))
        except InputError as exc:
            raise InputError(f"{where}: {exc}") from None
        if name.casefold() in names:
            raise InputError(f"{where}.name duplicates another port name: {name}")
        if repository.casefold() in repositories:
            raise InputError(f"{where}.repository duplicates another listed repository: {repository}")
        names.add(name.casefold())
        repositories.add(repository.casefold())
        ports.append(Port(name, repository, forge, host, owner, repo))
    return ports


def load_ports(path: str | os.PathLike[str]) -> list[Port]:
    try:
        raw = Path(path).read_text(encoding="utf-8-sig")
    except (OSError, UnicodeError) as exc:
        raise InputError(f"cannot read ports file {path}: {exc}") from None
    try:
        document = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise InputError(f"invalid JSON in ports file {path}: {exc}") from None
    return parse_ports(document)


def _clean_text(value: object, label: str) -> str:
    if not isinstance(value, str) or not value or len(value) > 255 or value != value.strip():
        raise ForgeError(f"malformed {label}: expected a non-empty trimmed string")
    if any(ord(char) < 32 or ord(char) == 127 for char in value):
        raise ForgeError(f"malformed {label}: contains control characters")
    return value


def _utc_date(value: object, label: str) -> str:
    if not isinstance(value, str) or not value or value != value.strip():
        raise ForgeError(f"malformed {label}: expected an RFC 3339 timestamp")
    text = value[:-1] + "+00:00" if value.endswith(("Z", "z")) else value
    try:
        moment = datetime.fromisoformat(text)
    except ValueError:
        raise ForgeError(f"malformed {label}: invalid timestamp {value!r}") from None
    if moment.tzinfo is None or moment.utcoffset() is None:
        raise ForgeError(f"malformed {label}: timestamp has no UTC offset")
    try:
        return moment.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    except (ValueError, OverflowError, OSError):
        raise ForgeError(f"malformed {label}: timestamp is outside the supported range") from None


class _NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def _header(headers: object, name: str) -> str | None:
    """Read a header from HTTPMessage or a plain mapping, ignoring ASCII case."""
    if headers is None:
        return None
    getter = getattr(headers, "get", None)
    if getter is None:
        return None
    value = getter(name)
    if value is None:
        wanted = name.casefold()
        items = headers.items() if hasattr(headers, "items") else ()
        value = next((item for key, item in items if str(key).casefold() == wanted), None)
    return None if value is None else str(value)


def _retry_after(headers: object) -> float | None:
    if headers is None:
        return None
    raw = _header(headers, "Retry-After")
    if raw is None:
        return None
    raw = raw.strip()
    try:
        seconds = float(raw)
    except ValueError:
        try:
            when = parsedate_to_datetime(raw)
        except (TypeError, ValueError, OverflowError):
            return None
        if when.tzinfo is None:
            when = when.replace(tzinfo=timezone.utc)
        seconds = (when - datetime.now(timezone.utc)).total_seconds()
    return max(0.0, seconds) if math.isfinite(seconds) else None


def _describe_http(status: int, headers: object) -> str:
    if status in REDIRECT_STATUSES:
        return f"HTTP {status}: redirects are not followed"
    if status == 403 and _header(headers, "X-RateLimit-Remaining") == "0":
        reset = _header(headers, "X-RateLimit-Reset")
        suffix = ""
        if reset is not None:
            try:
                suffix = " until " + datetime.fromtimestamp(int(reset), timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
            except (ValueError, OverflowError, OSError):
                pass
        return f"HTTP 403: public API rate limit exhausted{suffix}"
    if status == 429:
        return "HTTP 429: rate limited"
    return f"HTTP {status}"


class ForgeClient:
    """Small public-API GET client with a per-request timeout and bounded retry."""

    def __init__(
        self,
        *,
        opener: object | None = None,
        timeout: float = 10.0,
        retries: int = 2,
        backoff: float = 0.5,
        max_wait: float = 10.0,
        sleep: Callable[[float], None] = time.sleep,
        api_bases: Mapping[str, str] | None = None,
    ) -> None:
        for label, number, allow_zero in (("timeout", timeout, False), ("backoff", backoff, True), ("max_wait", max_wait, True)):
            if isinstance(number, bool) or not isinstance(number, (int, float)) or not math.isfinite(number) or number < 0 or (number == 0 and not allow_zero):
                raise ValueError(f"{label} must be a finite {'non-negative' if allow_zero else 'positive'} number")
        if isinstance(retries, bool) or not isinstance(retries, int) or not 0 <= retries <= MAX_RETRIES:
            raise ValueError(f"retries must be an integer from 0 through {MAX_RETRIES}")
        self.timeout = float(timeout)
        self.retries = retries
        self.backoff = float(backoff)
        self.max_wait = float(max_wait)
        self._sleep = sleep
        self._opener = opener if opener is not None else build_opener(_NoRedirect())
        # Test hook: map a canonical API root to a local mock server. The CLI never sets this.
        self._api_bases = {key.rstrip("/"): value.rstrip("/") for key, value in (api_bases or {}).items()}

    @staticmethod
    def _root(port: Port) -> str:
        return "https://api.github.com" if port.forge == "github" else f"https://{port.host}"

    def get_json(self, port: Port, suffix: str) -> tuple[object, str]:
        """Return decoded JSON and the canonical API URL, retrying transient failures only."""
        api = "" if port.forge == "github" else "/api/v1"
        canonical = self._root(port) + api + suffix
        request_url = self._api_bases.get(self._root(port), self._root(port)) + api + suffix
        attempts = self.retries + 1
        for attempt in range(attempts):
            try:
                return self._get_once(port, request_url), canonical
            except _Transient as exc:
                if attempt + 1 == attempts:
                    raise ForgeError(f"{exc} after {attempts} attempt(s)") from None
                delay = exc.retry_after if exc.retry_after is not None else self.backoff * (2 ** attempt)
                self._sleep(max(0.0, min(delay, self.max_wait)))
        raise AssertionError("retry loop must return or raise")

    def _get_once(self, port: Port, url: str) -> object:
        headers = {
            "User-Agent": USER_AGENT,
            "Accept": "application/vnd.github+json" if port.forge == "github" else "application/json",
        }
        if port.forge == "github":
            headers["X-GitHub-Api-Version"] = "2022-11-28"
        request = Request(url, headers=headers, method="GET")
        try:
            with self._opener.open(request, timeout=self.timeout) as response:
                status = getattr(response, "status", None)
                if status is None:
                    status = response.getcode()
                if status != 200:
                    if status in RETRY_STATUSES:
                        raise _Transient(f"HTTP {status}")
                    raise ForgeError(f"unexpected HTTP {status}")
                raw = response.read(MAX_RESPONSE_BYTES + 1)
        except HTTPError as exc:
            status, response_headers = exc.code, exc.headers
            exc.close()
            retry_after = _retry_after(response_headers)
            primary_limit = status == 403 and _header(response_headers, "X-RateLimit-Remaining") == "0"
            if status in RETRY_STATUSES or (status == 403 and retry_after is not None and not primary_limit):
                raise _Transient(_describe_http(status, response_headers), retry_after) from None
            raise ForgeError(_describe_http(status, response_headers), status=status) from None
        except (URLError, TimeoutError, ConnectionError, http.client.HTTPException) as exc:
            reason = getattr(exc, "reason", exc)
            raise _Transient(f"network error: {reason or type(reason).__name__}") from None
        if len(raw) > MAX_RESPONSE_BYTES:
            raise ForgeError(f"response exceeds {MAX_RESPONSE_BYTES} bytes")
        try:
            return json.loads(raw.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError) as exc:
            raise ForgeError(f"malformed JSON response: {exc}") from None


def _record(port: Port, version: str, kind: str, date: str, date_from: str, source: str) -> dict[str, object]:
    return {
        "name": port.name,
        "repository": port.repository,
        "forge": port.forge,
        "version": version,
        "version_kind": kind,
        "date": date,
        "date_from": date_from,
        "source": source,
    }


def _release_record(port: Port, payload: object, source: str) -> dict[str, object]:
    if not isinstance(payload, dict):
        raise ForgeError("malformed release: expected a JSON object")
    for flag in ("draft", "prerelease"):
        value = payload.get(flag)
        if not isinstance(value, bool):
            raise ForgeError(f"malformed release: {flag} must be present and boolean")
        if value:
            raise ForgeError(f"release endpoint returned a {flag} release")
    version = _clean_text(payload.get("tag_name"), "release tag_name")
    if payload.get("published_at") is not None:
        date = _utc_date(payload["published_at"], "release published_at")
        date_from = "published_at"
    else:
        date = _utc_date(payload.get("created_at"), "release created_at")
        date_from = "created_at"
    return _record(port, version, "release", date, date_from, source)


def read_port(port: Port, client: ForgeClient) -> dict[str, object]:
    """Read one port's version and date. No response other than JSON is consumed."""
    prefix = f"/repos/{quote(port.owner, safe='')}/{quote(port.repo, safe='')}"
    try:
        release, source = client.get_json(port, prefix + "/releases/latest")
    except ForgeError as exc:
        if exc.status != 404:
            raise
        release = None
    if release is not None:
        return _release_record(port, release, source)

    if port.forge == "github":
        tags_suffix = prefix + "/tags?per_page=1"
    else:
        tags_suffix = prefix + "/tags?limit=1"
    try:
        tags, source = client.get_json(port, tags_suffix)
    except ForgeError as exc:
        if exc.status == 404:
            raise ForgeError("repository not found or not public (HTTP 404)", status=404) from None
        raise
    if not isinstance(tags, list):
        raise ForgeError("malformed tag list: expected a JSON array")
    if not tags:
        raise ForgeError("no eligible published release or tag found")
    first = tags[0]
    if not isinstance(first, dict):
        raise ForgeError("malformed tag entry: expected an object")
    version = _clean_text(first.get("name"), "tag name")
    commit = first.get("commit")
    if not isinstance(commit, dict):
        raise ForgeError("malformed tag entry: missing commit object")

    if port.forge == "github":
        sha = commit.get("sha")
        if not isinstance(sha, str) or not _SHA_RE.fullmatch(sha):
            raise ForgeError("malformed tag entry: invalid commit sha")
        payload, _ = client.get_json(port, prefix + f"/commits/{sha.lower()}")
        if not isinstance(payload, dict):
            raise ForgeError("malformed commit response: expected an object")
        details = payload.get("commit")
        committer = details.get("committer") if isinstance(details, dict) else None
        if not isinstance(committer, dict):
            raise ForgeError("malformed commit response: missing committer")
        date = _utc_date(committer.get("date"), "commit.committer.date")
        return _record(port, version, "tag", date, "commit.committer.date", source)

    date = _utc_date(commit.get("created"), "tag.commit.created")
    return _record(port, version, "tag", date, "tag.commit.created", source)


def render_records(records: Sequence[dict[str, object]]) -> str:
    """Serialize the review file without a fetch timestamp, for byte-stable reruns."""
    return json.dumps({"schema": SCHEMA, "ports": list(records)}, ensure_ascii=False, indent=2) + "\n"


def load_existing(path: str | os.PathLike[str]) -> tuple[bytes | None, dict[str, object] | None]:
    path = Path(path)
    try:
        raw = path.read_bytes()
    except FileNotFoundError:
        return None, None
    except OSError as exc:
        raise InputError(f"cannot read existing data {path}: {exc}") from None
    try:
        document = json.loads(raw.decode("utf-8"))
    except (UnicodeError, json.JSONDecodeError) as exc:
        raise InputError(f"existing data {path} is not valid UTF-8 JSON: {exc}") from None
    if (
        not isinstance(document, dict)
        or set(document) != {"schema", "ports"}
        or type(document["schema"]) is not int
        or document["schema"] != SCHEMA
        or not isinstance(document["ports"], list)
    ):
        raise InputError(f"existing data {path} is not schema {SCHEMA}; move it aside to start a new review file")
    seen: set[str] = set()
    for index, record in enumerate(document["ports"]):
        name = record.get("name") if isinstance(record, dict) else None
        if not isinstance(name, str) or not name or name.casefold() in seen:
            raise InputError(f"existing data {path} has a missing, non-string, or duplicate name at ports[{index}]")
        seen.add(name.casefold())
    return raw, document


def diff_records(old_document: dict[str, object] | None, records: Sequence[dict[str, object]]) -> tuple[list[str], list[str]]:
    old_ports = [] if old_document is None else old_document["ports"]
    old_by_name = {record["name"]: record for record in old_ports}
    new_names = {record["name"] for record in records}
    statuses = []
    for record in records:
        previous = old_by_name.get(record["name"])
        statuses.append("added" if previous is None else ("updated" if previous != record else "unchanged"))
    removed = [record["name"] for record in old_ports if record["name"] not in new_names]
    return statuses, removed


def write_atomic(path: str | os.PathLike[str], text: str) -> None:
    """Write UTF-8 with LF beside the target, then replace it in one step."""
    path = Path(path)
    directory = path.parent
    fd, temporary = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp", dir=str(directory))
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(text)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
        temporary = ""
    finally:
        if temporary:
            try:
                os.unlink(temporary)
            except OSError:
                pass


def _same_file(first: str | os.PathLike[str], second: str | os.PathLike[str]) -> bool:
    left = os.path.normcase(str(Path(first).resolve()))
    right = os.path.normcase(str(Path(second).resolve()))
    return left == right


def run(
    ports_path: str | os.PathLike[str],
    data_path: str | os.PathLike[str],
    *,
    dry_run: bool = False,
    client: ForgeClient | None = None,
    out: TextIO | None = None,
    err: TextIO | None = None,
) -> int:
    """Read every port, report every version/date, and write only after all succeed."""
    out = sys.stdout if out is None else out
    err = sys.stderr if err is None else err
    try:
        if _same_file(ports_path, data_path):
            raise InputError("--data must name a different file from --ports")
        ports = load_ports(ports_path)
        old_bytes, old_document = load_existing(data_path)
    except InputError as exc:
        print(f"error: {exc}", file=err)
        return 2

    client = ForgeClient() if client is None else client
    records: list[dict[str, object]] = []
    failures: list[tuple[Port, str]] = []
    for port in ports:
        try:
            records.append(read_port(port, client))
        except ForgeError as exc:
            failures.append((port, str(exc)))
    if failures:
        for port, message in failures:
            print(f"error: {port.name} ({port.repository}): {message}", file=err)
        print(f"No changes written: {len(failures)} of {len(ports)} repositories failed.", file=err)
        return 1

    records.sort(key=lambda record: (str(record["name"]).casefold(), str(record["name"])))
    statuses, removed = diff_records(old_document, records)
    payload = render_records(records)
    changed = old_bytes != payload.encode("utf-8")
    counts = Counter(statuses)
    added, updated = counts["added"], counts["updated"]
    layout_only = changed and old_bytes is not None and not (added or updated or removed)
    for record, status in zip(records, statuses):
        print(f"{record['name']}: {record['version']} ({record['version_kind']}), {record['date']} [{status}]", file=out)
    for name in removed:
        print(f"{name}: [removed]", file=out)

    if dry_run:
        if not changed:
            print(f"Dry run: {len(records)} port(s), no changes; nothing written.", file=out)
        elif layout_only:
            print(f"Dry run: {len(records)} port(s), data layout would be normalized; nothing written.", file=out)
        else:
            print(f"Dry run: {len(records)} port(s), {added} added, {updated} updated, {len(removed)} removed; nothing written.", file=out)
        return 0
    if not changed:
        print(f"No changes: {data_path} is already current.", file=out)
        return 0
    try:
        write_atomic(data_path, payload)
    except OSError as exc:
        print(f"error: cannot write {data_path}: {exc}", file=err)
        return 2
    if layout_only:
        print(f"Normalized layout in {data_path}.", file=out)
    else:
        print(f"Wrote {data_path}: {added} added, {updated} updated, {len(removed)} removed.", file=out)
    return 0


def _positive_float(text: str) -> float:
    try:
        value = float(text)
    except ValueError:
        raise argparse.ArgumentTypeError("expected a number") from None
    if not math.isfinite(value) or value <= 0:
        raise argparse.ArgumentTypeError("expected a finite number greater than zero")
    return value


def _retry_count(text: str) -> int:
    try:
        value = int(text)
    except ValueError:
        raise argparse.ArgumentTypeError("expected an integer") from None
    if not 0 <= value <= MAX_RETRIES:
        raise argparse.ArgumentTypeError(f"expected an integer from 0 through {MAX_RETRIES}")
    return value


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Read each listed port's latest public release, or first listed tag, from its forge API."
    )
    parser.add_argument("--ports", required=True, type=Path, help="JSON file listing port names and repository URLs")
    parser.add_argument("--data", required=True, type=Path, help="review data file to compare with and write")
    parser.add_argument("--dry-run", action="store_true", help="list versions and dates; write nothing")
    parser.add_argument("--timeout", type=_positive_float, default=10.0, help="seconds allowed per HTTP request (default: 10)")
    parser.add_argument("--retries", type=_retry_count, default=2, help=f"transient retries per request, 0-{MAX_RETRIES} (default: 2)")
    args = parser.parse_args(argv)
    return run(args.ports, args.data, dry_run=args.dry_run, client=ForgeClient(timeout=args.timeout, retries=args.retries))


if __name__ == "__main__":
    raise SystemExit(main())
