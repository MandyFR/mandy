"""Print the Python test files CI runs, split into standalone and pytest.

CI keeps the selection predicate in PYTEST_FILE_MARKERS and a find tests ...
scan. This script reads those from the workflow and applies the same rule, so a
contributor or agent can run the CI subset without copying shell commands:

    python -I scripts/select_python_tests.py --list
    python -I scripts/select_python_tests.py --stdlib --shard 0/3
    python -I scripts/select_python_tests.py --pytest

A file is pytest when its source matches PYTEST_FILE_MARKERS or has no
__main__ substring; every other selected file is standalone. The semantic
directory is pruned, and one standalone file contributes a pytest node id.
"""
import argparse
from pathlib import Path
import re
import sys


MARKERS_SETTING = "PYTEST_FILE_MARKERS:"
TEX_HEADERS = "tests/test_tex_headers.py"
TEX_NODE = ("tests/test_tex_headers.py::TestTextureDescriptorParsing::"
            "test_stdlib_qword_scanner_edge_cases_and_parity")


def markers_from_workflow(path):
    """The value CI gives PYTEST_FILE_MARKERS, without its shell quoting."""
    text = Path(path).read_text(encoding="utf-8-sig")
    for line in text.splitlines():
        if MARKERS_SETTING in line:
            value = line.split(MARKERS_SETTING, 1)[1].strip()
            if len(value) >= 2 and value[0] == value[-1] and value[0] in "'\"":
                value = value[1:-1]
            return value
    raise ValueError(f"{path}: no {MARKERS_SETTING} line")


def selected(root):
    """The sorted repository-relative paths CI scans, semantic excluded."""
    tests = Path(root) / "tests"
    found = []
    for path in tests.rglob("test_*.py"):
        if "semantic" in path.relative_to(tests).parts:
            continue
        found.append(path.relative_to(root).as_posix())
    return sorted(found)


def classify(root, path, markers):
    """`pytest` or `stdlib`, matching the CI grep and __main__ substring."""
    source = (Path(root) / path).read_text(encoding="utf-8-sig", errors="replace")
    if re.search(markers, source, re.MULTILINE) or "__main__" not in source:
        return "pytest"
    return "stdlib"


def selection(root, markers):
    """`(bucket, path)` for every selected test, in sorted path order."""
    return [(classify(root, path, markers), path) for path in selected(root)]


def shard(paths, spec):
    """Every N-th path, 0-based K, as CI's `--shard K/N` does."""
    try:
        index, count = (int(part) for part in spec.split("/"))
    except ValueError:
        raise argparse.ArgumentTypeError("shard must be K/N, two integers") from None
    if count < 1 or not 0 <= index < count:
        raise argparse.ArgumentTypeError("shard must be K/N with 0 <= K < N")
    return paths[index::count]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", default=".", help="repository root (default: .)")
    parser.add_argument("--workflow", default=".github/workflows/ci.yml",
                        help="workflow holding PYTEST_FILE_MARKERS")
    parser.add_argument("--markers", help="override the workflow's predicate")
    parser.add_argument("--shard", default="0/1", metavar="K/N",
                        help="keep every N-th standalone path (0-based K)")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--list", action="store_true", help="print bucket and path (the default)")
    mode.add_argument("--stdlib", action="store_true", help="print standalone paths")
    mode.add_argument("--pytest", action="store_true", help="print pytest paths/node ids")
    args = parser.parse_args(argv)

    root = Path(args.root).resolve()
    markers = args.markers or markers_from_workflow(root / args.workflow)
    found = selection(root, markers)
    stdlib = [path for bucket, path in found if bucket == "stdlib"]
    pytest = [path for bucket, path in found if bucket == "pytest"]
    if TEX_HEADERS in stdlib:
        pytest.append(TEX_NODE)
        pytest.sort()

    if args.pytest:
        print("\n".join(pytest))
        return 0

    try:
        stdlib = shard(stdlib, args.shard)
    except argparse.ArgumentTypeError as exc:
        parser.error(str(exc))
    if args.stdlib:
        print("\n".join(stdlib))
        return 0

    for path in stdlib:
        print(f"stdlib\t{path}")
    for path in pytest:
        print(f"pytest\t{path}")
    return 0


if __name__ == "__main__":
    try:  # a redirected stdout is strict ANSI code page under -I; write '?' for what it cannot encode
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError, OSError):
        pass
    sys.exit(main())
