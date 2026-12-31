"""The pack's own programs beside our shorter ones on the processor: every word they write (see shader_run.py for what that cannot find).

    python -I tools/shader-run/compare_shorter.py <render.pack> <dxc.exe> [hash] [-D...]

For three programs the software card refuses. It wants the pack of a PC that has the game (one for NVIDIA's cards, waves of 32). Ours is compiled from
`shaders/shorter` as build.rs does it; `-D...` goes to the compiler. What a program's words mean is said in its source there.

Each runs twice on the same memory. In order, one group after the other: every word is to be the same. Then with groups, threads and waves (of 4 to 128
lanes) in an order of chance: where the game's own order is luck, in the lists and in who gets which place of them, what is compared is what holds in any.
"""

import collections
import os
import random
import struct
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from shader_run import CONSTANTS, READ, WORD, WRITTEN, Picture, Words, bits, disassembled, dispatch, read  # noqa: E402

SHORTER = os.path.join(HERE, "..", "..", "native", "crates", "leonida-native-pc", "shaders", "shorter")
WAVES = (4, 8, 16, 32, 64, 128)
UNTOUCHED = 0x77777777


def own(pack, program):
    """The compute program's code in the pack: rows of 56 bytes behind a head of 16."""
    with open(pack, "rb") as f:
        head = f.read(16)
        for _ in range(struct.unpack_from("<I", head, 8)[0]):
            row = f.read(56)
            found, stage, form, _, size, at = struct.unpack_from("<QBBHIQ", row)
            if (found, stage, form) == (program, 3, 0):
                f.seek(at + struct.unpack_from("<I", row, 48)[0])
                return f.read(size)
    raise SystemExit(f"{program:016x} is not in {pack}")


def both(pack, dxc, program, more):
    with tempfile.TemporaryDirectory() as folder:
        theirs, ours = os.path.join(folder, "theirs.dxil"), os.path.join(folder, "ours.dxil")
        with open(theirs, "wb") as f:
            f.write(own(pack, program))
        source = os.path.join(SHORTER, f"{program:016x}.compute.hlsl")
        subprocess.run([dxc, "-T", "cs_6_6", "-E", "main", "-HV", "2021", "-O3", *more, "-Fo", ours, source], check=True, stdin=subprocess.DEVNULL)
        return read(disassembled(theirs, dxc)), read(disassembled(ours, dxc))


def twin(memory):
    return {at: what.like() for at, what in memory.items()}


LOOKED_ELSEWHERE = collections.Counter()


def differ(a, b, what=lambda at, entries: entries):
    """Where the two have written something else, all channels of each entry, or have lost another number of writes outside."""
    for at in a:
        LOOKED_ELSEWHERE[at] += a[at].outside != b[at].outside
    return [at for at in a if what(at, a[at].entries()) != what(at, b[at].entries()) or a[at].lost != b[at].lost]


def four(entries, before):
    """A typed buffer with all four channels a program can write, whatever the game's has."""
    return Words([before] * entries * 4, channels=4)


def shifts(dice, places):
    """Raw views begin up to three words behind a multiple of 16 bytes; the bits nobody looks at are anything."""
    return dice.getrandbits(32) & ~sum(3 << p for p in places) | sum(dice.randrange(4) << p for p in places)


# --- 8dd8d739047fe557: the calls for what rays have hit ---

HIT = [0, 0, 0, 0, 1, 2, 31, 32, 33, 63, 64, 65, 500, 5000, 40000]
AT_THE_END = [0, 1, 31, 32, 33, 0x7FFFFFFF, 0x80000000, WORD, 0xFFFFFFE0, 0xFFFFFFE1]


def hits(dice, rays, materials=64, calls=40, by=32, two=1, first=0, kinds=39, old=(0,), end=64, lists=4000):
    count = lambda: [rays(dice) for _ in range(end)]
    calls_before = lambda: Words([dice.choice(old) for _ in range(8260)], raw=True)
    return {
        (CONSTANTS, 0, 0): Words([dice.getrandbits(32) for _ in range(6)] + [calls, by, two, materials, first, shifts(dice, (24, 26, 28, 30))]),
        (READ, 2, 0): Words([dice.getrandbits(22) | dice.randint(0, kinds) << 22 for _ in range(end * 29 + 8)], raw=True),
        (READ, 2, 1): Words(count()), (READ, 2, 2): Words(count()),
        (WRITTEN, 2, 0): Words([dice.randrange(100000) for _ in range(8)], raw=True), (WRITTEN, 2, 1): calls_before(), (WRITTEN, 2, 2): calls_before(),
        **{(WRITTEN, 2, u): four(n, UNTOUCHED) for u, n in ((3, lists), (4, end), (5, end), (6, lists))},
    }


