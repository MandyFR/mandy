"""Saves written by one engine and read by the other, in turns: python -I scripts/saves_between_engines.py [usual|native]

Each turn is a test of that engine's own code (`saves_go_from_one_engine_to_the_other` in `leonida-hle` and in `leonida-native-pc`): it finds what the other
has left, name by name and byte by byte, saves a part of it again, and leaves that. Nothing of the player's is touched: all of it is in a folder of its own.
`CLASSIC_TESTS` and `NATIVE_TESTS` name the tests' programs where they are built already; without them cargo builds them.
"""
import os
import re
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TEST = "saves_go_from_one_engine_to_the_other"
ENGINES = {
    "usual": ("CLASSIC_TESTS", ["-p", "leonida-hle", "--lib"]),
    "native": ("NATIVE_TESTS", ["--manifest-path", "native/Cargo.toml", "-p", "leonida-native-pc", "--lib"]),
}


def program(engine):
    variable, which = ENGINES[engine]
    if os.environ.get(variable):
        return os.environ[variable]
    built = subprocess.run(["cargo", "test", "--release", "--no-run", *which], cwd=ROOT, stderr=subprocess.PIPE, text=True, encoding="utf-8")
    found = re.findall(r"Executable .*\((.+?)\)", built.stderr)
    if built.returncode or not found:
        sys.exit(built.stderr)
    return os.path.join(ROOT, found[-1])


def main():
    first = sys.argv[1] if len(sys.argv) > 1 else "usual"
    if first not in ENGINES:
        sys.exit(__doc__)
    programs = {engine: program(engine) for engine in ENGINES}
    other = next(engine for engine in ENGINES if engine != first)
    with tempfile.TemporaryDirectory(prefix="leonida-saves-") as folder:
        # Twice the same one after another as well: what it left itself is read the same way.
        for turn, engine in enumerate([first, other, first, first, other, other, first], 1):
            ran = subprocess.run(
                [programs[engine], TEST, "--nocapture"],
                env={**os.environ, "LEONIDA_TEST_SAVES_EXCHANGE": folder},
                capture_output=True, text=True, encoding="utf-8", errors="replace",
            )
            left = f"turn {turn}: left by this engine" in ran.stdout
            print(f"turn {turn}, {engine}: {'as it was left, byte by byte' if left else 'FAILED'}")
            if ran.returncode or not left:
                sys.exit(ran.stdout + ran.stderr)
    print("saves go from one engine to the other")


if __name__ == "__main__":
    main()
