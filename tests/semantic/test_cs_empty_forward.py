"""Both incoming values at the compute shader's join reach their per-lane stores."""
from pathlib import Path
import unittest

from spirv_mini_interp import run_workgroup
from test_loop_ballot_barrier import _translate_cs


class EmptyForwardTests(unittest.TestCase):
    def test_both_arms_keep_their_value(self):
        fixture = Path(__file__).with_name("fixtures") / "cs_empty_forward.asm"
        lines = [line.partition(";")[0] for line in fixture.read_text(encoding="ascii").splitlines()]
        lanes = 64
        text, _ = _translate_cs(fixture.stem, ["s_mov_b64 exec, -1", *lines], threads=lanes, emulate=True)
        for selector, addend in ((0, 13), (1, 7)):
            with self.subTest(selector=selector):
                memory = run_workgroup(
                    text, lanes, 32,
                    inputs_for=lambda i: {"%wg_id": (0, 0, 0), "%local_id": (i, 0, 0),
                                          "%sg_lane": i % 32, "%local_index": i},
                    push_constants=[512, 0, 0, 0, selector] + [0] * 27,
                    memory={512: 0, 516: 0, 520: lanes * 4, 524: 0x31016FAC})
                self.assertEqual([memory[i * 4] for i in range(lanes)],
                                 [i + addend for i in range(lanes)])
