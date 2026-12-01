"""scripts/ai_index.py on a small repository made here: definitions, ranked passages, refresh, the MCP answers."""
import importlib.util
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
spec = importlib.util.spec_from_file_location("ai_index", os.path.join(ROOT, "scripts", "ai_index.py"))
ai = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ai)

FILES = {
    "tools/a.py": '\ufeffLIMIT = 3\n\n\nclass Reader:\n    """Reads a heap."""\n\n    def next_row(self):\n        return LIMIT\n'
                  '\n\ntry:\n    def inner():\n        pass\nexcept E:\n    WIDE: int = 3\n',
    "d3d12/src/draw.rs": "use x;\n\n/// Ends the batch early.\n/// More.\n#[inline]\npub(crate) unsafe fn end_batch(a: u32) {\n}\n"
                         "pub const MAX_ROWS: usize = 4;\nstatic mut COUNT: u32 = 0;\nmacro_rules! row { () => {} }\n",
    "runtime/x.cpp": "class Pool {\n};\nstruct Fwd;\nint Pool::take(int n) {\n  if (n) {\n  }\n}\n#define WIDE 4\n"
                     "struct One { int x; };\n  ULONG Release() override { return 1; }\n  int x = call(3);\n  return call(4);\n"
                     "  other(5);\nvoid later(int);\n",
    "scripts/p.ps1": "function Get-Thing {\n}\n",
    "docs/n.md": "# Title\n\n```sh\n# not a heading\n```\n\n## The heap reads rule\n\nwords about a heap and its reads\n",
    "d3d12/src/sw.rs": '/// Whether heap reads stay in a batch.\nfn heap() -> bool { asked!("LEONIDA_HEAP") }\n',
    "blob.bin": "end_batch",
}


