"""python -I tools/shader-run/test_shader_run.py (the programs are written here by hand: no pack, no compiler, no card)"""

import os
import random
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from shader_run import CONSTANTS, READ, WRITTEN, Broken, Picture, Unknown, Words, bits, dispatch, parts, read, real  # noqa: E402

HANDLE = "%dx.types.Handle"


def bound(name, kind, register, space=2):
    return (f"  {name} = call {HANDLE} @dx.op.createHandleFromBinding(i32 217, %dx.types.ResBind {{ i32 {register}, i32 {register}, i32 {space}, i8 {kind} }}, "
            f"i32 {register}, i1 false)\n")


def program(body, threads=(8, 1, 1), lanes=None, shared=""):
    x, y, z = threads
    waves = ", i32 11, !5" if lanes else ""
    return read(f"{shared}\ndefine void @main() {{\n{body}}}\n\n!3 = !{{i32 0, i64 0, i32 4, !4{waves}}}\n!4 = !{{i32 {x}, i32 {y}, i32 {z}}}\n!5 = !{{i32 {lanes or 0}}}\n")


THREAD = "  %1 = call i32 @dx.op.flattenedThreadIdInGroup.i32(i32 96)\n"
OUT = bound("%2", WRITTEN, 0)
WAIT = "  call void @dx.op.barrier(i32 80, i32 9)\n"


def store(what, at="%1"):
    return f"  call void @dx.op.bufferStore.i32(i32 69, {HANDLE} %2, i32 {at}, i32 undef, i32 {what}, i32 {what}, i32 {what}, i32 {what}, i8 15)\n"


def written(made, groups=1, size=None, more=None, **how):
    memory = {(WRITTEN, 2, 0): Words([99] * (size or groups * made.threads[0])), **(more or {})}
    waits = dispatch(made, range(groups), memory, **how)
    return memory[WRITTEN, 2, 0].words, waits


def of(instruction):
    """What one instruction gives each of eight threads; %1 is the thread."""
    return written(program(THREAD + OUT + f"  %3 = {instruction}\n" + store("%3") + "  ret void\n"))[0]


class Instructions(unittest.TestCase):
    def test_whole_numbers_wrap_at_32_bits(self):
        self.assertEqual(of("add i32 %1, -1")[:3], [0xFFFFFFFF, 0, 1])
        self.assertEqual(of("sub i32 0, %1")[:3], [0, 0xFFFFFFFF, 0xFFFFFFFE])
        self.assertEqual(of("mul i32 %1, -2147483647")[2], 2)
        self.assertEqual(of("shl i32 1, %1")[7], 128)
        self.assertEqual(of("ashr i32 -8, %1")[:4], [0xFFFFFFF8, 0xFFFFFFFC, 0xFFFFFFFE, 0xFFFFFFFF])
        self.assertEqual(of("lshr i32 -8, %1")[1], 0x7FFFFFFC)

    def test_a_sum_is_32_bits_wide_before_anything_is_made_of_it(self):
        made = program(THREAD + OUT + "  %3 = add i32 %1, -1\n  %4 = lshr i32 %3, 28\n" + store("%4") + "  ret void\n")
        self.assertEqual(written(made)[0], [15] + [0] * 7)

    def test_signs_count_only_where_the_program_says_so(self):
        asked = "  %4 = icmp HOW i32 %1, -1\n  %3 = select i1 %4, i32 5, i32 6\n"
        for how, gives in (("ult", 5), ("slt", 6), ("sgt", 5), ("ugt", 6)):
            self.assertEqual(written(program(THREAD + OUT + asked.replace("HOW", how) + store("%3") + "  ret void\n"))[0], [gives] * 8, how)

    def test_floats_are_rounded_to_32_bits_once(self):
        tenth = bits(0.1)
        made = program(OUT + "  %3 = fadd fast float 0x3FB99999A0000000, 1.000000e+00\n  %4 = bitcast float %3 to i32\n" + store("%4", "0") + "  ret void\n", (1, 1, 1))
        self.assertEqual(real(written(made)[0][0]), real(bits(real(tenth) + 1.0)))

    def test_nought_by_nought_is_no_number_and_no_comparison_holds_for_it(self):
        body = OUT + "  %3 = fdiv float 0.000000e+00, 0.000000e+00\n"
        for n, (how, gives) in enumerate((("oeq", 0), ("oge", 0), ("une", 1), ("ult", 1), ("ueq", 1), ("one", 0))):
            made = program(body + f"  %{10 + n} = fcmp {how} float %3, 1.000000e+00\n  %9 = zext i1 %{10 + n} to i32\n" + store("%9", "0") + "  ret void\n", (1, 1, 1))
            self.assertEqual(written(made)[0], [gives], how)

    def test_a_float_past_the_end_is_held_when_it_becomes_a_whole_number(self):
        for number, gives in (("-1.000000e+00", 0), ("3.900000e+00", 3), ("0x4200000000000000", 0xFFFFFFFF)):
            made = program(OUT + f"  %3 = fptoui float {number} to i32\n" + store("%3", "0") + "  ret void\n", (1, 1, 1))
            self.assertEqual(written(made)[0], [gives])

    def test_the_first_bit_from_either_end(self):
        self.assertEqual(of("call i32 @dx.op.unaryBits.i32(i32 32, i32 %1)"), [0xFFFFFFFF, 0, 1, 0, 2, 0, 1, 0])
        self.assertEqual(of("call i32 @dx.op.unaryBits.i32(i32 33, i32 %1)")[:3], [0xFFFFFFFF, 31, 30])

    def test_values_that_come_together_from_two_ways_change_places_at_once(self):
        body = (THREAD + OUT + "  br label %3\n\n; <label>:3\n  %4 = phi i32 [ 1, %0 ], [ %5, %3 ]\n  %5 = phi i32 [ 2, %0 ], [ %4, %3 ]\n"
                "  %6 = phi i32 [ 0, %0 ], [ %7, %3 ]\n  %7 = add i32 %6, 1\n  %8 = icmp ult i32 %7, 4\n  br i1 %8, label %3, label %9\n\n; <label>:9\n" + store("%4") + "  ret void\n")
        self.assertEqual(written(program(body))[0], [2] * 8)

    def test_what_is_not_known_is_refused_with_its_line(self):
        for line in ("%3 = call float @dx.op.unary.f32(i32 21, float 1.000000e+00)", "%3 = frem float 1.000000e+00, 2.000000e+00", "%3 = call i32 @dx.op.newThing.i32(i32 900)"):
            with self.assertRaisesRegex(Unknown, "dx.op|frem"):
                program(f"  {line}\n  ret void\n")

    def test_brackets_stay_whole(self):
        self.assertEqual(parts("i32 1, %a { i32 2, i32 3 }, i8 4"), ["i32 1", "%a { i32 2, i32 3 }", "i8 4"])


