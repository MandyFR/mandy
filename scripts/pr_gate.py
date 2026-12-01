#!/usr/bin/env python3
"""Says what a pull request still misses before it can be merged (docs/maintaining.md). Reads GitHub, changes nothing.

    python -I scripts/pr_gate.py <pull request number> [--repo OWNER/NAME] [--branch main] [--json]

Needs the GitHub CLI (`gh`), signed in. It checks the state, the claim line, the checks of the head, the last finished run
of the `CI` workflow on the base branch, and the GitHub approvals of this exact head by members other than the author.
When the changed paths can reach the picture it wants a comment that names a RUN of this head. It prints what a person
has to read: the RUN lines, the `Depends on:` lines, and the sensitive paths, which a maintainer has to look at
(.github/CODEOWNERS). It does not read the questions in the comments, nor the other workflows of the base branch. A clean
result is not an approval: somebody still reads the diff.

Exit 0: nothing missing. 1: something is missing. 2: a usage or GitHub error. Standard library only.
"""
import argparse
import json
import re
import subprocess
import sys

DEFAULT_REPO = "MandyFR/mandy"
MEMBERS = ("OWNER", "MEMBER", "COLLABORATOR")
REQUIRED = ("change-scope", "no-game-data", "check", "linux-python-and-viewer", "semantic-tests")
DECISIONS = ("APPROVED", "CHANGES_REQUESTED", "DISMISSED")
GOOD = ("SUCCESS", "SKIPPED", "NEUTRAL")
SENSITIVE = (".github/", ".claude/", "AGENTS.md", "CLAUDE.md", "CONTRIBUTING.md", "docs/maintaining.md",
                "docs/fr/MAINTENEUR.md",
                "scripts/pr_gate.py")
D3D12_CHECK = "d3d12 (windows-latest)"
RENDER = ("d3d12/",)
LEGACY = ("runtime/", "tests/semantic/", "make_game.py", "tools/rdna2spirv.py", "tools/rpf9dump/")
MIN_SHA = 9
FIELDS = ("number,state,isDraft,mergeable,reviewDecision,headRefOid,headRefName,baseRefName,body,author,statusCheckRollup,comments,"
          "reviews")


class GateError(Exception):
    pass


