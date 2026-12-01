"""scripts/pr_gate.py: what blocks a merge, from hand-written GitHub answers (no network)."""
import contextlib
import importlib.util
import io
import os
import unittest
from unittest import mock

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
spec = importlib.util.spec_from_file_location("pr_gate", os.path.join(ROOT, "scripts", "pr_gate.py"))
pg = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pg)

HEAD = "0123456789abcdef0123456789abcdef01234567"


def comment(body, who="bob"):
    return {"author": {"login": who}, "body": body}


def review(state="APPROVED", who="bob", role="MEMBER", sha=HEAD, at="2026-12-01T10:00:00Z"):
    return {"author": {"login": who}, "authorAssociation": role, "state": state, "commit": {"oid": sha}, "submittedAt": at}


def pull(**change):
    pr = {"state": "OPEN", "baseRefName": "main", "isDraft": False, "mergeable": "MERGEABLE", "reviewDecision": "", "headRefOid": HEAD,
          "author": {"login": "alice"}, "body": "Claimed in the coordination issue as: DOC-1\n",
          "statusCheckRollup": [{"name": n, "conclusion": "SUCCESS"} for n in pg.REQUIRED],
          "comments": [], "reviews": [review()]}
    pr.update(change)
    return pr


class MissingTest(unittest.TestCase):
    def one(self, text, pr=None, files=("docs/a.md",), main_ci="success", viewer="carol"):
        got = pg.missing(pr or pull(), list(files), main_ci, viewer)
        self.assertEqual(len(got), 1, got)
        self.assertIn(text, got[0])

    def test_nothing_missing(self):
        self.assertEqual(pg.missing(pull(), ["docs/a.md"], "success", "carol"), [])

    def test_state(self):
        self.one("merged", pull(state="MERGED"))
        self.one("draft", pull(isDraft=True))
        self.one("mergeable", pull(mergeable="CONFLICTING"))
        self.one("mergeable", pull(mergeable="UNKNOWN"))
        self.one("targets dev", pull(baseRefName="dev"))

    def test_own_pull_request(self):
        self.one("your own", viewer="Alice")

    def test_claim(self):
        self.one("claim", pull(body="Claimed in the coordination issue as: <!-- the item\n ID -->\n\nDepends on: #1"))
        self.one("claim", pull(body=None))

    def test_legacy_paths_are_out_of_scope(self):
        self.one("runtime/src/vulkan_x.cpp is out of scope", files=["runtime/src/vulkan_x.cpp", "docs/runtime/x.md"])
        self.assertEqual(len(pg.missing(pull(), ["runtime/%d.cpp" % i for i in range(9)], "success", "c")), 3)

    def test_a_sync_may_touch_everything(self):
        self.assertEqual(pg.missing(pull(headRefName="sync/mandy"), ["runtime/a.cpp"], "success", "c"), [])
        self.one("tools/rdna2spirv.py is out of scope", files=["tools/rdna2spirv.py", "tools/leonida_launcher.py"])

    def test_a_bot_claims_nothing(self):
        self.assertEqual(pg.missing(pull(body="", author={"login": "app/dependabot", "is_bot": True}), [], "success", "c"), [])

    def test_depends(self):
        self.assertEqual(pg.depends("Depends on: #3, #12 <!-- #9 -->\nDepends on: <!-- #N -->\nFixes: #4"), ["#3", "#12"])
        self.assertEqual(pg.depends(None), [])

    def test_github_still_asks(self):
        self.one("still asks", pull(reviewDecision="REVIEW_REQUIRED"))

    def test_checks(self):
        ok = pull()["statusCheckRollup"]
        self.one("check check did not run", pull(statusCheckRollup=[c for c in ok if c["name"] != "check"]))
        self.one("d3d12 is failure", pull(statusCheckRollup=ok + [{"name": "d3d12", "conclusion": "FAILURE"}]))
        self.one("d3d12 is in_progress",
                 pull(statusCheckRollup=ok + [{"name": "d3d12", "conclusion": "", "status": "IN_PROGRESS"}]))
        self.assertEqual(pg.missing(pull(statusCheckRollup=ok + [{"name": "x", "conclusion": "SKIPPED"}]), [], "success", "c"), [])

    def test_a_check_that_ran_twice(self):
        two = [{"name": "a", "conclusion": "FAILURE"}, {"name": "a", "conclusion": "SUCCESS"}]
        self.assertEqual(pg.check_results(two), {("", "a"): "FAILURE"})
        self.assertEqual(pg.check_results(two[::-1]), {("", "a"): "FAILURE"})
        old = {"name": "a", "conclusion": "CANCELLED", "startedAt": "2026-12-01T10:00:00Z"}
        new = {"name": "a", "conclusion": "SUCCESS", "startedAt": "2026-12-01T11:00:00Z"}
        self.assertEqual(pg.check_results([old, new]), {("", "a"): "SUCCESS"})
        self.assertEqual(pg.check_results([new, old]), {("", "a"): "SUCCESS"})
        self.assertEqual(pg.check_results([dict(old, conclusion="SUCCESS"), dict(new, conclusion="FAILURE")]), {("", "a"): "FAILURE"})

    def test_an_unfinished_rerun_and_a_namesake_do_not_hide(self):
        old = {"name": "a", "conclusion": "SUCCESS", "startedAt": "2026-12-01T10:00:00Z"}
        queued = {"name": "a", "conclusion": "", "status": "QUEUED", "startedAt": "0001-01-01T00:00:00Z"}
        for two in ([old, queued], [queued, old]):
            self.assertEqual(pg.check_results(two), {("", "a"): "QUEUED"})
        other = dict(old, conclusion="FAILURE", workflowName="Other", startedAt="2026-12-01T09:00:00Z")
        self.one("the check a is failure", pull(statusCheckRollup=pull()["statusCheckRollup"] + [old, other]))

    def test_red_base(self):
        self.one("CI run of main is failure", main_ci="failure")
        self.one("main has no finished CI run", main_ci=None)

    def test_approval_is_for_this_head_by_another_member(self):
        for r in (review(who="Alice"), review(role="NONE"), review(sha="f" * 40), review(state="COMMENTED"),
                  review(state="DISMISSED"), dict(review(), commit=None)):
            self.one("no approval", pull(reviews=[r]))
        self.one("no approval", pull(reviews=None))

    def test_the_last_decision_of_each_member_counts(self):
        later = "2026-12-01T11:00:00Z"
        for reviews in ([review(), review("CHANGES_REQUESTED", at=later)], [review("CHANGES_REQUESTED", at=later), review()]):
            got = pg.missing(pull(reviews=reviews), [], "success", "c")
            self.assertEqual(got, ["bob asked for changes", "no approval of this head by another member"])
        self.assertEqual(pg.missing(pull(reviews=[review("CHANGES_REQUESTED"), review(at=later)]), [], "success", "c"), [])
        self.assertEqual(pg.missing(pull(reviews=[review(), review("COMMENTED", at=later)]), [], "success", "c"), [])
        self.one("no approval", pull(reviews=[review(), review("DISMISSED", at=later)]))
        self.one("dan asked for changes", pull(reviews=[review(), review("CHANGES_REQUESTED", who="dan", sha="f" * 40)]))

    def test_run_is_named_for_this_head_and_shown(self):
        checks = pull()["statusCheckRollup"] + [{"name": pg.D3D12_CHECK, "conclusion": "SUCCESS"}]
        files = ["d3d12/crates/leonida-gpu/src/draw.rs"]
        for body in ("", f"RUN {HEAD[:7]} 320 s", "RUN 999999999 320 s", f"{HEAD[:9]} looks good", f"RUN\n{HEAD[:9]}"):
            self.one("no comment names a RUN", pull(statusCheckRollup=checks, comments=[comment(body)]), files=files)
        for body in (f"RUN `{HEAD[:9]}`: 320 s, 0 loss", f"intro\r\n**RUN {HEAD}** 320 s\r\nend"):
            self.assertEqual(pg.missing(pull(statusCheckRollup=checks, comments=[comment(body)]), files, "success", "c"), [])
        self.assertEqual(pg.run_reports([comment(f"RUN {HEAD[:9]} 40 s, crash")], HEAD), [("bob", f"RUN {HEAD[:9]} 40 s, crash")])

    def test_d3d12_code_needs_its_check_and_docs_do_not(self):
        self.one(f"the check {pg.D3D12_CHECK} did not run", pull(comments=[comment(f"RUN {HEAD[:9]}")]), files=["d3d12/a.rs"])
        self.assertEqual(pg.missing(pull(), ["d3d12/README.md"], "success", "carol"), [])

    def test_sensitive_paths(self):
        files = [".github/workflows/ci.yml", "AGENTS.md", "docs/AGENTS.md", ".claude/agents/relecteur.md", "tools/a.py"]
        self.assertEqual(pg.sensitive(files), [".github/workflows/ci.yml", "AGENTS.md", ".claude/agents/relecteur.md"])