class Memory(unittest.TestCase):
    def test_outside_a_buffer_it_reads_nought_and_keeps_nothing(self):
        made = program(THREAD + OUT + bound("%3", READ, 0) + f"  %4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %3, i32 %1, i32 undef)\n"
                       "  %5 = extractvalue %dx.types.ResRet.i32 %4, 0\n" + store("%5") + "  ret void\n")
        source = Words([7, 8, 9])
        self.assertEqual(written(made, size=5, more={(READ, 2, 0): source})[0], [7, 8, 9, 0, 0])
        self.assertEqual(source.lost, 5)

    def test_a_raw_buffer_is_asked_by_the_byte(self):
        made = program(THREAD + OUT + bound("%3", READ, 0) + "  %6 = shl i32 %1, 2\n"
                       f"  %4 = call %dx.types.ResRet.i32 @dx.op.rawBufferLoad.i32(i32 139, {HANDLE} %3, i32 %6, i32 undef, i8 3, i32 4)\n"
                       "  %5 = extractvalue %dx.types.ResRet.i32 %4, 1\n" + store("%5") + "  ret void\n")
        self.assertEqual(written(made, more={(READ, 2, 0): Words(range(10, 20), raw=True)})[0], list(range(11, 19)))

    def test_an_atomic_operation_on_a_raw_buffer_goes_by_the_byte_and_is_lost_outside(self):
        body = OUT + bound("%3", WRITTEN, 1) + "  %4 = shl i32 %1, 2\n" + f"  %5 = call i32 @dx.op.atomicBinOp.i32(i32 78, {HANDLE} %3, i32 7, i32 %4, i32 undef, i32 undef, i32 5)\n"
        there = Words([3, 9, 4], raw=True)
        self.assertEqual(written(program(THREAD + body + store("%5") + "  ret void\n"), more={(WRITTEN, 2, 1): there})[0], [3, 9, 4, 0, 0, 0, 0, 0])
        self.assertEqual((there.words, there.lost), ([5, 9, 5], 5))

    def test_constants_come_four_at_a_time(self):
        made = program(OUT + bound("%3", CONSTANTS, 0, 0) + f"  %4 = call %dx.types.CBufRet.i32 @dx.op.cbufferLoadLegacy.i32(i32 59, {HANDLE} %3, i32 1)\n"
                       "  %5 = extractvalue %dx.types.CBufRet.i32 %4, 2\n" + store("%5", "0") + "  ret void\n", (1, 1, 1))
        self.assertEqual(written(made, more={(CONSTANTS, 0, 0): Words(range(8))})[0], [6])

    def test_a_gather_takes_the_four_around_in_the_cards_order(self):
        picture = Picture(3, 2, [10, 11, 12, 20, 21, 22])
        self.assertEqual(picture.gather(bits(1 / 3), bits(0.5), 0)[:4], (20, 21, 11, 10))
        self.assertEqual(picture.gather(bits(0.0), bits(0.0), 0)[:4], (10, 10, 10, 10))
        self.assertEqual(picture.place(3, 0), -1)

    def test_a_copy_is_apart_and_counts_anew(self):
        one = Picture(2, 1, [1, 2])
        one.get(9)
        other = one.like()
        other.set(0, 5)
        self.assertEqual((one.words, one.lost, other.words, other.lost, other.width), ([1, 2], 1, [5, 2], 0, 2))


