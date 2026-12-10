"""Checks the launcher's French table (src/i18n/fr.json) against the texts the interface shows.

Every text passed to t('...') in src/*.ts, and every text from the Rust side that the interface translates when it
shows it (the settings' labels, descriptions and choices, the runtimes' details, the PC checks' titles, fixes,
fixed details and Measured / Expected templates), must have an entry. Prints the missing ones, the entries nothing
uses any more, the entries kept in English on purpose (same text) and the ones whose {placeholders} differ. Exits 1
when an entry is missing or a placeholder differs.

    python -I launcher/scripts/check_i18n.py
"""

import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
LAUNCHER = os.path.dirname(HERE)
REPO = os.path.dirname(LAUNCHER)
BS = chr(92)

TS_LITERAL = re.compile(r"\bt\(\s*('(?:[^'\\\n]|\\.)*'|\"(?:[^\"\\\n]|\\.)*\")")
RUST_STR = r'"((?:[^"\\]|\\.)*)"'


def unescape_ts(lit):
    body = lit[1:-1]
    out, i = [], 0
    while i < len(body):
        ch = body[i]
        if ch == BS and i + 1 < len(body):
            nxt = body[i + 1]
            out.append({"n": "\n", "t": "\t"}.get(nxt, nxt))
            i += 2
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def unescape_rust(text):
    return text.replace(BS + '"', '"').replace(BS + BS, BS)


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def ts_keys():
    keys = {}
    src = os.path.join(LAUNCHER, "src")
    for name in sorted(os.listdir(src)):
        if not name.endswith(".ts"):
            continue
        for lineno, line in enumerate(read(os.path.join(src, name)).splitlines(), 1):
            for m in TS_LITERAL.finditer(line):
                keys.setdefault(unescape_ts(m.group(1)), f"src/{name}:{lineno}")
    return keys


TITLE_CASE = {
    "default", "borderless", "windowed", "dlss", "fsr", "rcas", "cas", "off", "on", "boost", "hardware", "quality",
    "balanced", "performance", "ultra performance", "2x", "3x", "4x", "low", "medium", "high", "ultra", "full",
}


def choice_label(value):
    """The text formatChoiceLabel (main.ts) passes to t() for a choice, or None when it does not."""
    # Language codes (en, zh-CN) are shown as they are.
    if value in TITLE_CASE or re.fullmatch(r"\d+x\d+", value) or re.fullmatch(r"[a-z]{2}(-[A-Z]{2})?", value):
        return None
    label = value[:1].upper() + value[1:]
    return label if re.search(r"[A-Za-z]{2}", label) else None


def rust_keys():
    keys = {}
    settings = read(os.path.join(REPO, "crates", "leonida-game", "src", "settings.rs"))
    where = "crates/leonida-game/src/settings.rs"
    for field in ("label", "about"):
        for m in re.finditer(r"\b" + field + r":\s*" + RUST_STR, settings):
            keys.setdefault(unescape_rust(m.group(1)), where)
    for m in re.finditer(r"\buntested\(\s*" + RUST_STR + r",\s*" + RUST_STR + r",\s*" + RUST_STR, settings):
        keys.setdefault(unescape_rust(m.group(2)), where)
        keys.setdefault(unescape_rust(m.group(3)), where)
    for m in re.finditer(r"\bc\(\s*" + RUST_STR, settings):
        label = choice_label(unescape_rust(m.group(1)))
        if label:
            keys.setdefault(label, where + " (choice)")
    body = settings[settings.index("fn layer_default"):]
    body = body[: body.index("\n    }\n")]
    for m in re.finditer(r"Some\(" + RUST_STR + r"\)", body):
        label = choice_label(unescape_rust(m.group(1)))
        if label:
            keys.setdefault(label, where + " (default)")

    runtimes = read(os.path.join(LAUNCHER, "src-tauri", "src", "runtimes.rs"))
    for m in re.finditer(r"\bdetail:\s*" + RUST_STR, runtimes):
        keys.setdefault(unescape_rust(m.group(1)), "src-tauri/src/runtimes.rs")

    pcsetup = read(os.path.join(LAUNCHER, "src-tauri", "src", "pcsetup.rs"))
    where = "src-tauri/src/pcsetup.rs"
    for m in re.finditer(r"\blet title = " + RUST_STR, pcsetup):
        keys.setdefault(unescape_rust(m.group(1)), where)
    for m in re.finditer(r"\.fix\(\s*" + RUST_STR, pcsetup):
        keys.setdefault(unescape_rust(m.group(1)), where)
    check = r"Check::new\(\s*" + RUST_STR + r",\s*(?:title|" + RUST_STR + r"),\s*Status::\w+,\s*" + RUST_STR
    for m in re.finditer(check, pcsetup):
        if m.group(2):
            keys.setdefault(unescape_rust(m.group(2)), where)
        keys.setdefault(unescape_rust(m.group(3)), where)
    # The Measured / Expected templates (fact("...", [...])); one made of placeholders only has nothing to translate.
    for m in re.finditer(r"\bfact\(\s*" + RUST_STR, pcsetup):
        text = unescape_rust(m.group(1))
        if re.search(r"[A-Za-z]", re.sub(r"\{\w+\}", "", text)):
            keys.setdefault(text, where + " (fact)")
    return keys


def placeholders(text):
    return sorted(re.findall(r"\{(\w+)\}", text))


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    table_path = os.path.join(LAUNCHER, "src", "i18n", "fr.json")
    table = json.loads(read(table_path))
    used = ts_keys()
    for key, where in rust_keys().items():
        used.setdefault(key, where)

    missing = sorted(k for k in used if k not in table)
    unused = sorted(k for k in table if k not in used)
    same = sorted(k for k in used if table.get(k) == k)
    bad = sorted(k for k in used if k in table and placeholders(k) != placeholders(table[k]))

    for key in missing:
        print(f"MISSING  {used[key]}: {key!r}")
    for key in bad:
        print(f"PLACEHOLDERS  {key!r} -> {table[key]!r}")
    for key in unused:
        print(f"UNUSED   {key!r}")
    print(f"\n{len(used)} texts, {len(used) - len(missing)} in fr.json, {len(missing)} missing, "
          f"{len(same)} kept as in English, {len(unused)} unused entries, {len(bad)} placeholder mismatches")
    if "--same" in sys.argv:
        for key in same:
            print(f"SAME     {key!r}")
    return 1 if missing or bad else 0


if __name__ == "__main__":
    sys.exit(main())
