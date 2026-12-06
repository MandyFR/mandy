"""`LEONIDA_TEST_ADAPTER` lets a device test say which adapter class it must
run on, instead of silently skipping on a machine without it -- how my own
first verification of #3541 went wrong. Pins the switch's reading and that the
harness asks the decision; the truth table itself is the Rust test.
"""
import re
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "d3d12" / "crates" / "leonida-gpu" / "src" / "indirect.rs"
TESTS = ROOT / "d3d12" / "crates" / "leonida-gpu" / "src" / "adapter_class.rs"


class AdapterClassTest(unittest.TestCase):
    def test_the_switch_is_read_and_the_harness_asks_it(self):
        text = SRC.read_text(encoding="utf-8")
        self.assertIn("LEONIDA_TEST_ADAPTER", text, "the switch is not read")
        self.assertRegex(text, r"fn strict_test_adapter\(\)", "no reader for the switch")
        self.assertRegex(
            text,
            r"fn tests_adapter_class\(software: bool, strict: Option<bool>\)",
            "no decision on an adapter class",
        )
        self.assertIn(
            "Self::on_with(software, strict_test_adapter())",
            text,
            "on() does not hand the switch to the gated harness",
        )
        self.assertIn(
            "if tests_adapter_class(software, strict).is_none()",
            text,
            "the harness does not ask the decision before opening a device",
        )

    def test_the_unset_case_is_the_old_skip(self):
        text = TESTS.read_text(encoding="utf-8")
        body = re.search(r"fn an_unset_switch_keeps_the_skip\(\) \{(.*?)\n    \}", text, re.S)
        self.assertIsNotNone(body, "the unset case is not pinned")
        self.assertIn("tests_adapter_class(false, None), Some(false)", body.group(1))


if __name__ == "__main__":
    unittest.main()
