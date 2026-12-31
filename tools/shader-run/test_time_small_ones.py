"""python -I tools/shader-run/test_time_small_ones.py: which variant is taken (no pack, no card)"""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from time_small_ones import IN_THE_LIST, PROGRAMS, RECIPES, chosen  # noqa: E402

HITS, SORT = "8dd8d739047fe557", "b1317a69b11072be"
ORDER = "in the game's order"


class Chosen(unittest.TestCase):
    def test_less_than_five_percent_is_left(self):
        self.assertIsNone(chosen(SORT, {IN_THE_LIST: 4.9, "16 entries": 4.0}))
        self.assertEqual(chosen(SORT, {IN_THE_LIST: 5.0, "16 entries": 4.0}), IN_THE_LIST)

    def test_another_has_to_be_better_by_more_than_the_clock_can_tell(self):
        self.assertEqual(chosen(SORT, {IN_THE_LIST: 40.0, "16 entries": 42.0}), IN_THE_LIST)
        self.assertEqual(chosen(SORT, {IN_THE_LIST: 40.0, "16 entries": 42.1}), "16 entries")
        self.assertEqual(chosen(SORT, {IN_THE_LIST: 4.0, "16 entries": 6.1}), "16 entries")

    def test_the_games_order_is_kept_for_less_than_a_tenth_of_the_gain(self):
        self.assertEqual(chosen(HITS, {IN_THE_LIST: 50.0, ORDER: 45.1}), ORDER)
        self.assertEqual(chosen(HITS, {IN_THE_LIST: 50.0, ORDER: 45.0}), IN_THE_LIST)
        self.assertEqual(chosen(HITS, {IN_THE_LIST: 50.0, ORDER: 50.5}), ORDER)

    def test_a_loss_is_left_whatever_the_order(self):
        self.assertIsNone(chosen(HITS, {IN_THE_LIST: -3.0, ORDER: -1.0}))
        self.assertIsNone(chosen(HITS, {IN_THE_LIST: -1.0, ORDER: -3.0}))

    def test_the_game_s_order_never_goes_in_below_the_rule_where_the_other_does(self):
        self.assertEqual(chosen(HITS, {IN_THE_LIST: 5.2, ORDER: 4.9}), IN_THE_LIST)

    def test_each_count_has_its_recipe(self):
        for program, (_, counts) in PROGRAMS.items():
            for count in counts:
                self.assertTrue(os.path.exists(os.path.join(RECIPES, program + count + ".txt")), program + count)


if __name__ == "__main__":
    unittest.main()