COUNT = f"  %3 = call i32 @dx.op.atomicBinOp.i32(i32 78, {HANDLE} %2, i32 0, i32 100, i32 undef, i32 undef, i32 1)\n"


class Threads(unittest.TestCase):
    def test_in_order_the_threads_count_in_order_and_by_chance_they_do_not(self):
        made = program(THREAD + OUT + COUNT + store("%3") + "  ret void\n")
        self.assertEqual(written(made, size=101)[0][:8], [99, 100, 101, 102, 103, 104, 105, 106])
        by_chance = [written(made, size=101, dice=random.Random(n))[0][:8] for n in range(5)]
        self.assertTrue(all(sorted(c) == list(range(99, 107)) for c in by_chance))
        self.assertGreater(len({tuple(c) for c in by_chance}), 3)

    def test_between_two_counters_another_thread_may_come(self):
        second = COUNT.replace("%3", "%4").replace("i32 100", "i32 101")
        made = program(THREAD + OUT + COUNT + second + "  %5 = sub i32 %4, %3\n" + store("%5") + "  ret void\n")
        self.assertEqual(written(made, size=102)[0][:8], [0] * 8)
        self.assertTrue(any(any(written(made, size=102, dice=random.Random(n))[0][:8]) for n in range(5)))

    def test_each_group_and_thread_has_its_number(self):
        made = program("  %1 = call i32 @dx.op.threadId.i32(i32 93, i32 0)\n" + OUT + "  %3 = call i32 @dx.op.groupId.i32(i32 94, i32 0)\n" + store("%3") + "  ret void\n", (4, 1, 1))
        for how in ({}, {"dice": random.Random(3)}):
            self.assertEqual(written(made, 3, **how)[0], [0] * 4 + [1] * 4 + [2] * 4)

    def test_a_missing_wait_shows_by_chance_and_a_present_one_never(self):
        shared = '@"g" = external addrspace(3) global [8 x i32], align 4'
        place = '  %4 = getelementptr [8 x i32], [8 x i32] addrspace(3)* @"g", i32 0, i32 {0}\n'
        body = (THREAD + OUT + place.format("%1") + "  store i32 %1, i32 addrspace(3)* %4, align 4\nHERE  %5 = xor i32 %1, 7\n" + place.format("%5").replace("%4", "%6")
                + "  %7 = load i32, i32 addrspace(3)* %6, align 4\n" + store("%7") + "  ret void\n")
        right = [7, 6, 5, 4, 3, 2, 1, 0]
        with_wait = program(body.replace("HERE", WAIT), shared=shared)
        self.assertEqual({tuple(written(with_wait, dice=random.Random(n))[0]) for n in range(20)}, {tuple(right)})
        self.assertEqual(written(with_wait), (right, 1))
        self.assertNotEqual(written(program(body.replace("HERE", ""), shared=shared))[0], right)

    def test_the_groups_memory_starts_as_nothing_anybody_wrote(self):
        shared = '@"one" = external addrspace(3) global i32, align 4'
        made = program(OUT + '  %3 = load i32, i32 addrspace(3)* @"one", align 4\n' + store("%3", "0") + "  ret void\n", (1, 1, 1), shared=shared)
        self.assertEqual(written(made)[0], [0xDEADBEEF])

    def test_past_the_end_of_the_groups_memory_is_told(self):
        shared = '@"g" = external addrspace(3) global [7 x i32], align 4'
        body = THREAD + '  %4 = getelementptr [7 x i32], [7 x i32] addrspace(3)* @"g", i32 0, i32 %1\n  store i32 %1, i32 addrspace(3)* %4, align 4\n  ret void\n'
        with self.assertRaisesRegex(Broken, "past the end"):
            written(program(body, shared=shared))

    def test_a_wait_not_all_come_to_is_told(self):
        body = THREAD + "  %3 = icmp eq i32 %1, 0\n  br i1 %3, label %4, label %5\n\n; <label>:4\n" + WAIT + "  br label %5\n\n; <label>:5\n  ret void\n"
        with self.assertRaisesRegex(Broken, "1 of 8 threads"):
            written(program(body))