def places_are_apart(memory, after, materials, calls):
    """Each ray has a place of its own: the materials' stretches lie end to end from where the counter stood. And each call has its materials."""
    wrong, counter = [], (memory[CONSTANTS, 0, 0].words[11] >> 28) & 3
    for source, begins, at in ((2, 5, counter), (1, 4, counter + 1)):
        rays, place = memory[READ, 2, source].words, [entry[0] for entry in after[WRITTEN, 2, begins].entries()]
        next_one = start = memory[WRITTEN, 2, 0].words[at]
        for m in sorted((m for m in range(materials) if rays[m]), key=lambda m: place[m]):
            if place[m] != next_one:
                wrong.append((WRITTEN, 2, begins))
                break
            next_one += rays[m]
        if any(not start <= place[m] <= start + sum(rays[:materials]) for m in range(materials)):
            wrong.append((WRITTEN, 2, begins))
    return wrong


def compare_hits(theirs, ours, dice):
    few, any_number = (lambda d: d.choice(HIT)), (lambda d: d.choice(AT_THE_END) if d.random() < 0.3 else d.getrandbits(32))
    great = {"materials": 16385, "end": 16448, "lists": 23 * 16385, "calls": 22, "kinds": 19}
    cases = [{}, {"two": 0}, {"rays": lambda d: 0}, {"old": (0, 1, 7, 200, 5000, 0x7FFFFFFF, WORD)}, {"rays": any_number}, {"kinds": 1023, "materials": 50}, {"materials": 0}, {"materials": 1}, {"materials": 2},
             {"calls": 0}, {"calls": 1}, *({"by": by, "rays": any_number} for by in (0, 1, 3, 1 << 31, 0xFFFFFFFB)), {**great, "first": 255}, {**great, "first": 256}]
    wrong = []
    for case in cases:
        for _ in range(2 if "first" in case else 10):
            a = hits(dice, **{"rays": few, **case})
            b = twin(a)
            dispatch(theirs, range(1), a)
            dispatch(ours, range(1), b, lanes=32)
            wrong += [(case, at) for at in differ(a, b)[:1]]
    for lanes in WAVES * 2:
        materials = dice.choice((700, 703, 704, 705))
        start = hits(dice, lambda d: d.choice(HIT + [0] * 40), materials=materials, calls=62, kinds=59, end=768, lists=62 * materials)
        a, b = twin(start), twin(start)
        dispatch(theirs, range(12), a, dice=dice)
        dispatch(ours, range(12), b, lanes=lanes, dice=dice)
        by_call = lambda at, entries: [sorted(entries[n:n + materials]) for n in range(0, len(entries), materials)] if at in ((WRITTEN, 2, 3), (WRITTEN, 2, 6)) else None if at in ((WRITTEN, 2, 4), (WRITTEN, 2, 5)) else entries
        # (Where the rays begin is luck, but not that all four channels say the same.)
        wrong += [(f"waves of {lanes}", at) for at in ((WRITTEN, 2, 4), (WRITTEN, 2, 5)) for x in (a, b) if any(len(set(entry)) != 1 for entry in x[at].entries())]
        wrong += [(f"waves of {lanes}", at) for at in differ(a, b, by_call) + places_are_apart(start, a, materials, 62) + places_are_apart(start, b, materials, 62)]
    return wrong


# --- b1317a69b11072be: a list sorted by the upper eight bits ---

def compare_sorting(theirs, ours, dice):
    few = (0, 1, 2, 5, 6, 40, 255)
    kinds = {"any": lambda: dice.getrandbits(32), "few": lambda: dice.choice(few) << 24 | dice.getrandbits(18), "one": lambda: 255 << 24 | dice.getrandbits(24)}
    wrong = []
    for many in (0, 1, 31, 32, 33, 255, 256, 257, 1023, 1024, 1025, 5000, 8191, 8192, 8193, 16385, 34400, 1048832):
        for name, kind in kinds.items():
            # (The last: more than 2^20 by a whole round are not sorted at all. Between the two some threads of the game's go and the others wait for them.)
            source = [kind() for _ in range(min(many, 40000))]
            start = {(CONSTANTS, 0, 0): Words([9] * 6 + [3, 9, 9, 9, 0, 9]), (READ, 2, 0): Words(source), (WRITTEN, 2, 0): four(len(source) + 300, UNTOUCHED), (WRITTEN, 2, 1): Words([5, 6, 7, many, 8])}
            begins = [sum(v >> 24 < k for v in source) for k in range(257)] if many == len(source) else [0, 0]
            stretches = lambda at, entries: ([sorted(entries[p:q]) for p, q in zip(begins, begins[1:])], entries[begins[-1]:]) if at == (WRITTEN, 2, 0) else entries
            a = twin(start)
            dispatch(theirs, range(1), a)
            for how in ({"lanes": 32}, {"lanes": dice.choice(WAVES), "dice": dice}):
                b = twin(start)
                dispatch(ours, range(1), b, **how)
                wrong += [((many, name), at) for at in differ(a, b, stretches)]
    return wrong


# --- 2cc4c197ee29e291: the tiles a later pass has to do ---

LISTS, MAPS, TABLE = (3, 5, 7, 9), (12, 13), 5 * 32 * 7


