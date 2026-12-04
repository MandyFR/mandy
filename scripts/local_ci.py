"""Run the CI of a git.leonida.now pull request on this PC and post the result on the pull request.

The project's Forgejo has no runners yet, so a contributor runs the checks the GitHub workflows ran
(.github/workflows/ci.yml, no-game-data.yml, d3d12.yml) on their own machine and posts a short summary:

    python -I scripts/local_ci.py --pr 2 --expect-head 2=<head sha, 12+ hex> [--no-post] [--quick] [--full]
                                  [--ai-assisted "<who>"]

(scripts/run_ci_local.ps1 is the same from PowerShell.) --expect-head is required for every pull request: the head
you read is the head that runs, nothing else. The script keeps a bare mirror of the project under
%LOCALAPPDATA%\\mandy-ci (fetched from the project's URL; your checkout is never touched; hooks, alternates, grafts,
replace refs and the like are deleted from it on every run), makes a throwaway clone of it for each pull request in a
folder made fresh for that run (<cache>\\clones\\<run id>\\repo; git clone --no-local: no object or config is shared),
fetches the verified head there by its SHA, merges it into main, checks the merge's parents, runs the checks and
deletes the clone. Every git call runs with hooks off (core.hooksPath set to a new empty folder), core.fsmonitor=false
and replace refs off. Full logs stay in %TEMP%\\mandy-ci\\<pr>-<sha>\\; the comment carries the result per step, the
SHAs, the machine, and for a failing step its last lines after a scrub that removes absolute paths and the user name.

Posting: by default one comment, with MANDY_FORGEJO_TOKEN, a token with only the *issue* scope (read and write; *user*
read as well lets it update its own earlier comment for the same head instead of adding one). --set-status also sets
the commit status local-ci on the head: on Forgejo that needs *repository* write, which can also push, so it is
meant for a future runner server with a bot account the admins manage, not for contributors' PCs. The token is
taken out of this process's environment at start, so no check ever sees it, and is used only after every check has
ended; it goes to that host's API over HTTPS in an Authorization header, never in a URL, a log or a file, never
follows a redirect, and is removed from any text the comment quotes.

The checks run the pull request's own code (its scripts, tests, build.rs files) with your user's rights: reading the
diff before running it is the only real barrier. Hostile code can read what this account can read, Git's stored
credentials and the token included wherever they are stored (the registry, a file), and it can WRITE what this account
can write, so that it lasts: a Run key, a hook in one of your checkouts' .git/hooks, this script itself. Each check
runs in a Windows job object (a process group elsewhere) that is killed when the check ends, gets only a short allowed
list of environment variables (exact names: no token, password, proxy or game folder), Python runs isolated (-I) and
writes no bytecode, each pull request gets its own Rust build cache, and a pull request that changes how the checks
run (build.rs, any Cargo.toml, rust-toolchain, .cargo/, conftest.py, pytest.ini, .pytest.ini, pytest.toml,
.pytest.toml, pyproject.toml, setup.cfg, tox.ini, sitecustomize.py, a .pth file, a .py file at the top of the
repository, the test runners, scripts/check_no_game_data.py, this script, xtask) is refused unless --trust-pr-code is
given. Such files are compared again after the checks, in the clone and in every folder above it (.cargo/config,
rust-toolchain and the pytest config files there): one a check created or changed fails the run and nothing is
posted. Those above the clone, up to %LOCALAPPDATA%\\mandy-ci, are also deleted before and after each run.

Remaining limits, which only a separate Windows account for the CI would close: the token stays in this process's
memory until the last comment is posted (the variable is dropped right after, but Python cannot wipe a string) and,
when it is a user variable, in the registry, where the checks can read it; and a process a check starts through WMI
(Win32_Process.Create) or a scheduled task is not its child, so it escapes the job object and can outlive the check.

It never starts the game, and refuses the Rust steps while leonida.exe or gta6rt.exe runs.
"""
import argparse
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

def scrub(text, user=None, extra_paths=(), token=None):
    """`text` without absolute paths, the user name or `token`, for a comment anyone can read."""
    user = user if user is not None else (os.environ.get("USERNAME") or os.environ.get("USER") or "")
    for p in sorted((p for p in extra_paths if p), key=len, reverse=True):
        for form in {p, p.replace("\\", "/")}:
            text = text.replace(form, "<path>")
    text = re.sub(r"[A-Za-z]:[\\/][^\s:'\"<>|]*", "<path>", text)
    text = re.sub(r"(?<![\w.])/(?:c|d|e|home|Users|tmp|mnt|opt|usr|var)/[^\s:'\"<>|]*", "<path>", text)
    if user:
        text = re.sub(re.escape(user), "<user>", text, flags=re.I)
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


def auth_header(token):
    """The Authorization header for the Forgejo API from MANDY_FORGEJO_TOKEN (None without one). Git's stored
    credentials are never used: they are the account's password, with every right on every repository."""
    return "token " + token if token else None


HEX = re.compile(r"^[0-9a-f]{12,40}$")


