"""Offline tests for the DOT port-version reader. No external network is used."""

from __future__ import annotations

import contextlib
import io
import json
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest import mock
from urllib.error import HTTPError, URLError
from urllib.request import Request

TOOL_DIR = Path(__file__).resolve().parents[1]
SCRIPT = TOOL_DIR / "port_versions.py"
sys.path.insert(0, str(TOOL_DIR))
import port_versions as pv  # noqa: E402

ALPHA = "https://github.com/example/alpha"
BRAVO = "https://codeberg.org/example/bravo"
CHARLIE = "https://forge.example.test/example/charlie"
SHA = "a" * 40


class FakeResponse:
    def __init__(self, payload: object, status: int = 200) -> None:
        self.status = status
        self.body = payload if isinstance(payload, bytes) else json.dumps(payload).encode("utf-8")

    def read(self, limit: int = -1) -> bytes:
        return self.body if limit < 0 else self.body[:limit]

    def getcode(self) -> int:
        return self.status

    def __enter__(self) -> "FakeResponse":
        return self

    def __exit__(self, *args: object) -> None:
        return None


class FakeOpener:
    """Each route is a list of response objects; HTTPError and URLError are raised as given."""

    def __init__(self, routes: dict[str, list[object]]) -> None:
        self.routes = routes
        self.calls: list[tuple[str, str, dict[str, str], float]] = []

    def open(self, request: Request, timeout: float | None = None) -> FakeResponse:
        url = request.full_url
        self.calls.append((request.get_method(), url, dict(request.header_items()), timeout))
        if not self.routes.get(url):
            raise AssertionError(f"unexpected request: {url}")
        reply = self.routes[url].pop(0)
        if isinstance(reply, BaseException):
            raise reply
        return reply


def http_error(url: str, status: int, headers: dict[str, str] | None = None) -> HTTPError:
    return HTTPError(url, status, "fixture error", headers or {}, None)


