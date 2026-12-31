"""Times every variant of the three small compute programs beside the pack's own, off the game, and says which to take.

    python -I tools/shader-run/time_small_ones.py <render.pack> <dxc.exe> [the built test program] [--quick]

Without the test program it builds and runs it by cargo (`--release`). Hold the card at one speed and let nothing else run. It prints one line for each
variant and count, then what a frame has of them, then the verdict; send all of it. `--quick` only looks whether everything runs: its times say nothing.

The bench (`src/render/shorter/alike.rs`) runs the pack's own and ours in turns, many runs between two readings of the clock, so only the two times of
one line belong together. Each line is taken twice, the second time in the opposite order of variants: how far the two are apart is how sure it is.

The rule: a form goes in if it takes at least 5 % less of what a frame has of its program. Of several that do, the one of the list, unless another is
better by more than 2 % of the game's time. And 8dd8d739047fe557 takes the form that keeps the game's order if that costs less than a tenth of the gain.
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
NATIVE = os.path.join(HERE, "..", "..", "native")
CRATE = os.path.join(NATIVE, "crates", "leonida-native-pc")
RECIPES = os.path.join(CRATE, "src", "render", "shorter", "alike")

WORTH_IT, BETTER, OF_THE_GAIN = 5.0, 2.0, 0.1
IN_THE_LIST = "as in the list"
# Of each program its variants, and how often a frame has each count (the middle of fifteen recorded ones).
PROGRAMS = {
    "8dd8d739047fe557": ({IN_THE_LIST: [], "in the game's order": ["-DIN_ORDER"]}, {"-time": 4, "-time-both-kinds": 3}),
    "b1317a69b11072be": ({IN_THE_LIST: [], "4 entries at a time": ["-DENTRIES=4"], "16 entries": ["-DENTRIES=16"], "a wave together": ["-DTOGETHER"]}, {"-time-320": 2, "-time-6160": 3, "-time-27488": 1}),
    "2cc4c197ee29e291": ({IN_THE_LIST: []}, {"-time": 1, "-time-many": 0}),
}


def chosen(program, less):
    """The variant to take, or None. `less`: variant -> percent of the game's time in a frame that it saves."""
    best = max(less, key=less.get)
    take = best if less[best] - less[IN_THE_LIST] > BETTER else IN_THE_LIST
    ordered = "in the game's order"
    if program == "8dd8d739047fe557" and less[ordered] >= WORTH_IT and less[best] - less[ordered] < OF_THE_GAIN * less[best]:
        take = ordered
    return take if less[take] >= WORTH_IT else None


def compiled(dxc, program, more, folder):
    os.makedirs(folder)
    source = os.path.join(CRATE, "shaders", "shorter", f"{program}.compute.hlsl")
    out = os.path.join(folder, f"{program}.compute.dxil")
    subprocess.run([dxc, "-T", "cs_6_6", "-E", "main", "-HV", "2021", "-O3", "-Qstrip_reflect", "-Qstrip_debug", *more, "-Fo", out, source], check=True, stdin=subprocess.DEVNULL)


def bench(test, pack, program, code, recipes, folder, quick):
    """What the bench says of these recipes: name -> (the game's microseconds, ours, whether every round was the same)."""
    os.makedirs(folder)
    for name in recipes:
        with open(os.path.join(RECIPES, program + name + ".txt"), encoding="utf-8") as f:
            text = f.read()
        with open(os.path.join(folder, program + name + ".txt"), "w", encoding="utf-8", newline="\n") as f:
            f.write(re.sub(r"(?m)^(within|rounds) .*$", lambda m: m[1] + (" 1" if m[1] == "within" else " 2"), text) if quick else text)
    environment = dict(os.environ, LEONIDA_NATIVE_TEST_PACK=os.path.abspath(pack), LEONIDA_NATIVE_ALIKE=program, LEONIDA_NATIVE_ALIKE_CODE=code, LEONIDA_NATIVE_ALIKE_RECIPES=folder)
    which = ["the_card_makes_the_same_of_both", "--ignored", "--nocapture"]
    command = [os.path.abspath(test), *which] if test else ["cargo", "test", "--release", "-p", "leonida-native-pc", "--lib", "--", *which]
    said = subprocess.run(command, cwd=CRATE if test else NATIVE, env=environment, stdin=subprocess.DEVNULL, capture_output=True, text=True, encoding="utf-8", errors="replace")
    seen, name = {}, None
    for line in said.stdout.splitlines():
        if found := re.match(program + r"(\S*) \w+: \d+ and \d+ bytes", line):
            name = found[1]
        elif found := re.search(r"(\d+) of \d+ rounds not the same; ([\d.]+) -> ([\d.]+) microseconds", line):
            seen[name] = (float(found[2]), float(found[3]), found[1] == "0")
    if set(seen) != set(recipes):
        raise SystemExit(f"{program}: {sorted(set(recipes) - set(seen))} did not run:\n{said.stdout[-3000:]}\n{said.stderr[-3000:]}")
    return seen


def main():
    pack, dxc, *more = (a for a in sys.argv[1:] if a != "--quick")
    test, quick = more[0] if more else None, "--quick" in sys.argv
    verdicts = []
    with tempfile.TemporaryDirectory() as folder:
        for program, (variants, counts) in PROGRAMS.items():
            others = sorted(n[16:-4] for n in os.listdir(RECIPES) if n.startswith(program) and "-time" not in n)
            for n, (variant, defines) in enumerate(variants.items()):
                compiled(dxc, program, defines, os.path.join(folder, f"{program}-{n}"))
            runs = {variant: [] for variant in variants}
            for again in range(2):
                for n, variant in list(enumerate(variants))[::-1 if again else 1]:
                    where = os.path.join(folder, f"{program}-{n}")
                    if not again:
                        same = [v[2] for v in bench(test, pack, program, where, others, os.path.join(folder, "values"), quick).values()]
                        shutil.rmtree(os.path.join(folder, "values"))
                        print(f"{program}  {variant:20} values: the same in {sum(same)} of {len(same)} recipes", flush=True)
                    runs[variant].append(bench(test, pack, program, where, counts, os.path.join(folder, "times"), quick))
                    shutil.rmtree(os.path.join(folder, "times"))
            less = {}
            for variant, (first, second) in runs.items():
                for count in counts:
                    (a, b, _), (c, d, _) = first[count], second[count]
                    print(f"{program}  {variant:20} {count:18} {a:9.2f} -> {b:9.2f} us {(b / a - 1) * 100:+6.1f} %   again {(d / c - 1) * 100:+6.1f} %")
                before, after = (sum(run[count][n] * often for run in (first, second) for count, often in counts.items()) / 2 for n in (0, 1))
                less[variant] = (1 - after / before) * 100
                print(f"{program}  {variant:20} {'A FRAME OF THEM':18} {before:9.2f} -> {after:9.2f} us {-less[variant]:+6.1f} %")
            take = chosen(program, less)
            verdicts.append(f"{program}: {f'TAKE {take} ({-less[take]:+.1f} %)' if take else f'LEAVE IT: less than {WORTH_IT:.0f} % in every variant'}")
    print("\n".join(["", *verdicts]))


if __name__ == "__main__":
    main()
