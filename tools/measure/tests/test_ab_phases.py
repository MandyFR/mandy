"""tools/measure/ab_phases.py on a small hand-built journal (`python -I tools/measure/tests/test_ab_phases.py`)."""

import math
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import ab_phases  # noqa: E402

def line(number, bits, frame, jitter, worked, draws=2000, p99=40.0, over=0, busy=15.0, user=2.0):
    on = "SW" if bits & 1 else ""
    return (
        f"A/B phase {number} bits {bits} on [{on}]: 200 frames, mean {frame:.1f} ms, median 20.0, p90 30.0, "
        f"{draws} draws a frame; title presents jitter {jitter:.1f} ms spread 2.0; host presents 200 mean 20.0 ms "
        f"jitter 1.0 spread 2.0; card idle 5.0 ms a frame, busy {busy:.1f}; submitting thread worked {worked:.1f}; "
        f"tail: p99={p99:.1f}ms max={p99 + 5:.1f}ms over100={over}; cpu: list_calls=1.500ms tables=12.00 "
        f"search=0.250ms submit_user={user:.3f}ms submit_kernel=0.400ms"
    )

class AbPhases(unittest.TestCase):
    def test_disjoint_pairs_and_filter(self):
        # One switch: phases 0..5 alternate off, on; phase 5 is out of the world.
        log = [
            "noise",
            line(0, 0, 20.0, 10.0, 4.0, p99=40.0),
            line(1, 1, 18.0, 9.0, 3.0, p99=30.0),
            line(2, 0, 22.0, 11.0, 5.0, p99=60.0, over=1),
            line(3, 1, 20.0, 10.0, 4.0, p99=40.0),
            line(4, 0, 50.0, 40.0, 9.0, draws=10),
            line(5, 1, 50.0, 40.0, 9.0, draws=10),
        ]
        phases = ab_phases.parse(log)
        self.assertEqual(sorted(phases), [0, 1, 2, 3])
        text = ab_phases.report(phases)
        self.assertIn("bit 0 (SW)", text)
        # Pairs (0,1) and (2,3) only: -2 and -2, never (1,2).
        self.assertIn("frame_ms: median off 21.000 on 19.000; on-off paired -2.000", text)
        self.assertIn("(95 %, 2 pairs)", text)
        self.assertIn("worked_ms: median off 4.500 on 3.500; on-off paired -1.000", text)
        self.assertIn("jitter_ms: median off 10.500 on 9.500; on-off paired -1.000", text)
        self.assertIn("p99_ms: median off 50.000 on 35.000", text)
        self.assertIn("phases with a frame over 100 ms: off 1/2 on 0/2", text)
        self.assertIn("worst frame: off 65.0 ms on 45.0 ms", text)

    def test_two_switches_pair_n_with_n_xor_bit_in_the_cycle(self):
        # Cycle of four: bits 0,1,2,3 = off/off, A, B, A+B. A frame time: 20 + 4 for A, + 1 for B.
        log = []
        for cycle in range(3):
            for k in range(4):
                n = cycle * 4 + k
                log.append(line(n, k, 20.0 + 4.0 * (k & 1) + 1.0 * (k >> 1) + 0.01 * cycle, 5.0, 3.0))
        text = ab_phases.report(ab_phases.parse(log))
        a, b = text.split("bit 1")
        self.assertIn("frame_ms: median off 20.500 on 24.500", a)
        self.assertIn("on-off paired +4.000", a)
        self.assertIn("(95 %, 6 pairs)", a)
        self.assertIn("on-off paired +1.000", b)
        self.assertIn("(95 %, 6 pairs)", b)

    def test_a_missing_partner_leaves_no_pair(self):
        log = [line(0, 0, 20.0, 5.0, 3.0), line(1, 1, 18.0, 5.0, 3.0), line(2, 0, 20.0, 5.0, 3.0), line(4, 0, 20.0, 5.0, 3.0)]
        text = ab_phases.report(ab_phases.parse(log))
        self.assertIn("no interval", text)

    def test_a_line_of_this_base_reads(self):
        # As the runtime writes it (crates/leonida-gpu/src/ab.rs), ANSI colours around it.
        real = (
            "\x1b[32m INFO\x1b[0m A/B phase 3 bits 1 on [LEONIDA_GUARD_HOT]: 877 frames, mean 21.7 ms, median 20.6, "
            "p90 27.3, 7691 draws a frame; title presents jitter 4.0 ms spread 4.3; host presents 877 mean 21.7 ms "
            "jitter 3.1 spread 3.3; card idle 6.2 ms a frame, busy 15.5; submitting thread worked 5.8; "
            "tail: p99=37.4ms max=41.4ms over100=0; cpu: list_calls=1.234ms tables=56.70 search=0.089ms "
            "submit_user=4.321ms submit_kernel=0.765ms"
        )
        phase = ab_phases.parse([real])[3]
        self.assertEqual(phase["on"], ["LEONIDA_GUARD_HOT"])
        self.assertEqual((phase["frame_ms"], phase["jitter_ms"], phase["worked_ms"]), (21.7, 4.0, 5.8))
        self.assertEqual((phase["p99_ms"], phase["max_ms"], phase["over100"]), (37.4, 41.4, 0.0))
        self.assertEqual(phase["card_busy_ms"], 15.5)
        self.assertEqual(
            [phase[k] for k in ("list_calls_ms", "tables", "search_ms", "submit_user_ms", "submit_kernel_ms")],
            [1.234, 56.7, 0.089, 4.321, 0.765],
        )

    def test_the_median_not_the_mean_and_the_card_and_cpu_by_arm(self):
        log = [
            line(0, 0, 20.0, 5.0, 3.0, busy=10.0, user=1.0),
            line(1, 1, 20.0, 5.0, 3.0, busy=12.0, user=2.0),
            line(2, 0, 21.0, 5.0, 3.0, busy=10.0, user=1.0),
            line(3, 1, 21.0, 5.0, 3.0, busy=12.0, user=2.0),
            line(4, 0, 50.0, 5.0, 3.0, busy=10.0, user=1.0),
            line(5, 1, 50.0, 5.0, 3.0, busy=12.0, user=2.0),
        ]
        text = ab_phases.report(ab_phases.parse(log))
        self.assertIn("frame_ms: median off 21.000 on 21.000", text)
        self.assertIn("card_busy_ms: median off 10.000 on 12.000; on-off paired +2.000", text)
        self.assertIn("submit_user_ms: median off 1.000 on 2.000; on-off paired +1.000", text)

    def test_exactly_1000_draws_is_in_the_world(self):
        phases = ab_phases.parse([line(0, 0, 20.0, 5.0, 3.0, draws=1000), line(1, 1, 20.0, 5.0, 3.0, draws=999)])
        self.assertEqual(sorted(phases), [0])

    def test_a_gap_inside_and_just_outside_its_interval(self):
        # Pairs differing by 1 and 3: mean 2, half width 12.706 (t at one degree of freedom).
        self.assertIn("INSIDE", ab_phases.report(ab_phases.parse([
            line(0, 0, 20.0, 5.0, 3.0), line(1, 1, 21.0, 5.0, 3.0),
            line(2, 0, 20.0, 5.0, 3.0), line(3, 1, 23.0, 5.0, 3.0)])).split("frame_ms")[1].split("\n")[0])
        # Ten pairs, nine equal: the mean is past its half width (a real gap).
        mean, half = ab_phases.interval([1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.1])
        self.assertGreater(abs(mean), half)

    def test_t_by_degrees_of_freedom_then_1_96(self):
        diffs = [0.0, 2.0, 1.0]
        self.assertAlmostEqual(ab_phases.interval(diffs)[1], 4.303 * 1.0 / math.sqrt(3), places=6)
        thirty_one = [float(n % 2) for n in range(31)]
        sd = ab_phases.statistics.stdev(thirty_one)
        self.assertAlmostEqual(ab_phases.interval(thirty_one)[1], 2.042 * sd / math.sqrt(31), places=6)
        thirty_two = [float(n % 2) for n in range(32)]
        sd = ab_phases.statistics.stdev(thirty_two)
        self.assertAlmostEqual(ab_phases.interval(thirty_two)[1], 1.96 * sd / math.sqrt(32), places=6)

    def test_a_clear_gap_is_outside(self):
        log = []
        for n in range(8):
            on = n % 2 == 1
            log.append(line(n, int(on), 10.0 if on else 20.0 + n % 3 * 0.1, 5.0, 3.0))
        text = ab_phases.report(ab_phases.parse(log))
        self.assertIn("OUTSIDE the 95 % interval", text)
        self.assertIn("(95 %, 4 pairs)", text)

    def test_interval(self):
        mean, half = ab_phases.interval([1.0, 3.0])
        self.assertEqual(mean, 2.0)
        self.assertAlmostEqual(half, 12.706 * math.sqrt(2) / math.sqrt(2), places=3)
        self.assertIsNone(ab_phases.interval([1.0])[1])

    def test_empty(self):
        self.assertIn("no phase in the world", ab_phases.report({}))

if __name__ == "__main__":
    unittest.main()
