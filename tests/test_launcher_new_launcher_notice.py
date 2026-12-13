"""tools/leonida_launcher.py tells the player a new Mandy launcher is out: a banner across the top of the window and a
dialog at every start, both with a button to the new launcher's download page."""

import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import leonida_launcher as launcher  # noqa: E402

TEXTS = ("A new Mandy launcher is out",
         "This one will get no more updates: download and install the new one. It finds your game folder by itself.",
         "Download the new launcher", "Download", "Later", "Open this page in your browser: {url}")


class NewLauncherNoticeTests(unittest.TestCase):
    def test_the_url_is_the_latest_release_page(self):
        self.assertEqual(launcher.NEW_LAUNCHER_URL, "https://clearfieldswimming.com/leonida/mandy/releases/latest")

    def test_the_notice_says_it_in_english(self):
        with patch.dict(launcher.STRINGS, {}, clear=True):
            notice = launcher.new_launcher_notice()
        self.assertEqual(notice, {"title": TEXTS[0], "text": TEXTS[1], "button": TEXTS[2], "download": TEXTS[3],
                                  "later": TEXTS[4]})
        for text in notice.values():
            self.assertNotIn("beta", text.lower())

    def test_the_window_shows_the_banner_and_the_start_dialog(self):
        source = (ROOT / "tools" / "leonida_launcher.py").read_text(encoding="utf-8")
        self.assertIn("self.build_new_launcher_banner()", source)
        self.assertIn("self.root.after(400, self.offer_new_launcher)", source)
        for text in TEXTS:
            self.assertIn(text[:30], source)   # a long text is split over two lines in the source

    def test_every_language_has_the_texts(self):
        for code in launcher.LANGUAGE_NAMES:
            if code == "en":
                continue
            data = json.loads((ROOT / "tools" / "launcher_i18n" / f"{code}.json").read_text(encoding="utf-8"))
            for text in TEXTS:
                self.assertTrue(data.get(text, "").strip(), f"{code}: {text!r}")
                self.assertNotIn("beta", data[text].lower(), code)
            self.assertIn("{url}", data[TEXTS[5]], code)
            with patch.dict(launcher.STRINGS, data, clear=True):
                self.assertEqual(launcher.new_launcher_notice()["title"], data[TEXTS[0]])

    def test_open_url_falls_back_without_webbrowser(self):
        # Mandy 1.5.0's frozen Python has no webbrowser module: the system's opener takes the page.
        with patch.dict(sys.modules, {"webbrowser": None}):
            if launcher.WINDOWS:
                with patch.object(launcher.os, "startfile", create=True) as start:
                    self.assertTrue(launcher.open_url(launcher.NEW_LAUNCHER_URL, windows=True))
                    start.assert_called_once_with(launcher.NEW_LAUNCHER_URL)
            else:
                with patch.object(launcher.subprocess, "Popen") as popen:
                    self.assertTrue(launcher.open_url(launcher.NEW_LAUNCHER_URL, windows=False))
                    self.assertEqual(popen.call_args[0][0][-1], launcher.NEW_LAUNCHER_URL)

    def test_open_url_uses_webbrowser_when_there(self):
        fake = type(sys)("webbrowser")
        opened = []
        fake.open = lambda url: opened.append(url) or True
        with patch.dict(sys.modules, {"webbrowser": fake}):
            self.assertTrue(launcher.open_url(launcher.NEW_LAUNCHER_URL))
        self.assertEqual(opened, [launcher.NEW_LAUNCHER_URL])


if __name__ == "__main__":
    unittest.main()