def parse_expect_head(items, prs):
    """{pr: sha prefix} from the --expect-head PR=SHA items, or raises ValueError: every pull request run needs one,
    of 12 to 40 hex characters (a short prefix could match a commit the reader never saw)."""
    expected = {}
    for item in items:
        pr, sep, sha = item.partition("=")
        if not sep or not pr.strip().isdigit():
            raise ValueError(f"--expect-head takes PR=SHA, not {item!r}")
        sha = sha.strip().lower()
        if not HEX.match(sha):
            raise ValueError(f"--expect-head {item}: the SHA must be 12 to 40 hex characters")
        expected[int(pr)] = sha
    missing = [pr for pr in prs if pr not in expected]
    if missing:
        raise ValueError("every pull request needs --expect-head PR=SHA (the head you read): missing for "
                         + ", ".join(f"#{pr}" for pr in missing))
    return expected


def head_matches(head, expected):
    """Whether the fetched full head SHA starts with the expected prefix (12+ hex characters)."""
    return bool(expected and HEX.match(expected) and head.lower().startswith(expected))


# The only variables the pull request's code gets: what Windows, Python, Rust and the C++ tools need to run. No
# token, password, proxy, Git configuration or game folder (an allow list of exact names, no pattern: a new secret
# name is never let through). The MSVC and Windows SDK names are the ones VsDevCmd.bat -arch=amd64 of Visual Studio
# 2022 Build Tools adds (measured on Windows 11, December 2026), VCPKG_ROOT left out.
ALLOWED_VARS = frozenset(name.upper() for name in (
    "PATH", "PATHEXT", "SystemRoot", "SystemDrive", "windir", "ComSpec", "TEMP", "TMP", "TMPDIR", "HOME",
    "USERPROFILE", "HOMEDRIVE", "HOMEPATH", "USERNAME", "USER", "LOCALAPPDATA", "APPDATA", "ProgramData",
    "ALLUSERSPROFILE", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "CommonProgramFiles",
    "CommonProgramFiles(x86)", "CommonProgramW6432", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE",
    "PROCESSOR_ARCHITEW6432", "PROCESSOR_IDENTIFIER", "PROCESSOR_LEVEL", "PROCESSOR_REVISION", "OS", "LANG", "LC_ALL",
    "LC_CTYPE", "TERM", "CARGO_HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN",
    # MSVC and the Windows SDK (Developer PowerShell / VsDevCmd.bat)
    "INCLUDE", "LIB", "LIBPATH", "EXTERNAL_INCLUDE", "CommandPromptType", "DevEnvDir", "ExtensionSdkDir",
    "Framework40Version", "FrameworkDir", "FrameworkDir64", "FrameworkVersion", "FrameworkVersion64", "Platform",
    "UCRTVersion", "UniversalCRTSdkDir", "VCIDEInstallDir", "VCINSTALLDIR", "VCToolsInstallDir", "VCToolsRedistDir",
    "VCToolsVersion", "VisualStudioVersion", "VS170COMNTOOLS", "VSCMD_ARG_app_plat", "VSCMD_ARG_HOST_ARCH",
    "VSCMD_ARG_TGT_ARCH", "VSCMD_VER", "VSINSTALLDIR", "WindowsLibPath", "WindowsSdkBinPath", "WindowsSdkDir",
    "WindowsSDKLibVersion", "WindowsSdkVerBinPath", "WindowsSDKVersion",
    "PYTHONIOENCODING", "PYTHONUTF8"))


def safe_env(environ=None):
    """The environment the checks run in: the allowed variables of this one, Python without bytecode files."""
    environ = os.environ if environ is None else environ
    env = {k: v for k, v in environ.items() if k.upper() in ALLOWED_VARS}
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    return env


# Files that change how the checks themselves run: a pull request touching one is run only with --trust-pr-code.
SENSITIVE = re.compile(r"(^|/)build\.rs$|(^|/)Cargo\.toml$|(^|/)rust-toolchain(\.toml)?$|(^|/)\.cargo/|"
                       r"(^|/)conftest\.py$|(^|/)\.?pytest\.(ini|toml)$|(^|/)pyproject\.toml$|(^|/)setup\.cfg$|"
                       r"(^|/)tox\.ini$|"
                       r"(^|/)(site|user)customize\.py$|\.pth$|^[^/]+\.py$|^scripts/run_standalone_tests\.py$|"
                       r"^scripts/run_semantic_tests\.py$|^scripts/check_no_game_data\.py$|^scripts/local_ci\.py$|"
                       r"^scripts/run_ci_local\.ps1$|^d3d12/xtask/", re.I)


def sensitive_changes(changed):
    """The changed paths that alter how the checks run (build scripts, toolchain, test runners, this script)."""
    return [p for p in changed if SENSITIVE.search(p.replace("\\", "/"))]


def sensitive_snapshot(tree):
    """{path: sha256} of every file under `tree` (.git left out) that SENSITIVE matches, ignored files included.
    Symbolic links and junctions are recorded as such, never followed."""
    import hashlib
    found = {}
    stack = [""]
    while stack:
        rel = stack.pop()
        try:
            entries = list(os.scandir(os.path.join(tree, rel) if rel else tree))
        except OSError:
            continue
        for entry in entries:
            path = f"{rel}/{entry.name}" if rel else entry.name
            if not rel and entry.name == ".git":
                continue
            link = entry.is_symlink() or (hasattr(entry, "is_junction") and entry.is_junction())
            if not link and entry.is_dir(follow_symlinks=False):
                stack.append(path)
                if SENSITIVE.search(path + "/"):
                    found.setdefault(path + "/", "dir")
                continue
            if not SENSITIVE.search(path):
                continue
            if link:
                found[path] = "link"
                continue
            digest = hashlib.sha256()
            try:
                with open(entry.path, "rb") as f:
                    for chunk in iter(lambda: f.read(1 << 20), b""):
                        digest.update(chunk)
                found[path] = digest.hexdigest()
            except OSError:
                found[path] = "unreadable"
    return found


