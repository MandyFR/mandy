"""Independent check of ex_facts.py's rewrite of a flat per-lane replacement: runs the program's control skeleton
(ex, vcc, scc, m<n>, live, j_<addr>) with every data-dependent condition drawn at random, and asserts at
each rewritten line that the value the rewrite assumes true is true. A boolean assignment not modelled
exactly gets a random value (a superset of what the program can do), so a pass cannot hide a case the
program can reach; it can only fail where the rewrite is wrong or the model loose.
Usage: python -I ex_check.py <original.hlsl> <rewritten.hlsl> <runs>
(the original of a committed file: `git show <commit>:shaders/replace/<file>`)"""
import random
import re
import sys

orig = open(sys.argv[1], encoding="utf-8", newline="").read().replace("\r\n", "\n").split("\n")
new = open(sys.argv[2], encoding="utf-8", newline="").read().replace("\r\n", "\n").split("\n")
runs = int(sys.argv[3])
MARK = "if (gi < 8u) wave_flags[gi] = 0u;"
start = next(i for i, l in enumerate(orig) if MARK in l)
shift = next(i for i, l in enumerate(new) if MARK in l) - start
# The lines before the body may differ (the header says what was done); the body is compared line by line.
assert len(new) - shift == len(orig), "the bodies differ in length"
new = new[shift:] if shift >= 0 else [""] * (-shift) + new

BOOL = r"(?:ex|vcc|scc|m\d+)"
assign_re = re.compile(r"(?<![\w.])(" + BOOL + r")\s*=(?!=)")
names = set()
out = ["def run(R):", "    ex = True; vcc = False; scc = False; live = True; checks = 0"]
ind = "    "
rewritten = 0


def code_of(l):
    return l.split("//")[0].strip() if not l.strip().startswith("//") else ""


for i in range(start, len(orig)):
    s, t = code_of(orig[i]), code_of(new[i])
    if not s:
        continue
    pre = []
    if s != t:
        rewritten += 1
        if s.startswith("if (ex) ") and t == s[len("if (ex) "):]:
            pre.append("assert ex, %d" % (i + 1))
        elif re.fullmatch(r"(m\d+) = ex;", s) and t.endswith("= true;"):
            pre.append("assert ex, %d" % (i + 1))
        elif (m := re.fullmatch(r"ex = (m\d+);", s)) and t == "ex = true;":
            pre.append("assert %s, %d" % (m.group(1), i + 1))
        elif s.startswith("{ bool t = ") and "= true; ex = t;" in t:
            pre.append("assert ex, %d" % (i + 1))
        elif re.fullmatch(BOOL + r" = ex && \(.*\);", s) and t == s.replace(" = ex && (", " = (", 1):
            pre.append("assert ex, %d" % (i + 1))
        else:
            raise SystemExit(f"unrecognised rewrite at {i + 1}: {s!r} -> {t!r}")
        pre.append("checks += 1")
    if s == "if (live) {":
        out.append("    if live:")
        ind = "        "
        out.append(ind + "pass")
        continue
    if s == "}" and ind == "        " and orig[i].startswith("    }") and not orig[i].startswith("     "):
        ind = "    "
        continue
    body = []
    if (m := re.fullmatch(r"live = live \|\| j_(\w+);", s)):
        names.add("j_" + m.group(1))
        body.append(f"live = live or j_{m.group(1)}")
    elif (m := re.fullmatch(r"j_(\w+) = j_\1 \|\| \((!(\w+)|true)\); live = !\(\2\);", s)):
        j, var = "j_" + m.group(1), m.group(3)
        names.add(j)
        if var:
            body.append(f"{j} = {j} or (not {var}); live = {var}")
        else:
            body.append(f"{j} = True; live = False")
    elif s.startswith("if (ex) "):
        assert not assign_re.search(s[len("if (ex) "):])
    elif (m := re.fullmatch(r"(m\d+) = ex;", s)):
        names.add(m.group(1)); body.append(f"{m.group(1)} = ex")
    elif (m := re.fullmatch(r"ex = (m\d+);", s)):
        names.add(m.group(1)); body.append(f"ex = {m.group(1)}")
    elif (m := re.fullmatch(r"ex = (m\d+) && !ex; scc = ex;", s)):
        names.add(m.group(1)); body.append(f"ex = {m.group(1)} and not ex; scc = ex")
    elif (m := re.fullmatch(r"\{ bool t = (" + BOOL + r"); (m\d+) = ex; ex = ex && t; scc = ex; \}", s)):
        names.add(m.group(2)); body.append(f"t = {m.group(1)}; {m.group(2)} = ex; ex = ex and t; scc = ex")
    elif (m := re.fullmatch(r"(" + BOOL + r") = ex && \(.*\);", s)):
        names.add(m.group(1)); body.append(f"{m.group(1)} = ex and R()")
    elif (m := re.fullmatch(r"vcc = ex && (!?)(m\d+); scc = vcc;", s)):
        body.append(f"vcc = ex and ({'not ' if m.group(1) else ''}{m.group(2)}); scc = vcc")
    elif (m := re.fullmatch(r"(m\d+) = scc \? ex : false;", s)):
        names.add(m.group(1)); body.append(f"{m.group(1)} = ex if scc else False")
    elif (m := re.fullmatch(r"(m\d+) = vcc && \1; scc = \1;", s)):
        body.append(f"{m.group(1)} = vcc and {m.group(1)}; scc = {m.group(1)}")
    else:
        assert not re.search(r"(?<![\w.])live\s*=(?!=)", s), (i + 1, s)
        for tgt in sorted(set(assign_re.findall(s))):
            names.add(tgt)
            body.append(f"{tgt} = R()")
    for b in pre + body:
        out.append(ind + b)
out.append("    return checks")
init = "    " + "; ".join(f"{n} = False" for n in sorted(names - {"ex", "vcc", "scc"}))
out.insert(2, init)
ns = {}
exec(compile("\n".join(out), "skeleton", "exec"), ns)
run = ns["run"]
rng = random.Random(1)
total = 0
for k in range(runs):
    p = (0.03, 0.2, 0.5, 0.8, 0.97)[k % 5]
    total += run(lambda: rng.random() < p)
print(f"rewritten lines {rewritten}; {runs} runs, {total} checks passed")
