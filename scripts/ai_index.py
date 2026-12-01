#!/usr/bin/env python3
"""A local index of the repository for coding agents (docs/ai_index.md): finds the place to read instead of reading files.

    python -I scripts/ai_index.py find "heap reads batch" [--path d3d12/] [--limit 10]   # ranked passages
    python -I scripts/ai_index.py symbol draw_indexed [--path d3d12/]                     # definitions, headings, switches
    python -I scripts/ai_index.py refs LEONIDA_BATCH_HEAP_READS [--path d3d12/]           # every line that names it
    python -I scripts/ai_index.py outline d3d12/crates/leonida-gpu/src/draw.rs            # what a file defines
    python -I scripts/ai_index.py build [--full] | stats
    python -I scripts/ai_index.py mcp                                                     # the same, as an MCP server

Every answer is `path:line`. The index holds the files git tracks (Python, Rust, C++, PowerShell, Markdown and the like,
1 MB at most each), as they are in the working tree. It is an SQLite file in the git directory, never committed, brought up
to date before each answer: only changed files are read again. It reads the repository and nothing else, and runs no code
from it. Standard library only.

Exit 0: an answer. 1: nothing found. 2: a usage, git or SQLite error.
"""
import argparse
import ast
import json
import os
import re
import sqlite3
import subprocess
import sys
import warnings

VERSION = 1
MAX_BYTES = 1_000_000
CHUNK = 40
KINDS = {".py": "python", ".rs": "rust", ".ps1": "powershell", ".md": "markdown", ".h": "cpp", ".hpp": "cpp", ".cpp": "cpp",
         ".c": "cpp", ".toml": "text", ".cmake": "text", ".sh": "text", ".bat": "text", ".cmd": "text", ".yml": "text",
         ".js": "text", ".cjs": "text", ".html": "text", ".comp": "text", ".frag": "text", ".vert": "text", ".hlsl": "text",
         ".txt": "text"}
