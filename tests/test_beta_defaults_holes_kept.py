"""Beta branch only (BETA.md): the held holes (LEONIDA_HOLES_KEPT=all, d3d12/docs/findings.md "Held holes: the gates")
are a beta default, and the play set does not set the variable, or the default would never apply."""

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class BetaHolesKeptTests(unittest.TestCase):
    def test_held_holes_are_a_beta_default(self):
        lines = (ROOT / "beta-defaults.txt").read_text(encoding="utf-8").splitlines()
        self.assertIn("LEONIDA_HOLES_KEPT=all", [line.strip() for line in lines])

    def test_the_play_set_leaves_it_to_the_beta_defaults(self):
        play = (ROOT / "d3d12" / "scripts" / "play-nvidia.ps1").read_text(encoding="utf-8-sig")
        self.assertNotIn("LEONIDA_HOLES_KEPT =", play)
        self.assertNotIn("LEONIDA_HOLES_KEPT=", play)


if __name__ == "__main__":
    unittest.main()
