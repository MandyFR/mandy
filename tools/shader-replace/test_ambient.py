"""python -I tools/shader-replace/test_ambient.py: what a pixel's light takes of its neighbours', and where it takes nothing."""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import ambient  # noqa: E402


class Ambient(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        text = ambient.SOURCE.read_text(encoding="utf-8")
        cls.without, cls.ours = ambient.forms(text)
        cls.picture = ambient.Picture()
        cls.patch = ambient.road_patch(cls.picture)[::7]

    def setUp(self):
        self.picture.skipped = set()

    def seen(self, name):
        return [at for at, s in self.picture.surfaces.items() if s[0] == name]

    def test_the_grain_goes_and_the_light_stays(self):
        without = ambient.grain(self.without, self.picture, self.patch, 8)
        ours = ambient.grain(self.ours, self.picture, self.patch, 8)
        for n, (a, b) in enumerate(zip(without, ours, strict=True), 1):
            self.assertLess(b[1], a[1], f"{n} frames")
            self.assertAlmostEqual(a[0], b[0], delta=0.1, msg=f"{n} frames")
        self.assertLess(ours[0][1], 0.4 * without[0][1])
        self.assertLess(ours[1][1], 0.5 * without[1][1])

    def test_with_frames_enough_a_pixel_is_what_it_was(self):
        light = {at: 0.1 + (7 * at[0] + 3 * at[1]) % 11 for at in self.picture.surfaces}
        before = {at: 0.3 * v for at, v in light.items()}
        places = [at for at in light if self.picture.surfaces[at][0] != "sky"][::17]
        for n in (4, 5, 9, 15):
            for at in places:
                self.assertEqual(*(self.picture.look(f, light, *at, n, before) for f in (self.without, self.ours)))
        # (And with fewer it is not: the places are ones that would show it.)
        changed = [self.picture.look(self.without, light, *at, 3, before) != self.picture.look(self.ours, light, *at, 3, before) for at in places]
        self.assertGreater(sum(changed), len(places) // 2)

    def test_less_is_taken_with_every_frame(self):
        at = self.patch[len(self.patch) // 2]
        light, before = dict.fromkeys(self.picture.surfaces, 0.0), dict.fromkeys(self.picture.surfaces, 0.0)
        light[at] = 1.0
        for frames, share in ((1, 1), (2, 2 / 3), (3, 1 / 3), (4, 0)):
            own = 1 - share + share / 13
            self.assertAlmostEqual(self.picture.look(self.ours, light, *at, frames, before), own / frames, places=3)

    def test_no_light_crosses_from_one_surface_to_another(self):
        of = {"sky": 50.0, "road": 0.2, "kerb": 0.9, "car": 7.0}
        light = {at: of[s[0]] for at, s in self.picture.surfaces.items()}
        for name in ("road", "kerb", "car"):
            places = self.seen(name)
            self.assertGreater(len(places), 100, name)
            for at in places:
                self.assertAlmostEqual(self.picture.look(self.ours, light, *at, 1), of[name], places=9, msg=f"{name} {at}")

    def test_a_tile_left_out_is_not_read(self):
        light = dict.fromkeys(self.picture.surfaces, 0.2)
        self.picture.skipped = {(2, 3)}
        for x, y in light:
            if (x // 16, y // 16) == (2, 3):
                light[x, y] = 0.0
        beside = [(x, y) for x, y in self.seen("road") if (x // 16, y // 16) != (2, 3) and 29 < x < 50 and y > 45]
        self.assertGreater(len(beside), 50)
        for at in beside:
            self.assertAlmostEqual(self.picture.look(self.ours, light, *at, 1), 0.2, places=9, msg=f"{at}")


if __name__ == "__main__":
    unittest.main()
