"""Runs a finished compute program on the processor, thread by thread, with waves of any size and the threads in any order.

For programs no card at hand can be asked about: Windows' software card has waves of 4 lanes and refuses each program that
demands 32. Two forms of a program run on the same memory, and what each has written is compared by whoever calls this.

    program = read(disassembled("a.dxil", dxc))
    memory = {(CONSTANTS, 0, 0): Words([...]), (READ, 2, 0): Words([...], raw=True), (WRITTEN, 2, 0): Words([0] * 64)}
    dispatch(program, range(4), memory)                                 # one group after the other, the threads in order
    dispatch(program, range(4), memory, lanes=8, dice=random.Random(1)) # several groups at once, in an order of chance

What it does not do as a card does, so what it cannot find:
- Memory between groups. A word that is written is there for everybody at once. On a card another group may see it later, or
  never without a wait. So a wait for memory that is missing BETWEEN groups is not found. One that is missing inside a group
  is, if the order of chance hits it.
- Every order. Threads take turns before each atomic operation, at waits and at wave operations, not between plain reads and
  writes, and which order comes is chance. Many runs without a difference are many orders tried, not a proof.
- Which lanes are together. A wave operation is done when all threads of the wave have stopped somewhere, by those that stand
  at the first such place of the program. That is so where lanes meet again as the source says; a driver may do it otherwise.
- Floats of a card. Each operation is rounded once to 32 bits. A card may round a `mad` twice and take very small numbers
  (below 1.2e-38) for nought; here they stay what they are. `fast` in the program changes nothing. Roots, powers, logarithms
  and angles are not there at all, for no two cards agree in them.
- Pictures. One level, one slice; a gather takes the four nearest places of a picture that is not repeated. No filter, no
  format: a word is kept as it was written.
- Time. It says nothing of what is faster.

What it does not know it refuses, with the line of the program (`Unknown`). Standard library only.
"""

import collections
import math
import re
import struct
import subprocess

READ, WRITTEN, CONSTANTS, SAMPLER = range(4)
WORD = 0xFFFFFFFF


class Unknown(Exception):
    """The program has something in it that is not done here."""


class Broken(Exception):
    """The program does what no card promises an outcome for."""


# --- Values: everything is its bits, a float too ---

def real(bits):
    return struct.unpack("<f", struct.pack("<I", bits & WORD))[0]


def bits(value):
    try:
        return struct.unpack("<I", struct.pack("<f", value))[0]
    except OverflowError:
        return 0x7F800000 if value > 0 else 0xFF800000


def signed(word):
    return word - (1 << 32) if word & 0x80000000 else word


def divided(a, b):
    a, b = real(a), real(b)
    if b == 0:
        return 0x7FC00000 if a == 0 or a != a else bits(math.copysign(math.inf, a) * math.copysign(1, b))
    return bits(a / b)


def whole(word):
    """A float as a whole number without sign, held to what 32 bits have."""
    value = real(word)
    return 0 if value != value or value <= 0 else WORD if value >= 4294967296.0 else int(value)


def lowest(word):
    return WORD if word == 0 else (word & -word).bit_length() - 1


def highest(word):
    """Counted from the top, as the operation gives it."""
    return WORD if word == 0 else 32 - word.bit_length()


def larger(a, b):
    a, b = real(a), real(b)
    return bits(b if a != a else a if b != b else max(a, b))


def smaller(a, b):
    a, b = real(a), real(b)
    return bits(b if a != a else a if b != b else min(a, b))


# --- Memory ---

ATOMIC = [
    lambda old, new: old + new & WORD, lambda old, new: old & new, lambda old, new: old | new, lambda old, new: old ^ new,
    lambda old, new: min(signed(old), signed(new)) & WORD, lambda old, new: max(signed(old), signed(new)) & WORD,
    min, max, lambda old, new: new,
]