RUST = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:(?:default|async|unsafe|const|extern(?:\s+\"[^\"]*\")?)\s+)*"
                  r"(fn|struct|enum|union|trait|mod|type|const|static(?:\s+mut)?|macro_rules!)\s+([A-Za-z_]\w*)")
CPP = re.compile(r"^\s*(?:template\s*<.*>\s*)?(class|struct|enum(?:\s+class)?|union|namespace|#define)\s+([A-Za-z_]\w*)")
CPP_FN = re.compile(r"^\s*(?:[A-Za-z_][\w:<>,\[\]]*(?:\s*[*&]+\s*|\s+))+([A-Za-z_~][\w:~]*)\s*\(([^=;{]|=(?=[^;{]*\)))*"
                    r"(?:$|\{|:)")
CPP_NOT = re.compile(r"^\s*(?:return|else|if|for|while|switch|case|do|throw|delete|new|goto|using|typedef|co_return|std::unique_lock|std::lock_guard|"
                     r"std::scoped_lock)\b")
PS = re.compile(r"^\s*function\s+([\w:-]+)", re.I)
HEADING = re.compile(r"^(#{1,6})\s+(.+?)\s*#*\s*$")
SWITCH_ROW = re.compile(r"^\|\s*`(LEONIDA_\w+)`\s*\|(.*)\|\s*$")


SCHEMA = [f"DROP TABLE IF EXISTS {t}" for t in ("file", "symbol", "chunk", "body")] + [
    "CREATE TABLE file(id INTEGER PRIMARY KEY, path TEXT UNIQUE, size INTEGER, mtime INTEGER)",
    "CREATE TABLE symbol(file INTEGER, name TEXT, kind TEXT, line INTEGER, sig TEXT, doc TEXT)",
    "CREATE INDEX symbol_name ON symbol(name COLLATE NOCASE)", "CREATE INDEX symbol_file ON symbol(file)",
    "CREATE TABLE chunk(id INTEGER PRIMARY KEY, file INTEGER, line INTEGER)", "CREATE INDEX chunk_file ON chunk(file)",
    "CREATE VIRTUAL TABLE body USING fts5(path, text, tokenize=\"unicode61 tokenchars '_'\")"]


class IndexError_(Exception):
    pass


def git(root, *args, binary=False):
    try:
        p = subprocess.run(["git", "-C", root, *args], capture_output=True)
    except OSError as e:
        raise IndexError_(f"cannot run git: {e}") from e
    if p.returncode:
        raise IndexError_(p.stderr.decode("utf-8", "replace").strip() or f"git exited with {p.returncode}")
    return p.stdout if binary else p.stdout.decode("utf-8", "replace")


def find_root(start):
    return git(start, "rev-parse", "--show-toplevel").strip()


def python_symbols(text):
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        try:
            tree = ast.parse(text)
        except (SyntaxError, ValueError, RecursionError, MemoryError):
            return
    stack = [(tree, "")]
    while stack:
        node, prefix = stack.pop()
        for child in ast.iter_child_nodes(node):
            if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                kind = "class" if isinstance(child, ast.ClassDef) else "def"
                doc = (ast.get_docstring(child) or "").split("\n", 1)[0]
                yield child.name, kind, child.lineno, prefix + child.name, doc
                stack.append((child, prefix + child.name + "."))
            elif isinstance(child, (ast.Assign, ast.AnnAssign)):
                for t in [] if prefix else child.targets if isinstance(child, ast.Assign) else [child.target]:
                    if isinstance(t, ast.Name) and t.id.isupper():
                        yield t.id, "const", child.lineno, t.id, ""
            elif isinstance(child, (ast.stmt, ast.ExceptHandler)):
                stack.append((child, prefix))            # definitions under an if, a try or a with


def rust_symbols(lines):
    doc = []
    for n, line in enumerate(lines, 1):
        s = line.strip()
        if s.startswith("///"):
            doc.append(s[3:].strip())
            continue
        m = RUST.match(line)
        if m:
            yield m.group(2), m.group(1).replace("!", "").split()[0], n, s.rstrip("{ ")[:160], (doc[0] if doc else "")
        if not s.startswith("#["):
            doc = []


def cpp_symbols(lines):
    for n, line in enumerate(lines, 1):
        m = CPP.match(line)
        if m and ("{" in line or not line.rstrip().endswith(";")):
            yield m.group(2), m.group(1).split()[0].lstrip("#"), n, line.strip()[:160], ""
            continue
        m = None if CPP_NOT.match(line) else CPP_FN.match(line)
        if m:
            yield m.group(1).rsplit("::", 1)[-1], "fn", n, line.strip()[:160], ""


def symbols(path, kind, text):
    """(name, kind, line, signature, first line of its documentation) of what a file defines."""
    lines = text.split("\n")
    if kind == "python":
        yield from python_symbols(text)
    elif kind == "rust":
        yield from rust_symbols(lines)
    elif kind == "cpp":
        yield from cpp_symbols(lines)
    elif kind == "powershell":
        for n, line in enumerate(lines, 1):
            m = PS.match(line)
            if m:
                yield m.group(1), "function", n, line.strip()[:160], ""
    elif kind == "markdown":
        fence = False
        for n, line in enumerate(lines, 1):
            if line.lstrip().startswith(("```", "~~~")):
                fence = not fence
            m = None if fence else HEADING.match(line)
            if m:
                yield m.group(2), "heading", n, m.group(2), ""
            m = SWITCH_ROW.match(line) if path.endswith("switches.md") else None
            if m:
                yield m.group(1), "switch", n, m.group(1), re.split(r"(?<!\\)\|", m.group(2))[-1].strip()[:200]


class Index:
    def __init__(self, root, db=None):
        self.root = root
        if db is None:
            folder = os.path.join(root, git(root, "rev-parse", "--git-path", "ai-index").strip())
            os.makedirs(folder, exist_ok=True)
            db = os.path.join(folder, "index.sqlite")
        self.path = db
        try:
            self.db = self.open()
        except sqlite3.DatabaseError as e:               # a file cut short by a crash or written by something else
            if isinstance(e, sqlite3.OperationalError):  # busy, locked, disk: not a reason to throw another's index away
                raise
            for end in ("", "-wal", "-shm", "-journal"):
                if os.path.exists(db + end):
                    os.remove(db + end)
            self.db = self.open()

    def open(self):
        db = sqlite3.connect(self.path, timeout=300, isolation_level=None)
        try:
            if db.execute("PRAGMA user_version").fetchone()[0] != VERSION:
                with db:
                    db.execute("BEGIN IMMEDIATE")        # one process makes the tables, the others wait and see them
                    if db.execute("PRAGMA user_version").fetchone()[0] != VERSION:
                        for statement in SCHEMA:
                            db.execute(statement)
                        db.execute(f"PRAGMA user_version={VERSION}")
            return db
        except BaseException:
            db.close()
            raise

    def close(self):
        self.db.close()

    def wanted(self):
        out = {}
        for raw in git(self.root, "ls-files", "-z", "--cached", binary=True).split(b"\0"):
            path = raw.decode("utf-8", "replace")
            kind = KINDS.get(os.path.splitext(path)[1].lower())
            if kind is None:
                continue
            full = os.path.join(self.root, path)
            try:
                st = os.lstat(full)
            except OSError:
                continue
            if st.st_size <= MAX_BYTES and os.path.isfile(full) and not os.path.islink(full):
                out[path] = (kind, full, st.st_size, st.st_mtime_ns)
        return out

    def drop(self, file):
        self.db.execute("DELETE FROM body WHERE rowid IN (SELECT id FROM chunk WHERE file=?)", (file,))
        self.db.execute("DELETE FROM chunk WHERE file=?", (file,))
        self.db.execute("DELETE FROM symbol WHERE file=?", (file,))
        self.db.execute("DELETE FROM file WHERE id=?", (file,))

    def refresh(self, full=False):
        """Reads again what changed. Returns (files read, files removed)."""
        wanted = self.wanted()
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            known = {p: (i, s, m) for i, p, s, m in self.db.execute("SELECT id, path, size, mtime FROM file")}
            gone = [p for p in known if p not in wanted]
            changed = [p for p, (_, _, size, mtime) in wanted.items() if full or known.get(p, (0, -1, -1))[1:] != (size, mtime)]
            for p in gone + [p for p in changed if p in known]:
                self.drop(known[p][0])
            for p in changed:
                self.add(p, *wanted[p])
        return len(changed), len(gone)

    def add(self, path, kind, full, size, mtime):
        try:
            with open(full, "rb") as f:
                data = f.read()
        except OSError:
            return
        if b"\0" in data[:8192]:
            return
        text = data.decode("utf-8-sig", "replace").replace("\r\n", "\n")
        file = self.db.execute("INSERT INTO file(path, size, mtime) VALUES(?,?,?)", (path, size, mtime)).lastrowid
        self.db.executemany("INSERT INTO symbol VALUES(?,?,?,?,?,?)",
                            [(file, n, k, line, sig, doc) for n, k, line, sig, doc in symbols(path, kind, text)])
        lines = text.split("\n")
        for start in range(0, len(lines), CHUNK):
            body = "\n".join(lines[start:start + CHUNK])
            if body.strip():
                chunk = self.db.execute("INSERT INTO chunk(file, line) VALUES(?,?)", (file, start + 1)).lastrowid
                self.db.execute("INSERT INTO body(rowid, path, text) VALUES(?,?,?)", (chunk, path, body))

    def find(self, query, path="", limit=10):
        """Passages that hold every word, best first; with none, the ones that hold most."""
        words = [w for w in re.findall(r"\w+", query) if w]
        if not words:
            return []
        out = []
        for joint in (" AND ", " OR "):
            match = joint.join(f'"{w}"*' if len(w) > 2 else f'"{w}"' for w in words)
            rows = self.db.execute(
                "SELECT file.path, chunk.line, body.text FROM body JOIN chunk ON chunk.id = body.rowid JOIN file ON "
                "file.id = chunk.file WHERE body MATCH ? AND substr(file.path, 1, ?) = ? ORDER BY bm25(body, 2.0, 1.0), "
                "file.path, chunk.line LIMIT ?", (match, len(path), path, limit)).fetchall()
            low = [w.lower() for w in words]
            for p, line, text in rows:
                lines = text.split("\n")
                at = max(range(len(lines)), key=lambda i: (sum(w in lines[i].lower() for w in low), -i))
                out.append((p, line + at, lines[at].strip()[:200]))
            if out or len(words) == 1:
                break
        return out

    def symbol(self, name, path="", limit=20):
        """Definitions: the exact name first, then names that start with it, then names that contain it."""
        like = re.sub(r"([\\%_])", r"\\\1", name)
        return [(p, line, kind, sig, doc) for p, line, kind, sig, doc in self.db.execute(
            "SELECT file.path, line, kind, sig, doc FROM symbol JOIN file ON file.id = symbol.file WHERE "
            "name LIKE ? ESCAPE '\\' AND substr(file.path, 1, ?) = ? ORDER BY name <> ?, "
            "name NOT LIKE ? ESCAPE '\\', length(name), file.path, line LIMIT ?",
            (f"%{like}%", len(path), path, name, f"{like}%", limit))]

    def outline(self, path):
        return list(self.db.execute("SELECT line, kind, sig, doc FROM symbol JOIN file ON file.id = symbol.file WHERE "
                                    "file.path = ? ORDER BY line", (path.replace("\\", "/"),)))

    def refs(self, name, path="", limit=50):
        """Every tracked line that holds the text, from git itself."""
        p = subprocess.run(["git", "-C", self.root, "grep", "-nIF", "-e", name], capture_output=True)
        if p.returncode > 1:
            raise IndexError_(p.stderr.decode("utf-8", "replace").strip())
        out = []
        for line in p.stdout.decode("utf-8", "replace").split("\n"):
            m = re.match(r"(.+?):(\d+):(.*)", line)
            if m and m.group(1).startswith(path) and len(out) < limit:
                out.append((m.group(1), int(m.group(2)), m.group(3).strip()[:200]))
        return out

    def stats(self):
        one = lambda q: self.db.execute(q).fetchone()[0]  # noqa: E731
        return {"files": one("SELECT count(*) FROM file"), "symbols": one("SELECT count(*) FROM symbol"),
                "passages": one("SELECT count(*) FROM chunk"), "bytes": os.path.getsize(self.path)}


def shown(kind, sig, doc):
    head = sig if re.search(rf"\b{kind}\b", sig) else f"{kind} {sig}"
    return head + (f"  -- {doc}" if doc else "")


def answer(ix, what, text, path="", limit=0):
    """The lines that answer one question, as text."""
    ix.refresh()
    path = path.replace("\\", "/")
    path = path[2:] if path.startswith("./") else path
    if what == "find":
        return [f"{p}:{n}: {t}" for p, n, t in ix.find(text, path, limit or 10)]
    if what == "symbol":
        return [f"{p}:{n}: {shown(k, s, d)}" for p, n, k, s, d in ix.symbol(text, path, limit or 20)]
    if what == "refs":
        return [f"{p}:{n}: {t}" for p, n, t in ix.refs(text, path, limit or 50)]
    return [f"{text}:{n}: {shown(k, s, d)}" for n, k, s, d in ix.outline(text)[:limit or 400]]


TOOLS = {"find": "Ranked passages of the repository that hold the words. Start here.",
         "symbol": "Where a function, type, constant, document heading or LEONIDA_ switch is defined.",
         "refs": "Every tracked line that holds an exact text.",
         "outline": "What one file defines, with lines; `text` is its path from the repository root."}


def rpc(ix, message):
    """The answer to one JSON-RPC message of the Model Context Protocol, or None for a notification."""
    method, ident = message.get("method"), message.get("id")
    if ident is None:
        return None
    params = message.get("params") or {}
    if not isinstance(params, dict) or not isinstance(params.get("arguments") or {}, dict):
        return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32602, "message": "params is not an object"}}
    if method == "initialize":
        result = {"protocolVersion": params.get("protocolVersion", "2025-06-18"), "capabilities": {"tools": {}},
                  "serverInfo": {"name": "mandy-index", "version": str(VERSION)}}
    elif method == "ping":
        result = {}
    elif method == "tools/list":
        schema = {"type": "object", "required": ["text"], "properties": {
            "text": {"type": "string"}, "path": {"type": "string", "description": "only paths that start with this"},
            "limit": {"type": "integer", "minimum": 1, "maximum": 400}}}
        result = {"tools": [{"name": n, "description": d, "inputSchema": schema, "annotations": {"readOnlyHint": True}}
                            for n, d in TOOLS.items()]}
    elif method == "tools/call":
        args = params.get("arguments") or {}
        name, text, path, limit = params.get("name"), args.get("text"), args.get("path") or "", args.get("limit") or 0
        if (not isinstance(name, str) or name not in TOOLS or not isinstance(text, str) or not isinstance(path, str)
                or not isinstance(limit, int) or len(text) > 1000 or "\0" in text or "\0" in path):
            return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32602, "message": "bad tool call"}}
        try:
            lines, bad = answer(ix, name, text, path, max(0, min(limit, 400))), False
        except Exception as e:                           # one bad question must not end the server
            lines, bad = [f"{type(e).__name__}: {e}".encode("utf-8", "replace").decode("utf-8")], True
        result = {"content": [{"type": "text", "text": "\n".join(lines) or "nothing found"}], "isError": bad}
    else:
        return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32601, "message": f"no method {method}"}}
    return {"jsonrpc": "2.0", "id": ident, "result": result}


