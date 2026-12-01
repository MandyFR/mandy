"""scripts/claims.py: the claim board from hand-written comments (no network)."""
import contextlib
import datetime
import importlib.util
import io
import os
import unittest
from unittest import mock

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
spec = importlib.util.spec_from_file_location("claims", os.path.join(ROOT, "scripts", "claims.py"))
cl = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cl)

T = "2026-12-01T1{}:00:00Z"
PULLS = {7: {"title": "Heap reads", "who": "bob", "files": ["d3d12/src/draw.rs"]}}


def say(body, who="alice", hour=0):
    return {"author": {"login": who}, "body": body, "createdAt": T.format(hour)}


def rows(*comments, pulls=PULLS):
    return cl.board(cl.entries(list(comments)), pulls)


class BoardTest(unittest.TestCase):
    def test_a_claim_with_paths(self):
        self.assertEqual(rows(say("claiming: GPU-1 faster batches [paths: d3d12/src, `docs/a.md`]")),
                         [{"id": "GPU-1", "who": "alice", "what": "faster batches", "paths": ["d3d12/src", "docs/a.md"],
                           "since": T.format(0), "pr": None, "also": []}])

    def test_shapes_of_the_line(self):
        for body in ("claiming: GPU-1", "Claiming: gpu-1 x", "- claiming: GPU-1", "`claiming: GPU-1 x`", "hello\r\nclaiming: GPU-1\r\n", "**claiming:** GPU-1",
                     "**claiming: GPU-1**"):
            self.assertEqual([r["id"].upper() for r in rows(say(body))], ["GPU-1"], body)
        for body in ("> claiming: GPU-1", "I am claiming GPU-1", "claiming:", ""):
            self.assertEqual(rows(say(body)), [], body)

    def test_the_first_claim_holds_whatever_the_order_of_the_answer(self):
        got = rows(say("claiming: GPU-1 b", "bob", 2), say("claiming: gpu-1 a", "alice", 1))
        self.assertEqual([(r["who"], r["also"]) for r in got], [("alice", ["bob"])])

    def test_release_and_done_are_the_author_s(self):
        self.assertEqual(rows(say("claiming: A x"), say("releasing: A", hour=1)), [])
        self.assertEqual(len(rows(say("claiming: A x"), say("releasing: A", "bob", 1))), 1)
        self.assertEqual(rows(say("claiming: A x"), say("done: A -> #7", hour=1))[0]["pr"], 7)
        self.assertIsNone(rows(say("claiming: A x"), say("done: A -> #7", "bob", 1))[0]["pr"])
        self.assertEqual(rows(say("claiming: A x"), say("done: A -> #8", hour=1)), [])      # merged or closed
        self.assertEqual(rows(say("claiming: A x"), say("releasing: A", hour=1), say("claiming: A y", "bob", 2))[0]["who"], "bob")

    def test_a_claim_that_lives_is_never_lost(self):
        closed = [say("claiming: A x"), say("done: A -> #8", hour=1)]
        self.assertEqual(rows(*closed, say("claiming: A y", "bob", 2))[0]["who"], "bob")
        self.assertEqual(rows(*closed, say("claiming: A again", hour=2))[0]["what"], "again")
        both = [say("claiming: A x"), say("claiming: A y", "bob", 1), say("claiming: A z", "carol", 2)]
        got = rows(*both, say("releasing: A", hour=3))
        self.assertEqual([(r["who"], r["also"], r["since"]) for r in got], [("bob", ["carol"], T.format(1))])
        self.assertEqual(rows(*both, say("done: A -> #8", hour=3))[0]["who"], "bob")
        two = both[:2]
        self.assertEqual(rows(*two, say("releasing: A", "bob", 3), say("done: A -> #8", hour=4)), [])
        self.assertEqual(rows(*two, say("done: A -> #9", "bob", 3), say("releasing: A", hour=4)), [])
        self.assertEqual(rows(*two, say("done: A -> #7", "bob", 3), say("releasing: A", hour=4))[0]["pr"], 7)
        got = rows(*both, say("done: A -> #8", hour=3), say("claiming: A w", "dan", 4))
        self.assertEqual([(r["who"], r["also"]) for r in got], [("bob", ["carol", "dan"])])

    def test_state(self):
        row = rows(say("claiming: A x"))[0]
        day = datetime.datetime(2026, 12, 2, 10, tzinfo=datetime.timezone.utc)
        self.assertEqual(cl.state(row, day, 72), "claimed")
        self.assertEqual(cl.state(row, day, 12), "stale")
        self.assertEqual(cl.state(dict(row, pr=7), day, 12), "#7")
        self.assertEqual(cl.state(dict(row, since=""), day, 12), "claimed")

    def test_nearby(self):
        got = rows(say("claiming: A faster batches [paths: d3d12/src]"))
        self.assertEqual(len(cl.nearby(got, PULLS, ["d3d12/src/draw.rs"], "")), 2)
        self.assertEqual(len(cl.nearby(got, PULLS, ["d3d12"], "")), 2)
        self.assertEqual(cl.nearby(got, PULLS, ["d3d12/src2/draw.rs"], ""), [])
        self.assertEqual(len(cl.nearby(got, PULLS, [], "Batches")), 1)
        self.assertEqual(cl.nearby(got, PULLS, [], "heap reads"), ["#7 by bob: Heap reads"])
        self.assertEqual(cl.nearby(got, PULLS, [], ""), [])


class MainTest(unittest.TestCase):
    def run_main(self, *argv, comments=(), pulls=PULLS):
        out = io.StringIO()
        with mock.patch.object(cl, "load", return_value=(list(comments), pulls)), contextlib.redirect_stdout(out):
            return cl.main(list(argv)), out.getvalue()

    def test_board(self):
        code, text = self.run_main(comments=[say("claiming: A x"), say("finding: a bug", "bob", 1)])
        self.assertEqual(code, 0)
        self.assertIn("A  alice  x", text)
        self.assertIn("no claim  #7  bob  Heap reads", text)
        self.assertIn("finding  bob  a bug", text)
        self.assertEqual(self.run_main(pulls={})[1].strip(), "nothing claimed, no open pull request")

    def test_paths(self):
        self.assertEqual(self.run_main("--paths", "d3d12/")[0], 1)
        self.assertEqual(self.run_main("--paths", "viewer/"), (0, "nobody is there\n"))

    def test_no_issue_is_an_error(self):
        err = io.StringIO()
        with mock.patch.object(cl, "gh_json", return_value=[]), contextlib.redirect_stderr(err):
            self.assertEqual(cl.main([]), 2)
        self.assertIn("no open issue", err.getvalue())


if __name__ == "__main__":
    unittest.main()