class ClientTests(unittest.TestCase):
    def setUp(self) -> None:
        self.sleeps: list[float] = []

    def client(self, opener: FakeOpener, **options: object) -> pv.ForgeClient:
        return pv.ForgeClient(opener=opener, sleep=self.sleeps.append, **options)

    def port(self, url: str = ALPHA, **extra: object) -> pv.Port:
        repository, forge, host, owner, repo = pv.normalize_repository(url, extra.get("forge"))
        return pv.Port(extra.get("name", "fixture"), repository, forge, host, owner, repo)

    def test_github_release_date_and_request_headers(self) -> None:
        api = "https://api.github.com/repos/example/alpha/releases/latest"
        opener = FakeOpener({api: [FakeResponse({"tag_name": "v1.10.0", "draft": False, "prerelease": False, "published_at": "2026-03-02T01:02:03+02:00", "created_at": "2026-03-01T00:00:00Z"})]})
        record = pv.read_port(self.port(), self.client(opener, timeout=3.5))
        self.assertEqual(record, {"name": "fixture", "repository": ALPHA, "forge": "github", "version": "v1.10.0", "version_kind": "release", "date": "2026-03-01T23:02:03Z", "date_from": "published_at", "source": api})
        method, _, headers, timeout = opener.calls[0]
        self.assertEqual(method, "GET")
        self.assertEqual(timeout, 3.5)
        self.assertEqual(headers["User-agent"], pv.USER_AGENT)
        self.assertEqual(headers["Accept"], "application/vnd.github+json")
        self.assertEqual(headers["X-github-api-version"], "2022-11-28")
        self.assertEqual(self.sleeps, [])

    def test_forgejo_release_uses_created_when_no_publish_time(self) -> None:
        api = "https://forge.example.test/api/v1/repos/example/charlie/releases/latest"
        opener = FakeOpener({api: [FakeResponse({"tag_name": "1.2.0", "draft": False, "prerelease": False, "created_at": "2026-02-03T04:05:06+01:00", "published_at": None})]})
        record = pv.read_port(self.port(CHARLIE, forge="forgejo"), self.client(opener))
        self.assertEqual((record["version_kind"], record["date"], record["date_from"], record["source"]), ("release", "2026-02-03T03:05:06Z", "created_at", api))
        self.assertEqual(opener.calls[0][2]["Accept"], "application/json")

    def test_forgejo_published_date_preferred(self) -> None:
        api = "https://codeberg.org/api/v1/repos/example/bravo/releases/latest"
        opener = FakeOpener({api: [FakeResponse({"tag_name": "v0.8", "draft": False, "prerelease": False, "created_at": "2026-01-01T00:00:00Z", "published_at": "2026-01-02T00:00:00Z"})]})
        record = pv.read_port(self.port(BRAVO), self.client(opener))
        self.assertEqual((record["forge"], record["date"], record["date_from"]), ("forgejo", "2026-01-02T00:00:00Z", "published_at"))

    def test_github_tag_falls_back_after_release_404_and_resolves_commit_date(self) -> None:
        root = "https://api.github.com/repos/example/alpha"
        tags, commit = root + "/tags?per_page=1", root + f"/commits/{SHA}"
        opener = FakeOpener({
            root + "/releases/latest": [http_error(root + "/releases/latest", 404)],
            tags: [FakeResponse([{"name": "nightly-2026-02-01", "commit": {"sha": SHA.upper(), "url": "ignored"}}])],
            commit: [FakeResponse({"commit": {"committer": {"date": "2026-02-01T10:00:00-05:00"}, "author": {"date": "2020-01-01T00:00:00Z"}}})],
        })
        record = pv.read_port(self.port(), self.client(opener))
        self.assertEqual((record["version"], record["version_kind"], record["date"], record["date_from"]), ("nightly-2026-02-01", "tag", "2026-02-01T15:00:00Z", "commit.committer.date"))
        self.assertEqual([call[1] for call in opener.calls], [root + "/releases/latest", tags, commit])
        self.assertNotIn("ignored", json.dumps(record))

    def test_forgejo_tag_uses_commit_created_without_another_request(self) -> None:
        root = "https://codeberg.org/api/v1/repos/example/bravo"
        tags = root + "/tags?limit=1"
        opener = FakeOpener({
            root + "/releases/latest": [http_error(root + "/releases/latest", 404)],
            tags: [FakeResponse([{"name": "z-release", "commit": {"created": "2026-02-04T12:34:56+01:00", "sha": SHA}}])],
        })
        record = pv.read_port(self.port(BRAVO), self.client(opener))
        self.assertEqual((record["version"], record["version_kind"], record["date"], record["date_from"], record["source"]), ("z-release", "tag", "2026-02-04T11:34:56Z", "tag.commit.created", tags))
        self.assertEqual(len(opener.calls), 2)

    def test_empty_tag_list_is_not_a_version(self) -> None:
        root = "https://codeberg.org/api/v1/repos/example/bravo"
        opener = FakeOpener({root + "/releases/latest": [http_error("", 404)], root + "/tags?limit=1": [FakeResponse([])]})
        with self.assertRaisesRegex(pv.ForgeError, "no eligible"):
            pv.read_port(self.port(BRAVO), self.client(opener))

    def test_missing_repository_on_tag_lookup_is_reported(self) -> None:
        root = "https://codeberg.org/api/v1/repos/example/bravo"
        opener = FakeOpener({root + "/releases/latest": [http_error("", 404)], root + "/tags?limit=1": [http_error("", 404)]})
        with self.assertRaisesRegex(pv.ForgeError, "not found or not public") as caught:
            pv.read_port(self.port(BRAVO), self.client(opener))
        self.assertEqual(caught.exception.status, 404)
        self.assertEqual(len(opener.calls), 2)

    def test_release_404_does_not_mask_other_failures(self) -> None:
        url = "https://api.github.com/repos/example/alpha/releases/latest"
        for status in (400, 401, 403, 422):
            with self.subTest(status=status):
                opener = FakeOpener({url: [http_error(url, status)]})
                with self.assertRaises(pv.ForgeError) as caught:
                    pv.read_port(self.port(), self.client(opener))
                self.assertEqual(caught.exception.status, status)
                self.assertEqual(len(opener.calls), 1)

    def test_malformed_release_and_tag_payloads_fail_closed(self) -> None:
        gh = "https://api.github.com/repos/example/alpha"
        gj = "https://codeberg.org/api/v1/repos/example/bravo"
        releases = [{}, {"tag_name": "v1", "draft": True, "prerelease": False}, {"tag_name": "v1", "draft": False, "prerelease": True},
                    {"tag_name": "", "draft": False, "prerelease": False}, {"tag_name": "v1", "draft": False, "prerelease": False, "published_at": "2026-01-01"},
                    {"tag_name": "v1", "draft": False, "prerelease": False, "published_at": "2026-02-30T00:00:00Z"},
                    {"tag_name": "v1", "draft": "false", "prerelease": False}, {"tag_name": "v1", "draft": False}, {"tag_name": "v1\n", "draft": False, "prerelease": False},
                    {"tag_name": "v1", "draft": False, "prerelease": False, "published_at": "0001-01-01T00:00:00+05:00"}, []]
        for payload in releases:
            with self.subTest(payload=payload):
                opener = FakeOpener({gh + "/releases/latest": [FakeResponse(payload)]})
                with self.assertRaises(pv.ForgeError):
                    pv.read_port(self.port(), self.client(opener))
        tags = [[], {}, [{"name": "", "commit": {"created": "2026-01-01T00:00:00Z"}}],
                [{"name": "v1", "commit": None}], [{"name": "v1", "commit": {"created": "not-a-date"}}],
                [{"name": "v1", "commit": {"created": "2026-01-01T00:00:00"}}], ["v1"], [{"name": "v1", "commit": {"sha": "bad"}}]]
        for payload in tags:
            with self.subTest(payload=payload):
                opener = FakeOpener({gj + "/releases/latest": [http_error("", 404)], gj + "/tags?limit=1": [FakeResponse(payload)]})
                with self.assertRaises(pv.ForgeError):
                    pv.read_port(self.port(BRAVO), self.client(opener))

    def test_malformed_json_utf8_and_oversized_response(self) -> None:
        url = "https://api.github.com/repos/example/alpha/releases/latest"
        for body in (b"{not json", b"\xff\xfe", b"[]\n", b" " * 20, b"[" + b" " * pv.MAX_RESPONSE_BYTES + b"]"):
            with self.subTest(size=len(body)):
                opener = FakeOpener({url: [FakeResponse(body)]})
                with self.assertRaises(pv.ForgeError):
                    pv.read_port(self.port(), self.client(opener))
                self.assertEqual(len(opener.calls), 1)

    def test_transient_errors_retry_and_then_succeed(self) -> None:
        url = "https://api.github.com/repos/example/alpha/releases/latest"
        release = {"tag_name": "v2", "draft": False, "prerelease": False, "published_at": "2026-01-01T00:00:00Z"}
        for status in (408, 429, 500, 502, 503, 504):
            with self.subTest(status=status):
                self.sleeps.clear()
                opener = FakeOpener({url: [http_error(url, status), http_error(url, status), FakeResponse(release)]})
                record = pv.read_port(self.port(), self.client(opener, backoff=0.25, retries=2))
                self.assertEqual(record["version"], "v2")
                self.assertEqual(self.sleeps, [0.25, 0.5])
                self.assertEqual(len(opener.calls), 3)

    def test_network_failures_and_success_response_with_wrong_status_are_retried(self) -> None:
        url = "https://api.github.com/repos/example/alpha/releases/latest"
        release = {"tag_name": "v2", "draft": False, "prerelease": False, "published_at": "2026-01-01T00:00:00Z"}
        for errors in ([URLError("fixture offline")], [TimeoutError("fixture timeout")], [FakeResponse(b"{}", status=500)], [FakeResponse(b"{}", status=502)]):
            with self.subTest(errors=errors):
                self.sleeps.clear()
                opener = FakeOpener({url: list(errors) * 3})
                with self.assertRaises(pv.ForgeError):
                    pv.read_port(self.port(), self.client(opener, retries=2))
                self.assertEqual(len(opener.calls), 3)
        opener = FakeOpener({url: [FakeResponse(release, status=204)]})
        with self.assertRaisesRegex(pv.ForgeError, "unexpected HTTP 204"):
            pv.read_port(self.port(), self.client(opener, retries=2))
        self.assertEqual(len(opener.calls), 1)

    def test_retries_are_bounded_and_retry_after_is_capped(self) -> None:
        url = "https://api.github.com/repos/example/alpha/releases/latest"
        opener = FakeOpener({url: [http_error(url, 429, {"Retry-After": "120"})] * 6})
        with self.assertRaisesRegex(pv.ForgeError, r"HTTP 429: rate limited after 6 attempt"):
            pv.read_port(self.port(), self.client(opener, retries=5, max_wait=7.5, backoff=100))
        self.assertEqual(len(opener.calls), 6)
        self.assertEqual(self.sleeps, [7.5] * 5)
        self.sleeps.clear()
        opener = FakeOpener({url: [http_error(url, 503)]})
        with self.assertRaisesRegex(pv.ForgeError, "after 1 attempt"):
            pv.read_port(self.port(), self.client(opener, retries=0))
        self.assertEqual(len(opener.calls), 1)
        self.assertEqual(self.sleeps, [])

    def test_retry_after_zero_and_http_date_and_malformed_values(self) -> None:
        url = "https://api.github.com/repos/example/alpha/releases/latest"
        for value, expected in (("0", 0.0), ("-5", 0.0), ("soon", 0.5), ("1e999", 0.5), ("Wed, 21 Oct 2015 07:28:00 GMT", 0.0)):
            with self.subTest(value=value):
                self.sleeps.clear()
                opener = FakeOpener({url: [http_error(url, 503, {"Retry-After": value}), http_error(url, 503)]})
                with self.assertRaises(pv.ForgeError):
                    pv.read_port(self.port(), self.client(opener, retries=1, backoff=0.5))
                self.assertEqual(self.sleeps, [expected])

    def test_non_retryable_client_errors_do_not_retry(self) -> None:
        url = "https://api.github.com/repos/example/alpha/releases/latest"
        for status, headers in ((400, {}), (401, {}), (403, {}), (403, {"X-RateLimit-Remaining": "0", "X-RateLimit-Reset": "1798156534"}), (422, {})):
            with self.subTest(status=status, headers=headers):
                opener = FakeOpener({url: [http_error(url, status, headers)]})
                with self.assertRaises(pv.ForgeError) as caught:
                    pv.read_port(self.port(), self.client(opener, retries=3))
                self.assertEqual(len(opener.calls), 1)
                self.assertEqual(caught.exception.status, status)
                if headers.get("X-RateLimit-Remaining") == "0":
                    self.assertIn("public API rate limit exhausted until 2026-12-24T23:55:34Z", str(caught.exception))

    def test_secondary_rate_limit_403_with_retry_after_is_retried(self) -> None:
        url = "https://api.github.com/repos/example/alpha/releases/latest"
        opener = FakeOpener({url: [http_error(url, 403, {"Retry-After": "3"}), FakeResponse({"tag_name": "v1", "draft": False, "prerelease": False, "published_at": "2026-01-01T00:00:00Z"})]})
        record = pv.read_port(self.port(), self.client(opener, retries=1))
        self.assertEqual((record["version"], len(opener.calls), self.sleeps), ("v1", 2, [3.0]))

    def test_redirect_is_never_followed_or_retried(self) -> None:
        url = "https://api.github.com/repos/example/alpha/releases/latest"
        for status in pv.REDIRECT_STATUSES:
            with self.subTest(status=status):
                opener = FakeOpener({url: [http_error(url, status, {"Location": "https://example.test/elsewhere"})]})
                with self.assertRaisesRegex(pv.ForgeError, "redirects are not followed"):
                    pv.read_port(self.port(), self.client(opener, retries=3))
                self.assertEqual(len(opener.calls), 1)

    def test_later_commit_lookup_retries_only_that_request(self) -> None:
        root = "https://api.github.com/repos/example/alpha"
        tags, commit = root + "/tags?per_page=1", root + f"/commits/{SHA}"
        opener = FakeOpener({root + "/releases/latest": [http_error("", 404)], tags: [FakeResponse([{"name": "v1", "commit": {"sha": SHA}}])],
                             commit: [URLError("fixture reset"), FakeResponse({"commit": {"committer": {"date": "2026-01-01T00:00:00Z"}}})]})
        record = pv.read_port(self.port(), self.client(opener, retries=1, backoff=0.0))
        self.assertEqual(record["version"], "v1")
        self.assertEqual([call[1] for call in opener.calls].count(tags), 1)
        self.assertEqual([call[1] for call in opener.calls].count(commit), 2)

    def test_default_opener_is_used_and_client_options_validated(self) -> None:
        opener = FakeOpener({})
        with mock.patch.object(pv, "build_opener", return_value=opener) as factory:
            client = pv.ForgeClient()
            factory.assert_called_once()
            self.assertIsInstance(factory.call_args.args[0], pv._NoRedirect)
            self.assertIs(client._opener, opener)
        for options in ({"timeout": 0}, {"timeout": float("nan")}, {"backoff": -1}, {"retries": -1}, {"retries": 6}, {"retries": True}, {"max_wait": -1}):
            with self.subTest(options=options), self.assertRaises(ValueError):
                pv.ForgeClient(**options)


