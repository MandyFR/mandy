"""Runs a finished compute program on the processor, thread by thread, with waves of any size and the threads in any order.

For programs no card at hand can be asked about: Windows' software card has waves of 4 lanes and refuses each program that
demands 32. Two forms of a program run on the same memory, and what each has written is compared by whoever calls this.

    program = read(disassembled("a.dxil", dxc))
    memory = {(CONSTANTS, 0, 0): Words([...]), (READ, 2, 0): Words([...], raw=True), (WRITTEN, 2, 0): Words([0] * 64)}
    dispatch(program, range(4), memory)                                 # one group after the other, the threads in order
    dispatch(program, range(4), memory, lanes=8, dice=random.Random(1)) # several groups at once, in an order of chance

Where no card promises an outcome it does not judge but stops (`Broken`): a shift by as many places as a number has or more, a whole number divided by
nought, a value nobody defined, a place one thread reads and another writes, or both write differently, or one of them with an atomic operation, with no
wait between them that covers it (two that write the same are let be; a write of what another has read already is not), a lane that is read and is not there,
lanes of a wave that ask for different views and do not say so, a wait not every thread comes to, an address between two words, a loop without an end. What is not done here it refuses with the line of the
program (`Unknown`): numbers of 16 bits and floats of 64, sums of floats over a wave, records, slices, offsets. And it does not guess at what it was given: a view that is missing, a raw buffer for one of entries, a
buffer for a picture, channels nobody spoke of, one buffer in two places.

What a "the same" is worth: it holds for the memory the two were given, and says nothing of a branch that memory does not lead into. Both forms are read by
one table of what each instruction means; it was held against values worked out by hand and against Windows' software card (against_a_card.py), but a
mistake in it would make both wrong alike. A program that names no size of waves runs with 32 lanes where nobody says otherwise.

What it does not do as a card does, so what it cannot find:
- Memory between groups. What one group does to a place by atomic operations is there for the others at once. On a card they may see it later. (A plain
  read of what another group writes is told.)
- Every order. With `dice` threads take turns before each atomic operation, at waits and at wave operations, and which order comes is chance. (Between
  plain reads and writes no order matters: where one would, it is told.) Many runs without a difference are many orders tried, not a proof.
- Which lanes are together. A wave operation is done when all threads of the wave have stopped somewhere, by those at the first such place, in the same
  round of the same loops. Behind a loop all lanes are together again, whatever round they left it in. On one way out of several, before all
  ways meet (one that only ends the program does not count), it cannot be told, and is refused. All this is by the shape of the program; a driver may do it
  otherwise.
- Outside a buffer it reads nought and keeps nothing. How often is counted (`outside`, `lost`): whoever compares compares `lost` too.
- Floats of a card. Each operation is rounded once to 32 bits, a `mad` first to 53 and then to 24 places. A card may round a `mad` twice and take very
  small numbers (below 1.2e-38) for nought; here they stay what they are. And a whole number of 2^31 or more may become the float beside the nearest one. `fast` in the program changes nothing. Roots, powers, logarithms and angles are
  not there at all, for no two cards agree in them.
- Pictures. One level, one slice; a gather takes the four nearest places of a picture that is not repeated. No filter, no
  format: a buffer or picture has as many channels as it is given here, and a word is kept as it was written. What goes into a channel it has not is gone:
  whoever compares two forms gives each buffer and picture they write all the channels they write.
- Time. It says nothing of what is faster.

Standard library only.
"""

import collections
import functools
import math
import re
import struct
import subprocess

READ, WRITTEN, CONSTANTS, SAMPLER = range(4)
# What a view says it is: a buffer asked for by the byte, one of records.
RAW, RECORDS = 11, 12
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


def signed(word, size=32):
    return word - (1 << size) if word >> size - 1 & 1 else word


class Undefined:
    """What is left open. It may be handed on, not used."""

    def __init__(self, error, why):
        self.error, self.why = error, why

    def used(self, *_):
        raise self.error(self.why)

    for _name in ("add sub mul floordiv mod and or xor lshift rshift radd rsub rmul rfloordiv rmod rand ror rxor rlshift rrshift lt le gt ge eq ne bool int "
                  "index float getitem hash neg invert format").split():
        locals()[f"__{_name}__"] = used


UNDEFINED = Undefined(Broken, "a value nobody defined is used")
UNSAID = Undefined(Unknown, "a later channel is read: say how many channels it has")


def places(by, size):
    if by >= size:
        raise Broken(f"a number of {size} bits is moved by {by}")
    return by


