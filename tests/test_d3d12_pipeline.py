"""The D3D12 workflow: every test step blocks, and only clippy still reports.

    python -I tests/test_d3d12_pipeline.py

Standard library only, no network: the workflow is read as text.
"""
import os
import re
import unittest

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
WORKFLOW = os.path.join(REPO, ".github", "workflows", "d3d12.yml")


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def steps(text):
    """The workflow's steps as (name, block) pairs; a block runs to the next step."""
    out = []
    starts = list(re.finditer(r"^ +- name: (.+)$", text, re.M))
    for index, match in enumerate(starts):
        end = starts[index + 1].start() if index + 1 < len(starts) else len(text)
        out.append((match.group(1).strip(), text[match.end():end]))
    return out


class Workflow(unittest.TestCase):
    def setUp(self):
        self.steps = steps(read(WORKFLOW))

    def blocks(self, needle):
        return [(name, block) for name, block in self.steps if needle in block]

    def test_the_xtask_tests_block(self):
        found = self.blocks("cargo test -p xtask --locked")
        self.assertEqual(len(found), 1, f"cargo test -p xtask runs in {len(found)} steps")
        name, block = found[0]
        self.assertNotIn("continue-on-error", block, f"{name} still tolerates failure")
        self.assertIn("timeout-minutes:", block)

    def test_only_clippy_tolerates_failure(self):
        tolerant = [name for name, block in self.steps if "continue-on-error" in block]
        self.assertEqual(len(tolerant), 1, tolerant)
        self.assertIn("Clippy", tolerant[0])


if __name__ == "__main__":
    unittest.main()