class ValidationTests(unittest.TestCase):
    def test_normalizes_repository_root(self) -> None:
        self.assertEqual(pv.normalize_repository("https://GITHUB.com/Owner/repo.name.git/"), ("https://github.com/Owner/repo.name", "github", "github.com", "Owner", "repo.name"))
        self.assertEqual(pv.normalize_repository(CHARLIE, "gitea")[:3], (CHARLIE, "forgejo", "forge.example.test"))
        self.assertEqual(pv.normalize_repository("https://codeberg.org/a/b")[1], "forgejo")

    def test_rejects_non_repository_urls_and_embedded_secrets(self) -> None:
        bad = ["", " http://github.com/a/b", "http://github.com/a/b", "https://user:secret@github.com/a/b", "https://github.com/a/b?token=x",
               "https://github.com/a/b#readme", "https://github.com/a", "https://github.com/a/b/issues/1",
               "https://github.com:443/a/b", "https://127.0.0.1/a/b", "https://[::1]/a/b", "https://localhost/a/b", "https://x.home.arpa/a/b",
               "https://github.com/a//b", "https://github.com/a/b%2Fc", "https://github.com/a/b\n", "https://github.com/a/..", "https://github.com/a/.git",
               "ftp://github.com/a/b", "https://github.com\\@evil.test/a/b", "https://github.com/a/b?x=1", "https://github.com/a/b#x", 42, None]
        for raw in bad:
            with self.subTest(raw=raw), self.assertRaises(pv.InputError):
                pv.normalize_repository(raw)
        for hint in ("gitlab", "", 1, "GitHub"):
            with self.subTest(hint=hint), self.assertRaises(pv.InputError):
                pv.normalize_repository(ALPHA, hint)
        for raw, hint in ((ALPHA, "forgejo"), (BRAVO, "github"), ("https://forge.example.test/a/b", None)):
            with self.subTest(raw=raw, hint=hint), self.assertRaises(pv.InputError):
                pv.normalize_repository(raw, hint)

    def test_ports_document_validation(self) -> None:
        good = {"ports": [{"name": " alpha ", "repository": ALPHA}, {"name": "bravo", "repository": BRAVO, "forge": "gitea"}]}
        self.assertEqual([p.name for p in pv.parse_ports(good)], ["alpha", "bravo"])
        bad = [{}, {"ports": []}, {"ports": {}, "x": 1}, {"ports": [{"name": "a", "repository": ALPHA, "token": "fixture"}]},
               {"ports": [{"name": "a"}]}, {"ports": [{"repository": ALPHA}]}, {"ports": [{"name": "a", "repository": ALPHA}, {"name": "A", "repository": BRAVO}]},
               {"ports": [{"name": "a", "repository": ALPHA}, {"name": "b", "repository": ALPHA + ".git/"}]},
               {"ports": [{"name": "a\n", "repository": ALPHA}]}, {"ports": [{"name": "x" * 101, "repository": ALPHA}]}, {"ports": [{"name": 5, "repository": ALPHA}]},
               {"ports": ["not-an-object"]}, {"ports": [{"name": "a", "repository": ALPHA}], "extra": True}]
        for document in bad:
            with self.subTest(document=document), self.assertRaises(pv.InputError):
                pv.parse_ports(document)


class RunTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="dot-versions-test-")
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)
        self.ports_path = self.dir / "ports.json"
        self.data_path = self.dir / "review" / "versions.json"
        self.data_path.parent.mkdir()
        self.write_ports([{"name": "synthetic-port-alpha", "repository": ALPHA}, {"name": "synthetic-port-bravo", "repository": BRAVO}])
        self.gh = "https://api.github.com/repos/example/alpha"
        self.fj = "https://codeberg.org/api/v1/repos/example/bravo"
        self.routes: dict[str, list[object]] = {}

    def write_ports(self, entries: object) -> None:
        self.ports_path.write_text(json.dumps({"ports": entries}), encoding="utf-8", newline="\n")

    def add_release(self, root: str, version: str, date: str = "2026-02-01T00:00:00Z") -> None:
        self.routes.setdefault(root + "/releases/latest", []).append(FakeResponse({"tag_name": version, "draft": False, "prerelease": False, "published_at": date}))

    def run_tool(self, **options: object) -> tuple[int, str, str, FakeOpener]:
        dry_run = bool(options.pop("dry_run", False))
        opener = FakeOpener(self.routes)
        out, err = io.StringIO(), io.StringIO()
        client = pv.ForgeClient(opener=opener, backoff=0.0, **options)
        code = pv.run(self.ports_path, self.data_path, client=client, out=out, err=err, dry_run=dry_run)
        return code, out.getvalue(), err.getvalue(), opener

    def test_dry_run_missing_file_lists_every_port_and_creates_nothing(self) -> None:
        self.add_release(self.gh, "v1.10.0", "2026-02-01T12:00:00Z")
        self.add_release(self.fj, "v2.0.0", "2026-01-01T12:00:00Z")
        before = list(self.dir.rglob("*"))
        code, out, err, _ = self.run_tool(dry_run=True)
        self.assertEqual((code, err), (0, ""))
        self.assertIn("synthetic-port-alpha: v1.10.0 (release), 2026-02-01T12:00:00Z [added]", out)
        self.assertIn("synthetic-port-bravo: v2.0.0 (release), 2026-01-01T12:00:00Z [added]", out)
        self.assertIn("2 added, 0 updated, 0 removed; nothing written.", out)
        self.assertFalse(self.data_path.exists())
        self.assertEqual(list(self.dir.rglob("*")), before)

    def test_first_write_and_second_run_are_idempotent(self) -> None:
        self.add_release(self.gh, "v1.10.0")
        self.add_release(self.fj, "v2.0.0")
        code, out, err, _ = self.run_tool()
        self.assertEqual((code, err), (0, ""))
        self.assertIn("Wrote", out)
        raw = self.data_path.read_bytes()
        self.assertTrue(raw.endswith(b"\n"))
        self.assertNotIn(b"\r", raw)
        self.assertEqual(json.loads(raw.decode("utf-8"))["schema"], 1)
        self.assertEqual([p["name"] for p in json.loads(raw)["ports"]], ["synthetic-port-alpha", "synthetic-port-bravo"])
        stat = self.data_path.stat()
        self.add_release(self.gh, "v1.10.0")
        self.add_release(self.fj, "v2.0.0")
        code, out, err, _ = self.run_tool()
        self.assertEqual((code, err), (0, ""))
        self.assertIn("[unchanged]", out)
        self.assertIn("No changes", out)
        self.assertEqual(self.data_path.read_bytes(), raw)
        self.assertEqual(self.data_path.stat().st_mtime_ns, stat.st_mtime_ns)
        self.assertEqual(self.data_path.stat().st_ino, stat.st_ino)
        self.assertEqual([p.name for p in self.data_path.parent.iterdir()], ["versions.json"])

    def test_dry_run_existing_file_unchanged_even_when_releases_change(self) -> None:
        self.add_release(self.gh, "v1")
        self.add_release(self.fj, "v2")
        self.assertEqual(self.run_tool()[0], 0)
        raw = self.data_path.read_bytes()
        self.add_release(self.gh, "v3", "2026-12-25T00:00:00Z")
        self.add_release(self.fj, "v4", "2026-12-25T00:00:00Z")
        before = {p.relative_to(self.dir): (p.read_bytes(), p.stat().st_mtime_ns) for p in self.dir.rglob("*") if p.is_file()}
        code, out, err, _ = self.run_tool(dry_run=True)
        self.assertEqual((code, err), (0, ""))
        self.assertIn("synthetic-port-alpha: v3 (release), 2026-12-25T00:00:00Z [updated]", out)
        self.assertIn("0 added, 2 updated, 0 removed; nothing written.", out)
        self.assertEqual(self.data_path.read_bytes(), raw)
        after = {p.relative_to(self.dir): (p.read_bytes(), p.stat().st_mtime_ns) for p in self.dir.rglob("*") if p.is_file()}
        self.assertEqual(after, before)

    def test_input_order_does_not_change_bytes_and_removal_is_reported(self) -> None:
        self.add_release(self.gh, "v1")
        self.add_release(self.fj, "v2")
        self.assertEqual(self.run_tool()[0], 0)
        raw = self.data_path.read_bytes()
        self.write_ports([{"name": "synthetic-port-bravo", "repository": BRAVO}, {"name": "synthetic-port-alpha", "repository": ALPHA}])
        self.add_release(self.fj, "v2")
        self.add_release(self.gh, "v1")
        code, out, err, _ = self.run_tool()
        self.assertEqual((code, err), (0, ""))
        self.assertIn("No changes", out)
        self.assertEqual(self.data_path.read_bytes(), raw)
        self.write_ports([{"name": "synthetic-port-bravo", "repository": BRAVO}])
        self.add_release(self.fj, "v2")
        code, out, err, _ = self.run_tool()
        self.assertEqual(code, 0)
        self.assertIn("synthetic-port-alpha: [removed]", out)
        self.assertEqual([p["name"] for p in json.loads(self.data_path.read_bytes())["ports"]], ["synthetic-port-bravo"])

    def test_one_failed_port_writes_nothing_and_reports_every_failure(self) -> None:
        self.add_release(self.gh, "v1")
        self.add_release(self.fj, "v2")
        self.assertEqual(self.run_tool()[0], 0)
        raw = self.data_path.read_bytes()
        self.add_release(self.gh, "v99")
        self.routes[self.fj + "/releases/latest"].append(http_error("", 404))
        self.routes[self.fj + "/tags?limit=1"] = [FakeResponse([])]
        charlie = "https://forge.example.test/api/v1/repos/example/charlie"
        self.routes[charlie + "/releases/latest"] = [http_error("", 404)]
        self.routes[charlie + "/tags?limit=1"] = [http_error("", 404)]
        self.write_ports([{"name": "synthetic-port-alpha", "repository": ALPHA}, {"name": "synthetic-port-bravo", "repository": BRAVO}, {"name": "synthetic-port-charlie", "repository": CHARLIE, "forge": "forgejo"}])
        code, out, err, _ = self.run_tool()
        self.assertEqual(code, 1)
        self.assertEqual(out, "")
        self.assertIn("synthetic-port-bravo", err)
        self.assertIn("no eligible published release or tag found", err)
        self.assertIn("synthetic-port-charlie", err)
        self.assertIn("No changes written: 2 of 3 repositories failed.", err)
        self.assertEqual(self.data_path.read_bytes(), raw)
        self.assertEqual([p.name for p in self.data_path.parent.iterdir()], ["versions.json"])

    def test_dry_run_also_fails_cleanly_when_a_port_fails(self) -> None:
        self.add_release(self.gh, "v1")
        self.routes[self.fj + "/releases/latest"] = [http_error("", 403)]
        code, out, err, _ = self.run_tool(dry_run=True)
        self.assertEqual(code, 1)
        self.assertEqual(out, "")
        self.assertIn("No changes written", err)
        self.assertFalse(self.data_path.exists())

    def test_invalid_ports_make_no_requests_and_preserve_data(self) -> None:
        self.data_path.write_bytes(b"keep me\n")
        for entries in ([{"name": "x", "repository": "http://github.com/a/b"}], [{"name": "x", "repository": "https://github.com/a/b", "extra": 1}], []):
            self.write_ports(entries)
            code, out, err, opener = self.run_tool()
            self.assertEqual(code, 2)
            self.assertEqual((out, opener.calls), ("", []))
            self.assertIn("error:", err)
            self.assertEqual(self.data_path.read_bytes(), b"keep me\n")

    def test_invalid_existing_data_is_not_overwritten(self) -> None:
        self.add_release(self.gh, "v1")
        self.add_release(self.fj, "v2")
        for raw in (b"not json", b"[]", b'{"schema": 2, "ports": []}', b'{"schema": true, "ports": []}', b'{"schema": 1, "ports": {}}',
                    b'{"schema": 1, "ports": [{"name": "x"}, {"name": "x"}]}', b'{"schema": 1, "ports": [{"name": 2}]}'):
            with self.subTest(raw=raw):
                self.data_path.write_bytes(raw)
                code, out, err, opener = self.run_tool()
                self.assertEqual((code, out, opener.calls), (2, "", []))
                self.assertIn("existing data", err)
                self.assertEqual(self.data_path.read_bytes(), raw)

    def test_layout_normalization_is_explicit_and_dry_run_still_writes_nothing(self) -> None:
        self.add_release(self.gh, "v1")
        self.add_release(self.fj, "v2")
        self.assertEqual(self.run_tool()[0], 0)
        document = json.loads(self.data_path.read_bytes())
        loose = json.dumps(document, indent=4).encode("utf-8")
        self.data_path.write_bytes(loose)
        self.add_release(self.gh, "v1")
        self.add_release(self.fj, "v2")
        code, out, err, _ = self.run_tool(dry_run=True)
        self.assertEqual(code, 0)
        self.assertIn("layout would be normalized", out)
        self.assertEqual(self.data_path.read_bytes(), loose)
        self.add_release(self.gh, "v1")
        self.add_release(self.fj, "v2")
        code, out, err, _ = self.run_tool()
        self.assertEqual(code, 0)
        self.assertIn("Normalized layout", out)
        self.assertEqual(self.data_path.read_bytes(), pv.render_records(document["ports"]).encode("utf-8"))

    def test_write_failure_keeps_old_data_and_removes_temporary_sibling(self) -> None:
        self.add_release(self.gh, "v1")
        self.add_release(self.fj, "v2")
        self.assertEqual(self.run_tool()[0], 0)
        raw = self.data_path.read_bytes()
        self.add_release(self.gh, "v2")
        self.add_release(self.fj, "v3")
        with mock.patch.object(pv.os, "replace", side_effect=OSError("fixture replace failure")):
            code, out, err, _ = self.run_tool()
        self.assertEqual(code, 2)
        self.assertIn("cannot write", err)
        self.assertEqual(self.data_path.read_bytes(), raw)
        self.assertEqual([p.name for p in self.data_path.parent.iterdir()], ["versions.json"])

    def test_ports_and_data_must_be_different_files(self) -> None:
        original = self.ports_path.read_bytes()
        with contextlib.redirect_stderr(io.StringIO()) as captured:
            code = pv.run(self.ports_path, self.ports_path)
        self.assertEqual(code, 2)
        self.assertIn("must name a different file", captured.getvalue())
        self.assertEqual(self.ports_path.read_bytes(), original)

    def test_example_fixture_is_parseable_and_explicitly_synthetic(self) -> None:
        ports = pv.load_ports(TOOL_DIR / "ports.example.json")
        self.assertTrue(all(p.name.startswith("synthetic-port-") for p in ports))
        self.assertTrue(all(p.owner == "example" for p in ports))
        self.assertEqual({p.forge for p in ports}, {"github", "forgejo"})


