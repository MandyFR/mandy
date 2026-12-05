"""The launcher's desktop path and shortcut location, without touching a real desktop."""
import ctypes
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import leonida_launcher as launcher  # noqa: E402


@unittest.skipUnless(os.name == "nt", "requires the Windows shell folder API")
class DesktopDirTests(unittest.TestCase):
    def test_the_shell_folder_wins(self):
        def shell(_hwnd, _csidl, _token, _flags, buffer):
            buffer.value = r"C:\Users\p\OneDrive\Desktop"
            return 0

        with mock.patch.object(ctypes.windll.shell32, "SHGetFolderPathW", shell):
            self.assertEqual(launcher.deps.desktop_dir({"USERPROFILE": r"C:\Users\p"}),
                             r"C:\Users\p\OneDrive\Desktop")

    def test_the_environment_is_the_fallback(self):
        with mock.patch.object(ctypes.windll.shell32, "SHGetFolderPathW", return_value=1):
            self.assertEqual(launcher.deps.desktop_dir({"USERPROFILE": r"C:\Users\p"}),
                             os.path.join(r"C:\Users\p", "Desktop"))

    def test_the_shortcut_is_under_the_given_desktop(self):
        with tempfile.TemporaryDirectory() as desktop:
            self.assertEqual(launcher.desktop_shortcut(desktop),
                             os.path.join(desktop, launcher.deps.SHORTCUT_NAME))

    def test_making_the_shortcut_uses_the_default_desktop_and_its_name(self):
        with tempfile.TemporaryDirectory() as desktop:
            made = []
            with mock.patch.object(launcher.deps, "desktop_dir", return_value=desktop):
                lnk = launcher.make_desktop_shortcut(create=lambda *args: made.append(args),
                                                     icon=lambda _repo: "I.ico")
            self.assertEqual(lnk, os.path.join(desktop, launcher.deps.SHORTCUT_NAME))
            self.assertEqual(made[0][0], lnk)
            self.assertFalse(os.path.exists(lnk))


if __name__ == "__main__":
    unittest.main()