class Words:
    """A buffer. `raw`: it is asked for by the byte. Outside it reads nought and keeps nothing; `lost` counts how often."""

    def __init__(self, words, raw=False):
        self.words, self.raw, self.lost = list(words), raw, 0

    def like(self):
        """Another of the same content."""
        other = object.__new__(type(self))
        other.__dict__.update(self.__dict__, words=list(self.words), lost=0)
        return other

    def place(self, a, _b=0):
        return a >> 2 if self.raw else a

    def get(self, at):
        if 0 <= at < len(self.words):
            return self.words[at]
        self.lost += 1
        return 0

    def set(self, at, word):
        if 0 <= at < len(self.words):
            self.words[at] = word & WORD
        else:
            self.lost += 1

    def atomic(self, at, operation, word):
        if not 0 <= at < len(self.words):
            self.lost += 1
            return 0
        old = self.words[at]
        self.words[at] = ATOMIC[operation](old, word)
        return old


class Picture(Words):
    """`channels` words a place."""

    def __init__(self, width, height, words, channels=1):
        super().__init__(words)
        self.width, self.height, self.channels = width, height, channels

    def place(self, a, b=0):
        return (b * self.width + a) * self.channels if a < self.width and b < self.height else -1

    def gather(self, u, v, channel):
        x, y = math.floor(real(u) * self.width - 0.5), math.floor(real(v) * self.height - 0.5)

        def at(x, y):
            x, y = min(max(x, 0), self.width - 1), min(max(y, 0), self.height - 1)
            return self.words[(y * self.width + x) * self.channels + channel]

        return at(x, y + 1), at(x + 1, y + 1), at(x + 1, y), at(x, y), 1


# --- The program ---

Program = collections.namedtuple("Program", "run threads lanes shared source")

BINARY = {
    "add": "({0}+{1})&{mask}", "sub": "({0}-{1})&{mask}", "mul": "({0}*{1})&{mask}", "and": "{0}&{1}", "or": "{0}|{1}",
    "xor": "{0}^{1}", "shl": "({0}<<({1}&{top}))&{mask}", "lshr": "{0}>>({1}&{top})", "ashr": "(signed({0})>>({1}&{top}))&{mask}",
    "udiv": "({0}//{1} if {1} else {mask})", "urem": "({0}%{1} if {1} else {mask})",
    "fadd": "bits(real({0})+real({1}))", "fsub": "bits(real({0})-real({1}))", "fmul": "bits(real({0})*real({1}))",
    "fdiv": "divided({0},{1})",
}
WHOLE = {"eq": "{0}=={1}", "ne": "{0}!={1}", "gt": "{0}>{1}", "ge": "{0}>={1}", "lt": "{0}<{1}", "le": "{0}<={1}"}
FLOATS = {
    "oeq": "{0}=={1}", "ogt": "{0}>{1}", "oge": "{0}>={1}", "olt": "{0}<{1}", "ole": "{0}<={1}", "une": "{0}!={1}",
    "ult": "not {0}>={1}", "ule": "not {0}>{1}", "ugt": "not {0}<={1}", "uge": "not {0}<{1}",
    "one": "({0}<{1} or {0}>{1})", "ueq": "not ({0}<{1} or {0}>{1})", "ord": "({0}=={0} and {1}=={1})", "uno": "({0}!={0} or {1}!={1})",
}
SHARED_ATOMIC = {"add": "o+{0}&WORD", "or": "o|{0}", "and": "o&{0}", "xor": "o^{0}", "umax": "max(o,{0})", "umin": "min(o,{0})", "xchg": "{0}"}
# By the number of the operation: `binary`, `unary`, `unaryBits`, `tertiary` stand for several.
NUMBERED = {
    30: "int(format({0},'032b')[::-1],2)", 31: "bin({0}).count('1')", 32: "lowest({0})", 33: "highest({0})",
    35: "larger({0},{1})", 36: "smaller({0},{1})", 37: "max(signed({0}),signed({1}))&WORD", 38: "min(signed({0}),signed({1}))&WORD",
    39: "max({0},{1})", 40: "min({0},{1})", 46: "bits(real({0})*real({1})+real({2}))",
    48: "(signed({0})*signed({1})+signed({2}))&WORD", 49: "({0}*{1}+{2})&WORD",
}
SIMPLE = {
    "groupId": "group[{0}]", "threadId": "me[4+{0}]", "threadIdInGroup": "me[{0}]", "flattenedThreadIdInGroup": "me[3]",
    "waveGetLaneIndex": "lane", "waveGetLaneCount": "lanes", "bufferLoad": "(memory[{0}].get({1}),0,0,0x3f800000,1)",
    "createHandleFromHeap": "('heap',{0})", "textureGather": "memory[{0}].gather({2},{3},{8})",
}
NAME = r'@("[^"]+"|[\w.$?]+)'


