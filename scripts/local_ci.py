"""Run the CI of a git.leonida.now pull request on this PC and post the result on the pull request.

The project's Forgejo has no runners yet, so a contributor runs the checks the GitHub workflows ran
(.github/workflows/ci.yml, no-game-data.yml, d3d12.yml) on their own machine and posts a short summary:

    python -I scripts/local_ci.py --pr 2 [--pr 3] [--no-post] [--quick] [--full]

(scripts/run_ci_local.ps1 is the same from PowerShell.) Each pull request is fetched from the leonida-now remote,
merged into main in a temporary worktree under %TEMP%\\mandy-ci (the user's checkout is never touched), checked, and
the worktree is removed. Full logs stay in %TEMP%\\mandy-ci\\<pr>-<sha>\\; the comment carries the result per step, the
SHAs, the machine, and for a failing step its last lines after a scrub that removes absolute paths and the user name.

Posting needs MANDY_FORGEJO_TOKEN: a token limited to commenting and setting commit statuses (CONTRIBUTING.md
says which scopes). It goes to that host's API over HTTPS in an Authorization header, never in a URL, a log or a
file, never follows a redirect, and is removed from any text the comment quotes. A second run on the same head
updates the earlier comment instead of adding one.

The checks run the pull request's own code (its scripts, tests, build.rs files) with your user's rights. Hostile
code could still read what this account can read, Git's stored credentials included: read the diff before running
it. Its steps get only a short allowed list of environment variables (no token, password, proxy or game folder),
Python runs isolated (-I) and writes no bytecode, the reused worktree is cleaned of every untracked file, and a pull
request that changes how the checks run (build.rs, any Cargo.toml, rust-toolchain, .cargo/, conftest.py, pytest.ini,
pyproject.toml, setup.cfg, tox.ini, sitecustomize.py, a .pth file, a .py file at the top of the repository, the
test runners, scripts/check_no_game_data.py, this script, xtask) is refused unless --trust-pr-code is given together
with --expect-head for it.

It never starts the game, and refuses the Rust steps while leonida.exe or gta6rt.exe runs.
"""
import argparse
import base64
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

HOST = "git.leonida.now"
OWNER, REPO = "leonida", "mandy"
REMOTE = "leonida-now"
REMOTE_URL = f"https://{HOST}/{OWNER}/{REPO}.git"
MARKER = "<!-- run_ci_local head={sha} -->"
HEADER = "Local CI (run_ci_local.ps1)"
TAIL_LINES = 15
GAMES = ("leonida.exe", "gta6rt.exe")
# The predicate ci.yml uses to split pytest files from standalone ones.
PYTEST_MARKERS = re.compile(r"^import pytest|^ *HAVE_NUMPY =", re.M)
# The tracked-file check no-game-data.yml runs before check_no_game_data.py.
BINARY_EXT = re.compile(r"\.(rpf|ttpf|xvd|msixvc|dxbc|fssm|spv|spvasm|dds|bk2|awc|r9modeldata|obj|glb|ogg|wav|exe|dll)$",
                        re.I)


# ---------------------------------------------------------------- pure helpers (tested in tests/test_local_ci.py)

def scrub(text, user=None, extra_paths=()):
    """`text` without absolute paths or the user name, for a comment anyone can read."""
    user = user if user is not None else (os.environ.get("USERNAME") or os.environ.get("USER") or "")
    for p in sorted((p for p in extra_paths if p), key=len, reverse=True):
        for form in {p, p.replace("\\", "/")}:
            text = text.replace(form, "<path>")
    text = re.sub(r"[A-Za-z]:[\\/][^\s:'\"<>|]*", "<path>", text)
    text = re.sub(r"(?<![\w.])/(?:c|d|e|home|Users|tmp|mnt|opt|usr|var)/[^\s:'\"<>|]*", "<path>", text)
    if user:
        text = re.sub(re.escape(user), "<user>", text, flags=re.I)
    token = os.environ.get("MANDY_FORGEJO_TOKEN")
    if token and len(token) >= 8:
        text = text.replace(token, "<token>")
    text = re.sub(r"\b[0-9a-f]{40}\b(?=[^\n]*(token|password|authorization))", "<token>", text, flags=re.I)
    return text


def last_lines(text, n=TAIL_LINES):
    lines = [line for line in text.splitlines() if line.strip()]
    return "\n".join(lines[-n:])


def select_tests(paths, read):
    """(standalone, pytest) test files, split with ci.yml's predicate. `read(path)` returns the file's text."""
    standalone, pytest_files = [], []
    for path in sorted(paths):
        text = read(path)
        if PYTEST_MARKERS.search(text) or "__main__" not in text:
            pytest_files.append(path)
        else:
            standalone.append(path)
    return standalone, pytest_files


def auth_header(username, password, token):
    """The Authorization header for the Forgejo API: the token first (scoped, revocable), else Git's stored
    credentials (the account's password: full rights)."""
    if token:
        return "token " + token
    if username and password:
        raw = f"{username}:{password}".encode("utf-8")
        return "Basic " + base64.b64encode(raw).decode("ascii")
    return None