def divisor(word):
    if word == 0:
        raise Broken("a whole number is divided by nought")
    return word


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


def held(word):
    """Held to 0 and 1; no number is nought."""
    value = real(word)
    return bits(value) if 0 < value < 1 else bits(1.0) if value >= 1 else 0


def rounded(word, how):
    """To a whole number, still as a float. (Its sign stays, for a nought as well.)"""
    value = real(word)
    return word if value != value or math.isinf(value) else bits(math.copysign(how(value), value))


# --- Memory ---

ATOMIC = [
    lambda old, new: old + new & WORD, lambda old, new: old & new, lambda old, new: old | new, lambda old, new: old ^ new,
    lambda old, new: min(signed(old), signed(new)) & WORD, lambda old, new: max(signed(old), signed(new)) & WORD,
    min, max, lambda old, new: new,
]


class Words:
    """A buffer. `raw`: it is asked for by the byte. Else each entry has `channels` words: one where nothing is said, and then a program that writes
    different values into one entry is stopped. Outside it reads nought (`outside` counts how often) and keeps nothing (`lost`)."""

    def __init__(self, words, raw=False, channels=None):
        self.words, self.raw, self.channels, self.said, self.outside, self.lost = list(words), raw, channels or 1, channels is not None, 0, 0

    def like(self):
        """Another of the same content."""
        other = object.__new__(type(self))
        other.__dict__.update(self.__dict__, words=list(self.words), outside=0, lost=0)
        return other

    def entries(self):
        """The words of each entry together."""
        return self.words if self.channels == 1 else list(zip(*[iter(self.words)] * self.channels))

    def by_byte(self, address):
        if not self.raw:
            raise Unknown("asked for by the byte, and not given as raw")
        if address & 3:
            raise Broken(f"an address that is no multiple of 4: {address}")
        return address >> 2

    def entry(self, number):
        if self.raw:
            raise Unknown("asked for by its entries, and given as raw")
        return number

    def spot(self, _x, _y):
        raise Unknown("a picture is asked for, and a buffer was given")

    def place(self, a, b, shape):
        """Where an atomic operation goes. It does not say what it goes to; `shape` is what the view says, if it was asked."""
        if b is not None:
            return self.spot(a, b)
        return self.by_byte(a) if shape == RAW or shape is None and self.raw else self.entry(a)

    def gather(self, *_):
        raise Unknown("a picture is asked for, and a buffer was given")

    def get(self, at, who=None):
        """One word, of a raw buffer or of constants."""
        if 0 <= at < len(self.words):
            if who:
                who.reads(self, at)
            return self.words[at]
        self.outside += 1
        return 0

    def load(self, at, one, who=None):
        """An entry as a program gets it: what its format has not is nought, the last one."""
        at, have = self.entry(at), self.channels
        there = 0 <= at < len(self.words) // have
        self.outside += not there
        for i in range(have) if there and who else ():
            who.reads(self, at * have + i)
        return tuple((self.words[at * have + i] if there else 0) if i < have else (0, 0, 0, one)[i] if self.said else UNSAID for i in range(4)) + (1,)

    def put(self, at, values, mask, who):
        """What `mask` names of four values, into an entry, or into the words from `at` on if it is raw."""
        have = 1 if self.raw else self.channels
        if not self.raw and not self.said and any(mask >> i & 1 and word != values[0] for i, word in enumerate(values)):
            raise Unknown("different values are written into one entry: say how many channels it has")
        for i, word in enumerate(values):
            if not mask >> i & 1 or not self.raw and i >= have:
                continue
            place = at + i if self.raw else at * have + i
            if at < 0 or place >= len(self.words):
                self.lost += 1
                if not self.raw:
                    return
                continue
            who.writes(self, place, word & WORD)
            self.words[place] = word & WORD

    def atomic(self, at, operation, word, who):
        at *= 1 if self.raw else self.channels
        if not 0 <= at < len(self.words):
            self.lost += 1
            return 0
        who.trades(self, at)
        old = self.words[at]
        self.words[at] = ATOMIC[operation](old, word) & WORD
        return old