def sensitive_drift(before, after):
    """The sensitive paths a check created, changed or removed (sorted)."""
    return sorted(p for p in set(before) | set(after) if before.get(p) != after.get(p))


# Files cargo and pytest also read from the folders ABOVE the clone (cargo: every parent's .cargo/config[.toml] and
# rust-toolchain[.toml]; pytest: the first config file up from the tests' common folder, and conftest.py files). A
# check could write one there, outside the clone, and it would last into later runs.
PARENT_SENSITIVE = (".cargo/config.toml", ".cargo/config", ".cargo", "rust-toolchain.toml", "rust-toolchain",
                    "pytest.toml", ".pytest.toml", "pytest.ini", ".pytest.ini", "pyproject.toml", "tox.ini",
                    "setup.cfg", "conftest.py")


def parent_dirs(tree, stop=None):
    """The folders above `tree`, nearest first, up to `stop` included (to the drive root without one)."""
    out = []
    here = os.path.abspath(tree)
    stop = os.path.normcase(os.path.abspath(stop)) if stop else None
    while True:
        up = os.path.dirname(here)
        if up == here:
            return out
        out.append(up)
        if stop and os.path.normcase(up) == stop:
            return out
        here = up


def parent_snapshot(tree):
    """{path: sha256 | "dir" | "link"} of the PARENT_SENSITIVE entries in every folder above `tree`."""
    import hashlib
    found = {}
    for folder in parent_dirs(tree):
        for name in PARENT_SENSITIVE:
            p = os.path.join(folder, *name.split("/"))
            if not os.path.lexists(p):
                continue
            if os.path.islink(p) or (hasattr(os.path, "isjunction") and os.path.isjunction(p)):
                found[p] = "link"
            elif os.path.isdir(p):
                found[p] = "dir"
            else:
                try:
                    with open(p, "rb") as f:
                        found[p] = hashlib.sha256(f.read()).hexdigest()
                except OSError:
                    found[p] = "unreadable"
    return found


def clean_parents(tree, stop):
    """Delete the PARENT_SENSITIVE entries in the folders above `tree` up to `stop` (the CI's own folders: nothing
    of the user's is there). Returns what was deleted."""
    removed = []
    for folder in parent_dirs(tree, stop):
        for name in PARENT_SENSITIVE:
            p = os.path.join(folder, *name.split("/"))
            if os.path.lexists(p):
                remove_tree(p)
                removed.append(p)
    return removed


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


def cargo_target_dir(pr, environ=None):
    """The Rust build cache of one pull request (<cache>/cargo-target/pr-<N>), kept between its runs: no build output
    (a build script's above all) of one pull request ever reaches another."""
    return os.path.join(cache_base(environ), "cargo-target", f"pr-{int(pr)}")


def mirror_dir(environ=None):
    """The bare mirror of the project the throwaway clones are made from (<cache>/mirror.git)."""
    return os.path.join(cache_base(environ), "mirror.git")


TARGET_KEEP_DAYS = 14


def stale_targets(now, names_times, keep_days=TARGET_KEEP_DAYS):
    """The entries of <cache>/cargo-target to delete: anything not a pr-<N> folder (the cache shared by every pull
    request before), and pr-<N> folders unused for `keep_days`. `names_times` is [(name, mtime)]."""
    return sorted(name for name, mtime in names_times
                  if not re.fullmatch(r"pr-\d+", name) or now - mtime > keep_days * 86400)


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


def existing_comment(comments, head_sha, login):
    """The id of this script's earlier comment for `head_sha` written by `login` (the token's own user), or None:
    anyone can paste the marker, so a comment by someone else is never edited."""
    if not login:
        return None
    marker = MARKER.format(sha=head_sha)
    for comment in comments:
        author = ((comment.get("user") or {}).get("login") or "").lower()
        if author == login.lower() and marker in (comment.get("body") or ""):
            return comment.get("id")
    return None


def code_block(text):
    """`text` in a fenced block that it cannot close: the fence is longer than any backtick run in it."""
    longest = max((len(m) for m in re.findall(r"`+", text)), default=0)
    fence = "`" * max(3, longest + 1)
    return f"{fence}text\n{text}\n{fence}"


def cell(text):
    """`text` safe in one cell of a Markdown table: no line break, pipe, HTML or mention."""
    text = re.sub(r"\s+", " ", str(text)).strip()
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace("|", "\\|") \
        .replace("@", "&#64;").replace("`", "&#96;")


def ai_line(ai_assisted):
    """The comment's last line: None (no --ai-assisted) gives none, "" gives "AI-assisted", a name (who or what
    assisted, from --ai-assisted) gives "AI-assisted (<name>)" with the name made safe for Markdown."""
    if ai_assisted is None or ai_assisted is False:
        return None
    who = cell(ai_assisted) if isinstance(ai_assisted, str) else ""
    return f"AI-assisted ({who})" if who else "AI-assisted"