def disassembled(path, dxc="dxc.exe"):
    """The program as dxc writes it out."""
    said = subprocess.run([dxc, "-dumpbin", path], capture_output=True, text=True, errors="replace", stdin=subprocess.DEVNULL)
    if said.returncode or "define void @main" not in said.stdout:
        raise Unknown(f"{path}: {said.stderr.strip()[:200] or 'no program in it'}")
    return said.stdout


def parts(text):
    """What stands between the commas, brackets kept whole."""
    deep, made, out = 0, "", []
    for c in text:
        deep += c in "({["
        deep -= c in ")}]"
        if c == "," and deep == 0:
            out.append(made.strip())
            made = ""
        else:
            made += c
    return [*out, made.strip()]


def value(text, kind="i32"):
    text = text.strip()
    if text.startswith("%"):
        return "v" + text[1:].replace(".", "_")
    if text in ("true", "false"):
        return str(int(text == "true"))
    if text in ("undef", "zeroinitializer", "null"):
        return "0"
    if kind == "float":
        return str(bits(struct.unpack("<d", struct.pack("<Q", int(text, 16)))[0] if text.startswith("0x") else float(text)))
    return str(int(text) & ((1 << 64) - 1 if kind == "i64" else WORD))


def argument(text):
    kind, what = text.rsplit(" ", 1)
    return value(what, kind)


def shared_place(text):
    found = re.search(r"getelementptr (?:inbounds )?\(?\[\d+ x \w+\], \[\d+ x \w+\] addrspace\(3\)\* " + NAME + r", i32 0, i32 (%?\w+)", text)
    if found:
        return f"({found[1].strip(chr(34))!r},{value(found[2])})"
    found = re.search(r"addrspace\(3\)\* " + NAME, text)
    if found:
        return f"({found[1].strip(chr(34))!r},0)"
    return value(re.search(r"\* (%\w+)", text)[1])


def called(to, line, at):
    """A call of one of the card's operations, as lines of Python."""
    found = re.search(r"@dx\.op\.(\w+)[\w.]*\((.*)\)$", line)
    name, rest = found[1], parts(found[2])
    number, rest = int(rest[0].split()[-1]), rest[1:]
    arg = [argument(a) if not a.startswith("%dx.types.ResBind") and not a.startswith("%dx.types.ResourceP") else "0" for a in rest]
    if name == "createHandleFromBinding":
        found = [int(n) for n in re.findall(r"i\d+ (\d+)", rest[0])] or [0, 0, 0, 0]
        return [f"{to}=({found[3]},{found[2]},{arg[1]})"]
    if name == "annotateHandle":
        return [f"{to}={arg[0]}"]
    if name in SIMPLE:
        return [f"{to}={SIMPLE[name].format(*arg)}"]
    if name in ("binary", "unary", "unaryBits", "tertiary") and number in NUMBERED:
        return [f"{to}={NUMBERED[number].format(*arg)}"]
    if name == "cbufferLoadLegacy":
        return [f"m=memory[{arg[0]}]; q=4*{arg[1]}; {to}=(m.get(q),m.get(q+1),m.get(q+2),m.get(q+3))"]
    if name == "bufferStore":
        return [f"memory[{arg[0]}].set({arg[1]},{arg[3]})"]
    if name == "rawBufferLoad":
        return [f"m=memory[{arg[0]}]; q={arg[1]}>>2; {to}=(" + "".join(f"m.get(q+{i}) if {arg[3]}&{1 << i} else 0," for i in range(4)) + "1)"]
    if name == "rawBufferStore":
        return [f"m=memory[{arg[0]}]; q={arg[1]}>>2"] + [f"if {arg[7]}&{1 << i}: m.set(q+{i},{arg[3 + i]})" for i in range(4)]
    if name == "textureStore":
        return [f"m=memory[{arg[0]}]; m.set(m.place({arg[1]},{arg[2]}),{arg[4]})"]
    if name == "atomicBinOp":
        return ["yield ('turn',)", f"m=memory[{arg[0]}]; {to}=m.atomic(m.place({arg[2]},{arg[3]}),{arg[1]},{arg[5]})"]
    if name == "barrier":
        return [f"yield ('wait',{at})"]
    if name.startswith("wave"):
        return [f"{to}=yield ('wave',{at},{name!r},({''.join(a + ',' for a in arg)}))"]
    raise Unknown(line)