class Picture(Words):
    """`channels` words a place."""

    def __init__(self, width, height, words, channels=None):
        super().__init__(words, channels=channels)
        self.width, self.height = width, height

    def entry(self, _number):
        raise Unknown("a buffer is asked for, and a picture was given")

    by_byte = entry

    def spot(self, x, y):
        return y * self.width + x if x < self.width and y < self.height else -1

    def gather(self, u, v, channel, one):
        if channel and not self.said:
            raise Unknown(UNSAID.why)
        x, y = math.floor(real(u) * self.width - 0.5), math.floor(real(v) * self.height - 0.5)

        def at(x, y):
            x, y = min(max(x, 0), self.width - 1), min(max(y, 0), self.height - 1)
            return self.words[(y * self.width + x) * self.channels + channel] if channel < self.channels else (0, 0, 0, one)[channel]

        return at(x, y + 1), at(x + 1, y + 1), at(x + 1, y), at(x, y), 1


# --- The program ---

Program = collections.namedtuple("Program", "run run_by_chance threads lanes shared source")

BINARY = {
    "add": "({0}+{1})&{mask}", "sub": "({0}-{1})&{mask}", "mul": "({0}*{1})&{mask}", "and": "{0}&{1}", "or": "{0}|{1}",
    "xor": "{0}^{1}", "shl": "({0}<<places({1},{size}))&{mask}", "lshr": "{0}>>places({1},{size})", "ashr": "(signed({0},{size})>>places({1},{size}))&{mask}",
    "udiv": "{0}//divisor({1})", "urem": "{0}%divisor({1})",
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
# By the number of the operation: `binary`, `unary`, `unaryBits`, `tertiary`, `isSpecialFloat` stand for several.
NUMBERED = {
    6: "{0}&0x7fffffff", 7: "held({0})", 8: "int(real({0})!=real({0}))", 9: "int({0}&0x7fffffff==0x7f800000)", 10: "int({0}&0x7f800000!=0x7f800000)",
    26: "rounded({0},round)", 27: "rounded({0},math.floor)", 28: "rounded({0},math.ceil)", 29: "rounded({0},math.trunc)",
    30: "int(format({0},'032b')[::-1],2)", 31: "bin({0}).count('1')", 32: "lowest({0})", 33: "highest({0})",
    35: "larger({0},{1})", 36: "smaller({0},{1})", 37: "max(signed({0}),signed({1}))&WORD", 38: "min(signed({0}),signed({1}))&WORD",
    39: "max({0},{1})", 40: "min({0},{1})", 46: "bits(real({0})*real({1})+real({2}))",
    48: "(signed({0})*signed({1})+signed({2}))&WORD", 49: "({0}*{1}+{2})&WORD",
}
SIMPLE = {
    "groupId": "group[{0}]", "threadId": "me[4+{0}]", "threadIdInGroup": "me[{0}]", "flattenedThreadIdInGroup": "me[3]",
    "waveGetLaneIndex": "lane", "waveGetLaneCount": "lanes",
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
    if text == "undef":
        return "UNDEFINED"
    if text in ("zeroinitializer", "null"):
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


Asked = collections.namedtuple("Asked", "shared by_chance kinds shapes tables pointers")


def number_of(to, handle, number, marked, key):
    """The handle of a view. Lanes that ask for different ones have to say so."""
    asks = [] if marked == "1" or not number.startswith("v") else [f"who.asks({key},{number})"]
    return [*asks, f"{to}={handle}"]


def nothing_or_nought(text):
    return text.rsplit(" ", 1)[1] in ("undef", "0")


def called(to, line, key, asked):
    """A call of one of the card's operations, as lines of Python."""
    found = re.search(r"@dx\.op\.(\w+)(?:\.(\w+))?\((.*)\)$", line)
    name, kind, rest = found[1], found[2], parts(found[3])
    number, rest = int(rest[0].split()[-1]), rest[1:]
    if kind not in (None, "f32", "i32") and not (kind == "i1" and name.startswith("waveReadLane")):
        raise Unknown(line)
    arg = [argument(a) if not a.startswith("%dx.types.ResBind") and not a.startswith("%dx.types.ResourceP") else "0" for a in rest]
    one = "0x3f800000" if kind == "f32" else "1"
    if name == "createHandleFromBinding":
        found = [int(n) for n in re.findall(r"i\d+ (\d+)", rest[0])] or [0, 0, 0, 0]
        asked.kinds[to] = found[3]
        return number_of(to, f"({found[3]},{found[2]},{arg[1]})", arg[1], arg[2], key)
    if name == "createHandleFromHeap":
        return number_of(to, f"('heap',{arg[0]})", arg[0], arg[2], key)
    if name == "annotateHandle":
        asked.kinds[to] = asked.kinds.get(arg[0])
        asked.shapes[to] = int(re.search(r"i32 (-?\d+)", rest[1])[1]) & 0xFF
        return [f"{to}={arg[0]}"]
    if name in SIMPLE:
        return [f"{to}={SIMPLE[name].format(*arg)}"]
    if name in ("binary", "unary", "unaryBits", "tertiary", "isSpecialFloat") and number in NUMBERED:
        return [f"{to}={NUMBERED[number].format(*arg)}"]
    if name == "cbufferLoadLegacy":
        return [f"m=memory[{arg[0]}]; q=4*{arg[1]}; {to}=(m.get(q),m.get(q+1),m.get(q+2),m.get(q+3))"]
    if name == "barrier":
        covers = int(arg[0])
        if not covers & 1:
            return ["pass"]
        if asked.shared and not covers & 8:
            raise Unknown(f"a wait that does not cover the group's memory: {line}")
        return [f"yield ('wait',{key},{covers})"]
    if name.startswith("wave"):
        if kind == "f32" and not name.startswith("waveReadLane") and (name != "waveActiveOp" or arg[1] not in ("2", "3")):
            raise Unknown(line)
        if kind == "f32" and name == "waveActiveOp":
            name = "waveActiveOp of floats"
        return [f"{to}=yield ('wave',{key},{name!r},({''.join(a + ',' for a in arg)}))"]
    # What is left goes to memory. (Nobody writes what is bound to be read.)
    if arg and asked.shapes.get(arg[0]) == RECORDS:
        raise Unknown(f"a buffer of records: {line}")
    may_change = bool(arg) and asked.kinds.get(arg[0]) != READ
    turn, who = ["yield ('turn',)"] if asked.by_chance and may_change else [], "who" if may_change else "None"
    if name == "bufferLoad" and nothing_or_nought(rest[2]):
        return [f"{to}=memory[{arg[0]}].load({arg[1]},{one},{who})"]
    if name == "bufferStore" and nothing_or_nought(rest[2]):
        return [f"m=memory[{arg[0]}]; m.put(m.entry({arg[1]}),({','.join(arg[3:7])}),{arg[7]},who)"]
    if name == "rawBufferLoad" and nothing_or_nought(rest[2]):
        return [f"m=memory[{arg[0]}]; q=m.by_byte({arg[1]}); {to}=(" + "".join(f"m.get(q+{i},{who}) if {arg[3]}&{1 << i} else UNDEFINED," for i in range(4)) + "1)"]
    if name == "rawBufferStore" and nothing_or_nought(rest[2]):
        return [f"m=memory[{arg[0]}]; m.put(m.by_byte({arg[1]}),({','.join(arg[3:7])}),{arg[7]},who)"]
    if name == "textureStore" and arg[3] == "UNDEFINED":
        return [f"m=memory[{arg[0]}]; m.put(m.spot({arg[1]},{arg[2]}),({','.join(arg[4:8])}),{arg[8]},who)"]
    if name == "atomicBinOp" and arg[4] == "UNDEFINED":
        return [*turn, f"m=memory[{arg[0]}]; {to}=m.atomic(m.place({arg[2]},{None if arg[3] == 'UNDEFINED' else arg[3]},{asked.shapes.get(arg[0])}),{arg[1]},{arg[5]},who)"]
    if name == "textureGather" and not may_change and arg[4] == arg[5] == "UNDEFINED" and all(nothing_or_nought(a) for a in rest[6:8]):
        return [f"{to}=memory[{arg[0]}].gather({arg[2]},{arg[3]},{arg[8]},{one})"]
    raise Unknown(line)


def size_of(kind):
    if kind not in ("i1", "i32", "i64"):
        raise Unknown(f"numbers of the kind {kind}")
    return int(kind[1:])


def lines_of(to, line, key, asked):
    """One instruction that does not end its block, as lines of Python."""
    name = line.split(" ", 1)[0]
    if " @dx.op." in line and "call " in line:
        return called(to, line, key, asked)
    if re.search(r"\b(half|double|i8|i16)\b", line):
        raise Unknown(line)
    turn = ["yield ('turn',)"] if asked.by_chance else []
    if name in BINARY:
        found = re.match(r"\w+ (?:(?:fast|nnan|ninf|nsz|arcp|nsw|nuw|exact) )*(\S+) (.*)", line)
        a, b = parts(found[2])
        if (found[1] == "float") != name.startswith("f"):
            raise Unknown(line)
        size = 32 if found[1] == "float" else size_of(found[1])
        return [f"{to}=" + BINARY[name].format(value(a, found[1]), value(b, found[1]), mask=(1 << size) - 1, size=size)]
    if name in ("icmp", "fcmp"):
        found = re.match(r"\w+ (?:fast )?(\w+) (\S+) (.*)", line)
        both = [value(a, found[2]) for a in parts(found[3])]
        if name == "fcmp":
            return [f"{to}=int({FLOATS[found[1]].format(*(f'real({a})' for a in both))})"]
        size, how = size_of(found[2]), found[1] if found[1] in WHOLE else found[1][1:]
        return [f"{to}=int({WHOLE[how].format(*(f'signed({a},{size})' if found[1] in ('sgt', 'sge', 'slt', 'sle') else a for a in both))})"]
    if name == "select":
        which, a, b = (argument(a) for a in parts(line[7:]))
        return [f"{to}={a} if {which} else {b}"]
    found = re.match(r"(\w+) (\S+) (\S+) to (\S+)", line)
    if found and name in ("zext", "bitcast"):
        return [f"{to}={value(found[3], found[2])}"]
    if found and name == "sext":
        return [f"{to}=signed({value(found[3], found[2])},{size_of(found[2])})&{(1 << size_of(found[4])) - 1}"]
    if found and name == "trunc":
        return [f"{to}={value(found[3], found[2])}&{(1 << size_of(found[4])) - 1}"]
    if found and name == "uitofp" and found[2] in ("i1", "i32"):
        return [f"{to}=bits({value(found[3])}+0)"]
    if found and name == "sitofp" and found[2] == "i32":
        return [f"{to}=bits(signed({value(found[3])}))"]
    if found and name == "fptoui" and found[4] == "i32":
        return [f"{to}=whole({value(found[3], 'float')})"]
    if name == "extractvalue":
        found = re.match(r"extractvalue \S+ (\S+), (\d+)", line)
        return [f"{to}={value(found[1])}[{found[2]}]"]
    if name == "getelementptr" and "addrspace(3)" in line:
        return [f"{to}={shared_place(line)}"]
    found = re.match(r"getelementptr (?:inbounds )?\[\d+ x \w+\], \[\d+ x \w+\]\* " + NAME + r", i32 0, i32 (%?\w+)$", line)
    if found and found[1].strip('"') in asked.tables:
        asked.pointers.add(to)
        return [f"{to}=({found[1].strip(chr(34))!r},{value(found[2])})"]
    found = re.match(r"load \w+, \w+\* (%\w+)", line)
    if found and value(found[1]) in asked.pointers:
        return [f"q={value(found[1])}; {to}=tables[q[0]][q[1]]"]
    if name == "load" and "@dx.break.cond" in line:
        # (By this the compiler keeps in a loop what lanes do together before they leave it. It is always nought.)
        return [f"{to}=0"]
    if name == "load" and "addrspace(3)" in line:
        return [f"q={shared_place(line)}; {to}=shared[q[0]][q[1]]; who.reads_shared(q)"]
    if name == "store" and "addrspace(3)" in line:
        found = re.match(r"store (\S+) (\S+), (.*)", line)
        return [f"who.shares({shared_place(found[3])},{value(found[2], found[1])})"]
    if name == "atomicrmw":
        found = re.match(r"atomicrmw (\w+) (.*), i32 (\S+) seq_cst", line)
        if found and found[1] in SHARED_ATOMIC:
            new = SHARED_ATOMIC[found[1]].format(value(found[3]))
            return [*turn, f"q={shared_place(found[2])}; o=shared[q[0]][q[1]]; who.trades_shared(q); shared[q[0]][q[1]]={new}; {to}=o"]
    raise Unknown(line)


def in_order(ways, first="0"):
    """The blocks so that each comes behind those that lead to it, loops aside."""
    seen, out, todo = {first}, [], [(first, iter(ways[first]))]
    while todo:
        block, rest = todo[-1]
        for to in rest:
            if to not in seen:
                seen.add(to)
                todo.append((to, iter(ways[to])))
                break
        else:
            out.append(block)
            todo.pop()
    return out[::-1]


def passed(ways, order):
    """Block -> the blocks every way from the first of `order` to it goes through."""
    before = collections.defaultdict(set)
    for a in order:
        for b in ways[a]:
            before[b].add(a)
    needs, changed = {b: set(order) for b in order}, True
    needs[order[0]] = {order[0]}
    while changed:
        changed = False
        for b in order[1:]:
            new = {b} | set.intersection(*(needs[a] for a in before[b]))
            changed |= new != needs[b]
            needs[b] = new
    return needs, before


def loops_of(ways, order):
    """First block of each loop -> the blocks in it. A loop is what comes back to a block nothing in it can be reached without."""
    needs, before = passed(ways, order)
    loops = {}
    for a in order:
        for first in ways[a]:
            if first in needs[a]:
                inside, todo = loops.setdefault(first, {first}), [a]
                while todo:
                    b = todo.pop()
                    if b not in inside:
                        inside.add(b)
                        todo += before[b]
            elif order.index(first) <= order.index(a):
                raise Unknown("a loop with two ways into it")
    return loops


def rounds_of(ways, order, loops, ends, meets):
    """First block of each loop -> the blocks where lanes are still apart by the round they are in: the loop, and the ways out of it up to where all meet,
    or to where lanes come that never were in it. A way that only ends the program (`ends`) keeps nobody apart, if there is another. `meets`: the blocks in
    which threads meet; on such a way out it cannot be told which."""
    needs, apart = passed(ways, order)[0], {}
    for first, inside in loops.items():
        out = {b for a in inside for b in ways[a] if b not in inside}
        gone = out & ends if out - ends else set()
        back = collections.defaultdict(list)
        for a in order:
            for b in [b for b in ways[a] if a not in inside or b not in gone] or ["end"]:
                back[b].append(a)
        from_end = in_order(back, "end")
        if first not in from_end:
            raise Unknown("a loop without a way out")
        behind = passed(back, from_end)[0]
        # (Of the blocks every way comes to, the nearest: the one that has all others behind it.)
        meet = max((b for b in behind[first] if b not in inside), key=lambda b: len(behind[b]))
        apart[first], todo = set(), [first]
        while todo:
            b = todo.pop()
            if b not in apart[first] and b != meet and first in needs[b]:
                apart[first].add(b)
                todo += ways[b]
                if b not in inside and b in meets:
                    raise Unknown("a wave operation, a wait or a view by its number on one way out of a loop that has others: who does it together cannot be told")
    return apart


def read(text):
    """The program dxc wrote out, ready to run: a Python generator for a thread, that stops wherever threads have to do with each other."""
    shared = {n.strip('"'): int(many or 1) for n, many in re.findall("(?m)^" + NAME + r" = [^\n]*addrspace\(3\) global (?:\[(\d+) x )?(?:i32|float)\b", text)}
    if len(shared) != len(re.findall(r"(?m)^@[^\n]*addrspace\(3\) global", text)):
        raise Unknown("the group's memory has something else in it than words")

    tables = {}
    for name, many, kind, words in re.findall("(?m)^" + NAME + r" = internal (?:unnamed_addr )?constant \[(\d+) x (i32|float)\] (zeroinitializer|\[[^\]]*\])", text):
        tables[name.strip('"')] = [0] * int(many) if words == "zeroinitializer" else [argument(w) for w in parts(words[1:-1])]
        tables[name.strip('"')] = [int(w) for w in tables[name.strip('"')]]

    def numbers(tag):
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
            blocks[block].append((at, line.removeprefix("tail ")))
    ways = {b: re.findall(r"label %(\w+)", lines[-1][1]) if lines[-1][1].startswith("br ") else [] for b, lines in blocks.items()}
    order = in_order(ways)
    turn_of, loops, joins = {b: i for i, b in enumerate(order)}, loops_of(ways, order), {}
    for b in order:
        for _, line in blocks[b]:
            found = re.match(r"(%\S+) = phi (\S+) (.*)", line)
            for what, before in re.findall(r"\[ ([^,]+), %(\S+) \]", found[3]) if found else ():
                joins.setdefault((before, b), []).append((value(found[1]), value(what, found[2])))
    # The blocks in which nothing is left to do but to end.
    ends = {b for b in order if all(line.startswith(("phi ", "ret ")) or " = phi " in line for _, line in blocks[b])}
    while more := {b for b in order if b not in ends and ways[b] and set(ways[b]) <= ends and all(line.startswith("br ") or " = phi " in line for _, line in blocks[b])}:
        ends |= more
    # (A view by a worked-out number, without the mark that lanes may differ in it, is a question to the wave as well.)
    meets = {b for b in order if any(re.search(r"@dx\.op\.(wave(?!GetLane)|barrier\(i32 80, i32 \d*[13579]\)|createHandleFrom\w+\(.*%\w+, (i1 \w+, )?i1 false\)$)", line) for _, line in blocks[b])}
    apart = rounds_of(ways, order, loops, ends, meets)
    around = {b: sorted((first for first, blocks_apart in apart.items() if b in blocks_apart), key=turn_of.get) for b in order}

    def go(before, to):
        pairs, made = joins.get((before, to), []), []
        if pairs:
            made.append(",".join(a for a, _ in pairs) + "=" + ",".join(b for _, b in pairs))
        if to in loops:
            made.append(f"round{to}=who.goes_on(round{to})" if before in loops[to] else f"round{to}=0")
        return "; ".join([*made, f"block={turn_of[to]}"])

    def written(by_chance):
        # (The `yield` nobody comes to: a program in which threads never meet is a generator as well.)
        out, asked = ["def run(me,group,lane,lanes,memory,shared,who):", " if 0: yield", " block=0", " while True:"], Asked(shared, by_chance, {}, {}, tables, set())
        for b in order:
            out.append(f"  {'if' if b == '0' else 'elif'} block=={turn_of[b]}:")
            for at, line in blocks[b]:
                # Where the thread is: in which round of which loops, in which block, at which line. What is smaller comes first.
                key = "(" + "".join(f"{turn_of[first]},round{first}," for first in around[b]) + f"{turn_of[b]},{at})"
                found = re.match(r"(%\S+) = (.*)", line)
                to, line = (value(found[1]), found[2]) if found else ("_", line)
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
                    made = lines_of(to, line, key, asked)
                out += ["   " + m for m in made]
        source, space = "\n".join(out), dict(globals(), tables=tables)
        exec(compile(source, "the program", "exec"), space)
        return space["run"], source

    waves = numbers("11") or numbers("23")
    run, source = written(False)
    return Program(run, written(True)[0], numbers("4"), waves[0] if waves else 0, shared, source)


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
    if name == "waveActiveOp of floats":
        return all_get(functools.reduce(smaller if brought[first][1] == 2 else larger, given))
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


class Views(dict):
    """What the caller gave, and a word about what it did not."""

    def __init__(self, memory):
        super().__init__(memory)
        places = collections.defaultdict(list)
        for at, there in memory.items():
            places[id(getattr(there, "words", at))].append(at)
        for of_one in places.values():
            if len(of_one) > 1 and any(at[0] in (WRITTEN, "heap") for at in of_one):
                raise Unknown(f"one buffer is given as two views, and which of them is written is not looked after: {of_one}")

    def __missing__(self, at):
        name = f"number {at[1]} of the heap" if at[0] == "heap" else f"{('read', 'written', 'constants', 'a sampler')[at[0]]}, space {at[1]}, register {at[2]}"
        raise Unknown(f"the program asks for a view nobody gave: {name}")


class Thread:
    __slots__ = ("run", "state", "at", "answer", "number", "group", "wave")

    def __init__(self, number, group, wave):
        self.run, self.state, self.at, self.answer, self.number, self.group, self.wave = None, "turn", None, None, number, group, wave

    def goes_on(self, rounds):
        """Another round of a loop."""
        if rounds + 1 >= self.group.most_rounds:
            raise Broken(f"a loop goes on after {rounds + 1} rounds")
        return rounds + 1

    def writes(self, memory, place, word):
        self.touches(self.group.notes, (id(memory), place), "writes", self.group.waits_for_all, "a buffer or picture", word)

    def reads(self, memory, place):
        self.touches(self.group.notes, (id(memory), place), "reads", self.group.waits_for_all, "a buffer or picture")

    def trades(self, memory, place):
        """An atomic operation."""
        self.touches(self.group.notes, (id(memory), place), "trades", self.group.waits_for_all, "a buffer or picture")

    def shares(self, where, word):
        """A plain write to the group's memory."""
        self.touches(self.group.own_notes, where, "writes", self.group.waits_for_group, "the group's memory", word)
        self.group.shared[where[0]][where[1]] = word

    def reads_shared(self, where):
        self.touches(self.group.own_notes, where, "reads", self.group.waits_for_group, "the group's memory")

    def trades_shared(self, where):
        self.touches(self.group.own_notes, where, "trades", self.group.waits_for_group, "the group's memory")

    def asks(self, at, number):
        """For a view by its number, at this place of the program, in this round. A wave has to ask for one, or say that it does not."""
        asked = self.group.views.setdefault((self.wave, at), number)
        if asked != number:
            raise Broken(f"lanes of a wave ask for different views and do not say so: {asked} and {number}")

    def touches(self, notes, where, how, now, what, word=None):
        """Holds an access to a place against those of others with no wait between. Reads get on with each other, atomic operations too, and writes of one value."""
        there = notes.setdefault(where, {})
        for (group, other), (when, who, had) in there.items():
            if group is self.group and (when != now or who == self.number):
                continue
            if other == how and (how != "writes" or had == word):
                continue
            if other == how:
                raise Broken(f"two threads write different values to one place of {what} with no wait between: {had:#x} and {word:#x}")
            raise Broken(f"one {how} a place of {what} while another {other} it, with no wait between that covers it")
        old = there.get((self.group, how))
        alone = old is None or old[0] != now or old[1] == self.number
        there[self.group, how] = now, self.number if alone else None, word

    def step(self):
        """On to the next place where threads have to do with each other."""
        try:
            self.at = self.run.send(self.answer)
            self.state = self.at[0]
        except StopIteration:
            self.state = "end"
        except IndexError:
            raise Broken("a thread goes past the end of the group's memory or of a table") from None
        self.answer = None


class Group:
    def __init__(self, program, group, memory, lanes, dice, notes, most_rounds):
        self.most_rounds = most_rounds
        x, y, z = program.threads
        many, self.lanes, self.waits = x * y * z, lanes, 0
        # Who wrote what where, and how many waits ago that covered it.
        self.notes, self.own_notes, self.waits_for_all, self.waits_for_group = notes, {}, 0, 0
        self.shared, self.views = {name: [UNDEFINED] * size for name, size in program.shared.items()}, {}
        run = program.run_by_chance if dice else program.run
        numbers = dice.sample(range(many), many) if dice else range(many)
        self.threads = []
        for place, n in enumerate(numbers):
            i, j, k = n % x, n // x % y, n // (x * y)
            me = (i, j, k, n, group[0] * x + i, group[1] * y + j, group[2] * z + k)
            thread = Thread(n, self, place // lanes)
            thread.run = run(me, group, place % lanes, lanes, memory, self.shared, thread)
            self.threads.append(thread)

        # Chance alone keeps all about equally far. So in some groups half the waves or half the threads stand still for as long as any other can go on.
        self.asleep = set()
        how = dice.randrange(3) if dice else 0
        if how == 1:
            waves = range(0, many, lanes)
            self.asleep = {t for start in dice.sample(waves, len(waves) // 2) for t in self.threads[start:start + lanes]}
        elif how == 2:
            self.asleep = set(dice.sample(self.threads, many // 2))

    def ready(self):
        """The threads that can go on now."""
        ready = [t for t in self.threads if t.state == "turn"]
        return [t for t in ready if t not in self.asleep] or ready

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
            covers = waiting[0].at[2]
            # (One that leaves out the group's memory is refused where there is any.)
            self.waits_for_group += 1
            self.waits_for_all += covers >> 1 & 1 | covers >> 2 & 1
            for t in waiting:
                t.state = "turn"

    def over(self):
        return all(t.state == "end" for t in self.threads)


def dispatch(program, groups, memory, lanes=None, dice=None, at_once=6, most_rounds=1 << 20):
    """Runs `groups` (numbers along x, or x, y, z). `memory`: (kind, space, register) or ("heap", number) -> `Words` or `Picture`; it is written in place.

    Without `dice` one group after the other and its threads in order. With it (a `random.Random`) up to `at_once` groups at a
    time, the threads in any order, some of them far ahead of others, and which of them are a wave is chance too. A loop that goes on after
    `most_rounds` is taken for one without an end. Returns how often a group waited, at the most."""
    lanes = lanes or program.lanes or 32
    if program.lanes and lanes != program.lanes:
        raise Broken(f"the program demands waves of {program.lanes}, not {lanes}")
    memory = Views(memory)
    todo = [g if isinstance(g, tuple) else (g, 0, 0) for g in groups]
    if dice:
        dice.shuffle(todo)
    live, waits, notes = [], 0, {}
    while todo or live:
        while todo and len(live) < (at_once if dice else 1):
            live.append(Group(program, todo.pop(0), memory, lanes, dice, notes, most_rounds))
        group = dice.choice(live) if dice else live[0]
        ready = group.ready()
        for t in dice.sample(ready, min(len(ready), dice.choice((1, 4, 16, 64)))) if dice else ready:
            t.step()
            while not dice and t.state == "turn":
                t.step()
        group.meet()
        if group.over():
            waits = max(waits, group.waits)
            live.remove(group)
    return waits
