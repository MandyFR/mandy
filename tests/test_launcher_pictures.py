"""The launcher's pictures (tools/leonida_launcher.py): the scene, the cards and the rail's glyphs, drawn by Pillow.

    python -I tests/test_launcher_pictures.py -v

No display, no game files: the picture functions are pure (a Pillow image in, a Pillow image out) and the window's
PhotoImage side is not touched. Pillow is optional in the launcher, so the two fallbacks are checked in a subprocess:
LEONIDA_LAUNCHER_FLAT=1, and an interpreter where `PIL` cannot be imported at all.
"""
import os
from pathlib import Path
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import leonida_launcher as launcher  # noqa: E402


def rgb(colour: str) -> tuple:
    return tuple(int(colour[i:i + 2], 16) for i in (1, 3, 5))


def run_without(env_extra: dict, code: str) -> str:
    """The launcher imported the way Launcher.bat starts it (`python -I`), with `env_extra` in the environment."""
    env = dict(os.environ)
    env.update(env_extra)
    done = subprocess.run([sys.executable, "-I", "-c", code], cwd=str(ROOT), env=env, capture_output=True, text=True,
                          timeout=120)
    if done.returncode != 0:
        raise AssertionError(done.stderr or done.stdout)
    return done.stdout.strip()


def import_block(extra: str = "") -> str:
    return (f"import sys; sys.path.insert(0, {str(ROOT / 'tools')!r}); {extra}"
            "import leonida_launcher as l; print(l.PICTURES, l.Image is not None)")


@unittest.skipUnless(launcher.PICTURES, "Pillow is not installed here: the launcher draws its flat look")
class SceneTests(unittest.TestCase):
    def test_two_halos_light_the_ground(self):
        """A violet one up and to the left, a blue one with pink over the top right: both stand out from BG."""
        # As large as the window the launcher opens at, so each halo's centre lands where SCENE_HALOS puts it.
        width, height = 1120, 740
        picture = launcher.scene_picture(width, height)
        self.assertEqual(picture.size, (width, height))
        self.assertEqual(picture.mode, "RGB")
        for fx, fy, _rx, _ry, _colour, _alpha in launcher.SCENE_HALOS:
            lit = picture.getpixel((int(fx * width), int(fy * height)))
            dark = picture.getpixel((width - 2, height - 2))
            self.assertGreater(sum(lit) - sum(dark), 12, (lit, dark))

    def test_the_two_sides_are_their_own_colour(self):
        """Violet on the left (more blue than green), pink and blue on the right."""
        picture = launcher.scene_picture(1120, 740)
        left = picture.getpixel((int(0.16 * 1120), int(0.04 * 740)))
        right = picture.getpixel((int(0.96 * 1120) - 2, int(0.08 * 740)))
        ground = rgb(launcher.BG)
        self.assertGreater(left[2] - ground[2], left[1] - ground[1], left)   # blue climbs faster than green
        self.assertGreater(right[0], ground[0] + 4, right)                   # and the right one is warm
        self.assertNotEqual(left, right)

    def test_a_size_is_drawn_once(self):
        launcher.scene_picture.cache_clear()
        first = launcher.scene_picture(640, 400)
        again = launcher.scene_picture(640, 400)
        self.assertIs(first, again)
        self.assertEqual(launcher.scene_picture.cache_info().currsize, 1)
        launcher.scene_picture(320, 200)
        self.assertEqual(launcher.scene_picture.cache_info().currsize, 2)

    def test_the_flat_colour_a_widget_gets_is_the_picture_there(self):
        """scene_rgb is the same formula, so a widget given one flat colour matches the ground around it."""
        width, height = 1000, 700
        picture = launcher.scene_picture(width, height)
        for x, y in ((0.18 * width, 0.10 * height), (0.5 * width, 0.5 * height), (0.9 * width, 0.25 * height)):
            drawn = picture.getpixel((int(x), int(y)))
            flat = rgb(launcher.scene_rgb(x, y, width, height))
            self.assertLessEqual(max(abs(a - b) for a, b in zip(drawn, flat)), 6, (x, y, drawn, flat))


