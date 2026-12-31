"""python -I tools/shader-run/test_shader_run.py (the programs are written here by hand: no pack, no compiler, no card)"""

import os
import random
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from shader_run import CONSTANTS, READ, WORD, WRITTEN, Broken, Picture, Unknown, Words, bits, dispatch, parts, read, real  # noqa: E402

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
SHARED = '@"g" = external addrspace(3) global [8 x i32], align 4'
PLACE = '  %{0} = getelementptr [8 x i32], [8 x i32] addrspace(3)* @"g", i32 0, i32 {1}\n'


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



NEGATIVE = 1 << 32
NONE, UP = "0x7FF8000000000000", "0x7FF0000000000000"


def one(lines):
    """What one thread writes that works out %3."""
    return written(program(OUT + "".join(f"  {line}\n" for line in lines.split("; ")) + store("%3", "0") + "  ret void\n", (1, 1, 1)))[0][0]


class Table(unittest.TestCase):
    """What each instruction means, by values worked out by hand: two forms of a program go through the same table, so a mistake in it would make both wrong alike."""

    def test_whole_numbers(self):
        for line, gives in (("add i32 7, -9", NEGATIVE - 2), ("sub i32 7, 9", NEGATIVE - 2), ("mul i32 65537, 65537", 0x20001), ("and i32 12, 10", 8), ("or i32 12, 10", 14), ("xor i32 12, 10", 6), ("shl i32 3, 4", 48),
                            ("lshr i32 -16, 28", 15), ("ashr i32 -16, 2", NEGATIVE - 4), ("udiv i32 17, 5", 3), ("udiv i32 -1, 2", 0x7FFFFFFF), ("urem i32 17, 5", 2)):
            self.assertEqual(one(f"%3 = {line}"), gives, line)

    def test_floats(self):
        for line, gives in (("fadd float 1.500000e+00, 2.250000e+00", 3.75), ("fsub float 1.500000e+00, 2.250000e+00", -0.75), ("fmul fast float 1.500000e+00, -2.000000e+00", -3.0), ("fdiv float 3.000000e+00, 4.000000e+00", 0.75),
                            ("fdiv float 1.000000e+00, 0.000000e+00", float("inf")), ("fdiv float -1.000000e+00, 0.000000e+00", float("-inf")), ("fdiv float 1.000000e+00, -0.000000e+00", float("-inf")), ("fdiv float -1.000000e+00, -0.000000e+00", float("inf"))):
            self.assertEqual(real(one(f"%2000 = {line}; %3 = bitcast float %2000 to i32")), gives, line)
        # (0.1 by itself is a little over 0.01, and the nearest there is lies above the nearest to 0.01.)
        self.assertEqual(one("%9 = fmul float 0x3FB99999A0000000, 0x3FB99999A0000000; %3 = bitcast float %9 to i32"), 0x3C23D70B)

    def test_comparisons_of_whole_numbers(self):
        for how, minus_one_and_one, five_and_five in (("eq", 0, 1), ("ne", 1, 0), ("ugt", 1, 0), ("uge", 1, 1), ("ult", 0, 0), ("ule", 0, 1), ("sgt", 0, 0), ("sge", 0, 1), ("slt", 1, 0), ("sle", 1, 1)):
            self.assertEqual([one(f"%9 = icmp {how} i32 {a}, {b}; %3 = zext i1 %9 to i32") for a, b in ((-1, 1), (5, 5))], [minus_one_and_one, five_and_five], how)

    def test_comparisons_of_floats(self):
        # 1 and 2, 2 and 2, 3 and 2, no number and 2
        for how, *gives in (("oeq", 0, 1, 0, 0), ("ogt", 0, 0, 1, 0), ("oge", 0, 1, 1, 0), ("olt", 1, 0, 0, 0), ("ole", 1, 1, 0, 0), ("one", 1, 0, 1, 0), ("ord", 1, 1, 1, 0),
                            ("ueq", 0, 1, 0, 1), ("ugt", 0, 0, 1, 1), ("uge", 0, 1, 1, 1), ("ult", 1, 0, 0, 1), ("ule", 1, 1, 0, 1), ("une", 1, 0, 1, 1), ("uno", 0, 0, 0, 1)):
            self.assertEqual([one(f"%9 = fcmp {how} float {a}, 2.000000e+00; %3 = zext i1 %9 to i32") for a in ("1.000000e+00", "2.000000e+00", "3.000000e+00", NONE)], gives, how)

    def test_operations_of_the_card_on_whole_numbers(self):
        for call, gives in (("unary.i32(i32 30, i32 13)", 0xB0000000), ("unaryBits.i32(i32 31, i32 3855)", 8), ("unaryBits.i32(i32 32, i32 80)", 4), ("unaryBits.i32(i32 33, i32 80)", 25),
                            ("binary.i32(i32 37, i32 -5, i32 3)", 3), ("binary.i32(i32 38, i32 -5, i32 3)", NEGATIVE - 5), ("binary.i32(i32 39, i32 -5, i32 3)", NEGATIVE - 5), ("binary.i32(i32 40, i32 -5, i32 3)", 3),
                            ("tertiary.i32(i32 48, i32 -3, i32 4, i32 5)", NEGATIVE - 7), ("tertiary.i32(i32 49, i32 3, i32 4, i32 5)", 17)):
            self.assertEqual(one(f"%3 = call i32 @dx.op.{call}"), gives, call)

    def test_operations_of_the_card_on_floats(self):
        for number, a, b, gives in ((35, "-1.000000e+00", "-2.000000e+00", -1.0), (36, "-1.000000e+00", "-2.000000e+00", -2.0), (35, NONE, "2.000000e+00", 2.0), (35, "2.000000e+00", NONE, 2.0), (36, NONE, "2.000000e+00", 2.0), (36, "2.000000e+00", NONE, 2.0)):
            self.assertEqual(real(one(f"%9 = call float @dx.op.binary.f32(i32 {number}, float {a}, float {b}); %3 = bitcast float %9 to i32")), gives, (number, a, b))
        self.assertEqual(real(one("%9 = call float @dx.op.tertiary.f32(i32 46, float 2.000000e+00, float 3.000000e+00, float 5.000000e-01); %3 = bitcast float %9 to i32")), 6.5)
        # (1 + 2^-12) by itself less 1 is 2^-11 + 2^-24; were the product rounded first, the last part would be gone.
        self.assertEqual(one("%9 = call float @dx.op.tertiary.f32(i32 46, float 0x3FF0010000000000, float 0x3FF0010000000000, float -1.000000e+00); %3 = bitcast float %9 to i32"), 0x3A000400)

        # Absolute value, held to 0 and 1, to the nearest even one, down, up, towards nought
        for number, *rows in ((6, (-2.5, 2.5), (2.5, 2.5)), (7, (-2.5, 0.0), (0.25, 0.25), (2.5, 1.0)), (26, (2.5, 2.0), (3.5, 4.0), (-2.5, -2.0), (2.75, 3.0)), (27, (2.5, 2.0), (-2.5, -3.0)), (28, (2.25, 3.0), (-2.5, -2.0)), (29, (2.5, 2.0), (-2.5, -2.0))):
            for value_of, gives in rows:
                self.assertEqual(real(one(f"%9 = call float @dx.op.unary.f32(i32 {number}, float {value_of:e}); %3 = bitcast float %9 to i32")), gives, (number, value_of))
        self.assertEqual([real(one(f"%9 = call float @dx.op.unary.f32(i32 7, float {v}); %3 = bitcast float %9 to i32")) for v in (NONE, UP)], [0.0, 1.0])
        # (A nought keeps its sign.)
        self.assertEqual([one(f"%9 = call float @dx.op.unary.f32(i32 {n}, float -2.500000e-01); %3 = bitcast float %9 to i32") for n in (26, 28, 29)], [0x80000000] * 3)
        # Is it no number, is it endless, is it an ordinary one
        for number, gives in ((8, [1, 0, 0, 0]), (9, [0, 1, 1, 0]), (10, [0, 0, 0, 1])):
            self.assertEqual([one(f"%9 = call i1 @dx.op.isSpecialFloat.f32(i32 {number}, float {v}); %3 = zext i1 %9 to i32") for v in (NONE, UP, "0xFFF0000000000000", "1.000000e+00")], gives, number)

    def test_from_one_kind_of_number_to_another(self):
        for lines, gives in (("%9 = icmp eq i32 1, 1; %3 = sext i1 %9 to i32", WORD), ("%9 = icmp eq i32 1, 1; %3 = zext i1 %9 to i32", 1), ("%9 = zext i32 -1 to i64; %8 = shl i64 %9, 4; %7 = lshr i64 %8, 32; %3 = trunc i64 %7 to i32", 15),
                             ("%9 = sext i32 -2 to i64; %8 = lshr i64 %9, 32; %3 = trunc i64 %8 to i32", WORD), ("%9 = sitofp i32 -3 to float; %3 = bitcast float %9 to i32", 0xC0400000), ("%9 = uitofp i32 -1 to float; %3 = bitcast float %9 to i32", 0x4F800000),
                             ("%3 = fptoui float 7.900000e+00 to i32", 7)):
            self.assertEqual(one(lines), gives, lines)

    def test_atomic_operations(self):
        rows = ((0, "add", 12, 10, 22), (1, "and", 12, 10, 8), (2, "or", 12, 10, 14), (3, "xor", 12, 10, 6), (4, None, -5, 3, -5), (4, None, 3, -5, -5), (5, None, -5, 3, 3), (5, None, 3, -5, 3),
                (6, "umin", -5, 3, 3), (6, "umin", 3, -5, 3), (7, "umax", -5, 3, -5), (7, "umax", 3, -5, -5), (8, "xchg", 12, 10, 10))
        for number, name, old, new, after in rows:
            there = Words([0, old & WORD])
            made = program(OUT + bound("%4", WRITTEN, 1) + f"  %3 = call i32 @dx.op.atomicBinOp.i32(i32 78, {HANDLE} %4, i32 {number}, i32 1, i32 undef, i32 undef, i32 {new})\n" + store("%3", "0") + "  ret void\n", (1, 1, 1))
            self.assertEqual((written(made, more={(WRITTEN, 2, 1): there})[0], there.words), ([old & WORD], [0, after & WORD]), (number, old, new))
            if name:
                shared = f"  store i32 {old}, i32 addrspace(3)* %4, align 4\n  %3 = atomicrmw {name} i32 addrspace(3)* %4, i32 {new} seq_cst\n  %5 = load i32, i32 addrspace(3)* %4, align 4\n"
                made = program(OUT + PLACE.format(4, 3) + shared + store("%3", "0") + store("%5", "1") + "  ret void\n", (1, 1, 1), shared=SHARED)
                self.assertEqual(written(made, size=2)[0], [old & WORD, after & WORD], (name, old, new))

    def test_operations_of_a_wave(self):
        odd = "%8 = and i32 %1, 1; %9 = icmp ne i32 %8, 0; "
        third, few, none, all_ = "%9 = icmp eq i32 %1, 3; ", "%9 = icmp ult i32 %1, 7; ", "%9 = icmp ugt i32 %1, 7; ", "%9 = icmp ult i32 %1, 8; "
        eight, high = [0] * 8, "%7 = or i32 %1, 8; "
        wide = "; %3 = zext i1 %5 to i32"
        for lines, gives in ((third + "%5 = call i1 @dx.op.waveAnyTrue(i32 113, i1 %9)" + wide, [1] * 8), (none + "%5 = call i1 @dx.op.waveAnyTrue(i32 113, i1 %9)" + wide, eight),
                             (all_ + "%5 = call i1 @dx.op.waveAllTrue(i32 114, i1 %9)" + wide, [1] * 8), (few + "%5 = call i1 @dx.op.waveAllTrue(i32 114, i1 %9)" + wide, eight),
                             ("%5 = call i1 @dx.op.waveActiveAllEqual.i32(i32 115, i32 6)" + wide, [1] * 8), ("%5 = call i1 @dx.op.waveActiveAllEqual.i32(i32 115, i32 %1)" + wide, eight),
                             (odd + "%5 = call %dx.types.fouri32 @dx.op.waveActiveBallot(i32 116, i1 %9); %3 = extractvalue %dx.types.fouri32 %5, 0", [0xAA] * 8), (odd + "%5 = call %dx.types.fouri32 @dx.op.waveActiveBallot(i32 116, i1 %9); %3 = extractvalue %dx.types.fouri32 %5, 1", eight),
                             ("%7 = mul i32 %1, 3; %6 = sub i32 7, %1; %3 = call i32 @dx.op.waveReadLaneAt.i32(i32 117, i32 %7, i32 %6)", [21, 18, 15, 12, 9, 6, 3, 0]), ("%7 = add i32 %1, 5; %3 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 %7)", [5] * 8),
                             (high + "%3 = call i32 @dx.op.waveActiveBit.i32(i32 120, i32 %7, i8 0)", [8] * 8), (high + "%3 = call i32 @dx.op.waveActiveBit.i32(i32 120, i32 %7, i8 1)", [15] * 8), (high + "%3 = call i32 @dx.op.waveActiveBit.i32(i32 120, i32 %7, i8 2)", eight),
                             (odd + "%3 = call i32 @dx.op.waveAllOp(i32 135, i1 %9)", [4] * 8), (odd + "%3 = call i32 @dx.op.wavePrefixOp(i32 136, i1 %9)", [0, 0, 1, 1, 2, 2, 3, 3]),
                             ("%3 = call i32 @dx.op.waveGetLaneIndex(i32 111)", list(range(8))), ("%3 = call i32 @dx.op.waveGetLaneCount(i32 112)", [8] * 8), ("%5 = call i1 @dx.op.waveIsFirstLane(i32 110)" + wide, [1] + [0] * 7)):
            self.assertEqual(written(program(THREAD + OUT + "".join(f"  {line}\n" for line in lines.split("; ")) + store("%3") + "  ret void\n"), lanes=8)[0], gives, lines)

    def test_where_a_thread_stands_in_all_three_directions(self):
        # Groups of 4 x 2 x 3, two along x, three along y, two along z. Each thread writes at its own place: its group, its place in the group, that as one number.
        ask = {"%10": "threadId.i32(i32 93, i32 0", "%11": "threadId.i32(i32 93, i32 1", "%12": "threadId.i32(i32 93, i32 2", "%13": "groupId.i32(i32 94, i32 0", "%14": "groupId.i32(i32 94, i32 1", "%15": "groupId.i32(i32 94, i32 2",
               "%16": "threadIdInGroup.i32(i32 95, i32 0", "%17": "threadIdInGroup.i32(i32 95, i32 1", "%18": "threadIdInGroup.i32(i32 95, i32 2"}
        body = THREAD + OUT + "".join(f"  {to} = call i32 @dx.op.{what})\n" for to, what in ask.items())
        body += "  %20 = mul i32 %11, 8\n  %21 = mul i32 %12, 48\n  %22 = add i32 %20, %21\n  %23 = add i32 %22, %10\n"
        for to, (a, b, c) in ((40, (13, 14, 15)), (50, (16, 17, 18))):
            body += f"  %{to} = shl i32 %{b}, 8\n  %{to + 1} = shl i32 %{c}, 16\n  %{to + 2} = or i32 %{to}, %{to + 1}\n  %{to + 3} = or i32 %{to + 2}, %{a}\n"
        body += f"  call void @dx.op.bufferStore.i32(i32 69, {HANDLE} %2, i32 %23, i32 undef, i32 %43, i32 %53, i32 %1, i32 0, i8 15)\n  ret void\n"
        groups = [(x, y, z) for z in range(2) for y in range(3) for x in range(2)]
        wanted = [(x // 4 | y // 2 << 8 | z // 3 << 16, x % 4 | y % 2 << 8 | z % 3 << 16, x % 4 + y % 2 * 4 + z % 3 * 8, 0) for z in range(6) for y in range(6) for x in range(8)]
        for how in ({}, {"dice": random.Random(1)}):
            there = Words([99] * 4 * 288, channels=4)
            dispatch(program(body, (4, 2, 3)), groups, {(WRITTEN, 2, 0): there}, **how)
            self.assertEqual(there.entries(), wanted)

    def test_tables_of_constants(self):
        tables = '@w = internal unnamed_addr constant [3 x i32] [i32 5, i32 -6, i32 7], align 4\n@"f.x" = internal constant [2 x float] [float 1.500000e+00, float -2.000000e+00]\n@n = internal constant [4 x i32] zeroinitializer'
        look = "  %3 = getelementptr {0}, {0}* {1}, i32 0, i32 {2}\n  %4 = load {3}, {3}* %3, align 4\n"
        for table, name, kind, gives in (("[3 x i32]", "@w", "i32", [5, NEGATIVE - 6, 7]), ("[2 x float]", '@"f.x"', "float", [0x3FC00000, 0xC0000000]), ("[4 x i32]", "@n", "i32", [0] * 4)):
            body = THREAD + OUT + look.format(table, name, "%1", kind) + f"  %5 = bitcast {kind} %4 to i32\n" + store("%5") + "  ret void\n"
            self.assertEqual(written(program(body, (len(gives), 1, 1), shared=tables))[0], gives)
            with self.assertRaisesRegex(Broken, "past the end"):
                written(program(body, (len(gives) + 1, 1, 1), shared=tables))
        with self.assertRaises(Unknown):
            program(OUT + look.format("[2 x i32]", "@elsewhere", "0", "i32") + "  ret void\n", shared=tables)

    def test_views_are_told_apart_by_kind_space_and_register(self):
        views = {(READ, 1, 0): 11, (READ, 2, 0): 12, (READ, 2, 1): 13, (WRITTEN, 2, 1): 14}
        for (kind, space, register), number in views.items():
            made = program(OUT + bound("%3", kind, register, space) + f"  %4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %3, i32 0, i32 undef)\n  %5 = extractvalue %dx.types.ResRet.i32 %4, 0\n" + store("%5", "0") + "  ret void\n", (1, 1, 1))
            self.assertEqual(written(made, more={at: Words([n]) for at, n in views.items()})[0], [number])

    def test_every_word_of_a_read(self):
        for call, more in ((f"%4 = call %dx.types.CBufRet.i32 @dx.op.cbufferLoadLegacy.i32(i32 59, {HANDLE} %3, i32 1)", Words(range(20, 28))), (f"%4 = call %dx.types.ResRet.i32 @dx.op.rawBufferLoad.i32(i32 139, {HANDLE} %3, i32 16, i32 undef, i8 15, i32 4)", Words(range(20, 28), raw=True)),
                           (f"%4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %3, i32 1, i32 undef)", Words(range(20, 28), channels=4))):
            kind = CONSTANTS if "cbuffer" in call else READ
            made = program(OUT + bound("%3", kind, 0) + f"  {call}\n" + "".join(f"  %{10 + i} = extractvalue %x %4, {i}\n" for i in range(4)) + "".join(store(f"%{10 + i}", str(i)) for i in range(4)) + "  ret void\n", (1, 1, 1))
            self.assertEqual(written(made, size=4, more={(kind, 2, 0): more})[0], [24, 25, 26, 27], call)

    def test_a_picture_has_rows(self):
        # 3 wide, 2 high, 2 channels
        put = f"  call void @dx.op.textureStore.i32(i32 67, {HANDLE} %2, i32 X, i32 Y, i32 undef, i32 7, i32 8, i32 7, i32 7, i8 15)\n  ret void\n"
        for x, y, at in ((1, 0, 1), (0, 1, 3), (2, 1, 5), (3, 0, None), (0, 2, None), (2, 2, None)):
            picture = Picture(3, 2, [0] * 12, 2)
            dispatch(program(OUT + put.replace("X", str(x)).replace("Y", str(y)), (1, 1, 1)), range(1), {(WRITTEN, 2, 0): picture})
            self.assertEqual((picture.entries(), picture.lost), ([(7, 8) if n == at else (0, 0) for n in range(6)], int(at is None)), (x, y))
        high = Picture(2, 5, range(10))
        self.assertEqual(high.gather(bits(0.5), bits(1.0), 0, 1)[:4], (8, 9, 9, 8))
        self.assertEqual(high.gather(bits(1.0), bits(0.6), 0, 1)[:4], (7, 7, 5, 5))

    def test_a_raw_write_goes_on_word_by_word_past_the_end(self):
        there = Words([0] * 8, raw=True)
        made = program(OUT + f"  call void @dx.op.rawBufferStore.i32(i32 140, {HANDLE} %2, i32 24, i32 undef, i32 1, i32 2, i32 3, i32 4, i8 15, i32 4)\n  ret void\n", (1, 1, 1))
        dispatch(made, range(1), {(WRITTEN, 2, 0): there})
        self.assertEqual((there.words, there.lost), ([0] * 6 + [1, 2], 2))

    def test_groups_come_in_any_order_and_among_each_other(self):
        first = COUNT.replace("i32 100", "i32 50")
        two = program("  %1 = call i32 @dx.op.groupId.i32(i32 94, i32 0)\n" + OUT + first + first.replace("%3", "%4") + "  %5 = sub i32 %4, %3\n  %6 = add i32 %1, 20\n" + store("%3") + store("%5", "%6") + "  ret void\n", (1, 1, 1))
        alone = [written(two, 8, size=51, dice=random.Random(n), at_once=1)[0] for n in range(5)]
        self.assertTrue(all(a[20:28] == [1] * 8 for a in alone))
        self.assertTrue(any(a[:8] != sorted(a[:8]) for a in alone))
        self.assertTrue(any(written(two, 8, size=51, dice=random.Random(n))[0][20:28] != [1] * 8 for n in range(5)))

    def test_the_most_waits_of_a_group_are_told(self):
        body = "  %1 = call i32 @dx.op.groupId.i32(i32 94, i32 0)\n  %3 = icmp eq i32 %1, 1\n  br i1 %3, label %4, label %5\n\n; <label>:4\n" + WAIT + WAIT + "  br label %5\n\n; <label>:5\n" + WAIT + "  ret void\n"
        self.assertEqual(dispatch(program(body), range(3), {}), 3)


class Memory(unittest.TestCase):
    def test_outside_a_buffer_it_reads_nought_and_keeps_nothing(self):
        made = program(THREAD + OUT + bound("%3", READ, 0) + f"  %4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %3, i32 %1, i32 undef)\n"
                       "  %5 = extractvalue %dx.types.ResRet.i32 %4, 0\n" + store("%5") + "  ret void\n")
        source = Words([7, 8, 9])
        self.assertEqual(written(made, size=5, more={(READ, 2, 0): source})[0], [7, 8, 9, 0, 0])
        self.assertEqual(source.outside, 5)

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
        self.assertEqual(picture.gather(bits(1 / 3), bits(0.5), 0, 1)[:4], (20, 21, 11, 10))
        self.assertEqual(picture.gather(bits(0.0), bits(0.0), 0, 1)[:4], (10, 10, 10, 10))
        self.assertEqual([Picture(3, 2, [10, 11, 12, 20, 21, 22], 1).gather(bits(0.0), bits(0.0), c, 1)[0] for c in (0, 1, 3)], [10, 0, 1])
        self.assertEqual(picture.spot(3, 0), -1)

    def test_a_copy_is_apart_and_counts_anew(self):
        one = Picture(2, 1, [1, 2])
        one.get(9)
        other = one.like()
        other.words[0] = 5
        self.assertEqual((one.words, one.outside, other.words, other.outside, other.width), ([1, 2], 1, [5, 2], 0, 2))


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
        shared = '@"g" = external addrspace(3) global [2 x i32], align 4'
        place = '  %{0} = getelementptr [2 x i32], [2 x i32] addrspace(3)* @"g", i32 0, i32 {1}\n'
        body = THREAD + OUT + place.format(6, 0) + place.format(7, 1) + "".join(f"  store i32 0, i32 addrspace(3)* %{n}, align 4\n" for n in (6, 7)) + WAIT + "".join(f"  %{n - 3} = atomicrmw add i32 addrspace(3)* %{n}, i32 1 seq_cst\n" for n in (6, 7))
        made = program(body + "  %5 = sub i32 %4, %3\n" + store("%5") + "  ret void\n", shared=shared)
        self.assertEqual(written(made)[0], [0] * 8)
        self.assertTrue(any(any(written(made, dice=random.Random(n))[0]) for n in range(5)))

    def test_each_group_and_thread_has_its_number(self):
        made = program("  %1 = call i32 @dx.op.threadId.i32(i32 93, i32 0)\n" + OUT + "  %3 = call i32 @dx.op.groupId.i32(i32 94, i32 0)\n" + store("%3") + "  ret void\n", (4, 1, 1))
        for how in ({}, {"dice": random.Random(3)}):
            self.assertEqual(written(made, 3, **how)[0], [0] * 4 + [1] * 4 + [2] * 4)

    def test_a_missing_wait_is_told_and_a_present_one_is_no_quarrel(self):
        shared = '@"g" = external addrspace(3) global [8 x i32], align 4'
        place = '  %4 = getelementptr [8 x i32], [8 x i32] addrspace(3)* @"g", i32 0, i32 {0}\n'
        body = (THREAD + OUT + place.format("%1") + "  store i32 %1, i32 addrspace(3)* %4, align 4\nHERE  %5 = xor i32 %1, 7\n" + place.format("%5").replace("%4", "%6")
                + "  %7 = load i32, i32 addrspace(3)* %6, align 4\n" + store("%7") + "  ret void\n")
        right = [7, 6, 5, 4, 3, 2, 1, 0]
        with_wait = program(body.replace("HERE", WAIT), shared=shared)
        self.assertEqual({tuple(written(with_wait, dice=random.Random(n))[0]) for n in range(20)}, {tuple(right)})
        self.assertEqual(written(with_wait), (right, 1))
        for how in ({}, {"dice": random.Random(1)}):
            with self.assertRaisesRegex(Broken, "group's memory|nobody defined"):
                written(program(body.replace("HERE", ""), shared=shared), **how)

    def test_some_may_be_far_ahead_of_others(self):
        # Each thread takes two numbers of the same counter. In some orders half of them have both before any other has one.
        made = program(THREAD + OUT + COUNT + COUNT.replace("%3", "%4") + store("%4") + "  ret void\n", (64, 1, 1))
        first_half = lambda numbers: sum(n - 99 < 64 for n in numbers[:64])
        self.assertTrue(any(first_half(written(made, size=101, lanes=16, dice=random.Random(n))[0]) == 32 for n in range(20)))
        # And whole waves: the first lane of each takes four numbers, all lanes of a wave meeting before each. In some orders two of the four waves have all theirs first.
        meet = "  %{0} = call i1 @dx.op.waveIsFirstLane(i32 110)\n  br i1 %{0}, label %{1}, label %{2}\n\n; <label>:{1}\n" + COUNT.replace("%3", "%{3}").replace("{HANDLE}", HANDLE) + "  br label %{2}\n\n; <label>:{2}\n"
        body = THREAD + OUT + "".join(meet.replace("{0}", str(a)).replace("{1}", str(a + 1)).replace("{2}", str(a + 3)).replace("{3}", str(a + 2)) for a in (10, 14, 18, 22))
        body += "  %30 = phi i32 [ 0, %21 ], [ %24, %23 ]\n  %31 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 %30)\n" + store("%31") + "  ret void\n"
        made = program(body, (64, 1, 1))
        last = [sorted(set(written(made, size=101, lanes=16, dice=random.Random(n))[0][:64])) for n in range(12)]
        self.assertTrue(any(numbers[1] - 99 == 7 for numbers in last), last)

    def test_the_groups_memory_starts_as_nothing_anybody_wrote(self):
        shared = '@"one" = external addrspace(3) global i32, align 4'
        made = program(OUT + '  %3 = load i32, i32 addrspace(3)* @"one", align 4\n' + store("%3", "0") + "  ret void\n", (1, 1, 1), shared=shared)
        with self.assertRaisesRegex(Broken, "nobody defined"):
            written(made)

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



class WhatNoCardPromises(unittest.TestCase):
    """Where the first form of this tool said "equal" and a card would have done something else (found by a reader)."""

    def test_every_channel_of_a_write_is_kept(self):
        def two(second):
            made = program(OUT + f"  call void @dx.op.textureStore.i32(i32 67, {HANDLE} %2, i32 0, i32 0, i32 undef, i32 11, i32 {second}, i32 undef, i32 undef, i8 3)\n  ret void\n", (1, 1, 1))
            memory = {(WRITTEN, 2, 0): Picture(1, 1, [7, 7], 2)}
            dispatch(made, range(1), memory)
            return memory[WRITTEN, 2, 0].words
        self.assertEqual((two(22), two(99)), ([11, 22], [11, 99]))
        made = program(OUT + f"  call void @dx.op.bufferStore.i32(i32 69, {HANDLE} %2, i32 1, i32 undef, i32 1, i32 2, i32 3, i32 4, i8 13)\n  ret void\n", (1, 1, 1))
        there = Words([9] * 8, channels=4)
        dispatch(made, range(1), {(WRITTEN, 2, 0): there})
        self.assertEqual(there.words, [9] * 4 + [1, 9, 3, 4])

    def test_values_for_channels_nobody_spoke_of_are_told(self):
        for values, stops in (((11, 22), True), ((11, 11), False)):
            made = program(OUT + f"  call void @dx.op.bufferStore.i32(i32 69, {HANDLE} %2, i32 0, i32 undef, i32 {values[0]}, i32 {values[1]}, i32 11, i32 11, i8 15)\n  ret void\n", (1, 1, 1))
            if stops:
                with self.assertRaisesRegex(Unknown, "how many channels"):
                    dispatch(made, range(1), {(WRITTEN, 2, 0): Words([0, 0])})
            else:
                dispatch(made, range(1), {(WRITTEN, 2, 0): Words([0, 0])})
            only = Words([0, 0], channels=1)
            dispatch(made, range(1), {(WRITTEN, 2, 0): only})
            self.assertEqual(only.words, [11, 0])

    def test_what_a_buffer_has_not_reads_as_nought_and_one(self):
        for kind, one in (("i32", 1), ("f32", 0x3F800000)):
            body = OUT + bound("%3", READ, 0) + f"  %4 = call %dx.types.ResRet.{kind} @dx.op.bufferLoad.{kind}(i32 68, {HANDLE} %3, i32 0, i32 undef)\n"
            cast = "" if kind == "i32" else "".join(f"  %{10 + i} = bitcast float %{20 + i} to i32\n" for i in range(4))
            body += "".join(f"  %{(10 if kind == 'i32' else 20) + i} = extractvalue %dx.types.ResRet.{kind} %4, {i}\n" for i in range(4)) + cast + "".join(store(f"%{10 + i}", str(i)) for i in range(4)) + "  ret void\n"
            for entry, gives in ((0, [5, 6, 0, one]), (1, [7, 8, 0, one]), (2, [0, 0, 0, one])):
                there = Words([5, 6, 7, 8], channels=2)
                made = program(body.replace(f"{HANDLE} %3, i32 0, i32 undef", f"{HANDLE} %3, i32 {entry}, i32 undef"), (1, 1, 1))
                self.assertEqual(written(made, size=4, more={(READ, 2, 0): there})[0], gives)

    def read_channel(self, channel, kind="bufferLoad.i32(i32 68", more=")"):
        return program(OUT + bound("%3", READ, 0) + f"  %4 = call %dx.types.ResRet.i32 @dx.op.{kind}, {HANDLE} %3, i32 0, i32 undef{more}\n  %5 = extractvalue %dx.types.ResRet.i32 %4, {channel}\n" + store("%5", "0") + "  ret void\n", (1, 1, 1))

    def test_a_later_channel_nobody_spoke_of_cannot_be_read(self):
        self.assertEqual(written(self.read_channel(0), more={(READ, 2, 0): Words([5, 6])})[0], [5])
        self.assertEqual(written(self.read_channel(1), more={(READ, 2, 0): Words([5, 6], channels=2)})[0], [6])
        for channel in (1, 3):
            with self.assertRaisesRegex(Unknown, "how many channels"):
                written(self.read_channel(channel), more={(READ, 2, 0): Words([5, 6])})

    def test_a_raw_buffer_and_one_of_entries_are_not_taken_for_each_other(self):
        raw = {"kind": "rawBufferLoad.i32(i32 139", "more": ", i8 1, i32 4)"}
        self.assertEqual(written(self.read_channel(0, **raw), more={(READ, 2, 0): Words([5], raw=True)})[0], [5])
        for made, given in ((self.read_channel(0, **raw), Words([5])), (self.read_channel(0), Words([5], raw=True))):
            with self.assertRaisesRegex(Unknown, "raw"):
                written(made, more={(READ, 2, 0): given})
        store_raw = f"  call void @dx.op.rawBufferStore.i32(i32 140, {HANDLE} %2, i32 0, i32 undef, i32 5, i32 undef, i32 undef, i32 undef, i8 1, i32 4)\n"
        for body, given in ((store_raw, Words([5])), (store("5", "0"), Words([5], raw=True))):
            with self.assertRaisesRegex(Unknown, "raw"):
                dispatch(program(OUT + body + "  ret void\n"), range(1), {(WRITTEN, 2, 0): given})
        # An atomic operation does not say which it is, but the view does: 11 is raw, 10 has entries.
        for shape, right in ((4107, True), (4106, False)):
            body = OUT + f"  %3 = call {HANDLE} @dx.op.annotateHandle(i32 216, {HANDLE} %2, %dx.types.ResourceProperties {{ i32 {shape}, i32 0 }})\n  %4 = call i32 @dx.op.atomicBinOp.i32(i32 78, {HANDLE} %3, i32 0, i32 4, i32 undef, i32 undef, i32 1)\n  ret void\n"
            there = Words([0] * 8, raw=right)
            dispatch(program(body), range(1), {(WRITTEN, 2, 0): there})
            self.assertEqual(there.words[1 if right else 4], 8)
            with self.assertRaisesRegex(Unknown, "raw"):
                dispatch(program(body), range(1), {(WRITTEN, 2, 0): Words([0] * 8, raw=not right)})

    def test_an_address_between_two_words_is_told(self):
        for body in (f"  %4 = call %dx.types.ResRet.i32 @dx.op.rawBufferLoad.i32(i32 139, {HANDLE} %2, i32 6, i32 undef, i8 1, i32 4)\n",
                     f"  call void @dx.op.rawBufferStore.i32(i32 140, {HANDLE} %2, i32 5, i32 undef, i32 5, i32 undef, i32 undef, i32 undef, i8 1, i32 4)\n",
                     f"  %4 = call i32 @dx.op.atomicBinOp.i32(i32 78, {HANDLE} %2, i32 0, i32 3, i32 undef, i32 undef, i32 1)\n"):
            with self.assertRaisesRegex(Broken, "multiple of 4"):
                dispatch(program(OUT + body + "  ret void\n"), range(1), {(WRITTEN, 2, 0): Words([0] * 8, raw=True)})

    def test_a_picture_has_to_be_given_as_one_and_a_buffer_not(self):
        put = OUT + f"  call void @dx.op.textureStore.i32(i32 67, {HANDLE} %2, i32 1, i32 3, i32 undef, i32 7, i32 7, i32 7, i32 7, i8 15)\n  ret void\n"
        count = OUT + f"  %4 = call i32 @dx.op.atomicBinOp.i32(i32 78, {HANDLE} %2, i32 0, i32 1, i32 3, i32 undef, i32 1)\n  ret void\n"
        for body in (put, count):
            dispatch(program(body), range(1), {(WRITTEN, 2, 0): Picture(4, 4, [0] * 16)})
            with self.assertRaisesRegex(Unknown, "picture"):
                dispatch(program(body), range(1), {(WRITTEN, 2, 0): Words([0] * 16)})
        with self.assertRaisesRegex(Unknown, "picture"):
            dispatch(program(OUT + store("1", "0") + "  ret void\n"), range(1), {(WRITTEN, 2, 0): Picture(4, 4, [0] * 16)})
        gather = f"  %5 = call %dx.types.ResRet.f32 @dx.op.textureGather.f32(i32 73, {HANDLE} %3, {HANDLE} %4, float 0.000000e+00, float 0.000000e+00, float undef, float undef, i32 0, i32 0, i32 C)\n"
        body = bound("%3", READ, 0) + bound("%4", 3, 0) + gather + "  %6 = extractvalue %x %5, 0\n  %7 = bitcast float %6 to i32\n" + OUT + store("%7", "0") + "  ret void\n"
        with self.assertRaisesRegex(Unknown, "picture"):
            written(program(body.replace("i32 C", "i32 0")), more={(READ, 2, 0): Words([0] * 16)})
        with self.assertRaisesRegex(Unknown, "how many channels"):
            written(program(body.replace("i32 C", "i32 1")), more={(READ, 2, 0): Picture(4, 4, [0] * 16)})

    def test_a_view_nobody_gave_is_named(self):
        with self.assertRaisesRegex(Unknown, "read, space 2, register 0"):
            written(self.read_channel(0))
        body = OUT + f"  %3 = call {HANDLE} @dx.op.createHandleFromHeap(i32 218, i32 77, i1 false, i1 false)\n  %4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %3, i32 0, i32 undef)\n  ret void\n"
        with self.assertRaisesRegex(Unknown, "number 77"):
            written(program(body))

    def test_one_buffer_in_two_places_is_refused_if_it_is_written(self):
        one = Words([1] * 8)
        other = Words([1] * 8, raw=True)
        other.words = one.words
        made = program(OUT + store("5", "0") + "  ret void\n")
        for more in ({(READ, 2, 0): one}, {(WRITTEN, 2, 1): one}, {(WRITTEN, 2, 1): other}):
            with self.assertRaisesRegex(Unknown, "two views"):
                dispatch(made, range(1), {(WRITTEN, 2, 0): one, **more})
        dispatch(made, range(1), {(WRITTEN, 2, 0): one, (READ, 2, 0): other.like(), (READ, 2, 1): other.like()})
        twice = Words([1])
        dispatch(made, range(1), {(WRITTEN, 2, 0): one, (READ, 2, 0): twice, (READ, 2, 1): twice})

    def test_a_loop_without_an_end_is_told(self):
        body = THREAD + "  br label %3\n\n; <label>:3\n  %5 = phi i32 [ 0, %0 ], [ %6, %3 ]\n  %6 = add i32 %5, 0\n  %7 = icmp eq i32 %6, 0\n  br i1 %7, label %3, label %8\n\n; <label>:8\n  ret void\n"
        with self.assertRaisesRegex(Broken, "rounds"):
            dispatch(program(body), range(1), {}, most_rounds=1000)
        for rounds, stops in ((1000, False), (1001, True)):
            made = program(body.replace("add i32 %5, 0", "add i32 %5, 1").replace("icmp eq i32 %6, 0", f"icmp ult i32 %6, {rounds}"))
            if stops:
                with self.assertRaisesRegex(Broken, "rounds"):
                    dispatch(made, range(1), {}, most_rounds=1000)
            else:
                dispatch(made, range(1), {}, most_rounds=1000)

    def test_a_fence_is_no_wait(self):
        body = (THREAD + OUT + PLACE.format(4, "%1") + "  store i32 %1, i32 addrspace(3)* %4, align 4\n  call void @dx.op.barrier(i32 80, i32 KIND)\n  %5 = xor i32 %1, 7\n" + PLACE.format(6, "%5")
                + "  %7 = load i32, i32 addrspace(3)* %6, align 4\n" + store("%7") + "  ret void\n")
        self.assertEqual({tuple(written(program(body.replace("KIND", "9"), shared=SHARED), dice=random.Random(n))[0]) for n in range(20)}, {(7, 6, 5, 4, 3, 2, 1, 0)})
        for fence in ("8", "2"):
            with self.assertRaisesRegex(Broken, "group's memory|nobody defined"):
                written(program(body.replace("KIND", fence), shared=SHARED))
        for wait in ("1", "3"):
            with self.assertRaisesRegex(Unknown, "group's memory"):
                program(body.replace("KIND", wait), shared=SHARED)

    def test_floats_of_a_wave_are_floats(self):
        value_of = "  %4 = uitofp i32 %1 to float\n  %5 = fsub float 3.500000e+00, %4\n"
        for kind, gives in ((2, -3.5), (3, 3.5)):
            made = wave(value_of + f"  %6 = call float @dx.op.waveActiveOp.f32(i32 119, float %5, i8 {kind}, i8 0)\n  %3 = bitcast float %6 to i32\n")
            self.assertEqual([real(w) for w in written(made, lanes=8)[0]], [gives] * 8)
        for refused in ("waveActiveOp.f32(i32 119, float %5, i8 0, i8 0)", "wavePrefixOp.f32(i32 121, float %5, i8 0, i8 0)", "waveActiveOp.f16(i32 119, half %5, i8 2, i8 0)", "waveActiveOp.i64(i32 119, i64 %5, i8 2, i8 0)"):
            with self.assertRaises(Unknown, msg=refused):
                wave(value_of + f"  %3 = call float @dx.op.{refused}\n")

    def test_the_size_of_a_number_counts_where_its_sign_does(self):
        body = "  %4 = sext i32 -1 to i64\n  %5 = icmp slt i64 %4, 0\n  %6 = zext i1 %5 to i32\n  %7 = ashr i64 %4, 40\n  %8 = trunc i64 %7 to i32\n  %3 = add i32 %6, %8\n"
        self.assertEqual(written(wave(body))[0], [0] * 8)
        for line in ("%3 = icmp slt i16 -1, 0", "%3 = add i16 1, 2", "%3 = fcmp olt half 0xH3C00, 0xH4000", "%3 = fadd double 1.000000e+00, 2.000000e+00", "%3 = sitofp i64 1 to float", "%3 = zext i16 1 to i32"):
            with self.assertRaises(Unknown, msg=line):
                program(f"  {line}\n  ret void\n")

    def test_a_missing_wait_is_told_where_the_place_was_written_before_too(self):
        body = (THREAD + OUT + PLACE.format(4, "%1") + "  store i32 9, i32 addrspace(3)* %4, align 4\n" + WAIT + "  store i32 %1, i32 addrspace(3)* %4, align 4\nHERE  %5 = xor i32 %1, 7\n"
                + PLACE.format(6, "%5") + "  %7 = load i32, i32 addrspace(3)* %6, align 4\n" + store("%7") + "  ret void\n")
        self.assertEqual(written(program(body.replace("HERE", WAIT), shared=SHARED))[0], [7, 6, 5, 4, 3, 2, 1, 0])
        for how in ({}, {"dice": random.Random(3)}):
            with self.assertRaisesRegex(Broken, "of the group's memory while another"):
                written(program(body.replace("HERE", ""), shared=SHARED), **how)

    def test_read_add_write_without_an_atomic_operation_is_told(self):
        shared = "  store i32 0, i32 addrspace(3)* %4, align 4\n" + WAIT + "  %5 = load i32, i32 addrspace(3)* %4, align 4\n  %6 = add i32 %5, 1\n  store i32 %6, i32 addrspace(3)* %4, align 4\n" + WAIT + "  %7 = load i32, i32 addrspace(3)* %4, align 4\n"
        buffer = OUT + f"  %4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %2, i32 0, i32 undef)\n  %5 = extractvalue %dx.types.ResRet.i32 %4, 0\n  %6 = add i32 %5, 1\n" + store("%6", "0") + "  ret void\n"
        for made in (program(THREAD + OUT + PLACE.format(4, "0") + shared + store("%7") + "  ret void\n", shared=SHARED), program(buffer)):
            for how in ({}, {"dice": random.Random(1)}):
                with self.assertRaisesRegex(Broken, "one reads .* another writes|one writes .* another reads"):
                    written(made, **how)

    def buffer_between(self, wait):
        """Each thread writes its number and reads what its neighbour wrote."""
        return (THREAD + OUT + store("%1") + wait + "  %3 = xor i32 %1, 1\n" + f"  %4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %2, i32 %3, i32 undef)\n"
                "  %5 = extractvalue %dx.types.ResRet.i32 %4, 0\n  %6 = add i32 %1, 8\n" + store("%5", "%6") + "  ret void\n")

    def test_a_wait_counts_only_for_the_memory_it_covers(self):
        for covers, enough in ((11, True), (3, True), (5, True), (9, False), (1, False)):
            made = program(self.buffer_between(f"  call void @dx.op.barrier(i32 80, i32 {covers})\n"))
            for how in ({}, {"dice": random.Random(2)}):
                if enough:
                    self.assertEqual(written(made, size=16, **how)[0][8:], [1, 0, 3, 2, 5, 4, 7, 6], covers)
                else:
                    with self.assertRaisesRegex(Broken, "buffer or picture", msg=covers):
                        written(made, size=16, **how)

    def test_a_raw_buffer_and_the_groups_memory_are_watched_as_well(self):
        raw = (THREAD + OUT + "  %3 = shl i32 %1, 2\n" + f"  call void @dx.op.rawBufferStore.i32(i32 140, {HANDLE} %2, i32 %3, i32 undef, i32 %1, i32 undef, i32 undef, i32 undef, i8 1, i32 4)\nHERE  %4 = xor i32 %3, 4\n"
               f"  %5 = call %dx.types.ResRet.i32 @dx.op.rawBufferLoad.i32(i32 139, {HANDLE} %2, i32 %4, i32 undef, i8 1, i32 4)\n  ret void\n")
        dispatch(program(raw.replace("HERE", "  call void @dx.op.barrier(i32 80, i32 3)\n")), range(1), {(WRITTEN, 2, 0): Words([0] * 8, raw=True)})
        with self.assertRaisesRegex(Broken, "buffer or picture"):
            dispatch(program(raw.replace("HERE", "")), range(1), {(WRITTEN, 2, 0): Words([0] * 8, raw=True)})
        shared = (THREAD + OUT + PLACE.format(4, "0") + "  store i32 0, i32 addrspace(3)* %4, align 4\n" + WAIT + "  %5 = atomicrmw add i32 addrspace(3)* %4, i32 1 seq_cst\nHERE  %6 = load i32, i32 addrspace(3)* %4, align 4\n" + store("%6") + "  ret void\n")
        self.assertEqual(written(program(shared.replace("HERE", WAIT), shared=SHARED))[0], [8] * 8)
        with self.assertRaisesRegex(Broken, "trades"):
            written(program(shared.replace("HERE", ""), shared=SHARED))

    def test_a_wave_operation_is_no_wait_for_memory(self):
        between = "  %7 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n"
        with self.assertRaisesRegex(Broken, "buffer or picture"):
            written(program(self.buffer_between(between)), size=16, lanes=8)

    def test_a_write_behind_anothers_read_is_told_too(self):
        # Each thread reads its neighbour's place and then writes its own; the wave operation puts every write behind every read, and is no wait all the same.
        body = (THREAD + OUT + PLACE.format(4, "%1") + "  store i32 3, i32 addrspace(3)* %4, align 4\n" + WAIT + "  %5 = xor i32 %1, 1\n" + PLACE.format(6, "%5") + "  %7 = load i32, i32 addrspace(3)* %6, align 4\nHERE"
                "  store i32 WHAT, i32 addrspace(3)* %4, align 4\n" + store("%7") + "  ret void\n")
        meet = "  %8 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n"
        for what in ("%1", "3"):
            self.assertEqual(written(program(body.replace("HERE", WAIT).replace("WHAT", what), shared=SHARED), lanes=8)[0], [3] * 8)
            for how in ({}, {"dice": random.Random(5)}):
                with self.assertRaisesRegex(Broken, "one writes .* another reads"):
                    written(program(body.replace("HERE", meet).replace("WHAT", what), shared=SHARED), lanes=8, **how)

    def test_what_another_group_reads_cannot_be_written(self):
        made = program("  %1 = call i32 @dx.op.groupId.i32(i32 94, i32 0)\n" + OUT + f"  %4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %2, i32 1, i32 undef)\n" + store("%1", "%1") + "  ret void\n", (1, 1, 1))
        with self.assertRaisesRegex(Broken, "one writes .* another reads"):
            written(made, 2)

    def test_what_another_group_wrote_cannot_be_read(self):
        made = program("  %1 = call i32 @dx.op.groupId.i32(i32 94, i32 0)\n" + OUT + store("%1", "%1") + f"  %4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %2, i32 0, i32 undef)\n  ret void\n", (1, 1, 1))
        written(made, 1)
        with self.assertRaisesRegex(Broken, "buffer or picture"):
            written(made, 2)

    def test_a_plain_access_beside_an_atomic_one_is_told_and_atomic_ones_get_on(self):
        plain = f"  %4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %2, i32 100, i32 undef)\n"
        written(program(THREAD + OUT + COUNT + "  call void @dx.op.barrier(i32 80, i32 3)\n" + plain + "  ret void\n"), size=101)
        for body in (COUNT + plain, COUNT + store("%1", "100"), store("0", "100") + COUNT):
            with self.assertRaisesRegex(Broken, "while"):
                written(program(THREAD + OUT + body + "  ret void\n"), size=101)
        written(program(THREAD + OUT + COUNT + COUNT.replace("%3", "%5") + "  ret void\n"), size=101)

    def test_a_group_that_wrote_alike_is_not_forgotten_behind_the_others_wait(self):
        # Both groups write 5. Then group 0 waits and writes 6: group 1's 5 may land before or after it.
        body = ("  %1 = call i32 @dx.op.groupId.i32(i32 94, i32 0)\n" + OUT + store("5", "0") + "  call void @dx.op.barrier(i32 80, i32 3)\n  %3 = icmp eq i32 %1, WHO\n  br i1 %3, label %4, label %5\n\n; <label>:4\n"
                + store("6", "0") + "  br label %5\n\n; <label>:5\n  ret void\n")
        for who in ("0", "1"):
            for n in range(20):
                with self.assertRaisesRegex(Broken, "different values", msg=n):
                    written(program(body.replace("WHO", who), (1, 1, 1)), 2, dice=random.Random(n))

    def test_two_threads_that_write_different_values_to_one_place_are_told(self):
        for groups, body in ((1, THREAD + OUT + store("%1", "0")), (2, "  %1 = call i32 @dx.op.groupId.i32(i32 94, i32 0)\n" + OUT + store("%1", "0"))):
            for how in ({}, {"dice": random.Random(1)}):
                with self.assertRaisesRegex(Broken, "different values"):
                    written(program(body + "  ret void\n"), groups, **how)
        with self.assertRaisesRegex(Broken, "different values"):
            written(program(THREAD + OUT + PLACE.format(4, "0") + "  store i32 %1, i32 addrspace(3)* %4, align 4\n  ret void\n", shared=SHARED))

    def test_what_two_wrote_alike_neither_of_them_changes_without_a_wait(self):
        # Threads 0 and 1 write 5; then thread 0 writes 6 over it, or thread 1 does.
        for who in (0, 1):
            body = THREAD + OUT + store("5", "0") + f"  %3 = icmp eq i32 %1, {who}\n  br i1 %3, label %4, label %5\n\n; <label>:4\n" + "HERE" + store("6", "0") + "  br label %5\n\n; <label>:5\n  ret void\n"
            wait_a_little = "  %7 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n"
            with self.assertRaisesRegex(Broken, "different values"):
                written(program(body.replace("HERE", wait_a_little), (2, 1, 1)), size=1, lanes=2)

    def test_the_same_value_and_one_behind_a_wait_are_no_quarrel(self):
        self.assertEqual(written(program(OUT + store("5", "0") + "  ret void\n"), 2)[0][:2], [5, 99])
        once = "  %3 = icmp eq i32 %1, 3\n  br i1 %3, label %4, label %5\n\n; <label>:4\n" + store("%1", "0") + "  br label %5\n\n; <label>:5\n"
        self.assertEqual(written(program(THREAD + OUT + store("6", "0") + "  call void @dx.op.barrier(i32 80, i32 3)\n" + once + "  ret void\n"))[0][0], 3)
        with self.assertRaisesRegex(Broken, "different values"):
            written(program(THREAD + OUT + store("6", "0") + "  call void @dx.op.barrier(i32 80, i32 9)\n" + once + "  ret void\n"))

    def test_shifts_too_far_divisions_by_nought_and_nothing_at_all_are_told(self):
        for line in ("shl i32 1, %3", "lshr i32 1, %3", "ashr i32 1, %3", "udiv i32 1, %5", "urem i32 1, %5", "add i32 1, undef", "select i1 undef, i32 1, i32 2"):
            with self.assertRaises(Broken, msg=line):
                written(program(f"{THREAD}{OUT}  %5 = and i32 %1, 0\n  %3 = add i32 %5, 32\n  %4 = {line}\n" + store("%4") + "  ret void\n"))
        with self.assertRaises(Broken):
            written(program(THREAD + OUT + store("undef") + "  ret void\n"))
        body = THREAD + OUT + "  %3 = icmp ult i32 %1, 99\n  br i1 %3, label %4, label %6\n\n; <label>:4\n  br label %6\n\n; <label>:6\n  %7 = phi i32 [ undef, %0 ], [ 3, %4 ]\n" + store("%7") + "  ret void\n"
        self.assertEqual(written(program(body))[0], [3] * 8)

    def test_what_is_asked_and_not_done_is_refused(self):
        tex, sam = bound("%3", READ, 0), bound("%4", 3, 0, 0)
        gather = "  %5 = call %dx.types.ResRet.f32 @dx.op.textureGather.f32(i32 73, " + HANDLE + " %3, " + HANDLE + " %4, float 0.000000e+00, float 0.000000e+00, float {0}, float undef, i32 {1}, i32 0, i32 0)\n"
        load = "  %5 = call %dx.types.ResRet.i32 @dx.op.rawBufferLoad.i32(i32 139, " + HANDLE + " %3, i32 0, i32 {0}, i8 1, i32 4)\n"
        texture_store = f"  call void @dx.op.textureStore.i32(i32 67, {HANDLE} %2, i32 0, i32 0, i32 {{0}}, i32 1, i32 1, i32 1, i32 1, i8 15)\n"
        fine = (gather.format("undef", 0), gather.format("undef", "undef"), load.format("undef"), load.format("0"), texture_store.format("undef"))
        for body in fine:
            program(OUT + tex + sam + body + "  ret void\n")
        for body in (gather.format("undef", 1), gather.format("0.000000e+00", 0), load.format("8"), load.format("%9"), texture_store.format("0")):
            with self.assertRaises(Unknown, msg=body):
                program(OUT + tex + sam + body + "  ret void\n")
        structured = tex + "  %6 = call " + HANDLE + " @dx.op.annotateHandle(i32 216, " + HANDLE + " %3, %dx.types.ResourceProperties { i32 12, i32 8 })\n" + load.format("0").replace(HANDLE + " %3", HANDLE + " %6")
        with self.assertRaisesRegex(Unknown, "records"):
            program(structured + "  ret void\n")

    def test_lanes_that_ask_for_different_views_without_saying_so_are_told(self):
        def made(marked, number="%1"):
            return program(THREAD + OUT + f"  %3 = call {HANDLE} @dx.op.createHandleFromHeap(i32 218, i32 {number}, i1 false, i1 {marked})\n"
                           f"  %4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %3, i32 0, i32 undef)\n  %5 = extractvalue %dx.types.ResRet.i32 %4, 0\n" + store("%5") + "  ret void\n")
        heap = {("heap", n): Words([n * 10]) for n in range(8)}
        self.assertEqual(written(made("true"), more=heap)[0], list(range(0, 80, 10)))
        self.assertEqual(written(made("false", "3"), more=heap)[0], [30] * 8)
        self.assertEqual(written(made("false"), lanes=1, more=heap)[0], list(range(0, 80, 10)))
        with self.assertRaisesRegex(Broken, "different views"):
            written(made("false"), more=heap)

    def test_rounds_of_a_loop_are_not_mixed(self):
        # Three rounds; in the first the even lanes leave the sum out. Lanes meet again at the end of each round, and each round is a digit: 4 lanes, then 8, then 8.
        body = (THREAD + OUT + "  %20 = and i32 %1, 1\n  br label %3\n\n; <label>:3\n  %4 = phi i32 [ 0, %0 ], [ %12, %11 ]\n  %5 = phi i32 [ 0, %0 ], [ %13, %11 ]\n"
                "  %6 = or i32 %4, %20\n  %7 = icmp ne i32 %6, 0\n  br i1 %7, label %8, label %11\n\n; <label>:8\n  %9 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n"
                "  %30 = mul i32 %5, 10\n  %10 = add i32 %30, %9\n  br label %11\n\n; <label>:11\n  %13 = phi i32 [ %5, %3 ], [ %10, %8 ]\n  %12 = add i32 %4, 1\n  %14 = icmp ult i32 %12, 3\n"
                "  br i1 %14, label %3, label %15\n\n; <label>:15\n" + store("%13") + "  ret void\n")
        for how in ({}, {"dice": random.Random(2)}):
            self.assertEqual(sorted(written(program(body), lanes=8, **how)[0]), [88] * 4 + [488] * 4)

    def test_what_is_behind_a_loop_is_done_together_and_what_the_compiler_keeps_in_it_round_by_round(self):
        # One value after the other: the first lane's, and those that have it count themselves. The compiler marks what has to stay in the loop by a
        # way back that nobody goes (dx.break); without it the count is behind the loop.
        body = (THREAD + OUT + "  %20 = lshr i32 %1, 1\n  br label %3\n\n; <label>:3\n  %4 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 %20)\n  %5 = icmp eq i32 %4, %20\n"
                "  br i1 %5, label %6, label %3\n\n; <label>:6\n  %7 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n  LEAVE\n\n; <label>:8\n" + store("%7") + "  ret void\n")
        kept = "%9 = load i32, i32* getelementptr inbounds ([1 x i32], [1 x i32]* @dx.break.cond, i32 0, i32 0)\n  %10 = icmp eq i32 %9, 0\n  br i1 %10, label %8, label %3"
        self.assertEqual(written(program(body.replace("LEAVE", "br label %8")), lanes=8)[0], [8] * 8)
        self.assertEqual(written(program(body.replace("LEAVE", kept)), lanes=8)[0], [2] * 8)

    def test_a_wave_operation_on_one_of_several_ways_out_is_refused(self):
        # By the shape of the program nobody can say whether those that leave in different rounds do it together. (The compiler keeps in the loop what is to be done round by round.)
        body = (THREAD + OUT + "  %20 = lshr i32 %1, 1\n  br label %3\n\n; <label>:3\n  %21 = phi i32 [ 0, %0 ], [ %22, %9 ]\n  %4 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 %20)\n"
                "  %5 = icmp eq i32 %4, %20\n  br i1 %5, label %6, label %9\n\n; <label>:6\nHERE  br label %8\n\n; <label>:9\n  %22 = add i32 %21, 1\n  %23 = icmp ult i32 %22, 50\n"
                "  br i1 %23, label %3, label %8\n\n; <label>:8\n  %25 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n" + store("%25") + "  ret void\n")
        self.assertEqual(written(program(body.replace("HERE", "")), lanes=8)[0], [8] * 8)
        for here in ("  %7 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n", WAIT):
            with self.assertRaisesRegex(Unknown, "way out"):
                program(body.replace("HERE", here))
        view = f"  %7 = call {HANDLE} @dx.op.createHandleFromHeap(i32 218, i32 NUMBER, i1 false, i1 MARK)\n"
        for number, mark, refused in (("%20", "false", True), ("%20", "true", False), ("5", "false", False)):
            made = lambda: program(body.replace("HERE", view.replace("NUMBER", number).replace("MARK", mark)))
            if refused:
                with self.assertRaisesRegex(Unknown, "way out"):
                    made()
            else:
                made()

    def test_a_view_asked_for_by_number_holds_nobody(self):
        # Without the mark the lanes have to ask for the same one, but they do not wait for each other there.
        body = (THREAD + OUT + PLACE.format(4, "%1") + "  store i32 %1, i32 addrspace(3)* %4, align 4\n  %9 = and i32 %1, 0\n" + f"  %3 = call {HANDLE} @dx.op.createHandleFromHeap(i32 218, i32 %9, i1 false, i1 false)\n"
                "  %5 = xor i32 %1, 7\n" + PLACE.format(6, "%5") + "  %7 = load i32, i32 addrspace(3)* %6, align 4\n" + store("%7") + "  ret void\n")
        with self.assertRaisesRegex(Broken, "group's memory|nobody defined"):
            written(program(body, shared=SHARED), lanes=8)

    def test_a_way_out_that_ends_the_program_keeps_nobody_apart(self):
        # Each lane goes as many rounds as its number; past 4096 the program would end. Behind the loop all count together, whether lanes 0 and 1 went in or not.
        body = (THREAD + OUT + "  %3 = icmp ult i32 %1, FEW\n  br i1 %3, label %10, label %4\n\n; <label>:4\n  %5 = phi i32 [ 0, %0 ], [ %6, %8 ]\n  %6 = add i32 %5, 1\n"
                "  %7 = icmp ult i32 %6, %1\n  br i1 %7, label %8, label %10\n\n; <label>:8\n  %9 = icmp ult i32 %6, 4096\n  br i1 %9, label %4, label %20\n\n; <label>:10\n"
                "  %11 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n" + store("%11") + "  ret void\n\n; <label>:20\n  ret void\n")
        inside = body.replace("  %3 = icmp ult i32 %1, FEW\n  br i1 %3, label %10, label %4\n", "  br label %4\n")
        for made in (program(body.replace("FEW", "2")), program(inside)):
            for how in ({}, {"dice": random.Random(4)}):
                self.assertEqual(written(made, lanes=8, **how)[0], [8] * 8)

    def test_a_place_lanes_reach_without_the_loop_is_everybodys(self):
        # Two ways out with something of their own on one of them, and lanes that go round the loop come to the same place before the ways out meet.
        body = (THREAD + OUT + "  %3 = icmp ult i32 %1, 4\n  br i1 %3, label %6, label %4\n\n; <label>:4\n  %5 = phi i32 [ 0, %0 ], [ %7, %8 ]\n  %7 = add i32 %5, 1\n"
                "  %9 = icmp eq i32 %7, %1\n  br i1 %9, label %6, label %8\n\n; <label>:8\n  %10 = icmp ult i32 %7, 6\n  br i1 %10, label %4, label %11\n\n; <label>:6\n"
                "  %12 = call i32 @dx.op.waveActiveOp.i32(i32 119, i32 1, i8 0, i8 1)\n  br label %11\n\n; <label>:11\n  %13 = phi i32 [ %12, %6 ], [ 0, %8 ]\n" + store("%13") + "  ret void\n")
        # (Lanes 4, 5 and 6 leave in three rounds, lane 7 by the other way.)
        self.assertEqual(written(program(body), lanes=8)[0], [7] * 7 + [0])

    def test_reads_and_writes_outside_are_counted_apart(self):
        made = program(THREAD + OUT + bound("%3", READ, 0) + f"  %4 = call %dx.types.ResRet.i32 @dx.op.bufferLoad.i32(i32 68, {HANDLE} %3, i32 %1, i32 undef)\n  %5 = extractvalue %dx.types.ResRet.i32 %4, 0\n" + store("%5") + "  ret void\n")
        source, there = Words([1] * 6), Words([0] * 5)
        dispatch(made, range(1), {(READ, 2, 0): source, (WRITTEN, 2, 0): there})
        self.assertEqual((source.outside, source.lost, there.outside, there.lost), (2, 0, 0, 3))


if __name__ == "__main__":
    unittest.main()
