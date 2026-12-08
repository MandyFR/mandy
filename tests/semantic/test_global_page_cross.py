"""Global loads and stores of two to four dwords across a 64 KiB page end (fixtures/cs_global_page_cross.asm).

Rule: the dwords of global_load_dwordx2..x4 and global_store_dwordx2..x4 are at address, address + 4, ... whatever
page they fall in. The D3D12 translator keeps title memory as one host copy per 64 KiB page and once resolved only the
first page of such an access (leonida-shader lower.rs memory_group); tools/rdna2spirv.py addresses memory flat, so
here the fixture checks that it reads and writes each dword at its own address across the page end.
"""
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

sys.dont_write_bytecode = True

from test_global_mem_offset import GlobalBodyEvaluator, rdna2spirv, parse_line, tagged  # noqa: E402

FIXTURE = os.path.join(HERE, "fixtures", "cs_global_page_cross.asm")
BASE = 0x000000030000FFF8
PAGE_END = 0x0000000300010000
VGPR = {4: BASE & 0xFFFFFFFF, 5: BASE >> 32, 6: 0x11111111, 7: 0x22222222, 8: 0x33333333, 9: 0x44444444}


def fixture_lines():
    with open(FIXTURE, encoding="utf-8") as f:
        return [line.strip() for line in f if line.strip() and not line.lstrip().startswith(";")]


def run(line, memory):
    ins = parse_line(line)
    g = rdna2spirv.Gen("cs")
    g.global_mem(ins["op"], ins["args"], ins["mods"])
    regs = {**VGPR, **{r: 0xEEEEEEEE for r in range(10, 14)}}
    return GlobalBodyEvaluator(g, {}, regs, memory)


class GlobalPageCrossTests(unittest.TestCase):
    def test_fixture_has_loads_and_stores(self):
        ops = [line.split()[0] for line in fixture_lines()]
        self.assertIn("global_load_dwordx4", ops)
        self.assertIn("global_store_dwordx4", ops)

    def test_each_dword_at_its_own_address(self):
        for line in fixture_lines():
            op = line.split()[0]
            count = {"x2": 2, "x3": 3, "x4": 4}[op[-2:]]
            off = int(line.split("offset:")[1]) if "offset:" in line else 0
            want = [BASE + off + 4 * k for k in range(count)]
            self.assertTrue(want[0] < PAGE_END <= want[-1], line)
            with self.subTest(line=line):
                if op.startswith("global_load_"):
                    memory = {a: tagged(a) for a in range(BASE - 0x10, BASE + 0x20, 4)}
                    ev = run(line, memory)
                    self.assertEqual(ev.reads, want)
                    self.assertEqual([ev.regs["%vgpr"][10 + k] for k in range(count)], [tagged(a) for a in want])
                else:
                    ev = run(line, {})
                    self.assertEqual(ev.writes, want)
                    self.assertEqual(ev.memory, {a: VGPR[6 + k] for k, a in enumerate(want)})


if __name__ == "__main__":
    unittest.main()