def lines_of(to, line, at):
    """One instruction that does not end its block, as lines of Python."""
    name = line.split(" ", 1)[0]
    if " @dx.op." in line and "call " in line:
        return called(to, line, at)
    if name in BINARY:
        found = re.match(r"\w+ (?:(?:fast|nnan|ninf|nsz|arcp|nsw|nuw|exact) )*(\S+) (.*)", line)
        a, b = parts(found[2])
        size = 32 if found[1] == "float" else int(found[1][1:])
        return [f"{to}=" + BINARY[name].format(value(a, found[1]), value(b, found[1]), mask=(1 << size) - 1, top=size - 1)]
    if name in ("icmp", "fcmp"):
        found = re.match(r"\w+ (?:fast )?(\w+) (\S+) (.*)", line)
        both = [value(a, found[2]) for a in parts(found[3])]
        if name == "fcmp":
            return [f"{to}=int({FLOATS[found[1]].format(*(f'real({a})' for a in both))})"]
        how = found[1] if found[1] in WHOLE else found[1][1:]
        return [f"{to}=int({WHOLE[how].format(*(f'signed({a})' if found[1] in ('sgt', 'sge', 'slt', 'sle') else a for a in both))})"]
    if name == "select":
        which, a, b = (argument(a) for a in parts(line[7:]))
        return [f"{to}={a} if {which} else {b}"]
    found = re.match(r"(\w+) (\S+) (\S+) to (\S+)", line)
    if found and name in ("zext", "bitcast"):
        return [f"{to}={value(found[3], found[2])}"]
    if found and name == "sext":
        return [f"{to}=({value(found[3])}^{1 << int(found[2][1:]) - 1})-{1 << int(found[2][1:]) - 1}&{(1 << int(found[4][1:])) - 1}"]
    if found and name == "trunc":
        return [f"{to}={value(found[3], found[2])}&{(1 << int(found[4][1:])) - 1}"]
    if found and name == "uitofp":
        return [f"{to}=bits({value(found[3])})"]
    if found and name == "sitofp":
        return [f"{to}=bits(signed({value(found[3])}))"]
    if found and name == "fptoui":
        return [f"{to}=whole({value(found[3], 'float')})"]
    if name == "extractvalue":
        found = re.match(r"extractvalue \S+ (\S+), (\d+)", line)
        return [f"{to}={value(found[1])}[{found[2]}]"]
    if name == "getelementptr":
        return [f"{to}={shared_place(line)}"]
    if name == "load":
        return [f"q={shared_place(line)}; {to}=shared[q[0]][q[1]]"]
    if name == "store":
        found = re.match(r"store (\S+) (\S+), (.*)", line)
        return [f"q={shared_place(found[3])}; shared[q[0]][q[1]]={value(found[2], found[1])}"]
    if name == "atomicrmw":
        found = re.match(r"atomicrmw (\w+) (.*), i32 (\S+) seq_cst", line)
        if found and found[1] in SHARED_ATOMIC:
            new = SHARED_ATOMIC[found[1]].format(value(found[3]))
            return ["yield ('turn',)", f"q={shared_place(found[2])}; o=shared[q[0]][q[1]]; shared[q[0]][q[1]]={new}; {to}=o"]
    raise Unknown(line)


