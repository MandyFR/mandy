#!/usr/bin/env python3
"""Who works on what, from the coordination issue and the open pull requests. Reads GitHub, changes nothing.

    python -I scripts/claims.py [--repo OWNER/NAME] [--stale-hours 72] [--json]
    python -I scripts/claims.py --paths d3d12/crates/leonida-gpu/src/draw.rs docs/    # who is already there
    python -I scripts/claims.py --words "heap reads"

The comments it reads, one per line, as in CONTRIBUTING.md:

    claiming: <ID> <what>  [paths: <path>, <path>]
    done: <ID> -> #<pull request>
    releasing: <ID>
    finding: <one line>

The first claim of an ID holds until its author releases it or its pull request is merged or closed; a later one by someone
else is shown as `also`. A claim with no pull request after --stale-hours is `stale`: ask its author, do not take it over.
Needs the GitHub CLI (`gh`), signed in. Standard library only.

Exit 0: read. 1: --paths or --words found somebody. 2: a usage or GitHub error.
"""
import argparse
import datetime
import json
import re
import subprocess
import sys

TITLE = "Coordinating who works on what"
LINE = re.compile(r"^[\s*-]*`?(claiming|done|releasing|finding):[\s*]*(.*?)[`*\s]*$", re.I)


class ClaimError(Exception):
    pass


