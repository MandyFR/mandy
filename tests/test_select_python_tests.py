"""The CI Python test selection, without running the selected tests."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import select_python_tests as select  # noqa: E402


class SelectPythonTests(unittest.TestCase):
    def make_tree(self, root):
        tests = Path(root) / "tests"
        (tests / "semantic").mkdir(parents=True)
        (Path(root) / ".github" / "workflows").mkdir(parents=True)
        (Path(root) / ".github" / "workflows" / "ci.yml").write_text(
            "env:\n  PYTEST_FILE_MARKERS: '^import pytest|^ *HAVE_NUMPY ='\n",
            encoding="utf-8",
        )
        (tests / "test_stdlib.py").write_text(
            "if __name__ == '__main__':\n    pass\n", encoding="utf-8")
        (tests / "test_marker.py").write_text("import pytest\n", encoding="utf-8")
        (tests / "test_no_main.py").write_text("print('collected')\n", encoding="utf-8")
        (tests / "test_tex_headers.py").write_text(
            "if __name__ == '__main__':\n    pass\n", encoding="utf-8")
        (tests / "semantic" / "test_semantic.py").write_text(
            "import pytest\n", encoding="utf-8")

    def test_buckets_and_semantic_prune(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.make_tree(tmp)
            markers = select.markers_from_workflow(Path(tmp) / ".github" / "workflows" / "ci.yml")
            self.assertEqual(markers, "^import pytest|^ *HAVE_NUMPY =")
            found = select.selection(tmp, markers)
        self.assertEqual(found, [
            ("pytest", "tests/test_marker.py"),
            ("pytest", "tests/test_no_main.py"),
            ("stdlib", "tests/test_stdlib.py"),
            ("stdlib", "tests/test_tex_headers.py"),
        ])

    def test_cli_modes_and_shard(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.make_tree(tmp)
            env = {**os.environ, "PYTHONPATH": str(ROOT / "scripts")}
            base = [sys.executable, "-I", str(ROOT / "scripts" / "select_python_tests.py"),
                    "--root", tmp]
            stdlib = subprocess.run(base + ["--stdlib"], text=True, capture_output=True, env=env, timeout=30)
            pytest = subprocess.run(base + ["--pytest"], text=True, capture_output=True, env=env, timeout=30)
            shard = subprocess.run(base + ["--stdlib", "--shard", "1/2"], text=True, capture_output=True, env=env, timeout=30)
        self.assertEqual(stdlib.returncode, 0, stdlib.stderr)
        self.assertEqual(stdlib.stdout.splitlines(), ["tests/test_stdlib.py", "tests/test_tex_headers.py"])
        self.assertEqual(pytest.stdout.splitlines(), [
            "tests/test_marker.py",
            "tests/test_no_main.py",
            "tests/test_tex_headers.py::TestTextureDescriptorParsing::test_stdlib_qword_scanner_edge_cases_and_parity",
        ])
        self.assertEqual(shard.stdout.splitlines(), ["tests/test_tex_headers.py"])

    def test_invalid_shard_is_usage(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.make_tree(tmp)
            result = subprocess.run(
                [sys.executable, "-I", str(ROOT / "scripts" / "select_python_tests.py"),
                 "--root", tmp, "--stdlib", "--shard", "3/3"],
                text=True, capture_output=True, timeout=30,
            )
        self.assertEqual(result.returncode, 2)


if __name__ == "__main__":
    unittest.main()
