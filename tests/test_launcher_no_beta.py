"""tools/leonida_launcher.py with no beta offered (BETA_AVAILABLE off): the branch menu shows beta greyed with
"No beta available", picking it does nothing, and a copy set to beta runs main."""

import os
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import leonida_launcher as launcher  # noqa: E402


class NoBetaTests(unittest.TestCase):
    def test_no_beta_is_offered(self):
        self.assertFalse(launcher.BETA_AVAILABLE)

    def test_the_menu_shows_beta_greyed_and_says_why(self):
        rows = launcher.branch_menu_rows({}, "main")
        beta = [row for row in rows if row["value"] == launcher.BETA_BRANCH]
        self.assertEqual(len(beta), 1)
        self.assertTrue(beta[0]["disabled"])
        self.assertEqual(beta[0]["help"], launcher.t("No beta available"))
        self.assertFalse(any(row.get("disabled") for row in rows if row["value"] != launcher.BETA_BRANCH))

    def test_picking_beta_does_nothing(self):
        for present in (True, False):
            plan = launcher.branch_menu_plan({}, "main", launcher.BETA_BRANCH, present)
            self.assertEqual(plan["action"], "none")
            self.assertEqual(plan["changes"], {})

    def test_a_copy_set_to_beta_runs_main(self):
        with tempfile.TemporaryDirectory() as tmp:
            home, beta = os.path.join(tmp, "repo"), os.path.join(tmp, "repo-beta")
            settings = {"channel": "beta", "beta_dir": beta}
            self.assertEqual(launcher.active_channel(settings, home, lambda _p: True), "main")
            self.assertEqual(launcher.active_channel(settings, beta, lambda _p: True), "main")
            self.assertEqual(launcher.channel_repo(settings, home, lambda _p: True), home)


if __name__ == "__main__":
    unittest.main()