def tiles(dice, width, height, marks, kinds, whole=None, alone=0, limit=1 << 30, lists=9000):
    word, places = (lambda: dice.getrandbits(32)), width * height
    constants, words = [word() for _ in range(200)], [word() for _ in range(400)]
    constants[0], constants[12:16], constants[198] = bits(float(whole or width)), [bits(v) for v in (width, height, 1 / width, 1 / height)], limit
    for entry in LISTS + MAPS:
        words[(TABLE >> 5) + entry] = 900 + entry | dice.getrandbits(4) << 28
    picture = {0: [word() for _ in range(places * 4)], 1: [word() for _ in range(places * 4)]}
    picture[0][3::4], picture[1][1::4] = [kinds() for _ in range(places)], [marks() for _ in range(places)]
    counters = lambda n: Words([dice.randrange(100) * 4 for _ in range(n)], raw=True)
    return {
        (CONSTANTS, 0, 0): Words([word() for _ in range(5)] + [TABLE] + [word() for _ in range(3)] + [alone, shifts(dice, (24, 26, 28, 30)), word()]), (CONSTANTS, 1, 128): Words(constants),
        (READ, 1, 252): Words(words, raw=True), **{(READ, 2, t): Picture(width, height, p, 4) for t, p in picture.items()},
        (WRITTEN, 2, 0): counters(32), (WRITTEN, 2, 1): counters(40), (WRITTEN, 2, 2): counters(8), (WRITTEN, 2, 3): Picture(width, height, [7] * places * 4, 4), (WRITTEN, 2, 4): four(places + 300, 7),
        **{(WRITTEN, 2, u): four(lists, 7) for u in (5, 6)}, **{("heap", 900 + e): four(lists, 7) for e in LISTS},
        **{("heap", 900 + e): Picture(64, 64, [word() & word() & word() for _ in range(4096)], 1) for e in MAPS},
    }


def compare_tiles(theirs, ours, dice):
    alpha = lambda *of: lambda: bits((dice.choice(of) + 0.5) / 255.0)
    marked = lambda part: lambda: dice.choice((1, 2, 3, 8, 11, 0x80, 0xFB)) if dice.random() < part else dice.choice((0, 0, 4, 5, 6, 7, 12, 255))
    any_kind, plain = alpha(*range(256)), alpha(*(v for v in range(256) if v % 32 not in (2, 13)))
    cases = [(64, 32, lambda: 0, any_kind, {}), (64, 32, marked(0), any_kind, {}), (128, 64, marked(0.3), any_kind, {}), (128, 64, marked(0.004), any_kind, {"alone": 1}), (128, 64, marked(0.004), any_kind, {"limit": 700}),
             # (Few marks as well: with many, every bit of the maps is set in the end, whichever it should have been.)
             (300, 1100, marked(0.0003), plain, {"whole": 100}), (1300, 560, marked(0.0003), any_kind, {}), (300, 1100, marked(0.00003), any_kind, {}), (1300, 560, marked(0.00003), plain, {"whole": 100}),
             *((w, h, marked(0.003), kinds, {"whole": whole}) for w, h in ((128, 64), (101, 43)) for kinds in (any_kind, plain) for whole in (None, 9, 500))]
    in_any_order = lambda at, entries: sorted(entries) if at in ((WRITTEN, 2, 5), (WRITTEN, 2, 6)) or at[0] == "heap" and at[1] - 900 in LISTS else entries
    wrong = []
    for width, height, marks, kinds, more in cases:
        start = tiles(dice, width, height, marks, kinds, **more)
        groups = [(x, y, 0) for y in range((height + 15) // 16 + 1) for x in range((width + 15) // 16 + 1)]
        a = twin(start)
        dispatch(theirs, groups, a)
        for how in ({"lanes": 32}, {"lanes": dice.choice(WAVES), "dice": dice}):
            b = twin(start)
            dispatch(ours, groups, b, **how)
            wrong += [((width, height, more), at) for at in differ(a, b, in_any_order if "dice" in how else lambda at, entries: entries)]
    return wrong


COMPARED = {0x8DD8D739047FE557: compare_hits, 0xB1317A69B11072BE: compare_sorting, 0x2CC4C197EE29E291: compare_tiles}


def main():
    more = [a for a in sys.argv[1:] if a.startswith("-D")]
    pack, dxc, *only = (a for a in sys.argv[1:] if not a.startswith("-D"))
    red = 0
    for program, compare in COMPARED.items():
        if only and int(only[0], 16) != program:
            continue
        theirs, ours = both(pack, dxc, program, more)
        LOOKED_ELSEWHERE.clear()
        wrong = compare(theirs, ours, random.Random(1))
        if +LOOKED_ELSEWHERE:
            print(f"{program:016x}: reads another number of times outside, which need be no fault: {dict(+LOOKED_ELSEWHERE)}")
        print(f"{program:016x}: {'the same' if not wrong else f'{len(wrong)} DIFFER, the first {wrong[0]}'}", flush=True)
        red |= bool(wrong)
    return red


if __name__ == "__main__":
    sys.exit(main())
