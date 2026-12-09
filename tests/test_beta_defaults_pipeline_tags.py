"""Beta branch only: beta-defaults.txt turns LEONIDA_PIPELINE_TAGS on, so every beta run keeps the key list
(d3d12/docs/pipeline-list.md), and play-nvidia.ps1 does not set the variable itself (the default would never apply)."""

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class BetaDefaultsPipelineTagsTests(unittest.TestCase):
    def test_the_default_line_is_on(self) -> None:
        text = (ROOT / "beta-defaults.txt").read_text(encoding="utf-8")
        active = [line.strip() for line in text.splitlines() if not line.lstrip().startswith("#")]
        self.assertIn("LEONIDA_PIPELINE_TAGS=1", active)

    def test_the_comment_points_at_the_list_doc(self) -> None:
        text = (ROOT / "beta-defaults.txt").read_text(encoding="utf-8")
        self.assertIn("d3d12/docs/pipeline-list.md", text)

    def test_the_launcher_does_not_set_it(self) -> None:
        script = (ROOT / "d3d12" / "scripts" / "play-nvidia.ps1").read_text(encoding="utf-8-sig")
        self.assertIsNone(re.search(r"LEONIDA_PIPELINE_TAGS\s*=", script))


if __name__ == "__main__":
    unittest.main()