# The only variables the pull request's code gets: what Windows, Python, Rust and the C++ tools need to run. No
# token, password, proxy, Git configuration or game folder (an allow list: a new secret name is never let through).
ALLOWED_VARS = re.compile(r"^(PATH|PATHEXT|SYSTEMROOT|SYSTEMDRIVE|WINDIR|COMSPEC|TEMP|TMP|TMPDIR|HOME|USERPROFILE|"
                          r"HOMEDRIVE|HOMEPATH|USERNAME|USER|LOCALAPPDATA|APPDATA|PROGRAMDATA|ALLUSERSPROFILE|"
                          r"PROGRAMFILES|PROGRAMFILES\(X86\)|PROGRAMW6432|COMMONPROGRAMFILES|COMMONPROGRAMFILES\(X86\)|"
                          r"COMMONPROGRAMW6432|NUMBER_OF_PROCESSORS|PROCESSOR_\w+|OS|LANG|LC_\w+|TERM|"
                          r"CARGO_HOME|RUSTUP_HOME|RUSTUP_TOOLCHAIN|INCLUDE|LIB|LIBPATH|EXTERNAL_INCLUDE|"
                          r"VCINSTALLDIR|VCTOOLSINSTALLDIR|VCTOOLSVERSION|VCTOOLSREDISTDIR|VSINSTALLDIR|VSCMD_\w+|"
                          r"VISUALSTUDIOVERSION|WINDOWSSDK\w*|WINDOWSLIBPATH|UCRTVERSION|UNIVERSALCRTSDKDIR|"
                          r"DEVENVDIR|PLATFORM|FRAMEWORK\w*|PYTHONIOENCODING|PYTHONUTF8)$", re.I)


def safe_env(environ=None):
    """The environment the checks run in: the allowed variables of this one, Python without bytecode files."""
    environ = os.environ if environ is None else environ
    env = {k: v for k, v in environ.items() if ALLOWED_VARS.match(k)}
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    return env


# Files that change how the checks themselves run: a pull request touching one is run only with --trust-pr-code.
SENSITIVE = re.compile(r"(^|/)build\.rs$|(^|/)Cargo\.toml$|(^|/)rust-toolchain(\.toml)?$|(^|/)\.cargo/|"
                       r"(^|/)conftest\.py$|(^|/)pytest\.ini$|(^|/)pyproject\.toml$|(^|/)setup\.cfg$|(^|/)tox\.ini$|"
                       r"(^|/)(site|user)customize\.py$|\.pth$|^[^/]+\.py$|^scripts/run_standalone_tests\.py$|"
                       r"^scripts/run_semantic_tests\.py$|^scripts/check_no_game_data\.py$|^scripts/local_ci\.py$|"
                       r"^scripts/run_ci_local\.ps1$|^d3d12/xtask/", re.I)


def sensitive_changes(changed):
    """The changed paths that alter how the checks run (build scripts, toolchain, test runners, this script)."""
    return [p for p in changed if SENSITIVE.search(p.replace("\\", "/"))]


def parse_credential(output):
    """username and password from `git credential fill` output."""
    values = {}
    for line in output.splitlines():
        key, sep, value = line.partition("=")
        if sep:
            values[key] = value
    return values.get("username"), values.get("password")


def post_problem(pull, head_sha):
    """Why a comment must not go on this pull request ("" = it may): it has to be an open pull request whose head is
    the commit that was checked, so a wrong number or a stale run never lands on someone else's pull request."""
    if not pull or "head" not in pull:
        return "not a pull request"
    if pull.get("state") != "open" or pull.get("merged"):
        return f"the pull request is {'merged' if pull.get('merged') else pull.get('state')}"
    if (pull.get("head") or {}).get("sha") != head_sha:
        return "its head is no longer the commit that was checked"
    return ""


def status_payload(result, steps, target_url=""):
    """The Forgejo commit status for the checked head: context local-ci, so branch protection can require it."""
    failed = [s["name"] for s in steps if s["status"] == "FAIL"]
    if failed:
        description = "Local CI failed: " + ", ".join(failed)
    else:
        description = f"Local CI passed ({sum(1 for s in steps if s['status'] == 'PASS')} steps)"
    if len(description) > 140:
        description = description[:139] + "…"
    payload = {"state": "success" if result == "PASS" else "failure", "context": "local-ci",
               "description": description}
    if target_url:
        payload["target_url"] = target_url
    return payload


# Paths a pull request may change and still get the quick run by default: the launcher, the Setup, scripts and docs.
QUICK_PREFIXES = ("tools/leonida_launcher.py", "tools/launcher_i18n/", "tools/mandy_setup", "tools/mandy_deps.py",
                  "tools/bug_report_info.py", "tools/leonida_mods.py", "tools/leonida_saves.py", "launcher/",
                  "packaging/", "scripts/", "docs/", ".github/", "assets/", "Launcher.bat", "tests/test_")
QUICK_SUFFIXES = (".md",)
# Always part of a quick run: the docs checks and the checks that every tool follows the repository's conventions.
QUICK_ALWAYS = ("tests/test_docs_links.py", "tests/test_docs_cli_flags.py", "tests/test_text_write_line_endings.py",
                "tests/test_tool_stdout_encoding.py", "tests/test_tool_startup.py")