@unittest.skipUnless(shutil.which("git"), "needs git")
class IndexTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name
        self.git("init", "-q")
        for path, text in FILES.items():
            self.write(path, text)
        self.git("add", "-A")
        self.ix = ai.Index(self.root)
        self.ix.refresh()

    def tearDown(self):
        self.ix.close()
        self.tmp.cleanup()

    def git(self, *args):
        subprocess.run(["git", "-C", self.root, *args], check=True, capture_output=True)

    def write(self, path, text):
        full = os.path.join(self.root, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)

    def names(self, path):
        return [(n, k, s.split("(")[0]) for n, k, s, _ in self.ix.outline(path)]

    def test_definitions(self):
        self.assertEqual(self.names("tools/a.py"), [(1, "const", "LIMIT"), (4, "class", "Reader"), (7, "def", "Reader.next_row"),
                                                    (12, "def", "inner"), (15, "const", "WIDE")])
        self.assertEqual([(n, k) for n, k, _, _ in self.ix.outline("d3d12\\src\\draw.rs")],
                         [(6, "fn"), (8, "const"), (9, "static"), (10, "macro_rules")])
        self.assertEqual([(n, k) for n, k, _, _ in self.ix.outline("runtime/x.cpp")],
                         [(1, "class"), (4, "fn"), (8, "define"), (9, "struct"), (10, "fn")])
        self.assertEqual(self.names("scripts/p.ps1"), [(1, "function", "function Get-Thing {")])
        self.assertEqual(self.names("docs/n.md"), [(1, "heading", "Title"), (7, "heading", "The heap reads rule")])

    def test_a_long_expression_is_read_quickly(self):
        start = time.monotonic()
        list(ai.cpp_symbols(["  " + "ab&&" * 4000 + "c(", "std::unique_lock<M> lock(m);", "int a&b&c&d e(f);"]))
        self.assertLess(time.monotonic() - start, 5)
        self.assertEqual([x[0] for x in ai.cpp_symbols(["  std::unique_lock lock(m)", "Foo* make(int a) {", "Foo &ref()"])],
                         ["make", "ref"])

    def test_documentation_and_switches(self):
        self.assertEqual(self.ix.symbol("end_batch")[0][4], "Ends the batch early.")
        self.assertEqual(self.ix.symbol("Reader")[0][4], "Reads a heap.")
        self.assertEqual([r[:3] + r[4:] for r in self.ix.symbol("LEONIDA_HEAP")],
                         [("d3d12/src/sw.rs", 2, "switch", "Whether heap reads stay in a batch.")])

    def test_symbol_order_and_path(self):
        self.write("z.py", "def batch():\n    pass\n\n\ndef batch_end():\n    pass\n")
        self.git("add", "-A")
        self.ix.refresh()
        self.assertEqual([r[:2] for r in self.ix.symbol("batch")], [("z.py", 1), ("z.py", 5), ("d3d12/src/draw.rs", 6)])
        self.assertEqual([r[0] for r in self.ix.symbol("batch", "d3d12/")], ["d3d12/src/draw.rs"])
        self.assertEqual(self.ix.symbol("%"), [])

    def test_find(self):
        self.assertEqual(self.ix.find("heap reads rule")[0][:2], ("docs/n.md", 7))
        self.assertTrue(self.ix.find("heap zebra"))                       # no passage has both: the ones with most
        self.assertEqual(self.ix.find("zebra"), [])
        self.assertEqual(self.ix.find('" OR * ('), [])
        self.assertEqual({p for p, _, _ in self.ix.find("heap", "tools/")}, {"tools/a.py"})

    def test_refs_take_the_text_as_it_is(self):
        self.assertEqual(self.ix.refs("end_batch"), [("blob.bin", 1, "end_batch"),
                                                     ("d3d12/src/draw.rs", 6, "pub(crate) unsafe fn end_batch(a: u32) {")])
        self.assertEqual(self.ix.refs("end.batch"), [])
        self.assertEqual(self.ix.refs("--help"), [])

    def test_refresh_reads_only_what_changed(self):
        self.assertEqual(self.ix.refresh(), (0, 0))
        self.write("tools/a.py", "def other_name():\n    pass\n")
        self.write("untracked.py", "def never():\n    pass\n")
        os.remove(os.path.join(self.root, "scripts/p.ps1"))
        self.assertEqual(self.ix.refresh(), (1, 1))
        self.assertEqual(self.names("tools/a.py"), [(1, "def", "other_name")])
        self.assertEqual(self.ix.find("Reader"), [])
        self.assertEqual(self.ix.symbol("never"), [])
        self.assertEqual(self.ix.refresh(full=True), (5, 0))

    def test_odd_files(self):
        self.write("bad.py", "def broken(:\n")
        self.write("big.md", "# Big\n" + "x" * ai.MAX_BYTES)
        self.write("zero.txt", "a\0b zebra")
        self.git("add", "-A")
        self.ix.refresh()
        self.assertTrue(self.ix.find("broken"))
        self.assertEqual(self.ix.symbol("Big"), [])
        self.assertEqual(self.ix.find("zebra"), [])

    def test_paths_as_windows_writes_them(self):
        self.assertTrue(ai.answer(self.ix, "find", "batch", "d3d12\\src"))
        self.assertTrue(ai.answer(self.ix, "symbol", "end_batch", "./d3d12/s"))
        self.assertEqual(len(ai.answer(self.ix, "refs", "end_batch", "d3d12/s")), 1)

    def test_several_first_uses_at_once(self):
        root = self.root
        code = ("import importlib.util as u,sys\ns=u.spec_from_file_location('a',sys.argv[1]);m=u.module_from_spec(s)\n"
                "s.loader.exec_module(m);i=m.Index(sys.argv[2]);i.refresh();print(len(i.symbol('Reader')))")
        path = self.ix.path
        self.ix.close()
        os.remove(path)
        run = [subprocess.Popen([sys.executable, "-I", "-c", code, spec.origin, root], stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, text=True) for _ in range(4)]
        self.assertEqual([(p.communicate(timeout=120)[0].strip(), p.returncode) for p in run], [("1", 0)] * 4)
        self.ix = ai.Index(root)

    def test_a_broken_index_is_made_again(self):
        path = self.ix.path
        self.ix.close()
        with open(path, "wb") as f:
            f.write(b"not a database" * 100)
        self.ix = ai.Index(self.root)
        self.ix.refresh()
        self.assertTrue(self.ix.symbol("Reader"))

    def test_the_index_is_not_in_the_tree(self):
        out = subprocess.run(["git", "-C", self.root, "status", "--porcelain", "--ignored"], capture_output=True, text=True)
        self.assertNotIn("ai-index", out.stdout)
        self.assertGreater(self.ix.stats()["symbols"], 5)

    def test_mcp(self):
        def call(method, **params):
            return {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
        asked = [call("initialize", protocolVersion="2025-06-18"), {"jsonrpc": "2.0", "method": "notifications/initialized"},
                 call("tools/list"), call("tools/call", name="symbol", arguments={"text": "Reader"}),
                 call("tools/call", name="find", arguments={"text": "zebra"}), call("tools/call", name="rm", arguments={"text": "x"}),
                 call("tools/call", name="find", arguments={"text": 3}), call("nope"),
                 call("tools/call", name="refs", arguments={"text": "a\0"}), call("tools/call", name="find", arguments=[1]),
                 call("tools/call", name=["find"], arguments={"text": "x"}), dict(call("ping"), params=[1]),
                 call("tools/call", name="find", arguments={"text": "x" * 40000}),
                 call("tools/call", name="symbol", arguments={"text": "\ud800"})]
        sink = io.BytesIO()
        ai.serve(self.ix, io.BytesIO("\n".join([json.dumps(m) for m in asked] + ["[broken"]).encode()), sink)
        got = [json.loads(x) for x in sink.getvalue().splitlines()]
        self.assertEqual(len(got), 14)
        self.assertEqual({t["name"] for t in got[1]["result"]["tools"]}, set(ai.TOOLS))
        self.assertEqual(got[2]["result"]["content"][0]["text"], "tools/a.py:4: class Reader  -- Reads a heap.")
        self.assertEqual(got[3]["result"]["content"][0]["text"], "nothing found")
        self.assertEqual([g["error"]["code"] for g in got[4:] if "error" in g],
                         [-32602, -32602, -32601, -32602, -32602, -32602, -32602, -32602, -32700])


if __name__ == "__main__":
    unittest.main()