def serve(ix, source, sink):
    for line in source:
        try:
            message = json.loads(line)
        except ValueError:
            message = None
        if isinstance(message, dict):
            reply = rpc(ix, message)
        else:
            reply = {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "not a JSON object"}}
        if reply is not None:
            sink.write((json.dumps(reply) + "\n").encode("utf-8"))
            sink.flush()


def main(argv=None):
    ap = argparse.ArgumentParser(description="A local index of the repository for coding agents.")
    sub = ap.add_subparsers(dest="what", required=True)
    for name, text in TOOLS.items():
        p = sub.add_parser(name, help=text)
        p.add_argument("text")
        p.add_argument("--path", default="", help="only paths that start with this")
        p.add_argument("--limit", type=int, default=0)
    sub.add_parser("build", help="bring the index up to date").add_argument("--full", action="store_true")
    sub.add_parser("stats", help="what the index holds")
    sub.add_parser("mcp", help="serve the same questions over stdio (Model Context Protocol)")
    a = ap.parse_args(argv)
    try:
        ix = Index(find_root(os.path.dirname(os.path.abspath(__file__))))
        try:
            if a.what == "mcp":
                serve(ix, sys.stdin.buffer, sys.stdout.buffer)
                return 0
            if a.what == "build":
                print("%d files read, %d removed" % ix.refresh(a.full))
                return 0
            if a.what == "stats":
                ix.refresh()
                print(json.dumps(ix.stats()))
                return 0
            lines = answer(ix, a.what, a.text, a.path, max(0, a.limit))
        finally:
            ix.close()
    except (IndexError_, sqlite3.Error, OSError) as e:
        print(f"ERROR: {e}", file=sys.stderr)
        return 2
    print("\n".join(lines) if lines else "nothing found")
    return 0 if lines else 1


if __name__ == "__main__":
    try:  # a redirected stdout is strict ANSI code page under -I; write '?' for what it cannot encode
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError, OSError):
        pass
    sys.exit(main())