class LoopbackForge:
    """Local HTTP fixture serving both forge API shapes on one ephemeral port."""

    def __init__(self) -> None:
        self.requests: list[tuple[str, str, str]] = []
        self.fail_next: dict[str, int] = {}
        self.mode = "ok"
        fixture = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *args: object) -> None:
                pass

            def do_GET(self) -> None:
                fixture.requests.append(("GET", self.path, self.headers.get("User-Agent", "")))
                if self.path in fixture.fail_next and fixture.fail_next[self.path] > 0:
                    fixture.fail_next[self.path] -= 1
                    self.respond(503, b'{"message":"fixture temporarily unavailable"}', {"Retry-After": "0"})
                    return
                if self.path == "/api/v1/repos/example/empty/releases/latest":
                    self.respond(404, b'{"message":"not found"}')
                    return
                if fixture.mode == "slow":
                    time.sleep(0.35)
                if fixture.mode == "redirect":
                    self.respond(302, b"", {"Location": "/somewhere-else"})
                    return
                routes = {
                    "/repos/example/alpha/releases/latest": {"tag_name": "v3.2.1", "draft": False, "prerelease": False, "published_at": "2026-05-06T07:08:09Z"},
                    "/repos/example/tags-only/tags?per_page=1": [{"name": "fixture-tag", "commit": {"sha": "b" * 40}}],
                    "/repos/example/tags-only/commits/" + "b" * 40: {"commit": {"committer": {"date": "2026-04-01T00:00:00Z"}}},
                    "/api/v1/repos/example/bravo/releases/latest": {"tag_name": "0.9", "draft": False, "prerelease": False, "created_at": "2026-05-01T00:00:00Z"},
                    "/api/v1/repos/example/charlie/releases/latest": {"tag_name": "0.9", "draft": False, "prerelease": False, "created_at": "2026-05-01T00:00:00Z"},
                    "/api/v1/repos/example/empty/tags?limit=1": [],
                }
                if self.path not in routes:
                    self.respond(404, b'{"message":"fixture route not found"}')
                else:
                    self.respond(200, json.dumps(routes[self.path]).encode("utf-8"), {"Content-Type": "application/json"})

            def respond(self, status: int, body: bytes, headers: dict[str, str] | None = None) -> None:
                self.send_response(status)
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                for key, value in (headers or {}).items():
                    self.send_header(key, value)
                self.end_headers()
                try:
                    self.wfile.write(body)
                except (BrokenPipeError, ConnectionAbortedError, ConnectionResetError):
                    pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    def __enter__(self) -> "LoopbackForge":
        self.thread.start()
        return self

    def __exit__(self, *args: object) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)