def gh_json(args):
    try:
        p = subprocess.run(["gh"] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    except OSError as e:
        raise ClaimError(f"cannot run gh: {e}") from e
    if p.returncode:
        raise ClaimError((p.stderr or p.stdout).strip() or f"gh exited with {p.returncode}")
    try:
        return json.loads(p.stdout)
    except ValueError as e:
        raise ClaimError(f"gh printed something that is not JSON: {e}") from e


def entries(comments):
    """(verb, text, who, when) of every marked line, oldest first. A quoted line is somebody else's."""
    out = []
    for c in sorted(comments, key=lambda c: c.get("createdAt") or ""):
        who = (c.get("author") or {}).get("login") or "?"
        for line in (c.get("body") or "").splitlines():
            m = LINE.match(line)
            if m and m.group(2) and not line.lstrip().startswith(">"):
                out.append((m.group(1).lower(), m.group(2), who, c.get("createdAt") or ""))
    return out


def split_claim(text):
    """(ID, what, paths) of `<ID> <what> paths: a, b`."""
    m = re.search(r"\[?paths?:\s*([^\]]+)\]?\s*$", text, re.I)
    paths = [p.strip().strip("`") for p in m.group(1).split(",")] if m else []
    text = text[:m.start()] if m else text
    ident, _, what = text.strip().partition(" ")
    return ident.strip("`:,"), what.strip(" :-"), [p for p in paths if p]


def same_place(a, b):
    """Whether two paths name the same file, or one is a folder that holds the other."""
    a, b = a.replace("\\", "/").rstrip("/"), b.replace("\\", "/").rstrip("/")
    return a == b or a.startswith(b + "/") or b.startswith(a + "/")


def board(items, pulls):
    """[{id, who, what, paths, since, pr, also}] of the claims that still hold."""
    live = {}
    for verb, text, who, when in items:
        if verb == "claiming":
            ident, what, paths = split_claim(text)
            key = ident.upper()
            if not key:
                continue
            row = live.get(key)
            while row and row["pr"] is not None and row["pr"] not in pulls:   # its pull request is merged or closed
                row = live[key] = dict(row["also"][0], also=row["also"][1:]) if row["also"] else None
            new = {"id": ident, "who": who, "what": what, "paths": paths, "since": when, "pr": None, "also": []}
            if row is None:
                live[key] = new
            elif row["who"].lower() == who.lower():
                row.update(what=what or row["what"], paths=paths or row["paths"])
            elif who.lower() not in [w["who"].lower() for w in row["also"]]:
                row["also"].append(new)
        elif verb in ("done", "releasing"):
            key = split_claim(text)[0].upper()
            row = live.get(key)
            if row is None:
                continue
            mine = [r for r in [row] + row["also"] if r["who"].lower() == who.lower()]
            if not mine:
                continue
            if verb == "done":
                m = re.search(r"#(\d+)", text)
                mine[0]["pr"] = int(m.group(1)) if m else mine[0]["pr"]
            elif mine[0] is not row:                     # one who waited gives up
                row["also"].remove(mine[0])
            elif row["also"]:                            # the next one who asked has it now
                live[key] = dict(row["also"][0], also=row["also"][1:])
            else:
                del live[key]
    out = []
    for r in live.values():
        while r and r["pr"] is not None and r["pr"] not in pulls:
            r = dict(r["also"][0], also=r["also"][1:]) if r["also"] else None
        if r:
            out.append(dict(r, also=[w["who"] for w in r["also"]]))
    return out


def state(row, now, stale_hours):
    if row["pr"]:
        return f"#{row['pr']}"
    try:
        since = datetime.datetime.fromisoformat(row["since"].replace("Z", "+00:00"))
    except ValueError:
        return "claimed"
    return "stale" if now - since > datetime.timedelta(hours=stale_hours) else "claimed"


def nearby(rows, pulls, paths, words):
    """Who already works at these paths or on these words, one line each."""
    out = []
    low = [w.lower() for w in words.split()]
    for r in rows:
        text = f"{r['id']} {r['what']}".lower()
        hit = [p for p in paths for q in r["paths"] if same_place(p, q)]
        if hit or (low and all(w in text for w in low)):
            out.append(f"claim {r['id']} by {r['who']}: {r['what']}" + (f" ({', '.join(sorted(set(hit)))})" if hit else ""))
    for n, p in sorted(pulls.items()):
        hit = [a for a in paths for f in p["files"] if same_place(a, f)]
        if hit or (low and all(w in p["title"].lower() for w in low)):
            out.append(f"#{n} by {p['who']}: {p['title']}" + (f" ({', '.join(sorted(set(hit)))})" if hit else ""))
    return out


def load(repo):
    found = gh_json(["issue", "list", "-R", repo, "--state", "open", "--search", f"{TITLE} in:title", "--json", "number,title"])
    issues = sorted(i["number"] for i in found if TITLE.lower() in i["title"].lower())
    if not issues:
        raise ClaimError(f"{repo} has no open issue titled {TITLE!r}")
    comments = []
    for n in issues:
        issue = gh_json(["issue", "view", str(n), "-R", repo, "--json", "body,author,createdAt,comments"])
        comments += issue["comments"]
    listed = gh_json(["pr", "list", "-R", repo, "--state", "open", "--limit", "500", "--json", "number,title,author,files"])
    pulls = {p["number"]: {"title": p["title"], "who": (p.get("author") or {}).get("login") or "?",
                           "files": [f["path"] for f in p.get("files") or []]} for p in listed}
    return comments, pulls


def main(argv=None):
    ap = argparse.ArgumentParser(description="Who works on what; changes nothing.")
    ap.add_argument("--repo", default="MandyFR/mandy")
    ap.add_argument("--stale-hours", type=float, default=72)
    ap.add_argument("--paths", nargs="+", default=[])
    ap.add_argument("--words", default="")
    ap.add_argument("--json", action="store_true")
    a = ap.parse_args(argv)
    try:
        comments, pulls = load(a.repo)
    except ClaimError as e:
        print(f"ERROR: {e}", file=sys.stderr)
        return 2
    items = entries(comments)
    rows = board(items, pulls)
    now = datetime.datetime.now(datetime.timezone.utc)
    if a.paths or a.words:
        near = nearby(rows, pulls, a.paths, a.words)
        print(json.dumps(near) if a.json else "\n".join(near) or "nobody is there")
        return 1 if near else 0
    claimed = {r["pr"] for r in rows}
    for r in rows:
        r["state"] = state(r, now, a.stale_hours)
    loose = [n for n in sorted(pulls) if n not in claimed]
    findings = [(t, w) for v, t, w, _ in items if v == "finding"]
    if a.json:
        print(json.dumps({"claims": rows, "unclaimed_pulls": loose, "findings": findings}, indent=2))
        return 0
    for r in rows:
        print(f"{r['state']:>8}  {r['id']}  {r['who']}  {r['what']}" + (f"  also: {', '.join(r['also'])}" if r["also"] else ""))
    for n in loose:
        print(f"no claim  #{n}  {pulls[n]['who']}  {pulls[n]['title']}")
    for t, w in findings:
        print(f" finding  {w}  {t}")
    if not (rows or loose or findings):
        print("nothing claimed, no open pull request")
    return 0


if __name__ == "__main__":
    try:  # a redirected stdout is strict ANSI code page under -I; write '?' for what it cannot encode
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError, OSError):
        pass
    sys.exit(main())