def format_summary(pr, head_sha, main_sha, machine, steps, ai_assisted=None):
    """The comment: overall result, one row per step, then the scrubbed tail of each failing step."""
    failed = [s for s in steps if s["status"] == "FAIL"]
    result = "FAIL" if failed else "PASS"
    out = [MARKER.format(sha=head_sha),
           f"**{HEADER}: {result}**",
           "",
           f"- PR head `{head_sha[:9]}` merged into main `{main_sha[:9]}`",
           f"- Machine: {cell(machine)}",
           "",
           "| Step | Result | Details | Time |",
           "|---|---|---|---|"]
    for s in steps:
        out.append(f"| {cell(s['name'])} | {s['status']} | {cell(s.get('detail', ''))} | {s.get('seconds', 0):.0f} s |")
    for s in failed:
        if s.get("tail"):
            out += ["", f"<details><summary>{cell(s['name'])}: last lines</summary>", "", code_block(s["tail"]),
                    "", "</details>"]
    out += ["", "Run with `scripts/run_ci_local.ps1` while the Forgejo has no runners; full logs stay on the machine "
                "that ran it."]
    line = ai_line(ai_assisted)
    if line:
        out += ["", line]
    return "\n".join(out) + "\n", result


# ---------------------------------------------------------------- the run

# Every git call: hooks read from a new empty folder (none run), no fsmonitor command, no credential helper, no
# prompt, and the allowed environment only. A pull request's code can write a hook or core.fsmonitor into a clone's
# .git while its checks run; none of that is ever read.
GIT_SAFE = ("-c", "core.fsmonitor=false", "-c", "credential.helper=")


def git_env():
    # GIT_NO_REPLACE_OBJECTS: a refs/replace/ ref (in the mirror or a clone) never swaps the commits that are checked.
    return dict(safe_env(), GIT_TERMINAL_PROMPT="0", GIT_NO_REPLACE_OBJECTS="1")


def git(repo, *args, check=True):
    with tempfile.TemporaryDirectory(prefix="mandy-ci-nohooks-") as hooks:
        return subprocess.run(["git", "-c", f"core.hooksPath={hooks}", *GIT_SAFE, "-C", repo, *args], check=check,
                              text=True, encoding="utf-8", errors="replace", stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, env=git_env())


def machine_line():
    def ps(expr):
        try:
            r = subprocess.run(["powershell", "-NoProfile", "-Command", expr], capture_output=True, text=True,
                               timeout=30, errors="replace", env=safe_env())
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
        r = subprocess.run(["tasklist", "/fo", "csv", "/nh"], capture_output=True, text=True, errors="replace",
                           env=safe_env())
    except OSError:
        return []
    names = {line.split(",")[0].strip('"').lower() for line in r.stdout.splitlines() if line}
    return [g for g in GAMES if g in names]


def find_rust_lld(scratch):
    """rust-lld.exe from the default Rust toolchain (it ships with rustup), or None. Asked from `scratch`, so no
    rust-toolchain file of a pull request picks the toolchain."""
    try:
        os.makedirs(scratch, exist_ok=True)
        sysroot = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, cwd=scratch,
                                 timeout=60, env=safe_env()).stdout.strip()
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
                            os.path.join(scratch, "lld_probe.exe")], capture_output=True, cwd=scratch, timeout=120,
                           env=safe_env())
        return r.returncode == 0
    except (OSError, subprocess.SubprocessError):
        return False


# ---------------------------------------------------------------- running the pull request's code, contained

class _WindowsJob:
    """A job object that kills every process in it when closed: a check's leftover children (a server a test
    started, a detached process) never outlive the check, so none is alive when the result is posted."""

    def __init__(self):
        import ctypes
        from ctypes import wintypes
        self.ctypes = ctypes
        self.k32 = ctypes.WinDLL("kernel32", use_last_error=True)
        self.ntdll = ctypes.WinDLL("ntdll")

        class Io(ctypes.Structure):
            _fields_ = [(n, ctypes.c_ulonglong) for n in ("r", "w", "o", "rt", "wt", "ot")]

        class Basic(ctypes.Structure):
            _fields_ = [("PerProcessUserTimeLimit", ctypes.c_longlong), ("PerJobUserTimeLimit", ctypes.c_longlong),
                        ("LimitFlags", wintypes.DWORD), ("MinimumWorkingSetSize", ctypes.c_size_t),
                        ("MaximumWorkingSetSize", ctypes.c_size_t), ("ActiveProcessLimit", wintypes.DWORD),
                        ("Affinity", ctypes.c_size_t), ("PriorityClass", wintypes.DWORD),
                        ("SchedulingClass", wintypes.DWORD)]

        class Extended(ctypes.Structure):
            _fields_ = [("Basic", Basic), ("Io", Io), ("ProcessMemoryLimit", ctypes.c_size_t),
                        ("JobMemoryLimit", ctypes.c_size_t), ("PeakProcessMemoryUsed", ctypes.c_size_t),
                        ("PeakJobMemoryUsed", ctypes.c_size_t)]
        k32 = self.k32
        k32.CreateJobObjectW.restype = wintypes.HANDLE
        k32.CreateJobObjectW.argtypes = [ctypes.c_void_p, wintypes.LPCWSTR]
        k32.SetInformationJobObject.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
        k32.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
        k32.TerminateJobObject.argtypes = [wintypes.HANDLE, wintypes.UINT]
        k32.TerminateProcess.argtypes = [wintypes.HANDLE, wintypes.UINT]
        k32.CloseHandle.argtypes = [wintypes.HANDLE]
        self.ntdll.NtResumeProcess.argtypes = [wintypes.HANDLE]
        self.job = k32.CreateJobObjectW(None, None)
        if not self.job:
            raise OSError(ctypes.get_last_error(), "CreateJobObject failed")
        info = Extended()
        info.Basic.LimitFlags = 0x2000   # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, no breakaway allowed
        if not k32.SetInformationJobObject(self.job, 9, ctypes.byref(info), ctypes.sizeof(info)):
            k32.CloseHandle(self.job)
            raise OSError(ctypes.get_last_error(), "SetInformationJobObject failed")

    def start(self, cmd, **kw):
        """Popen `cmd` suspended, put it in the job, then let it run: it cannot start a child outside the job."""
        proc = subprocess.Popen(cmd, creationflags=0x4, **kw)   # CREATE_SUSPENDED
        handle = int(proc._handle)
        if not self.k32.AssignProcessToJobObject(self.job, handle):
            error = self.ctypes.get_last_error()
            self.k32.TerminateProcess(handle, 1)
            proc.wait()
            raise OSError(error, "could not put the check in a job object; nothing of it ran")
        self.ntdll.NtResumeProcess(handle)
        return proc

    def close(self):
        self.k32.TerminateJobObject(self.job, 1)
        self.k32.CloseHandle(self.job)


