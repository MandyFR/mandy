"""The part of HLSL that the replacement shaders' formulas are written in, put into Python.

For the measurements beside this file: they read a program's functions, or some lines of its `main`, from the source as
it stands and run them on data of their own, so that what is measured is the source and not a copy of it. Floats are
Python's (64 bits). Standard library only.
"""

import math
import re
import struct


# --- HLSL's vectors and functions, as far as the edge needs them ---

class V(tuple):
    """A vector; every operation goes component by component."""

    __slots__ = ()

    def _with(self, other, f):
        if isinstance(other, V):
            return V(f(a, b) for a, b in zip(self, other, strict=True))
        return V(f(a, other) for a in self)

    def __add__(self, o): return self._with(o, lambda a, b: a + b)
    def __sub__(self, o): return self._with(o, lambda a, b: a - b)
    def __mul__(self, o): return self._with(o, lambda a, b: a * b)
    def __radd__(self, o): return self._with(o, lambda a, b: b + a)
    def __rsub__(self, o): return self._with(o, lambda a, b: b - a)
    def __rmul__(self, o): return self._with(o, lambda a, b: b * a)
    def __rshift__(self, o): return self._with(o, lambda a, b: a >> b)
    def __neg__(self): return V(-a for a in self)
    def __lt__(self, o): return self._with(o, lambda a, b: a < b)
    def __le__(self, o): return self._with(o, lambda a, b: a <= b)
    def __gt__(self, o): return self._with(o, lambda a, b: a > b)
    def __ge__(self, o): return self._with(o, lambda a, b: a >= b)
    def __eq__(self, o): return self._with(o, lambda a, b: a == b)
    def __ne__(self, o): return self._with(o, lambda a, b: a != b)
    __hash__ = None


class Struct:
    pass


def divide(a, b):
    return a / b if b else math.copysign(math.inf, a) if a else math.nan


def vec(n, x):
    return V(x) if isinstance(x, V) else V((x,) * n)


def make(*parts):
    return V(c for p in parts for c in (p if isinstance(p, V) else (p,)))


def whole(x):
    """A float as an integer: what is behind the point goes."""
    return V(int(c) for c in x) if isinstance(x, V) else int(x)


def swizzle(x, names):
    if not isinstance(x, V):
        x = (x,) * 4
    return x["xyzw".index(names)] if len(names) == 1 else V(x["xyzw".index(n)] for n in names)


def each(f):
    def g(*args):
        n = next((len(a) for a in args if isinstance(a, V)), 0)
        if not n:
            return f(*args)
        return V(f(*(a[i] if isinstance(a, V) else a for a in args)) for i in range(n))
    return g


def saturate(x):
    return min(max(x, 0.0), 1.0)


BUILT_IN = {
    "mad": lambda a, b, c: a * b + c,
    "min": each(min), "max": each(max), "abs": each(abs), "saturate": each(saturate),
    "select": each(lambda c, a, b: a if c else b), "or": each(lambda a, b: bool(a or b)),
    "any": lambda x: any(x) if isinstance(x, V) else bool(x),
    "all": lambda x: all(x) if isinstance(x, V) else bool(x),
    "dot": lambda a, b: sum(x * y for x, y in zip(a, b, strict=True)),
    "normalize": lambda a: a * (1.0 / math.sqrt(sum(x * x for x in a))),
    "sqrt": each(lambda x: math.sqrt(x) if x >= 0 else math.nan), "isfinite": each(math.isfinite),
    "lerp": lambda a, b, t: a + (b - a) * t,
    "frac": each(lambda x: x - math.floor(x)),
    "asfloat": each(lambda x: struct.unpack("<f", struct.pack("<I", x))[0]),
    "asuint": each(lambda x: x if isinstance(x, int) else struct.unpack("<I", struct.pack("<f", x))[0]),
}


# --- From HLSL to Python ---

TOKEN = re.compile(r"\s+|//[^\n]*|(0x[0-9a-fA-F]+|(?:\d+\.\d*|\.\d+|\d+)(?:[eE][-+]?\d+)?)[uUfF]?"
                   r"|([A-Za-z_]\w*)|(\|\||&&|<<|>>|[-+*/|&^]=|[<>=!]=|\+\+|[-+*/%&|^~!<>=?:;,.(){}\[\]])")
LEVELS = [("||",), ("&&",), ("|",), ("^",), ("&",), ("==", "!="), ("<", ">", "<=", ">="), ("<<", ">>"), ("+", "-"), ("*", "/", "%")]
TYPE = re.compile(r"^(float|uint|int|bool)([234]?)$")


