"""``tests/session_display.py``: the answer a Tk test needs, and the guard it replaces.

Two things are measured here. The first is that the helper answers without raising and answers the same way twice. The second is
the claim that made it necessary: on Windows, when the helper says this session shows no window, a window this session makes is
**not** viewable — while ``tk.Tk()`` still succeeds, which is why the guard the tests used before never fired.

Nothing here needs a real window; the point is the difference between "Tk starts" and "a window can be shown".
"""

import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

from session_display import shows_windows, visible_root  # noqa: E402  (after the path, as the other tests do)


class ShowsWindowsTests(unittest.TestCase):
    def test_it_answers_a_bool_and_answers_it_twice_the_same(self):
        first = shows_windows()
        self.assertIsInstance(first, bool)
        self.assertEqual(first, shows_windows(), "the answer changed between two calls")

    @unittest.skipUnless(sys.platform == "win32", "there is no window station outside Windows")
    def test_a_window_this_session_makes_is_viewable_only_when_it_says_so(self):
        root = visible_root()
        if root is None:
            self.skipTest("Tk or its display is unavailable")
        try:
            import tkinter
        except ImportError:
            self.skipTest("Tkinter is unavailable")
        top = tkinter.Toplevel(root)
        top.geometry("40x30+0+0")
        top.deiconify()
        root.update_idletasks()
        root.update()
        try:
            viewable = bool(top.winfo_viewable())
        finally:
            top.destroy()
            root.destroy()
        # One direction only: a session that shows no window must not report a viewable one. The other way round would
        # fail on a desktop whose window manager maps lazily, which is not what this guards.
        if not shows_windows():
            self.assertFalse(viewable, "reported no window yet a window came out viewable")

    def test_the_tk_root_helper_is_withdrawn_when_it_answers(self):
        root = visible_root()
        if root is None:
            self.skipTest("Tk or its display is unavailable")
        try:
            self.assertEqual(root.state(), "withdrawn")
        finally:
            root.destroy()


if __name__ == "__main__":
    unittest.main()