def gh(args):
    try:
        p = subprocess.run(["gh"] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    except OSError as e:
        raise GateError(f"cannot run gh: {e}") from e
    if p.returncode:
        raise GateError((p.stderr or p.stdout).strip() or f"gh exited with {p.returncode}")
    return p.stdout


def gh_json(args):
    try:
        return json.loads(gh(args))
    except ValueError as e:
        raise GateError(f"gh printed something that is not JSON: {e}") from e


def check_results(rollup):
    """{(workflow, check name): conclusion or state}. A check that ran more than once on the head is unfinished while one
    run is, then keeps its latest run; without dates, its worst result."""
    out, when = {}, {}
    for c in rollup or []:
        key = (c.get("workflowName") or "", c.get("name") or c.get("context") or "?")
        result = (c.get("conclusion") or c.get("state") or c.get("status") or "PENDING").upper()
        finished = bool(c.get("conclusion")) or c.get("state") in ("SUCCESS", "FAILURE", "ERROR")
        date = (c.get("startedAt") or "") if finished else "~"          # sorts after every date
        if key in out and (date < when[key] or (date == when[key] and out[key] not in GOOD)):
            continue
        out[key], when[key] = result, date
    return out


def claim_text(body):
    """What follows `Claimed in the coordination issue as:`, with the template's HTML comment removed."""
    body = re.sub(r"<!--.*?-->", "", body or "", flags=re.S)
    m = re.search(r"^Claimed in the coordination issue as:[ \t]*(.*)$", body, re.M | re.I)
    return m.group(1).strip() if m else ""


def reviewers(reviews, head, author):
    """(members whose last review approves this exact head, members whose last review asks for changes)."""
    last = {}
    for r in sorted(reviews or [], key=lambda r: r.get("submittedAt") or ""):
        who = ((r.get("author") or {}).get("login") or "").lower()
        if who and who != author.lower() and r.get("authorAssociation") in MEMBERS and r.get("state") in DECISIONS:
            last[who] = r
    yes = [w for w, r in last.items() if r["state"] == "APPROVED" and (r.get("commit") or {}).get("oid") == head]
    return sorted(yes), sorted(w for w, r in last.items() if r["state"] == "CHANGES_REQUESTED")


def run_reports(comments, head):
    """(who, line) of every line that says RUN and names this head, for a person to read."""
    out = []
    for c in comments or []:
        for line in (c.get("body") or "").splitlines():
            shas = re.findall(rf"(?<![0-9a-zA-Z])[0-9a-f]{{{MIN_SHA},40}}(?![0-9a-zA-Z])", line)
            if re.search(r"\bRUN\b", line) and any(head.startswith(x) for x in shas):
                out.append(((c.get("author") or {}).get("login") or "?", line.strip()))
    return out


def is_doc(path):
    return path.endswith(".md")


def sensitive(files):
    return [f for f in files if any(f.startswith(p) if p.endswith("/") else f == p for p in SENSITIVE)]


def depends(body):
    """The pull requests the description says it builds on."""
    body = re.sub(r"<!--.*?-->", "", body or "", flags=re.S)
    return [m for line in re.findall(r"^Depends on:(.*)$", body, re.M | re.I) for m in re.findall(r"#\d+", line)]


def needs_run(files):
    return any(f.startswith(RENDER) for f in files if not is_doc(f))


def missing(pr, files, main_ci, viewer, branch="main"):
    """Every blocker, one line each. `main_ci` is the conclusion of the last finished CI run of the base, or None."""
    out = []
    author = (pr.get("author") or {}).get("login") or "?"
    head = pr.get("headRefOid") or ""
    if pr.get("state") != "OPEN":
        out.append(f"the pull request is {str(pr.get('state')).lower()}")
    if pr.get("baseRefName") != branch:
        out.append(f"it targets {pr.get('baseRefName')}, not {branch}")
    if pr.get("isDraft"):
        out.append("it is a draft")
    if pr.get("mergeable") != "MERGEABLE":
        out.append(f"GitHub does not call it mergeable ({pr.get('mergeable')})")
    if not claim_text(pr.get("body")) and not (pr.get("author") or {}).get("is_bot"):
        out.append("the claim line is empty")
    if viewer.lower() == author.lower():
        out.append("it is your own pull request")
    results = check_results(pr.get("statusCheckRollup"))
    code = [f for f in files if not is_doc(f)]
    d3d12 = any(f.startswith("d3d12/") for f in code)
    names = {n for _, n in results}
    out += [f"the check {n} did not run" for n in REQUIRED + ((D3D12_CHECK,) if d3d12 else ()) if n not in names]
    out += [f"the check {n} is {r.lower()}" for (_, n), r in sorted(results.items()) if r not in GOOD]
    if main_ci != "success":
        out.append(f"the last finished CI run of {branch} is {main_ci}" if main_ci else f"{branch} has no finished CI run")
    if pr.get("reviewDecision") == "REVIEW_REQUIRED":
        out.append("GitHub still asks for an approval")
    yes, no = reviewers(pr.get("reviews"), head, author)
    out += [f"{w} asked for changes" for w in no]
    if not yes:
        out.append("no approval of this head by another member")
    if not (pr.get("headRefName") or "").startswith("sync/"):        # a sync with Mandy brings everything
        out += [f"{f} is out of scope here (docs/mandy_fr.md)" for f in files if f.startswith(LEGACY)][:3]
    if needs_run(files) and not run_reports(pr.get("comments"), head):
        out.append("no comment names a RUN of this head")
    return out


def load(number, repo, branch):
    pr = gh_json(["pr", "view", str(number), "-R", repo, "--json", FIELDS])
    listing = gh(["api", f"repos/{repo}/pulls/{number}/files", "--paginate", "--jq",
                  ".[] | .filename, (.previous_filename // empty)"])
    files = [x for x in listing.splitlines() if x]
    listed = gh_json(["run", "list", "-R", repo, "--branch", branch, "--workflow", "CI", "--limit", "50", "--json",
                      "status,conclusion,event"])
    # a pull request from a fork's own `main` is listed under the same branch name
    done = [r for r in listed if r.get("event") != "pull_request" and r.get("status") == "completed"
            and r.get("conclusion") != "cancelled"]
    viewer = gh(["api", "user", "--jq", ".login"]).strip()
    return pr, files, (done[0].get("conclusion") if done else None), viewer


def main(argv=None):
    ap = argparse.ArgumentParser(description="What a pull request still misses before it can be merged; changes nothing.")
    ap.add_argument("number", type=int)
    ap.add_argument("--repo", default=DEFAULT_REPO)
    ap.add_argument("--branch", default="main")
    ap.add_argument("--json", action="store_true")
    a = ap.parse_args(argv)
    try:
        pr, files, main_ci, viewer = load(a.number, a.repo, a.branch)
    except GateError as e:
        print(f"ERROR: {e}", file=sys.stderr)
        return 2
    blockers, paths = missing(pr, files, main_ci, viewer, a.branch), sensitive(files)
    if a.json:
        print(json.dumps({"number": a.number, "head": pr.get("headRefOid"), "missing": blockers, "sensitive": paths},
                         indent=2))
    else:
        print(f"#{a.number} head {pr.get('headRefOid')}")
        for b in blockers:
            print(f"  MISSING  {b}")
        for f in paths:
            print(f"  SENSITIVE {f}")
        for n in depends(pr.get("body")):
            print(f"  READ     depends on {n}")
        for who, line in (run_reports(pr.get("comments"), pr.get("headRefOid") or "") if needs_run(files) else []):
            print(f"  READ     {who}: {line}")
        if blockers:
            print(f"{len(blockers)} missing")
        else:
            print("nothing missing of what this reads; read the diff and the questions, then merge this head:")
            print(f"  gh pr merge {a.number} -R {a.repo} --merge --match-head-commit {pr.get('headRefOid')}")
    return 1 if blockers else 0


if __name__ == "__main__":
    sys.stdout.reconfigure(errors="replace")
    sys.stderr.reconfigure(errors="replace")
    sys.exit(main())