@unittest.skipUnless(launcher.PICTURES, "Pillow is not installed here: the launcher draws its flat look")
class CardTests(unittest.TestCase):
    def test_the_pane_has_round_corners_a_lit_rim_and_a_face(self):
        picture = launcher.card_picture(300, 120, launcher.CARD_RADIUS, launcher.CARD_SHADOW)
        self.assertEqual(picture.size, (300, 120))
        self.assertEqual(picture.mode, "RGBA")
        shadow = launcher.CARD_SHADOW
        self.assertEqual(picture.getpixel((shadow, shadow))[3], 0)            # the round corner: nothing drawn
        self.assertEqual(picture.getpixel((150, 60))[3], 255)                 # the face
        self.assertEqual(picture.getpixel((150, 60))[:3], rgb(launcher.PANEL))
        rim = picture.getpixel((150, shadow))[:3]
        self.assertGreater(sum(rim), sum(rgb(launcher.PANEL)) + 20, rim)      # the lit top edge

    def test_the_shadow_falls_outside_the_pane_and_the_room_is_clear(self):
        picture = launcher.card_picture(300, 120, launcher.CARD_RADIUS, launcher.CARD_SHADOW)
        self.assertEqual(picture.getpixel((0, 0))[3], 0)                      # the room's own corner: nothing drawn
        self.assertGreater(picture.getpixel((150, 119))[3], 0)                # under the pane: the shadow
        self.assertLess(picture.getpixel((150, 119))[3], 255)

    def test_a_card_is_drawn_once_per_size(self):
        launcher.card_picture.cache_clear()
        first = launcher.card_picture(240, 90, launcher.CARD_RADIUS, launcher.CARD_SHADOW)
        self.assertIs(first, launcher.card_picture(240, 90, launcher.CARD_RADIUS, launcher.CARD_SHADOW))
        self.assertIsNot(first, launcher.card_picture(241, 90, launcher.CARD_RADIUS, launcher.CARD_SHADOW))


@unittest.skipUnless(launcher.PICTURES, "Pillow is not installed here: the launcher draws its flat look")
class GlyphTests(unittest.TestCase):
    GLYPHS = ("play", "gear", "keys", "list", "save", "pen", "chip", "news", "help", "info")

    def test_every_rail_glyph_is_drawn_at_the_size_asked(self):
        for name in self.GLYPHS:
            picture = launcher.glyph_picture(name, 15, launcher.MUTED)
            self.assertEqual(picture.size, (15, 15), name)
            self.assertEqual(picture.mode, "RGBA", name)
            self.assertIsNotNone(picture.getbbox(), f"{name} drew nothing")

    def test_the_glyph_takes_the_colour_it_is_asked_for(self):
        muted = launcher.glyph_picture("gear", 15, launcher.MUTED)
        violet = launcher.glyph_picture("gear", 15, launcher.VIOLET)
        self.assertNotEqual(muted.tobytes(), violet.tobytes())
        # The strokes' own pixels are the colour asked (their edges are the anti-aliasing, which LANCZOS brightens).
        solid = [pixel for count, pixel in violet.getcolors(4096) if pixel[3] == 255]
        self.assertIn(rgb(launcher.VIOLET) + (255,), solid)

    def test_a_glyph_is_drawn_once_per_colour(self):
        launcher.glyph_picture.cache_clear()
        first = launcher.glyph_picture("chip", 15, launcher.TEXT)
        self.assertIs(first, launcher.glyph_picture("chip", 15, launcher.TEXT))
        self.assertIsNot(first, launcher.glyph_picture("chip", 15, launcher.MUTED))


class FlatLookTests(unittest.TestCase):
    def test_the_environment_can_ask_for_the_flat_look(self):
        """LEONIDA_LAUNCHER_FLAT=1: the launcher keeps its plain colours even where Pillow is installed."""
        self.assertEqual(run_without({"LEONIDA_LAUNCHER_FLAT": "1"}, import_block()), "False True")

    def test_without_pillow_the_launcher_still_starts(self):
        """No PIL at all: no picture is made, and the module (settings and all) imports as before."""
        code = import_block("sys.modules['PIL'] = None; ")
        self.assertEqual(run_without({}, code), "False False")

    def test_the_pure_parts_do_not_need_pillow(self):
        code = (f"import sys; sys.path.insert(0, {str(ROOT / 'tools')!r}); sys.modules['PIL'] = None; "
                "import leonida_launcher as l; off = l.normalise({'dlss': False}); "
                "print(off['dlss'], l.switch_args(off)[0])")
        self.assertEqual(run_without({}, code), "False -NoDlss")


if __name__ == "__main__":
    unittest.main()
