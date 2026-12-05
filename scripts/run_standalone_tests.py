"""Run selected standalone Python test files, one subprocess per file.

Read a newline-delimited list of paths from stdin and run each with python -I
from the caller's working directory. Selection stays with the CI workflow, so
pytest and standalone tests use the same predicate. Bounded parallelism keeps
each file's output together and still reports every failure at the end.

`--shard K/N` keeps every N-th path of the list (0-based K), so N CI jobs fed the same sorted list cover it exactly
once between them.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import os
import subprocess
import sys
import time


def positive_int(value):
    jobs = int(value)
    if jobs < 1:
        raise argparse.ArgumentTypeError("jobs must be positive")
    return jobs


def shard_spec(value):
    try:
        index, count = (int(part) for part in value.split("/"))
    except ValueError:
        raise argparse.ArgumentTypeError("shard must be K/N, two integers") from None
    if count < 1 or not 0 <= index < count:
        raise argparse.ArgumentTypeError("shard must be K/N with 0 <= K < N")
    return index, count


def run_file(path, timeout=600):
    started = time.monotonic()
    try:
        # A test (or one of its children) must not read the stream of selected paths.
        result = subprocess.run([sys.executable, "-I", path], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True, errors="replace", timeout=timeout or None)
    except subprocess.TimeoutExpired as exc:
        output = exc.stdout or ""
        if isinstance(output, bytes):
            output = output.decode(errors="replace")
        return None, output + f"\nTimed out after {timeout} s\n", time.monotonic() - started, \
            f"timed out after {timeout} s"
    except OSError as exc:
        return None, f"Could not start test: {exc}\n", time.monotonic() - started, "could not start"
    return result.returncode, result.stdout, time.monotonic() - started, None


def exit_status(code):
    """A Windows exit status in hex when it is an NTSTATUS, otherwise decimal."""
    if os.name == "nt":
        if code < 0:
            return f"0x{code & 0xFFFFFFFF:08X}"
        if code >= 0x80000000:
            return f"0x{code:08X}"
    return str(code)


def supported_python(version_info=None, allow_old=None):
    """Whether this interpreter may run the batch; the tests can pass a fake version."""
    version_info = sys.version_info if version_info is None else version_info
    allow_old = os.environ.get("LEONIDA_ALLOW_OLD_PYTHON") == "1" if allow_old is None else allow_old
    return allow_old or version_info >= (3, 12)


def run_tests(paths, jobs, timeout=600):
    if not paths:
        print("No standalone test files selected", file=sys.stderr)
        return 1

    failed = []
    timings = []
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        pending = {pool.submit(run_file, path, timeout): path for path in paths}
        for future in as_completed(pending):
            path = pending.pop(future)
            code, output, elapsed, failure = future.result()
            timings.append((elapsed, path))
            print(f"== {path}", flush=True)
            if output:
                print(output, end="" if output.endswith("\n") else "\n", flush=True)
            if failure or code is None or code:
                failed.append((path, code, failure))

    # Match the Windows check job's file annotations, regardless of completion order.
    for path, code, failure in sorted(failed, key=lambda item: item[0]):
        if failure:
            print(f"::error file={path}::{path} {failure}")
        else:
            print(f"::error file={path}::{path} failed (exit {exit_status(code)})")
    slowest = sorted(timings, reverse=True)[:3]
    if slowest:
        print("slowest: " + ", ".join(f"{path} ({elapsed:.1f}s)" for elapsed, path in slowest), flush=True)
    print(f"{len(paths)} files, {len(failed)} files failed", flush=True)
    return int(bool(failed))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("-j", "--jobs", type=positive_int, default=1, help="files at a time (default: 1)")
    parser.add_argument("--timeout", type=positive_int, default=600,
                        help="seconds per file (default: 600)")
    parser.add_argument("--shard", type=shard_spec, default=(0, 1), metavar="K/N",
                        help="run only every N-th path, starting at the K-th (default: 0/1, all)")
    args = parser.parse_args(argv)
    if not supported_python():
        print(f"Python 3.12 or newer is required; this is {sys.version.split()[0]} at {sys.executable}. "
              "Use py -3.12 or python3.12.", file=sys.stderr)
        return 3
    # Unicode line separators can occur in filenames. Only stdin's newlines separate paths.
    paths = [path for path in sys.stdin.read().split("\n") if path]
    index, count = args.shard
    return run_tests(paths[index::count], args.jobs, args.timeout)


if __name__ == "__main__":
    if sys.stdout.isatty():
        sys.stdout.reconfigure(errors="replace")
    else:
        # GitHub Actions reads annotations as UTF-8, including on Windows.
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    # Git Bash writes its find/printf paths as UTF-8, even on Windows.
    sys.stdin.reconfigure(encoding="utf-8", newline=None)
    sys.exit(main())