class Reader:
    """A recursive descent over the part of HLSL these programs are written in."""

    def __init__(self, text, structs=(), outs=None):
        self.tokens, at = [], 0
        while at < len(text):
            m = TOKEN.match(text, at)
            if not m:
                raise SyntaxError(f"not read: {text[at:at + 40]!r}")
            at = m.end()
            kind = m.lastindex and ("number", "name", "sign")[m.lastindex - 1]
            if kind:
                self.tokens.append((kind, m[m.lastindex]))
        self.at, self.structs, self.lines, self.own_outs = 0, set(structs), [], []
        self.outs = outs if outs is not None else {}   # how many `out` arguments each function has

    def peek(self, ahead=0):
        return self.tokens[self.at + ahead][1] if self.at + ahead < len(self.tokens) else ""

    def take(self, *wanted):
        kind, text = self.tokens[self.at]
        if wanted and text not in wanted:
            raise SyntaxError(f"{wanted} expected at {' '.join(t for _, t in self.tokens[self.at:self.at + 12])}")
        self.at += 1
        return text

    def passes(self, text):
        if self.peek() == text:
            self.at += 1
            return True
        return False

    def is_type(self, ahead=0):
        return bool(TYPE.match(self.peek(ahead))) or self.peek(ahead) in self.structs

    # Expressions, as Python text.

    def expression(self):
        test = self.level(0)
        if not self.passes("?"):
            return test
        a = self.expression()
        self.take(":")
        return f"({a} if {test} else {self.expression()})"

    def level(self, n):
        if n == len(LEVELS):
            return self.unary()
        left = self.level(n + 1)
        while self.peek() in LEVELS[n]:
            sign = self.take()
            right = self.level(n + 1)
            if sign == "/":
                left = f"div({left}, {right})"
            else:
                left = f"({left} {dict([('||', 'or'), ('&&', 'and')]).get(sign, sign)} {right})"
        return left

    def unary(self):
        if self.passes("-"):
            return f"(-{self.unary()})"
        if self.passes("!"):
            return f"(not {self.unary()})"
        if self.peek() == "(" and TYPE.match(self.peek(1)) and self.peek(2) == ")":
            self.take()
            kind, wide = TYPE.match(self.take()).groups()
            self.take()
            value = f"whole({self.unary()})" if kind in ("int", "uint") else self.unary()
            return f"vec({wide}, {value})" if wide else value
        return self.postfix()

    def postfix(self):
        kind, text = self.tokens[self.at]
        self.at += 1
        if text == "(":
            out = f"({self.expression()})"
            self.take(")")
        elif kind == "number":
            out = str(int(text, 16)) if text.lower().startswith("0x") else text
        elif self.peek() == "(":
            args = self.arguments()
            shape = TYPE.match(text)
            out = f"make({args})" if shape and shape[2] else f"({args})" if shape else f"f_{text}({args})"
            if shape and shape[1] in ("int", "uint"):
                out = f"whole({out})"
        else:
            out = {"true": "True", "false": "False"}.get(text, text)
        while self.peek() in (".", "["):
            if self.passes("["):
                out += f"[{self.expression()}]"
                self.take("]")
                continue
            self.take()
            name = self.take()
            if self.peek() == "(":
                out += f".{name}({self.arguments()})"
            elif re.fullmatch("[xyzw]{1,4}", name):
                out = f"swizzle({out}, '{name}')"
            else:
                out += f".{name}"
        return out

    def arguments(self):
        self.take("(")
        args = []
        while not self.passes(")"):
            args.append(self.expression())
            self.passes(",")
        return ", ".join(args)

    # Statements.

    def line(self, depth, text):
        self.lines.append("    " * depth + text)

    def assigned(self, name, value):
        """`name = value`, the function's `out` arguments taken with it."""
        call = re.match(r"f_(\w+)\(", value)
        if call and call[1] in self.outs:
            into = [a.strip() for a in split_arguments(value)][-self.outs[call[1]]:]
            return f"{', '.join([name, *into])} = {value}"
        return f"{name} = {value}"

    def statement(self, depth):
        if self.passes("{"):
            while not self.passes("}"):
                self.statement(depth)
            self.line(depth, "pass")
        elif self.passes("["):
            self.take("loop", "branch")
            self.take("]")
        elif self.passes("if"):
            self.take("(")
            self.line(depth, f"if {self.expression()}:")
            self.take(")")
            self.statement(depth + 1)
            if self.passes("else"):
                self.line(depth, "else:")
                self.statement(depth + 1)
        elif self.passes("for"):
            self.take("(")
            self.take("uint")
            name = self.take()
            self.take("=")
            first = self.expression()
            self.take(";")
            self.take(name)
            self.take("<")
            end = self.expression()
            self.take(";")
            self.take("++")
            self.take(name)
            self.take(")")
            self.line(depth, f"for {name} in range({first}, {end}):")
            self.statement(depth + 1)
        elif self.peek() in ("break", "continue"):
            self.line(depth, self.take())
            self.take(";")
        elif self.passes("return"):
            value = self.expression()
            self.take(";")
            self.line(depth, f"return {', '.join(['(' + value + ')', *self.own_outs])}")
        elif self.peek() in ("precise", "const") or self.is_type() and self.tokens[self.at + 1][0] == "name":
            if self.peek() in ("precise", "const"):
                self.take()
            kind = self.take()
            wide = (TYPE.match(kind) or [None, None, ""])[2]
            while True:
                name, value = self.take(), "Struct()" if kind in self.structs else "None"
                if self.passes("["):
                    value = f"[None] * {self.expression()}"
                    self.take("]")
                elif self.passes("="):
                    value = self.expression()
                    value = f"vec({wide}, {value})" if wide else value
                self.line(depth, self.assigned(name, value))
                if self.take(",", ";") == ";":
                    break
        else:
            target = self.postfix()
            how = self.take("=", "+=", "-=", "*=", "|=", "&=")
            value = self.expression()
            self.take(";")
            self.line(depth, f"{target} {how} {value}" if how != "=" else self.assigned(target, value))

    def function(self):
        """One function; its `out` parameters are returned beside its value."""
        self.take()
        name = self.take()
        self.take("(")
        params = []
        while not self.passes(")"):
            out = self.passes("out")
            self.take()
            param = self.take()
            if self.passes("["):
                self.take()
                self.take("]")
            params.append(param + ("=None" if out else ""))
            if out:
                self.own_outs.append(param)
            self.passes(",")
        if self.own_outs:
            self.outs[name] = len(self.own_outs)
        self.line(0, f"def f_{name}({', '.join(params)}):")
        self.statement(1)
        return name