class MainTest(unittest.TestCase):
    def run_main(self, pr, main_ci="success"):
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(pg, "load", return_value=(pr, ["docs/a.md"], main_ci, "carol")):
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                return pg.main(["7"]), out.getvalue()

    def test_exit_codes(self):
        self.assertEqual(self.run_main(pull())[0], 0)
        code, text = self.run_main(pull(isDraft=True))
        self.assertEqual(code, 1)
        self.assertIn("MISSING  it is a draft", text)

    def test_github_error_is_exit_2(self):
        err = io.StringIO()
        with mock.patch.object(pg, "gh", side_effect=pg.GateError("no access")), contextlib.redirect_stderr(err):
            self.assertEqual(pg.main(["7"]), 2)
        self.assertIn("no access", err.getvalue())

    def test_load_ignores_cancelled_and_unfinished_runs_and_lists_renames(self):
        answers = {"pr": "{}", "run": '[{"event":"pull_request","status":"completed","conclusion":"failure"},'
                   '{"event":"push","status":"in_progress","conclusion":""},'
                   '{"event":"push","status":"completed","conclusion":"cancelled"},'
                   '{"event":"push","status":"completed","conclusion":"success"}]'}

        def fake(args):
            if args[0] == "api":
                return "carol\n" if args[1] == "user" else "new.md\nold.md\n"
            return answers[args[0]]
        with mock.patch.object(pg, "gh", side_effect=fake):
            self.assertEqual(pg.load(7, "o/r", "main"), ({}, ["new.md", "old.md"], "success", "carol"))


if __name__ == "__main__":
    unittest.main()