def read(text):
    """The program dxc wrote out, ready to run: a Python generator for a thread, that stops wherever threads have to do with each other."""
    shared = {n.strip('"'): int(many or 1) for n, many in re.findall("(?m)^" + NAME + r" = [^\n]*addrspace\(3\) global (?:\[(\d+) x )?(?:i32|float)\b", text)}

    def asked(tag):
        found = re.search(r"i32 " + tag + r", (![0-9]+)", text)
        return [int(n) for n in re.findall(r"i32 (\d+)", re.search(re.escape(found[1]) + r" = !\{(.*)\}", text)[1])] if found else None

    blocks, block = {"0": []}, "0"
    body = text[text.index("define void @main"):]
    for at, line in enumerate(body[body.index("{\n") + 2:body.index("\n}")].split("\n")):
        found = re.match(r"; <label>:(\d+)|(\d+):", line)
        if found:
            block = found[1] or found[2]
            blocks[block] = []
            continue
        line = re.sub(r", !\w[\w.]* !\d+", "", re.sub(r"\s+;[^\n]*$", "", line)).strip()
        if line and not line.startswith(";"):
            blocks[block].append((at, line))
    order, joins = {b: i for i, b in enumerate(blocks)}, {}
    for b, lines in blocks.items():
        for _, line in lines:
            found = re.match(r"(%\S+) = phi (\S+) (.*)", line)
            for what, before in re.findall(r"\[ ([^,]+), %(\S+) \]", found[3]) if found else ():
                joins.setdefault((before, b), []).append((value(found[1]), value(what, found[2])))

    def go(before, to):
        pairs = joins.get((before, to), [])
        return (",".join(a for a, _ in pairs) + "=" + ",".join(b for _, b in pairs) + "; " if pairs else "") + f"block={order[to]}"

    # (The `yield` nobody comes to: a program in which threads never meet is a generator as well.)
    out = ["def run(me,group,lane,lanes,memory,shared):", " if 0: yield", " block=0", " while True:"]
    for b, lines in blocks.items():
        out.append(f"  {'if' if b == '0' else 'elif'} block=={order[b]}:")
        for at, line in lines:
            found = re.match(r"(%\S+) = (.*)", line)
            to, line = (value(found[1]), found[2]) if found else ("_", line)
            line = line.removeprefix("tail ")
            if line.startswith("phi "):
                continue
            if line.startswith("ret "):
                made = ["return"]
            elif line.startswith("br label"):
                made = [go(b, line.rsplit("%", 1)[1])]
            elif line.startswith("br "):
                found = re.match(r"br i1 (\S+), label %(\S+), label %(\S+)", line)
                made = [f"if {value(found[1])}: {go(b, found[2])}", f"else: {go(b, found[3])}"]
            else:
                made = lines_of(to, line, at)
            out += ["   " + m for m in made]
    source, space = "\n".join(out), dict(globals())
    exec(compile(source, "the program", "exec"), space)
    waves = asked("11") or asked("23")
    return Program(space["run"], asked("4"), waves[0] if waves else 0, shared, source)


# --- Running it ---

def by_wave(name, brought):
    """What a wave operation gives each lane. `brought`: lane -> what it came with."""
    lanes = sorted(brought)
    first = lanes[0]
    given = [brought[n][0] if brought[n] else 0 for n in lanes]
    all_get = lambda what: dict.fromkeys(lanes, what)
    if name == "waveIsFirstLane":
        return {n: int(n == first) for n in lanes}
    if name == "waveReadLaneFirst":
        return all_get(given[0])
    if name == "waveReadLaneAt":
        for n in lanes:
            if brought[n][1] not in brought:
                raise Broken(f"lane {brought[n][1]} is read and is not there: {lanes}")
        return {n: brought[brought[n][1]][0] for n in lanes}
    if name == "waveAnyTrue":
        return all_get(int(any(given)))
    if name == "waveAllTrue":
        return all_get(int(all(given)))
    if name == "waveActiveAllEqual":
        return all_get(int(len(set(given)) == 1))
    if name == "waveAllOp":
        return all_get(sum(given))
    if name == "waveActiveBallot":
        mask = sum(1 << n for n in lanes if brought[n][0])
        return all_get(tuple(mask >> 32 * i & WORD for i in range(4)))
    if name == "waveMatch":
        masks = collections.Counter()
        for n in lanes:
            masks[brought[n][0]] += 1 << n
        return {n: tuple(masks[brought[n][0]] >> 32 * i & WORD for i in range(4)) for n in lanes}
    if name == "waveMultiPrefixBitCount":
        on = sum(1 << n for n in lanes if brought[n][0])
        return {n: (sum(m << 32 * i for i, m in enumerate(brought[n][1:5])) & on & (1 << n) - 1).bit_count() for n in lanes}
    if name == "wavePrefixOp" and len(brought[first]) == 1:
        kind, sign = 0, 1
    elif name in ("waveActiveOp", "wavePrefixOp"):
        kind, sign = brought[first][1:3]
    elif name == "waveActiveBit":
        kind, sign = brought[first][1] + 10, 1
    else:
        raise Unknown(name)
    key = signed if sign == 0 else int
    how = {0: ATOMIC[0], 2: lambda a, b: min(a, b, key=key), 3: lambda a, b: max(a, b, key=key), 10: ATOMIC[1], 11: ATOMIC[2], 12: ATOMIC[3]}
    if kind not in how or (name == "wavePrefixOp" and kind != 0):
        raise Unknown(f"{name} of kind {kind}")
    so_far, before = None, {}
    for n in lanes:
        before[n] = so_far or 0
        so_far = brought[n][0] if so_far is None else how[kind](so_far, brought[n][0])
    return before if name == "wavePrefixOp" else all_get(so_far)