def run_contained(cmd, cwd, env, log_path, stdin_text=None, timeout=3600):
    """Run `cmd` (the pull request's code) with its output to `log_path`; when it ends, every process it started is
    killed (a Windows job object, a process group elsewhere). Returns the exit code (1 on a timeout or an error,
    written to the log)."""
    if env is None:
        raise ValueError("the pull request's code runs only with an explicit environment (safe_env)")
    stdin_path = None
    if stdin_text is not None:
        stdin_path = log_path + ".stdin"
        with open(stdin_path, "w", encoding="utf-8", newline="\n") as f:
            f.write(stdin_text)
    job = proc = None
    with open(log_path, "w", encoding="utf-8", newline="\n") as log, \
            open(stdin_path or os.devnull, "r", encoding="utf-8") as stdin:
        kw = dict(cwd=cwd, env=env, stdin=stdin, stdout=log, stderr=subprocess.STDOUT)
        try:
            if os.name == "nt":
                job = _WindowsJob()
                proc = job.start(cmd, **kw)
            else:
                proc = subprocess.Popen(cmd, start_new_session=True, **kw)
            try:
                code = proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                log.flush()
                log.write(f"\nlocal_ci: timed out after {timeout} s, killed\n")
                code = 1
        except OSError as exc:
            log.write(f"\nlocal_ci: {type(exc).__name__}: {exc}\n")
            code = 1
        finally:
            if job is not None:
                job.close()
            elif proc is not None:
                import signal
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except OSError:
                    pass
            if proc is not None:
                proc.wait()
    return code