def split_arguments(call):
    """The arguments of the Python call `f(...)`."""
    inner, depth, parts = call[call.index("(") + 1:-1], 0, [""]
    for c in inner:
        depth += (c in "([") - (c in ")]")
        if c == "," and not depth:
            parts.append("")
        else:
            parts[-1] += c
    return parts


def read(path):
    """A source with what it includes in its place."""
    out = []
    for line in path.read_text(encoding="utf-8").splitlines():
        m = re.match(r'#include "([^"]+)"', line)
        out.append(read(path.parent / m[1]) if m else line)
    return "\n".join(out)


def side(text, switch, on):
    """The source as the compiler sees it with `switch` on or off; the lines of any other condition are left out."""
    out, taken = [], [True]
    for line in text.splitlines():
        if line.startswith("#if"):
            taken.append(on if line.split() == ["#if", switch] else line.startswith("#ifndef"))
        elif line.startswith("#else"):
            taken[-1] = not taken[-1]
        elif line.startswith("#endif"):
            taken.pop()
        elif all(taken) and not line.startswith("#"):
            out.append(line)
    return "\n".join(out)


class Program:
    """The functions and tables of a source with the switch on or off, in Python."""

    def __init__(self, text, switch, on, functions, tables, structs=()):
        self.code, self.structs, self.outs = side(text, switch, on), structs, {}
        self.names = {"vec": vec, "make": make, "whole": whole, "swizzle": swizzle, "div": each(divide), "Struct": Struct,
                      **{f"f_{k}": v for k, v in BUILT_IN.items()}}
        for name, value in re.findall(r"^static const (?:int|uint|float) (\w+) = (-?\d[\w.]*);", self.code, re.M):
            self.run(f"{name} = {Reader(value).expression()}")
        for table in tables:
            rows = re.search(rf"\b{table}\[\w+\] = \{{(.*?)\n\}};", self.code, re.S)
            if rows:
                reader = Reader(rows[1])
                values = []
                while reader.at < len(reader.tokens):
                    values.append(reader.expression())
                    reader.passes(",")
                self.run(f"{table} = [{', '.join(values)}]")
        for name in functions:
            start = re.search(rf"^\w+ {name}\(", self.code, re.M)
            if start:
                reader = Reader(self.body(start.start()), structs, self.outs)
                reader.function()
                self.run("\n".join(reader.lines))

    def body(self, start):
        """From `start` to the end of the block that opens next."""
        depth = 0
        for m in re.finditer(r"[{}]", self.code[start:]):
            depth += 1 if m[0] == "{" else -1
            if not depth:
                return self.code[start:start + m.end()]
        raise SyntaxError("a block that does not end")

    def run(self, python):
        exec(compile(python, "<hlsl>", "exec"), self.names)

    def block(self, name, params, first, last, gives):
        """The lines of `main` from the one with `first` up to the one with `last`, as a function of `params`."""
        a = self.code.index(first)
        b = self.code.index(last, a)
        reader = Reader(self.code[self.code.rindex("\n", 0, a) + 1:self.code.rindex("\n", 0, b)], self.structs, self.outs)
        reader.line(0, f"def {name}({', '.join(params)}):")
        while reader.at < len(reader.tokens):
            reader.statement(1)
        reader.line(1, f"return {gives}")
        self.run("\n".join(reader.lines))
        return self.names[name]