def select_mode(changed, quick=False, full=False):
    """"quick", "normal" or "full". --full wins, then --quick; with neither, a pull request that only changes the
    launcher, the Setup, scripts or docs gets the quick run, anything else the normal one (the CI's checks)."""
    if full:
        return "full"
    if quick:
        return "quick"
    if changed and all(p.startswith(QUICK_PREFIXES) or p.endswith(QUICK_SUFFIXES) for p in changed):
        return "quick"
    return "normal"


def related_tests(changed, tests, read):
    """The test files a quick run takes: the changed test files, the ones that name a changed module or script, and
    QUICK_ALWAYS. `tests` are the repository's test files, `read(path)` their text."""
    picked = {p for p in changed if p in tests}
    stems = set()
    for p in changed:
        name = p.rsplit("/", 1)[-1]
        stem = name.rsplit(".", 1)[0]
        if p.startswith(("tools/", "scripts/")) and name.endswith((".py", ".ps1", ".sh", ".bat")):
            stems.add(stem)
        if p.startswith("tools/launcher_i18n/"):
            stems.add("leonida_launcher")
        if p.startswith("tools/mandy_setup_i18n/"):
            stems.add("mandy_setup")
        if p == "Launcher.bat":
            stems.add("Launcher")
    for t in tests:
        if t in picked:
            continue
        text = read(t)
        if any(re.search(r"\b" + re.escape(stem) + r"\b", text) for stem in stems):
            picked.add(t)
    picked.update(t for t in QUICK_ALWAYS if t in tests)
    return sorted(picked)


def cache_base(environ=None):
    """Where the CI keeps what it reuses between runs: %LOCALAPPDATA%/mandy-ci, else $XDG_CACHE_HOME/mandy-ci."""
    environ = os.environ if environ is None else environ
    base = (environ.get("LOCALAPPDATA") or environ.get("XDG_CACHE_HOME")
            or os.path.join(os.path.expanduser("~"), ".cache"))
    return os.path.join(base, "mandy-ci")


def cargo_target_dir(environ=None):
    """The Rust build cache kept between runs (<cache>/cargo-target), so a run rebuilds only what changed."""
    return os.path.join(cache_base(environ), "cargo-target")


def work_tree_dir(environ=None):
    """The one worktree the CI reuses (<cache>/work): checked out again for each run instead of recreated, so the
    files that did not change keep their times and Rust's incremental build stays valid."""
    return os.path.join(cache_base(environ), "work")


# ---------------------------------------------------------------- how hard this PC can work

GB = 1024 ** 3
RUST_JOB_BYTES = 1.5 * GB   # what one rustc job may take at its peak on this workspace


def free_ram_bytes():
    """The memory free now (Windows: GlobalMemoryStatusEx, Linux: MemAvailable), or None when unknown."""
    if os.name == "nt":
        try:
            import ctypes

            class MemoryStatus(ctypes.Structure):
                _fields_ = [("dwLength", ctypes.c_ulong), ("dwMemoryLoad", ctypes.c_ulong),
                            ("ullTotalPhys", ctypes.c_ulonglong), ("ullAvailPhys", ctypes.c_ulonglong),
                            ("ullTotalPageFile", ctypes.c_ulonglong), ("ullAvailPageFile", ctypes.c_ulonglong),
                            ("ullTotalVirtual", ctypes.c_ulonglong), ("ullAvailVirtual", ctypes.c_ulonglong),
                            ("ullAvailExtendedVirtual", ctypes.c_ulonglong)]
            status = MemoryStatus()
            status.dwLength = ctypes.sizeof(MemoryStatus)
            if ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(status)):
                return int(status.ullAvailPhys)
        except (OSError, AttributeError, ValueError):
            return None
        return None
    try:
        with open("/proc/meminfo", encoding="ascii") as f:
            for line in f:
                if line.startswith("MemAvailable:"):
                    return int(line.split()[1]) * 1024
    except (OSError, ValueError):
        return None
    return None