def read_text(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read()


def workspace_packages(d3d12, repo_root, logs):
    """({crate: folder from the repository root}, {crate: [workspace crates it depends on]}) from cargo metadata,
    or ({}, {}) when cargo cannot tell (the scope then falls back to the whole workspace)."""
    out = os.path.join(logs, "cargo_metadata.json")
    code = run_contained(["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked", "-q"], d3d12,
                         safe_env(), out, timeout=300)
    try:
        meta = json.loads(read_text(out)) if code == 0 else {}
    except ValueError:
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
        code = run_contained(cmd, cwd or self.tree, env if env is not None else safe_env(), log, stdin_text=stdin,
                             timeout=timeout)
        output = read_text(log)
        status = "PASS" if code == 0 else ("REPORT" if report_only else "FAIL")
        detail = detail_from(output) if detail_from else ""
        if report_only and code:
            detail = (detail + " (report only, as in the GitHub workflow)").strip()
        self.steps.append({"name": name, "status": status, "detail": detail, "seconds": time.time() - start,
                           "tail": scrub(last_lines(output), extra_paths=self.extra) if status == "FAIL" else ""})
        print(f"  {status:6} {name} ({time.time() - start:.0f} s)", flush=True)
        return code == 0

    def note(self, name, status, detail, tail=""):
        self.steps.append({"name": name, "status": status, "detail": detail, "seconds": 0, "tail": tail})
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


# ---------------------------------------------------------------- the mirror and the throwaway clones

MIRROR_CONFIG = "[core]\n\trepositoryformatversion = 0\n\tfilemode = false\n\tbare = true\n\tfsmonitor = false\n"


def remove_tree(path):
    """Delete a folder git wrote (read-only pack files included); a link is removed, never followed."""
    import stat

    def onexc(func, p, exc):
        try:
            os.chmod(p, stat.S_IWRITE)
            func(p)
        except OSError:
            pass
    if os.path.islink(path) or (os.name == "nt" and hasattr(os.path, "isjunction") and os.path.isjunction(path)):
        os.unlink(path) if os.path.islink(path) else os.rmdir(path)
    elif os.path.isdir(path):
        if sys.version_info >= (3, 12):
            shutil.rmtree(path, onexc=onexc)
        else:
            shutil.rmtree(path, onerror=lambda f, p, e: onexc(f, p, e))
    elif os.path.lexists(path):
        os.remove(path)


# What git reads in a repository besides its objects and refs, and a pull request's code could have written in the
# mirror on an earlier run: deleted on every run. A mirror with `shallow` or `commondir` is fetched over again.
MIRROR_FOREIGN = ("hooks", "info/attributes", "info/grafts", "objects/info/alternates",
                  "objects/info/http-alternates", "commondir", "shallow", "refs/replace", "config.worktree",
                  "worktrees")
MIRROR_REFETCH = ("shallow", "commondir")


def drop_replace_refs(packed_refs):
    """packed-refs text without its refs/replace/ entries (and their peeled ^ lines)."""
    out, dropped = [], False
    for line in packed_refs.splitlines(keepends=True):
        if line.startswith("^"):
            if not dropped:
                out.append(line)
            continue
        dropped = " refs/replace/" in line
        if not dropped:
            out.append(line)
    return "".join(out)


def clean_mirror(mirror):
    """Write the mirror's config again and delete MIRROR_FOREIGN, so nothing a pull request's code wrote there
    earlier is read."""
    with open(os.path.join(mirror, "config"), "w", encoding="utf-8", newline="\n") as f:
        f.write(MIRROR_CONFIG)
    for name in MIRROR_FOREIGN:
        remove_tree(os.path.join(mirror, *name.split("/")))
    packed = os.path.join(mirror, "packed-refs")
    if os.path.isfile(packed):
        with open(packed, encoding="utf-8", errors="surrogateescape", newline="") as f:
            text = f.read()
        kept = drop_replace_refs(text)
        if kept != text:
            with open(packed, "w", encoding="utf-8", errors="surrogateescape", newline="") as f:
                f.write(kept)


def update_mirror(mirror, pr, clean=False):
    """The bare mirror with main and the pull request's head fetched from the project's URL. Its config is written
    again and what git would read besides objects and refs (hooks, alternates, grafts, replace refs...) removed on
    every run, so nothing a pull request's code wrote there earlier is kept."""
    if clean or any(os.path.lexists(os.path.join(mirror, n)) for n in MIRROR_REFETCH):
        remove_tree(mirror)
    if not os.path.isdir(os.path.join(mirror, "objects")):
        remove_tree(mirror)
        os.makedirs(os.path.dirname(mirror), exist_ok=True)
        git(os.path.dirname(mirror), "init", "-q", "--bare", "--template=", mirror)
    clean_mirror(mirror)
    git(mirror, "fetch", "-q", "--no-tags", "--no-write-fetch-head", REMOTE_URL,
        "+refs/heads/main:refs/heads/main", f"+refs/pull/{pr}/head:refs/heads/pr-{pr}")
    head = git(mirror, "rev-parse", f"refs/heads/pr-{pr}").stdout.strip()
    main = git(mirror, "rev-parse", "refs/heads/main").stdout.strip()
    return head, main


def make_clone(mirror, dest, head, main):
    """A throwaway clone of the mirror at `main` (git clone --no-local: its own objects and config, nothing shared
    with the mirror or the user's checkout), with the verified head fetched BY ITS SHA as refs/local-ci/head (a ref
    name could have moved in the mirror since it was read). Raises RuntimeError if what was fetched is not it."""
    remove_tree(dest)
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    git(os.path.dirname(dest), "clone", "-q", "--no-local", "--no-checkout", "--template=", "--single-branch",
        "--branch", "main", "--config", "core.fsmonitor=false", "--config", "core.hooksPath=" + os.devnull,
        mirror, dest)
    git(dest, "fetch", "-q", "--no-tags", "origin", f"+{head}:refs/local-ci/head")
    got = git(dest, "rev-parse", "--verify", "refs/local-ci/head^{commit}").stdout.strip()
    if got != head:
        raise RuntimeError(f"the clone fetched {got} for the head {head}")
    git(dest, "checkout", "-q", "--force", "--detach", main)


def merge_parents_ok(tree, head, main):
    """Whether the merge commit at HEAD has `main` as first parent and the checked head as second: the code that
    runs is the head that was verified, merged into the main that was read. A head main already contains (a merged
    pull request) makes no merge commit: HEAD must then be that main."""
    parents = git(tree, "rev-parse", "HEAD^1", "HEAD^2", check=False).stdout.split()
    if parents == [main, head]:
        return True
    return (git(tree, "rev-parse", "HEAD", check=False).stdout.strip() == main
            and git(tree, "merge-base", "--is-ancestor", head, main, check=False).returncode == 0)


def prune_targets(root):
    """Delete the Rust cache earlier versions shared between pull requests, and per-PR caches unused for
    TARGET_KEEP_DAYS days."""
    try:
        entries = [(e.name, e.stat(follow_symlinks=False).st_mtime) for e in os.scandir(root)]
    except OSError:
        return
    for name in stale_targets(time.time(), entries):
        remove_tree(os.path.join(root, name))


def run_pr(repo, pr, args, token=None):
    print(f"PR #{pr}", flush=True)
    base = os.path.join(tempfile.gettempdir(), "mandy-ci")
    os.makedirs(base, exist_ok=True)
    expected = args.expect_head[pr]
    head, main = update_mirror(mirror_dir(), pr, clean=args.clean)
    if not head_matches(head, expected):
        print(f"  #{pr} head is {head}, not the expected {expected}: wrong pull request number, or it moved since "
              "you read it? Nothing run.", flush=True)
        return False
    logs = os.path.join(base, f"{pr}-{head[:9]}")
    os.makedirs(logs, exist_ok=True)
    # Each run clones into a folder of its own made fresh here (<cache>/clones/<run id>/repo), and the files cargo
    # and pytest would read from a folder above the clone are deleted up to <cache> before the run and after it.
    clones = os.path.join(cache_base(), "clones")
    os.makedirs(clones, exist_ok=True)
    run_dir = tempfile.mkdtemp(prefix=f"pr-{pr}-{head[:9]}-", dir=clones)
    tree = os.path.join(run_dir, "repo")
    for p in clean_parents(tree, cache_base()):
        print(f"  removed {scrub(p)} (left above the clones by an earlier run)", flush=True)
    try:
        make_clone(mirror_dir(), tree, head, main)
        return check_clone(repo, pr, head, main, tree, logs, base, args, token)
    finally:
        remove_tree(run_dir)
        clean_parents(tree, cache_base())


SENSITIVE_STEP = "Sensitive files unchanged by the checks"


def check_clone(repo, pr, head, main, tree, logs, base, args, token):
    run = Run(tree, logs, (tree, base, repo, cache_base(), os.path.expanduser("~")))
    merged = git(tree, "-c", "user.name=local-ci", "-c", "user.email=local-ci@invalid", "merge", "--no-ff",
                 "--no-edit", head, check=False)
    if merged.returncode:
        conflicts = git(tree, "diff", "--name-only", "--diff-filter=U", check=False).stdout.split()
        run.steps.append({"name": "Merge into main", "status": "FAIL", "seconds": 0,
                          "detail": f"conflict in {len(conflicts)} file(s)",
                          "tail": scrub("\n".join(conflicts[:TAIL_LINES]), extra_paths=run.extra)})
        return finish(pr, head, main, run, args, token)
    if not merge_parents_ok(tree, head, main):
        print(f"  #{pr}: the merge's parents are not main {main[:12]} and the head {head[:12]}. Nothing run, "
              "nothing posted.", flush=True)
        return False
    run.note("Merge into main", "PASS", "clean")
    changed = git(tree, "diff", "--name-only", main, "HEAD").stdout.split()
    print("  runs this pull request's code with your rights (no token or game folder in its environment): "
          "read its diff first", flush=True)
    risky = sensitive_changes(changed)
    if risky and not args.trust_pr_code:
        print(f"  #{pr} changes how the checks run ({', '.join(risky[:5])}): read them, then run again with "
              "--trust-pr-code. Nothing run, nothing posted.", flush=True)
        return False
    tracked = git(tree, "ls-files").stdout.splitlines()
    before = sensitive_snapshot(tree)
    parents_before = parent_snapshot(tree)

    # no-game-data.yml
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
        return read_text(os.path.join(tree, path))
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
            dirs, deps = workspace_packages(d3d12, tree, logs)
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
                          cwd=logs, env=safe_env()).returncode == 0:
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
        target = cargo_target_dir(pr)
        prune_targets(os.path.dirname(target))
        env = dict(safe_env(), CARGO_TARGET_DIR=target, CARGO_BUILD_JOBS=str(plan["rust"]),
                   RUST_TEST_THREADS=str(plan["test_threads"]))
        if os.name == "nt":
            scratch = os.path.join(cache_base(), "lld-probe")
            lld = find_rust_lld(scratch)
            extra = linker_env(True, lld, bool(lld) and probe_lld(lld, scratch))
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
    # Every check has ended and every process it started is gone (each ran in its own job). A check could still have
    # written a file that changes how checks run (conftest.py, .cargo/config.toml...), in the clone or in a folder
    # above it: compare them again.
    drift = sensitive_drift(before, sensitive_snapshot(tree))
    drift += [scrub(p, extra_paths=run.extra) for p in sensitive_drift(parents_before, parent_snapshot(tree))]
    if drift:
        run.note(SENSITIVE_STEP, "FAIL", f"{len(drift)} created or changed during the run: not posted",
                 tail=scrub("\n".join(drift[:TAIL_LINES]), extra_paths=run.extra))
    else:
        run.note(SENSITIVE_STEP, "PASS", f"{len(before)} checked")
    return finish(pr, head, main, run, args, token)