class Thread:
    __slots__ = ("run", "state", "at", "answer")

    def __init__(self, run):
        self.run, self.state, self.at, self.answer = run, "turn", None, None

    def step(self):
        """On to the next place where threads have to do with each other."""
        try:
            self.at = self.run.send(self.answer)
            self.state = self.at[0]
        except StopIteration:
            self.state = "end"
        except IndexError:
            raise Broken("a thread goes past the end of the group's memory") from None
        self.answer = None


class Group:
    def __init__(self, program, group, memory, lanes, dice):
        x, y, z = program.threads
        many, self.lanes, self.waits = x * y * z, lanes, 0
        # (What nobody has written is no nought.)
        shared = {name: [0xDEADBEEF] * size for name, size in program.shared.items()}
        numbers = dice.sample(range(many), many) if dice else range(many)
        self.threads = []
        for place, n in enumerate(numbers):
            i, j, k = n % x, n // x % y, n // (x * y)
            me = (i, j, k, n, group[0] * x + i, group[1] * y + j, group[2] * z + k)
            self.threads.append(Thread(program.run(me, group, place % lanes, lanes, memory, shared)))

    def meet(self):
        """Wave operations every thread of the wave has come to, and the wait all threads of the group have come to."""
        for start in range(0, len(self.threads), self.lanes):
            wave = self.threads[start:start + self.lanes]
            if any(t.state == "turn" for t in wave):
                continue
            there = {n: t for n, t in enumerate(wave) if t.state == "wave"}
            if there:
                first = min(t.at[1] for t in there.values())
                there = {n: t for n, t in there.items() if t.at[1] == first}
                given = by_wave(next(iter(there.values())).at[2], {n: t.at[3] for n, t in there.items()})
                for n, t in there.items():
                    t.state, t.answer = "turn", given[n]
        waiting = [t for t in self.threads if t.state == "wait"]
        if waiting and all(t.state in ("wait", "end") for t in self.threads):
            if len(waiting) != len(self.threads) or len({t.at[1] for t in waiting}) != 1:
                raise Broken(f"{len(waiting)} of {len(self.threads)} threads come to a wait, or not all to the same")
            self.waits += 1
            for t in waiting:
                t.state = "turn"

    def over(self):
        return all(t.state == "end" for t in self.threads)


def dispatch(program, groups, memory, lanes=None, dice=None, at_once=6):
    """Runs `groups` (numbers along x, or x, y, z). `memory`: (kind, space, register) or ("heap", number) -> `Words` or `Picture`; it is written in place.

    Without `dice` one group after the other and its threads in order. With it (a `random.Random`) up to `at_once` groups at a
    time, the threads in any order, and which of them are a wave is chance too. Returns how often a group waited, at the most."""
    lanes = lanes or program.lanes or 32
    if program.lanes and lanes != program.lanes:
        raise Broken(f"the program demands waves of {program.lanes}, not {lanes}")
    todo = [g if isinstance(g, tuple) else (g, 0, 0) for g in groups]
    if dice:
        dice.shuffle(todo)
    live, waits = [], 0
    while todo or live:
        while todo and len(live) < (at_once if dice else 1):
            live.append(Group(program, todo.pop(0), memory, lanes, dice))
        group = dice.choice(live) if dice else live[0]
        ready = [t for t in group.threads if t.state == "turn"]
        for t in dice.sample(ready, min(len(ready), dice.choice((1, 4, 16, 64)))) if dice else ready:
            t.step()
            while not dice and t.state == "turn":
                t.step()
        group.meet()
        if group.over():
            waits = max(waits, group.waits)
            live.remove(group)
        elif all(t.state != "turn" for t in group.threads):
            raise Broken("no thread of the group can go on")
    return waits