class LoopbackTests(unittest.TestCase):
    """Real urllib sockets, confined to 127.0.0.1; these tests never contact a public forge."""

    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="dot-versions-http-")
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)
        self.ports = self.dir / "ports.json"
        self.data = self.dir / "versions.json"
        self.sleeps: list[float] = []

    def configure(self, forge: LoopbackForge, entries: list[dict[str, str]], **options: object) -> pv.ForgeClient:
        self.ports.write_text(json.dumps({"ports": entries}), encoding="utf-8", newline="\n")
        base = f"http://127.0.0.1:{forge.server.server_port}"
        return pv.ForgeClient(api_bases={"https://api.github.com": base, "https://forge.example.test": base}, sleep=self.sleeps.append, **options)

    def test_real_http_release_tag_and_date_listing(self) -> None:
        with LoopbackForge() as forge:
            client = self.configure(forge, [{"name": "synthetic-port-alpha", "repository": ALPHA}, {"name": "synthetic-port-bravo", "repository": CHARLIE, "forge": "forgejo"}])
            out, err = io.StringIO(), io.StringIO()
            code = pv.run(self.ports, self.data, dry_run=True, client=client, out=out, err=err)
            self.assertEqual((code, err.getvalue()), (0, ""))
            self.assertIn("synthetic-port-alpha: v3.2.1 (release), 2026-05-06T07:08:09Z", out.getvalue())
            self.assertIn("synthetic-port-bravo: 0.9 (release), 2026-05-01T00:00:00Z", out.getvalue())
            self.assertFalse(self.data.exists())
            self.assertEqual([path for method, path, _ in forge.requests], ["/repos/example/alpha/releases/latest", "/api/v1/repos/example/charlie/releases/latest"])
            self.assertTrue(all(method == "GET" for method, _, _ in forge.requests))
            self.assertTrue(all(agent == pv.USER_AGENT for _, _, agent in forge.requests))
            self.assertEqual(forge.requests[0][2], pv.USER_AGENT)
            self.assertNotIn("token", forge.requests[0][1].lower())
            records = json.loads(pv.render_records([pv.read_port(port, client) for port in pv.load_ports(self.ports)]))
            self.assertEqual(records["ports"][0]["source"], "https://api.github.com/repos/example/alpha/releases/latest")
            self.assertEqual(records["ports"][1]["source"], "https://forge.example.test/api/v1/repos/example/charlie/releases/latest")

    def test_real_http_tag_fallback_resolves_github_commit(self) -> None:
        with LoopbackForge() as forge:
            client = self.configure(forge, [{"name": "synthetic-tags-only", "repository": "https://github.com/example/tags-only"}])
            out, err = io.StringIO(), io.StringIO()
            code = pv.run(self.ports, self.data, dry_run=True, client=client, out=out, err=err)
            self.assertEqual((code, err.getvalue()), (0, ""))
            self.assertIn("synthetic-tags-only: fixture-tag (tag), 2026-04-01T00:00:00Z", out.getvalue())
            self.assertEqual([path for _, path, _ in forge.requests], ["/repos/example/tags-only/releases/latest", "/repos/example/tags-only/tags?per_page=1", "/repos/example/tags-only/commits/" + "b" * 40])
            self.assertFalse(self.data.exists())

    def test_real_http_retry_then_success_and_bounded_503(self) -> None:
        with LoopbackForge() as forge:
            path = "/api/v1/repos/example/charlie/releases/latest"
            forge.fail_next[path] = 2
            client = self.configure(forge, [{"name": "synthetic-port-bravo", "repository": CHARLIE, "forge": "forgejo"}], retries=2)
            out, err = io.StringIO(), io.StringIO()
            self.assertEqual(pv.run(self.ports, self.data, dry_run=True, client=client, out=out, err=err), 0)
            self.assertEqual([p for _, p, _ in forge.requests], [path] * 3)
            self.assertEqual(self.sleeps, [0.0, 0.0])
            self.assertFalse(self.data.exists())
            forge.requests.clear()
            forge.fail_next[path] = 10
            out, err = io.StringIO(), io.StringIO()
            self.assertEqual(pv.run(self.ports, self.data, client=client, out=out, err=err), 1)
            self.assertEqual(len(forge.requests), 3)
            self.assertIn("HTTP 503 after 3 attempt(s)", err.getvalue())
            self.assertFalse(self.data.exists())

    def test_real_http_timeout_is_retried_then_reported(self) -> None:
        with LoopbackForge() as forge:
            forge.mode = "slow"
            client = self.configure(forge, [{"name": "synthetic-port-bravo", "repository": CHARLIE, "forge": "forgejo"}], timeout=0.06, retries=1, backoff=0)
            out, err = io.StringIO(), io.StringIO()
            self.assertEqual(pv.run(self.ports, self.data, client=client, out=out, err=err), 1)
            self.assertEqual(len(forge.requests), 2)
            self.assertIn("after 2 attempt(s)", err.getvalue())
            self.assertIn("timed out", err.getvalue().lower())
            self.assertFalse(self.data.exists())

    def test_real_http_redirect_is_not_followed(self) -> None:
        with LoopbackForge() as forge:
            forge.mode = "redirect"
            client = self.configure(forge, [{"name": "synthetic-port-bravo", "repository": CHARLIE, "forge": "forgejo"}], retries=2)
            out, err = io.StringIO(), io.StringIO()
            self.assertEqual(pv.run(self.ports, self.data, client=client, out=out, err=err), 1)
            self.assertEqual(len(forge.requests), 1)
            self.assertIn("HTTP 302: redirects are not followed", err.getvalue())
            self.assertFalse(self.data.exists())

    def test_real_http_missing_repository_and_empty_tags(self) -> None:
        with LoopbackForge() as forge:
            client = self.configure(forge, [{"name": "synthetic-empty", "repository": "https://forge.example.test/example/empty", "forge": "gitea"}])
            out, err = io.StringIO(), io.StringIO()
            self.assertEqual(pv.run(self.ports, self.data, client=client, out=out, err=err), 1)
            self.assertIn("no eligible published release or tag found", err.getvalue())
            self.assertEqual(len(forge.requests), 2)
            self.assertFalse(self.data.exists())

    def test_cli_in_isolated_mode_dry_run_then_write_then_noop(self) -> None:
        """Uses a loopback fixture through the real CLI in a child interpreter with -I."""
        with LoopbackForge() as forge:
            # Run the script's real CLI with the standard library only. The test driver
            # maps canonical roots to the loopback socket; it never alters the tool.
            driver = self.dir / "run_cli.py"
            driver.write_text(
                "import runpy, sys\n"
                f"sys.path.insert(0, {str(TOOL_DIR)!r})\n"
                "import port_versions as pv\n"
                f"base = 'http://127.0.0.1:{forge.server.server_port}'\n"
                "real = pv.ForgeClient\n"
                "pv.ForgeClient = lambda *a, **kw: real(*a, api_bases={'https://api.github.com': base, 'https://forge.example.test': base}, **kw)\n"
                f"sys.argv = [{str(SCRIPT)!r}] + sys.argv[1:]\n"
                "raise SystemExit(pv.main())\n",
                encoding="utf-8",
            )
            self.ports.write_text(json.dumps({"ports": [{"name": "synthetic-port-alpha", "repository": ALPHA}]}), encoding="utf-8", newline="\n")
            command = [sys.executable, "-I", str(driver), "--ports", str(self.ports), "--data", str(self.data), "--dry-run"]
            first = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", timeout=15)
            self.assertEqual((first.returncode, first.stderr), (0, ""))
            self.assertIn("synthetic-port-alpha: v3.2.1 (release), 2026-05-06T07:08:09Z [added]", first.stdout)
            self.assertIn("nothing written", first.stdout)
            self.assertFalse(self.data.exists())
            command.remove("--dry-run")
            second = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", timeout=15)
            self.assertEqual((second.returncode, second.stderr), (0, ""))
            self.assertIn("Wrote", second.stdout)
            raw = self.data.read_bytes()
            third = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", timeout=15)
            self.assertEqual((third.returncode, third.stderr), (0, ""))
            self.assertIn("No changes", third.stdout)
            self.assertEqual(self.data.read_bytes(), raw)

    def test_cli_help_and_invalid_arguments(self) -> None:
        help_result = subprocess.run([sys.executable, "-I", str(SCRIPT), "--help"], capture_output=True, text=True, timeout=15)
        self.assertEqual(help_result.returncode, 0)
        self.assertIn("--dry-run", help_result.stdout)
        for args in (["--ports", str(self.ports)], ["--ports", str(self.ports), "--data", str(self.data), "--timeout", "0"], ["--ports", str(self.ports), "--data", str(self.data), "--retries", "6"]):
            with self.subTest(args=args):
                result = subprocess.run([sys.executable, "-I", str(SCRIPT), *args], capture_output=True, text=True, timeout=15)
                self.assertEqual(result.returncode, 2)
                self.assertFalse(self.data.exists())


if __name__ == "__main__":
    unittest.main()