def plan_jobs(cpus, free_bytes, python=True, rust=True, override=None):
    """How many jobs each group gets on this PC: every logical CPU but one or two left to the user (one on a PC
    with four or fewer), `override` (--jobs) instead when given. With both groups running at once, Python takes a
    third and Rust the rest; Rust jobs are capped so that jobs x 1.5 GB fits in the free memory (fewer jobs on a
    PC short of RAM, at least one). Returns {"cpus", "usable", "python", "rust", "test_threads", "free_gb"}."""
    cpus = max(1, cpus or 1)
    usable = max(1, override) if override else max(1, cpus - (1 if cpus <= 4 else 2))
    ram_cap = max(1, int(free_bytes // RUST_JOB_BYTES)) if free_bytes else usable
    if python and rust:
        py_jobs = max(1, usable // 3)
        rust_jobs = max(1, min(usable - py_jobs, ram_cap))
    elif rust:
        py_jobs, rust_jobs = 0, max(1, min(usable, ram_cap))
    else:
        py_jobs, rust_jobs = (usable if python else 0), 0
    return {"cpus": cpus, "usable": usable, "python": py_jobs, "rust": rust_jobs, "test_threads": max(1, rust_jobs),
            "free_gb": round(free_bytes / GB, 1) if free_bytes else None}


# ---------------------------------------------------------------- what the Rust steps cover

RUST_WORKSPACE_FILES = ("d3d12/Cargo.toml", "d3d12/Cargo.lock", "d3d12/.cargo/", "d3d12/rust-toolchain",
                        "d3d12/clippy.toml", "d3d12/rustfmt.toml")
BUILD_SCRIPTS = ("d3d12/scripts/build-",)
LEONIDA_APP = "d3d12/apps/leonida/"


def is_docs(path):
    """A file that only documents: Markdown anywhere, or anything under d3d12/docs/."""
    return path.endswith(".md") or path.startswith("d3d12/docs/")


def rust_scope(changed, package_dirs, dependencies=None):
    """("none" | "crates" | "workspace", crates). `package_dirs` maps each workspace crate to its folder from the
    repository root (cargo metadata); `dependencies` maps a crate to the workspace crates it depends on. A change to
    a crate tests that crate and the workspace crates that depend on it; a Cargo.toml, Cargo.lock or cargo setting,
    mods/, or any other runtime file outside a crate tests the whole workspace. Docs and d3d12/scripts/ need no
    Rust."""
    crates = set()
    dirs = sorted(((d.rstrip("/") + "/", name) for name, d in package_dirs.items()), key=lambda x: -len(x[0]))
    for path in changed:
        if is_docs(path) or path.startswith("d3d12/scripts/"):
            continue
        if path.startswith(RUST_WORKSPACE_FILES) or path.endswith("Cargo.toml") or path.startswith("mods/"):
            return "workspace", []
        if not path.startswith("d3d12/"):
            continue
        owner = next((name for d, name in dirs if path.startswith(d)), None)
        if owner is None:
            return "workspace", []
        crates.add(owner)
    if not crates:
        return "none", []
    if dependencies:
        grew = True
        while grew:
            grew = False
            for name, deps in dependencies.items():
                if name not in crates and crates & set(deps):
                    crates.add(name)
                    grew = True
    return "crates", sorted(crates)


def build_needed(changed):
    """Whether the shipped build (leonida with its features) is worth its own build: the app crate, the build
    scripts or the cargo files changed. Otherwise the tests' build already compiled the code."""
    return any(p.startswith((LEONIDA_APP,) + BUILD_SCRIPTS + RUST_WORKSPACE_FILES) or
               (p.startswith("d3d12/") and p.endswith("Cargo.toml")) for p in changed)


def linker_env(windows, lld_path, probe_ok):
    """The environment that links with rust-lld on Windows when it is there and a probe link worked; {} otherwise,
    which keeps the default linker."""
    if not (windows and lld_path and probe_ok):
        return {}
    return {"CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER": lld_path,
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS": "-Clinker-flavor=lld-link"}


def existing_comment(comments, head_sha):
    """The id of this script's earlier comment for `head_sha` (or None)."""
    marker = MARKER.format(sha=head_sha)
    for comment in comments:
        if marker in (comment.get("body") or ""):
            return comment.get("id")
    return None


def format_summary(pr, head_sha, main_sha, machine, steps, ai_assisted=False):
    """The comment: overall result, one row per step, then the scrubbed tail of each failing step."""
    failed = [s for s in steps if s["status"] == "FAIL"]
    result = "FAIL" if failed else "PASS"
    out = [MARKER.format(sha=head_sha),
           f"**{HEADER}: {result}**",
           "",
           f"- PR head `{head_sha[:9]}` merged into main `{main_sha[:9]}`",
           f"- Machine: {machine}",
           "",
           "| Step | Result | Details | Time |",
           "|---|---|---|---|"]
    for s in steps:
        out.append(f"| {s['name']} | {s['status']} | {s.get('detail', '')} | {s.get('seconds', 0):.0f} s |")
    for s in failed:
        if s.get("tail"):
            out += ["", f"<details><summary>{s['name']}: last lines</summary>", "", "```", s["tail"], "```",
                    "", "</details>"]
    out += ["", "Run with `scripts/run_ci_local.ps1` while the Forgejo has no runners; full logs stay on the machine "
                "that ran it."]
    if ai_assisted:
        out += ["", "AI-assisted (oreofr-agent)"]
    return "\n".join(out) + "\n", result


# ---------------------------------------------------------------- the run

def git(repo, *args, check=True, capture=True):
    return subprocess.run(["git", "-C", repo, *args], check=check, text=True, encoding="utf-8", errors="replace",
                          stdout=subprocess.PIPE if capture else None, stderr=subprocess.STDOUT if capture else None)


def machine_line():
    def ps(expr):
        try:
            r = subprocess.run(["powershell", "-NoProfile", "-Command", expr], capture_output=True, text=True,
                               timeout=30, errors="replace")
            return " / ".join(v.strip() for v in r.stdout.splitlines() if v.strip())
        except (OSError, subprocess.SubprocessError):
            return ""
    if os.name == "nt":
        cpu = ps("(Get-CimInstance Win32_Processor).Name") or platform.processor()
        gpu = ps("(Get-CimInstance Win32_VideoController).Name")
        system = f"Windows {platform.version()}"
    else:
        cpu, gpu, system = platform.processor() or platform.machine(), "", f"{platform.system()} {platform.release()}"
    parts = [p for p in (cpu, gpu, system, f"Python {platform.python_version()}") if p]
    return scrub(", ".join(parts))


def game_running():
    if os.name != "nt":
        return []
    try:
        r = subprocess.run(["tasklist", "/fo", "csv", "/nh"], capture_output=True, text=True, errors="replace")
    except OSError:
        return []
    names = {line.split(",")[0].strip('"').lower() for line in r.stdout.splitlines() if line}
    return [g for g in GAMES if g in names]


def find_rust_lld():
    """rust-lld.exe from the active Rust toolchain (it ships with rustup), or None."""
    try:
        sysroot = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True,
                                 timeout=60).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return None
    path = os.path.join(sysroot, "lib", "rustlib", "x86_64-pc-windows-msvc", "bin", "rust-lld.exe")
    return path if sysroot and os.path.isfile(path) else None


def probe_lld(lld_path, scratch):
    """Whether rust-lld links a tiny program here (MSVC libraries found): the CI falls back to the default
    linker when it does not."""
    try:
        os.makedirs(scratch, exist_ok=True)
        src = os.path.join(scratch, "lld_probe.rs")
        with open(src, "w", encoding="utf-8", newline="\n") as f:
            f.write("fn main() {}\n")
        r = subprocess.run(["rustc", "-C", f"linker={lld_path}", "-C", "linker-flavor=lld-link", src, "-o",
                            os.path.join(scratch, "lld_probe.exe")], capture_output=True, timeout=120)
        return r.returncode == 0
    except (OSError, subprocess.SubprocessError):
        return False


def workspace_packages(d3d12, repo_root):
    """({crate: folder from the repository root}, {crate: [workspace crates it depends on]}) from cargo metadata,
    or ({}, {}) when cargo cannot tell (the scope then falls back to the whole workspace)."""
    try:
        r = subprocess.run(["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"], cwd=d3d12,
                           capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=300)
        meta = json.loads(r.stdout) if r.returncode == 0 else {}
    except (OSError, subprocess.SubprocessError, ValueError):
        meta = {}
    dirs, deps = {}, {}
    names = {p["name"] for p in meta.get("packages", [])}
    for p in meta.get("packages", []):
        folder = os.path.relpath(os.path.dirname(p["manifest_path"]), repo_root).replace("\\", "/")
        dirs[p["name"]] = folder
        deps[p["name"]] = sorted({d["name"] for d in p.get("dependencies", []) if d["name"] in names})
    return dirs, deps


class Run:
    def __init__(self, tree, logs, extra_paths):
        self.tree, self.logs, self.extra = tree, logs, extra_paths
        self.steps = []

    def group(self):
        """A Run for a group of steps that runs alongside another one (its steps are merged back in order)."""
        return Run(self.tree, self.logs, self.extra)

    def step(self, name, cmd, cwd=None, stdin=None, env=None, detail_from=None, report_only=False, timeout=3600):
        start = time.time()
        log = os.path.join(self.logs, re.sub(r"\W+", "_", name).strip("_") + ".log")
        try:
            r = subprocess.run(cmd, cwd=cwd or self.tree, input=stdin, capture_output=True, text=True,
                               encoding="utf-8", errors="replace", env=env if env is not None else safe_env(),
                               timeout=timeout)
            output, code = (r.stdout or "") + (r.stderr or ""), r.returncode
        except (OSError, subprocess.TimeoutExpired) as exc:
            output, code = f"{type(exc).__name__}: {exc}", 1
        with open(log, "w", encoding="utf-8", newline="\n") as f:
            f.write(output)
        status = "PASS" if code == 0 else ("REPORT" if report_only else "FAIL")
        detail = detail_from(output) if detail_from else ""
        if report_only and code:
            detail = (detail + " (report only, as in the GitHub workflow)").strip()
        self.steps.append({"name": name, "status": status, "detail": detail, "seconds": time.time() - start,
                           "tail": scrub(last_lines(output), extra_paths=self.extra) if status == "FAIL" else ""})
        print(f"  {status:6} {name} ({time.time() - start:.0f} s)", flush=True)
        return code == 0

    def note(self, name, status, detail):
        self.steps.append({"name": name, "status": status, "detail": detail, "seconds": 0, "tail": ""})
        print(f"  {status:6} {name}: {detail}", flush=True)


def standalone_detail(output):
    m = re.search(r"(\d+) files, (\d+) files failed", output)
    return f"{m.group(1)} files, {m.group(2)} failed" if m else ""


def pytest_detail(output):
    m = re.search(r"=+ (.*?) in [\d.]+s", output)
    return m.group(1) if m else ""


def cargo_detail(output):
    passed = sum(int(n) for n in re.findall(r"test result: \w+\. (\d+) passed", output))
    failed = sum(int(n) for n in re.findall(r"(\d+) failed;", output))
    return f"{passed} passed, {failed} failed" if passed or failed else ""


def prepare_tree(repo, tree, main, clean=False):
    """The reused worktree at `main`: registered once, then checked out again (git checkout --force, git clean -x:
    no file a pull request left, ignored ones included, survives into the next) instead of recreated. The Rust
    build cache lives outside it (CARGO_TARGET_DIR). --clean starts it over."""
    registered = tree.replace("\\", "/").lower() in git(repo, "worktree", "list", "--porcelain",
                                                         check=False).stdout.replace("\\", "/").lower()
    if clean or (os.path.exists(tree) and not registered):
        git(repo, "worktree", "remove", "--force", tree, check=False)
        shutil.rmtree(tree, ignore_errors=True)
        git(repo, "worktree", "prune", check=False)
        registered = False
    if not registered:
        os.makedirs(os.path.dirname(tree), exist_ok=True)
        git(repo, "worktree", "add", "-q", "--detach", tree, main)
        return
    git(tree, "merge", "--abort", check=False)
    git(tree, "checkout", "-q", "--force", "--detach", main)
    git(tree, "clean", "-q", "-fdx")


def pick_remote(repo, run_git=None):
    """The remote that already points at the project (any name, .git or not), else a new `leonida-now` one."""
    run_git = run_git or git
    lines = run_git(repo, "remote", "-v").stdout.splitlines()
    want = REMOTE_URL.rstrip("/").removesuffix(".git").lower()
    for line in lines:
        parts = line.split()
        if len(parts) >= 2 and parts[1].rstrip("/").removesuffix(".git").lower() == want:
            return parts[0]
    run_git(repo, "remote", "add", "leonida-now", REMOTE_URL)
    return "leonida-now"


def run_pr(repo, pr, args):
    print(f"PR #{pr}", flush=True)
    base = os.path.join(tempfile.gettempdir(), "mandy-ci")
    os.makedirs(base, exist_ok=True)
    git(repo, "fetch", "-q", REMOTE, f"+refs/pull/{pr}/head:refs/local-ci/pr-{pr}",
        f"+refs/heads/main:refs/remotes/{REMOTE}/main")
    head = git(repo, "rev-parse", f"refs/local-ci/pr-{pr}").stdout.strip()
    main = git(repo, "rev-parse", f"refs/remotes/{REMOTE}/main").stdout.strip()
    expected = (args.expect_head or {}).get(pr)
    if expected and not head.startswith(expected):
        print(f"  #{pr} head is {head[:9]}, not the expected {expected}: wrong pull request number? Nothing run.",
              flush=True)
        return False
    logs = os.path.join(base, f"{pr}-{head[:9]}")
    os.makedirs(logs, exist_ok=True)
    tree = work_tree_dir()
    prepare_tree(repo, tree, main, clean=args.clean)
    run = Run(tree, logs, (tree, base, repo, cache_base(), os.path.expanduser("~")))
    merged = git(tree, "-c", "user.name=local-ci", "-c", "user.email=local-ci@invalid", "merge", "--no-ff",
                 "--no-edit", head, check=False)
    if merged.returncode:
        conflicts = git(tree, "diff", "--name-only", "--diff-filter=U", check=False).stdout.split()
        git(tree, "merge", "--abort", check=False)
        run.steps.append({"name": "Merge into main", "status": "FAIL", "seconds": 0,
                          "detail": f"conflict in {len(conflicts)} file(s)",
                          "tail": scrub("\n".join(conflicts[:TAIL_LINES]), extra_paths=run.extra)})
        return finish(repo, pr, head, main, run, args)
    run.note("Merge into main", "PASS", "clean")
    changed = git(tree, "diff", "--name-only", main, "HEAD").stdout.split()
    print("  runs this pull request's code with your rights (no tokens or game folder in its environment): "
          "read its diff first", flush=True)
    risky = sensitive_changes(changed)
    if risky and not (args.trust_pr_code and expected):
        print(f"  #{pr} changes how the checks run ({', '.join(risky[:5])}): read them, then run again with "
              "--trust-pr-code. Nothing run, nothing posted.", flush=True)
        return False

    # no-game-data.yml
    tracked = git(tree, "ls-files").stdout.splitlines()
    bad = [p for p in tracked if BINARY_EXT.search(p)]
    if bad:
        run.steps.append({"name": "No game data tracked", "status": "FAIL", "seconds": 0,
                          "detail": f"{len(bad)} binary file(s)", "tail": "\n".join(bad[:TAIL_LINES])})
    else:
        run.note("No game data tracked", "PASS", f"{len(tracked)} files")
    run.step("No game data under another name", [sys.executable, "-I", "scripts/check_no_game_data.py"])

    tests = []
    for root, dirs, files in os.walk(os.path.join(tree, "tests")):
        dirs[:] = [d for d in dirs if os.path.join(root, d) != os.path.join(tree, "tests", "semantic")]
        tests += [os.path.relpath(os.path.join(root, f), tree).replace("\\", "/") for f in files
                  if f.startswith("test_") and f.endswith(".py")]

    def read(path):
        with open(os.path.join(tree, path), encoding="utf-8", errors="replace") as f:
            return f.read()
    mode = select_mode(changed, quick=args.quick, full=args.full)
    run.note("Mode", "INFO", {"quick": f"quick ({'--quick' if args.quick else 'launcher, Setup, scripts or docs only'})",
                              "normal": "normal (the CI's checks)", "full": "full (everything)"}[mode])
    if mode == "quick":
        tests = related_tests(changed, tests, read)
    standalone, pytest_files = select_tests(tests, read)

    # d3d12.yml: which crates, and whether the shipped build is needed
    d3d12 = os.path.join(tree, "d3d12")
    if mode == "quick":
        scope, crates, rust_note = "none", [], "quick run"
    elif mode == "full":
        scope, crates, rust_note = "workspace", [], ""
    else:
        # Without crate folders every runtime file counts as workspace-wide, so this first pass only tells whether
        # any Rust is involved; cargo metadata is asked only then, to narrow it to the changed crates.
        scope, crates = rust_scope(changed, {})
        if scope != "none":
            dirs, deps = workspace_packages(d3d12, tree)
            if dirs:
                scope, crates = rust_scope(changed, dirs, deps)
        rust_note = "" if scope != "none" else "the pull request changes no Rust (docs and scripts need none)"
    shipped = mode == "full" or (scope != "none" and build_needed(changed))
    rust = scope != "none" or shipped
    plan = plan_jobs(os.cpu_count(), free_ram_bytes(), python=True, rust=rust, override=args.jobs)
    print(f"  this PC: {plan['cpus']} logical CPUs, {plan['free_gb']} GB free; using {plan['usable']}: "
          f"Python {plan['python']} at a time, Rust {plan['rust']} jobs, {plan['test_threads']} test threads"
          + (f"; Rust scope {scope}" + (f" ({', '.join(crates)})" if crates else "") if rust else ""), flush=True)

    py, rs = run.group(), run.group()

    def python_group():
        py.step("Compile Python", [sys.executable, "-I", "-B", "-m", "compileall", "-q", "make_game.py", "tools",
                "tests"])
        py.step("make_game.py --help", [sys.executable, "-I", "make_game.py", "--help"])
        py.step("Python tests (standard library)", [sys.executable, "-I", "scripts/run_standalone_tests.py", "-j",
                str(max(1, plan["python"]))], stdin="\n".join(standalone) + "\n", detail_from=standalone_detail)
        if subprocess.run([sys.executable, "-I", "-m", "pytest", "--version"], capture_output=True,
                          env=safe_env()).returncode == 0:
            py.step("Python tests (pytest)", [sys.executable, "-I", "-B", "-m", "pytest", "-q", "-p",
                    "no:cacheprovider", *pytest_files],
                    detail_from=pytest_detail)
        else:
            py.note("Python tests (pytest)", "SKIP",
                    f"pytest not installed here ({len(pytest_files)} files): pip install -r tests/requirements.txt")
        if mode == "full":
            py.step("Translator suite", [sys.executable, "-I", "scripts/run_semantic_tests.py", "tests/semantic"])

    def rust_group():
        if not rust:
            rs.note("D3D12 runtime (Rust)", "SKIP", rust_note)
            return
        if game_running():
            rs.note("D3D12 runtime (Rust)", "FAIL", f"{', '.join(game_running())} is running: close the game first")
            return
        env = dict(safe_env(), CARGO_TARGET_DIR=cargo_target_dir(), CARGO_BUILD_JOBS=str(plan["rust"]),
                   RUST_TEST_THREADS=str(plan["test_threads"]))
        if os.name == "nt":
            lld = find_rust_lld()
            extra = linker_env(True, lld, bool(lld) and probe_lld(lld, os.path.join(cache_base(), "lld-probe")))
            env.update(extra)
            print(f"  linker: {'rust-lld' if extra else 'default (rust-lld not found or did not link)'}", flush=True)
        pkgs = ["--workspace", "--exclude", "xtask"] if scope == "workspace" else \
            [a for c in crates if c != "xtask" for a in ("-p", c)]
        if scope != "none" and pkgs:
            rs.step("Rust tests", ["cargo", "test", *pkgs, "--locked"], cwd=d3d12, env=env, detail_from=cargo_detail)
        if scope == "workspace" or "leonida-gpu" in crates:
            rs.step("Rust replay test", ["cargo", "test", "-p", "leonida-gpu", "--features", "diagnostics",
                    "--test", "replay", "--locked"], cwd=d3d12, env=env, detail_from=cargo_detail)
        if scope == "workspace" or "xtask" in crates:
            rs.step("Rust asset policy", ["cargo", "test", "-p", "xtask", "--locked"], cwd=d3d12, env=env,
                    report_only=True, detail_from=cargo_detail)
        if shipped:
            rs.step("Rust build as shipped", ["cargo", "build", "-p", "leonida", "--features",
                    "diagnostics,mimalloc", "--locked"], cwd=d3d12, env=env)
        if scope != "none":
            clippy_pkgs = ["--workspace"] if scope == "workspace" else [a for c in crates for a in ("-p", c)]
            rs.step("Clippy -D warnings", ["cargo", "clippy", *clippy_pkgs, "--all-targets", "--locked", "--", "-D",
                    "warnings"], cwd=d3d12, env=env, report_only=True)

    import threading
    threads = [threading.Thread(target=python_group), threading.Thread(target=rust_group)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    run.steps += py.steps + rs.steps
    return finish(repo, pr, head, main, run, args)


def finish(repo, pr, head, main, run, args):
    body, result = format_summary(pr, head, main, machine_line(), run.steps, ai_assisted=args.ai_assisted)
    path = os.path.join(run.logs, "summary.md")
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(body)
    print(f"PR #{pr}: {result} (summary: {path})", flush=True)
    if not args.no_post:
        url = post(repo, pr, head, body, status_payload(result, run.steps))
        print(f"  posted: {url}" if url else f"  not posted: post {path} on the pull request by hand", flush=True)
    return result == "PASS"


def credentials(repo, environ=None, run=subprocess.run):
    """The header from MANDY_FORGEJO_TOKEN, a token limited to comments and commit statuses; None without one. Git's
    stored credentials are never used: they are the account's password, with every right on every repository."""
    environ = os.environ if environ is None else environ
    return auth_header(None, None, environ.get("MANDY_FORGEJO_TOKEN"))


class NoRedirect(urllib.request.HTTPRedirectHandler):
    """Refuses every redirect: urllib would otherwise send the Authorization header on to the new address."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise urllib.error.HTTPError(req.full_url, code, f"redirect refused (to {newurl})", headers, fp)


OPENER = urllib.request.build_opener(NoRedirect)


def api(method, path, header, payload=None):
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    req = urllib.request.Request(f"https://{HOST}/api/v1{path}", data=data, method=method,
                                 headers={"Authorization": header, "Content-Type": "application/json",
                                          "Accept": "application/json"})
    with OPENER.open(req, timeout=60) as r:
        return json.loads(r.read() or b"null")


def post(repo, pr, head, body, status=None):
    header = credentials(repo)
    if not header:
        print("  not posted: set MANDY_FORGEJO_TOKEN to a token limited to comments and commit statuses "
              "(CONTRIBUTING.md)", flush=True)
        return None
    base = f"/repos/{OWNER}/{REPO}/issues"
    try:
        pull = api("GET", f"/repos/{OWNER}/{REPO}/pulls/{pr}", header) or {}
        problem = post_problem(pull, head)
        if problem:
            print(f"  not posting on #{pr}: {problem}", flush=True)
            return None
        comments = api("GET", f"{base}/{pr}/comments", header) or []
        old = existing_comment(comments, head)
        if old:
            c = api("PATCH", f"{base}/comments/{old}", header, {"body": body})
        else:
            c = api("POST", f"{base}/{pr}/comments", header, {"body": body})
        url = (c or {}).get("html_url") or f"https://{HOST}/{OWNER}/{REPO}/pulls/{pr}"
        if status:
            # A commit status on the checked head (context local-ci), which branch protection can require.
            api("POST", f"/repos/{OWNER}/{REPO}/statuses/{head}", header, dict(status, target_url=url))
        return url
    except (urllib.error.URLError, OSError, ValueError) as exc:
        print(f"  posting failed: {scrub(str(exc))}", flush=True)
        return None


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--pr", type=int, action="append", required=True, help="pull request number (repeatable)")
    parser.add_argument("--no-post", action="store_true", help="write the summary only, do not comment")
    parser.add_argument("--quick", action="store_true", help="quick run: no-game-data, docs checks and the tests "
                        "related to the changed files (default for launcher, Setup, scripts or docs pull requests)")
    parser.add_argument("--full", action="store_true", help="everything: all tests, the Rust steps and the "
                        "translator suite")
    parser.add_argument("--ai-assisted", action="store_true", help="end the comment with an AI-assisted line")
    parser.add_argument("--jobs", type=int, default=None, help="jobs to use instead of this PC's logical CPUs "
                        "minus one or two")
    parser.add_argument("--clean", action="store_true", help="start the reused worktree over")
    parser.add_argument("--trust-pr-code", action="store_true", help="run a pull request that changes how the "
                        "checks run (build.rs, rust-toolchain, .cargo/config, conftest.py, the test runners, this "
                        "script), after reading those changes")
    parser.add_argument("--expect-head", action="append", default=[], metavar="PR=SHA",
                        help="refuse to run a pull request whose head does not start with SHA (repeatable)")
    args = parser.parse_args(argv)
    if args.trust_pr_code and not args.expect_head:
        parser.error("--trust-pr-code needs --expect-head PR=SHA: the head you read is the head that runs")
    try:
        args.expect_head = {int(k): v.lower() for k, v in (item.split("=", 1) for item in args.expect_head)}
    except ValueError:
        parser.error("--expect-head takes PR=SHA")
    repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    global REMOTE
    REMOTE = pick_remote(repo)
    ok = True
    for pr in args.pr:
        ok = run_pr(repo, pr, args) and ok
    return 0 if ok else 1


if __name__ == "__main__":
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(errors="replace")
        sys.stderr.reconfigure(errors="replace")
    sys.exit(main())
