"""Drops the EXEC guards a flat per-lane replacement (`shaders/replace`, the form whose header says "a
branch clears `live` up to its target") does not need, keeping every value it writes bit for bit.

A forward pass over the statements finds which lane-mask booleans (ex, vcc, scc, m<n>) hold whenever a
statement runs: after `live = !(!ex)` ex holds; a mask copied from ex while ex holds holds until it is
written again; at a join (`live = live || j_<addr>`), what holds on the fall-through and at every jump
to it. That is sound because the program has no back edge (every jump comes before its join, asserted)
and every write of `live` ends its block (asserted). Where ex holds, `if (ex) S` becomes `S`, `X = ex &&
(c)` becomes `X = (c)` and `m<n> = ex` becomes `m<n> = true`; where the mask an EXEC restore reads holds,
`ex = m<n>` becomes `ex = true`. Each such statement does for every lane what it did before.

Usage: python -I ex_facts.py <source.hlsl> <out.hlsl>. Check the result with ex_check.py."""
import re
import sys

src, dst = sys.argv[1], sys.argv[2]
consts = 0
text = open(src, encoding="utf-8", newline="").read()
nl = "\r\n" if "\r\n" in text else "\n"
lines = text.split(nl)

TOP = None  # unreachable: every fact holds
BOOL = r"(?:ex|vcc|scc|m\d+)"
assign_re = re.compile(r"(?<![\w.])(" + BOOL + r")\s*=(?!=)")


def meet(a, b):
    if a is TOP:
        return None if b is TOP else set(b)
    if b is TOP:
        return set(a)
    return a & b


start = next(i for i, l in enumerate(lines) if "if (gi < 8u) wave_flags[gi] = 0u;" in l)
K = {"ex"}
jumps = {}
joined = set()
in_block = False
removed_if = removed_and = kept_if = 0
out = list(lines)
for i in range(start, len(lines)):
    raw = lines[i]
    code = raw.split("//")[0].rstrip() if "//" in raw and not raw.strip().startswith("//") else raw.rstrip()
    s = code.strip()
    if not s or s.startswith("//"):
        continue
    if code == "    if (live) {":
        assert not in_block
        in_block = True
        continue
    if code == "    }" and in_block:
        in_block = False
        continue
    m = re.fullmatch(r"live = live \|\| j_(\w+);", s)
    if m:
        assert not in_block
        j = m.group(1)
        assert j not in joined, j
        joined.add(j)
        acc = K
        for f in jumps.get(j, []):
            acc = meet(acc, f)
        K = acc
        continue
    m = re.fullmatch(r"j_(\w+) = j_\1 \|\| \((!(\w+)|true)\); live = !\(\2\);", s)
    if m:
        assert in_block
        j, var = m.group(1), m.group(3)
        assert j not in joined, ("jump after its join", j)
        nxt = lines[i + 1].rstrip()
        assert nxt == "    }", ("branch not last in block", i + 1)
        if K is not TOP and not (var is not None and var in K):
            jumps.setdefault(j, []).append(set(K) - ({var} if var else set()))
        if var is None:
            K = TOP
        elif K is not TOP:
            K = K | {var}
        continue
    assert "live" not in assign_re.pattern
    if re.search(r"(?<![\w.])live\s*=(?!=)", s):
        raise SystemExit(f"unhandled live write at {i + 1}: {s}")
    known = K is not TOP and "ex" in K
    if s.startswith("if (ex) "):
        inner = s[len("if (ex) "):]
        assert not assign_re.search(inner), (i + 1, s)
        if known:
            out[i] = raw.replace("if (ex) ", "", 1)
            removed_if += 1
        else:
            kept_if += 1
        continue
    if K is TOP:
        # Unreachable code: no rewrite, no facts needed.
        continue
    m = re.fullmatch(r"(m\d+) = ex;", s)
    if m:
        if "ex" in K:
            out[i] = raw.replace(f"{m.group(1)} = ex;", f"{m.group(1)} = true;", 1)
            consts += 1
        K = (K | {m.group(1)}) if "ex" in K else (K - {m.group(1)})
        continue
    m = re.fullmatch(r"ex = (m\d+);", s)
    if m:
        if m.group(1) in K:
            out[i] = raw.replace(f"ex = {m.group(1)};", "ex = true;", 1)
            consts += 1
        K = (K | {"ex"}) if m.group(1) in K else (K - {"ex"})
        continue
    m = re.fullmatch(r"\{ bool t = (" + BOOL + r"); (m\d+) = ex; ex = ex && t; scc = ex; \}", s)
    if m:
        t, ma = m.group(1), m.group(2)
        ex_was, t_was = "ex" in K, t in K
        if ex_was:
            out[i] = raw.replace(f"{ma} = ex; ex = ex && t;", f"{ma} = true; ex = t;", 1)
            consts += 1
        K = set(K) - {ma, "ex", "scc"}
        if ex_was:
            K.add(ma)
        if ex_was and t_was:
            K |= {"ex", "scc"}
        continue
    m = re.fullmatch(r"(" + BOOL + r") = ex && (\(.*\));", s)
    if m and known:
        out[i] = raw.replace(f"{m.group(1)} = ex && (", f"{m.group(1)} = (", 1)
        removed_and += 1
    targets = set(assign_re.findall(s))
    K = set(K) - targets

assert not in_block
for j in jumps:
    assert j in joined or j == "07e70", ("jump never joined", j)
open(dst, "w", encoding="utf-8", newline="").write(nl.join(out))
print(f"if(ex) removed {removed_if}, kept {kept_if}; 'ex &&' removed {removed_and}; known-true assignments {consts}")