def finish(pr, head, main, run, args, token=None):
    body, result = format_summary(pr, head, main, machine_line(), run.steps, ai_assisted=args.ai_assisted)
    path = os.path.join(run.logs, "summary.md")
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(body)
    print(f"PR #{pr}: {result} (summary: {path})", flush=True)
    if any(s["name"] == SENSITIVE_STEP and s["status"] == "FAIL" for s in run.steps):
        print("  not posted: a check created or changed a file that changes how checks run (listed in the summary)",
              flush=True)
    elif not args.no_post:
        status = status_payload(result, run.steps) if args.set_status else None
        url = post(pr, head, body, token, status)
        token = None   # this frame's reference goes now; main() drops the last one after the last pull request
        print(f"  posted: {url}" if url else f"  not posted: post {path} on the pull request by hand", flush=True)
    return result == "PASS"


def read_token(environ=None, registry=True):
    """MANDY_FORGEJO_TOKEN, taken OUT of `environ` (os.environ by default) so that no process started afterwards
    inherits it; with `registry`, on Windows, the user variable in HKCU\\Environment when `environ` has none."""
    environ = os.environ if environ is None else environ
    token = environ.pop("MANDY_FORGEJO_TOKEN", None)
    if not token and registry and os.name == "nt":
        try:
            import winreg
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, "Environment") as key:
                token = winreg.QueryValueEx(key, "MANDY_FORGEJO_TOKEN")[0]
        except OSError:
            token = None
    return token or None


