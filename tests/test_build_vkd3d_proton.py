"""scripts/build_vkd3d_proton.py pins one VKD3D-Proton commit and its dxil-spirv, and builds only the 64-bit DLLs.

    python -I tests/test_build_vkd3d_proton.py

The dry run prints the pinned source and the commands without git, meson, a compiler or the network; the cross file
and the source note are checked as text. No game files.
"""
import importlib.util
import re
import subprocess
import sys
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "build_vkd3d_proton.py"
FETCH = Path(__file__).resolve().parents[1] / "scripts" / "fetch_vkd3d_proton.py"
HASH = re.compile(r"^[0-9a-f]{40}$")


def load():
    spec = importlib.util.spec_from_file_location("build_vkd3d_proton", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class BuildVkd3dProton(unittest.TestCase):
    def test_pins_are_full_commits(self):
        module = load()
        self.assertRegex(module.COMMIT, HASH)
        self.assertRegex(module.DXIL_SPIRV, HASH)

    def test_same_layout_as_the_release_fetch(self):
        module = load()
        fetch_spec = importlib.util.spec_from_file_location("fetch_vkd3d_proton", FETCH)
        fetch = importlib.util.module_from_spec(fetch_spec)
        fetch_spec.loader.exec_module(fetch)
        self.assertEqual(module.DLLS, fetch.DLLS)
        self.assertEqual(set(module.LICENSE_FILES), set(fetch.LICENSE_FILES))

    def test_dry_run_names_the_pinned_source_and_builds_x64_only(self):
        p = subprocess.run([sys.executable, "-I", str(SCRIPT), "--dry-run"], capture_output=True, text=True,
                           timeout=60)
        self.assertEqual(p.returncode, 0, p.stderr)
        module = load()
        self.assertIn(module.COMMIT, p.stdout)
        self.assertIn(module.DXIL_SPIRV, p.stdout)
        commands = [line for line in p.stdout.splitlines() if line.startswith("+ ")]
        self.assertTrue(any(f"fetch -q --depth 1 {module.REPOSITORY} {module.COMMIT}" in c for c in commands))
        meson = next(c for c in commands if c.startswith("+ meson setup"))
        self.assertIn("--buildtype release", meson)
        self.assertIn("--bindir x64", meson)
        self.assertNotIn("x86", meson.replace("x86_64", ""))

    def test_cross_file_takes_the_compilers_and_flags(self):
        text = load().cross_file("x86_64-w64-mingw32-gcc-posix", "x86_64-w64-mingw32-g++-posix", ["-DPATHCCH_NONE=0"])
        self.assertIn("c = 'x86_64-w64-mingw32-gcc-posix'", text)
        self.assertIn("cpp = 'x86_64-w64-mingw32-g++-posix'", text)
        self.assertIn("c_args = ['-DPATHCCH_NONE=0']", text)
        self.assertIn("cpu_family = 'x86_64'", text)
        self.assertIn("c_args = []", load().cross_file("gcc", "g++", []))


if __name__ == "__main__":
    unittest.main()