def wave(call):
    return program(THREAD + OUT + call + store("%3") + "  ret void\n", (8, 1, 1))


class Waves(unittest.TestCase):
    def test_sums_go_by_the_size_of_the_wave(self):
        before = wave("  %3 = call i32 @dx.op.wavePrefixOp.i32(i32 121, i32 %1, i8 0, i8 1)\n")
        whole = wave("  %3 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 %1, i8 0, i8 1)\n")
        self.assertEqual(written(before, lanes=8)[0], [0, 0, 1, 3, 6, 10, 15, 21])
        self.assertEqual(written(before, lanes=4)[0], [0, 0, 1, 3, 0, 4, 9, 15])
        self.assertEqual(written(whole, lanes=4)[0], [6] * 4 + [22] * 4)
        self.assertEqual(written(whole, lanes=128)[0], [28] * 8)

    def test_only_those_that_came_take_part(self):
        body = (THREAD + OUT + "  %3 = and i32 %1, 1\n  %4 = icmp eq i32 %3, 0\n  br i1 %4, label %5, label %8\n\n; <label>:5\n"
                "  %6 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n  br label %8\n\n; <label>:8\n  %9 = phi i32 [ 0, %0 ], [ %6, %5 ]\n" + store("%9") + "  ret void\n")
        self.assertEqual(written(program(body), lanes=8)[0], [4, 0] * 4)

    def test_which_threads_are_a_wave_is_chance_too(self):
        made = wave("  %3 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 %1)\n")
        self.assertEqual(written(made, lanes=4)[0], [0] * 4 + [4] * 4)
        by_chance = [written(made, lanes=4, dice=random.Random(n))[0] for n in range(6)]
        self.assertTrue(all(sorted(c.count(v) for v in set(c)) == [4, 4] for c in by_chance))
        self.assertGreater(len({tuple(c) for c in by_chance}), 3)

    def test_those_that_left_a_loop_wait_for_the_others_behind_it(self):
        body = (THREAD + OUT + "  br label %3\n\n; <label>:3\n  %4 = phi i32 [ 0, %0 ], [ %5, %3 ]\n  %5 = add i32 %4, 1\n"
                "  %6 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n  %7 = icmp ult i32 %4, %1\n  br i1 %7, label %3, label %8\n\n; <label>:8\n"
                "  %9 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n  %10 = mul i32 %9, 100\n  %11 = add i32 %10, %6\n" + store("%11") + "  ret void\n")
        self.assertEqual(written(program(body), lanes=8)[0], [808, 807, 806, 805, 804, 803, 802, 801])

    def test_smallest_and_largest_with_and_without_sign(self):
        for kind, sign, gives in ((2, 1, 0), (3, 1, 0xFFFFFFFF), (2, 0, 0xFFFFFFFF), (3, 0, 6)):
            made = wave(f"  %4 = icmp eq i32 %1, 7\n  %5 = select i1 %4, i32 -1, i32 %1\n  %3 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 %5, i8 {kind}, i8 {sign})\n")
            self.assertEqual(written(made, lanes=8)[0], [gives] * 8, (kind, sign))

    def test_lanes_of_the_same_value_find_each_other(self):
        made = wave("  %4 = and i32 %1, 1\n  %5 = call %dx.types.fouri32 @dx.op.waveMatch.i32(i32 165, i32 %4)\n  %6 = extractvalue %dx.types.fouri32 %5, 0\n"
                    "  %3 = call i32 @dx.op.waveMultiPrefixBitCount(i32 167, i1 true, i32 %6, i32 0, i32 0, i32 0)\n")
        self.assertEqual(written(made, lanes=8)[0], [0, 0, 1, 1, 2, 2, 3, 3])

    def test_a_lane_that_is_not_there_cannot_be_read(self):
        with self.assertRaisesRegex(Broken, "lane 9"):
            written(wave("  %3 = call i32 @dx.op.waveReadLaneAt.i32(i32 117, i32 %1, i32 9)\n"), lanes=8)

    def test_a_program_that_demands_a_size_gets_no_other(self):
        made = program("  ret void\n", lanes=32)
        self.assertEqual(made.lanes, 32)
        with self.assertRaisesRegex(Broken, "waves of 32, not 4"):
            dispatch(made, range(1), {}, lanes=4)


if __name__ == "__main__":
    unittest.main()