class NoRedirect(urllib.request.HTTPRedirectHandler):
    """Refuses every redirect: urllib would otherwise send the Authorization header on to the new address."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise urllib.error.HTTPError(req.full_url, code, f"redirect refused (to {newurl})", headers, fp)


OPENER = urllib.request.build_opener(NoRedirect)


def api(method, path, header=None, payload=None):
    """One Forgejo API call; `header` None makes it anonymous (the reads: the repository is public)."""
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    headers = {"Content-Type": "application/json", "Accept": "application/json"}
    if header:
        headers["Authorization"] = header
    req = urllib.request.Request(f"https://{HOST}/api/v1{path}", data=data, method=method, headers=headers)
    with OPENER.open(req, timeout=60) as r:
        return json.loads(r.read() or b"null")


def post(pr, head, body, token, status=None):
    """Comment on the pull request and, only with `status` (--set-status), set the local-ci commit status on its
    head. Reads are anonymous; the token is sent only to write and to ask whose it is (GET /user): an earlier comment
    for the same head is updated only when the token's own user wrote it, else a new one is added."""
    header = auth_header(token)
    if not header:
        print("  not posted: set MANDY_FORGEJO_TOKEN to a token with only the issue scope (CONTRIBUTING.md)",
              flush=True)
        return None
    body = scrub(body, user="", token=token)
    base = f"/repos/{OWNER}/{REPO}/issues"
    try:
        pull = api("GET", f"/repos/{OWNER}/{REPO}/pulls/{pr}") or {}
        problem = post_problem(pull, head)
        if problem:
            print(f"  not posting on #{pr}: {problem}", flush=True)
            return None
        try:
            login = (api("GET", "/user", header) or {}).get("login")
        except urllib.error.HTTPError:
            login = None   # a token without the user scope: never edit, add a comment
        comments = api("GET", f"{base}/{pr}/comments") or []
        old = existing_comment(comments, head, login)
        if old:
            c = api("PATCH", f"{base}/comments/{old}", header, {"body": body})
        else:
            c = api("POST", f"{base}/{pr}/comments", header, {"body": body})
        url = (c or {}).get("html_url") or f"https://{HOST}/{OWNER}/{REPO}/pulls/{pr}"
        if status:
            # Only with --set-status: Forgejo wants repository write for it, which can also push.
            api("POST", f"/repos/{OWNER}/{REPO}/statuses/{head}", header, dict(status, target_url=url))
        return url
    except (urllib.error.URLError, OSError, ValueError) as exc:
        print(f"  posting failed: {scrub(str(exc), token=token)}", flush=True)
        return None


def main(argv=None):
    # Taken out of the environment before anything else runs: no git, cargo, rustc or Python process started below
    # inherits it, whatever env= it is given. Only post() gets it, after every check has ended.
    token = read_token(registry=False)
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--pr", type=int, action="append", required=True, help="pull request number (repeatable)")
    parser.add_argument("--expect-head", action="append", default=[], metavar="PR=SHA",
                        help="required for each --pr: run it only if its head starts with SHA (12 to 40 hex "
                        "characters: the head you read)")
    parser.add_argument("--no-post", action="store_true", help="write the summary only, do not comment")
    parser.add_argument("--set-status", action="store_true", help="also set the local-ci commit status on the head: "
                        "needs a token with repository write (which can push); meant for a runner server with a bot "
                        "account the admins manage, not for contributors' PCs")
    parser.add_argument("--quick", action="store_true", help="quick run: no-game-data, docs checks and the tests "
                        "related to the changed files (default for launcher, Setup, scripts or docs pull requests)")
    parser.add_argument("--full", action="store_true", help="everything: all tests, the Rust steps and the "
                        "translator suite")
    parser.add_argument("--ai-assisted", nargs="?", const="", default=None, metavar="WHO",
                        help="end the comment with an AI-assisted line, naming WHO assisted when given (for example "
                        "--ai-assisted \"Claude Code\")")
    parser.add_argument("--jobs", type=int, default=None, help="jobs to use instead of this PC's logical CPUs "
                        "minus one or two")
    parser.add_argument("--clean", action="store_true", help="fetch the mirror over again")
    parser.add_argument("--trust-pr-code", action="store_true", help="run a pull request that changes how the "
                        "checks run (build.rs, rust-toolchain, .cargo/config, conftest.py, the test runners, this "
                        "script), after reading those changes")
    args = parser.parse_args(argv)
    try:
        args.expect_head = parse_expect_head(args.expect_head, args.pr)
    except ValueError as exc:
        parser.error(str(exc))
    if args.no_post:
        token = None
    elif not token:
        token = read_token(environ={}, registry=True)
    repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    old_tree = os.path.join(cache_base(), "work")
    if os.path.isdir(old_tree):
        # The worktree of the user's repository that earlier versions reused: not used any more, not trusted.
        remove_tree(old_tree)
        git(repo, "worktree", "prune", check=False)
    ok = True
    try:
        for pr in args.pr:
            ok = run_pr(repo, pr, args, token=token) and ok
    finally:
        # The last reference this script holds goes right after the last post(). Python cannot wipe a string's
        # memory, and a user variable stays in the registry: see the remaining limits in the docstring.
        del token
    return 0 if ok else 1


if __name__ == "__main__":
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(errors="replace")
        sys.stderr.reconfigure(errors="replace")
    sys.exit(main())
