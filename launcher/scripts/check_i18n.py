"""Checks the launcher's language files in src/lib/i18n/locales against the code that uses them.

Message ids (en.json is the source; fr, de, es, pt and ru carry the same ids):
  * every id the code asks for with t('id') or tn('base', n) exists (tn needs base.one and base.other);
  * an id nothing uses is reported, unless it sits under a DYNAMIC_PREFIXES entry (ids built at runtime);
  * the ids the Rust sources imply exist: setting.<key>.label / .hint and a choice id per choice (settings.rs),
    check.<id>.title and .fix (pcsetup.rs), crash.<reason> (process.rs, enum CrashReason);
  * the other way round, a setting./check./crash./note. id whose source is gone is reported (a setting key settings.rs
    does not define, a check id no Check::new has, a crash code that is not a CrashReason variant, a note id that is not
    a key of NOTE_PREFIXES in src/lib/state/progress.ts);
  * every language has the same keys and the same {placeholders} as en; a plural form needs its .other,
    and the extra forms of the language (EXTRA_PLURAL_FORMS: Russian needs .few and .many beside .one and .other).
Backend texts (the English sentences the Rust side sends without a stable id, translated by tBackend: the runtimes'
details, the PC checks' facts and fixed details, the paths never chosen): each one is a key of every
<lang>.backend.json (en.backend.json too, where each text is its own key), and the tables hold nothing else.
French typography is checked on fr.json and fr.backend.json:
a no-break space (U+00A0 or U+202F) before : ; ? ! and inside « », and the apostrophe is U+2019.

    python launcher/scripts/check_i18n.py

Prints one line per problem and exits 1, or prints "i18n ok: <N> ids, 6 languages" and exits 0. Standard library only.
"""

import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
LAUNCHER = os.path.dirname(HERE)
REPO = os.path.dirname(LAUNCHER)

SOURCE_LANGUAGE = "en"
TRANSLATIONS = ("fr", "de", "es", "pt", "ru")
LANGUAGES = (SOURCE_LANGUAGE,) + TRANSLATIONS

# Ids built at runtime (backend keys, crash kinds, notes): the code never spells them out, so they are not "unused".
DYNAMIC_PREFIXES = ("setting.", "check.", "crash.", "note.")

# "x.mac" is said on a Mac in the place of "x" (src/lib/i18n/index.svelte.ts): used where "x" is.
OF_A_MAC = ".mac"

PLURAL_FORMS = ("zero", "one", "two", "few", "many", "other")
# The plural forms a language needs beyond the .one and .other of en.json (its CLDR categories). Its .one is also said of
# 21, 31..., so there {n} cannot be left out of it.
EXTRA_PLURAL_FORMS = {"ru": ("few", "many")}
NO_BREAK_SPACES = (" ", " ")
BS = chr(92)

RUST_STR = r'"((?:[^"\\]|\\.)*)"'
SETTINGS_RS = "crates/leonida-game/src/settings.rs"
RUNTIMES_RS = "launcher/src-tauri/src/runtimes.rs"
PCSETUP_RS = "launcher/src-tauri/src/pcsetup.rs"
PROCESS_RS = "launcher/src-tauri/src/process.rs"
CONFIG_RS = "launcher/src-tauri/src/config.rs"
RELEASES_RS = "launcher/src-tauri/src/mods/releases.rs"
PROFILES_RS = "launcher/src-tauri/src/mods/profiles.rs"
PROGRESS_TS = "src/lib/state/progress.ts"  # relative to the launcher folder
# A crash id the front end builds itself (the precompile's access violation), with no CrashReason variant.
FRONT_END_CRASH_IDS = ("crash.prepare.access_violation",)

# t('a.b') and tn('a.b', n): a plain literal as the first argument (a template literal with ${} is a dynamic id).
CALL = re.compile(r"(?<![\w.$])(tn|t)\(\s*(?:'([^'\\\n]*)'|\"([^\"\\\n]*)\"|`([^`$\\\n]*)`)")
# Any quoted dotted identifier: ids held in data files (fields.ts, layout.ts).
QUOTED_ID = re.compile(r"""(['"`])([A-Za-z0-9_]+(?:\.[A-Za-z0-9_]+)+)\1""")


def choice_id(key, value):
    """The message id of a choice: setting.<key>.choice.<slug>; same rule as choiceId in src/lib/settings/choices.ts.
    A leading - or + is spelled out first (minus_, plus_) so that -0.5 and +0.5 get different ids."""
    value = re.sub(r"^-", "minus_", value)
    value = re.sub(r"^\+", "plus_", value)
    slug = re.sub(r"[^a-z0-9]+", "_", value.lower()).strip("_")
    return "setting.%s.choice.%s" % (key, slug)


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def unescape_rust(text):
    return text.replace(BS + '"', '"').replace(BS + BS, BS)


def usual_id(key):
    """The id a text for Macs stands in for; any other id is its own."""
    return key[: -len(OF_A_MAC)] if key.endswith(OF_A_MAC) else key


def placeholders(text):
    return set(re.findall(r"\{(\w+)\}", text))


def plural_split(key):
    """('base', 'one') for 'base.one'; None when the key does not end in a plural form."""
    base, _, form = key.rpartition(".")
    return (base, form) if base and form in PLURAL_FORMS else None


# ---------------------------------------------------------------------------------------------------- locale files


def locales_dir(launcher):
    return os.path.join(launcher, "src", "lib", "i18n", "locales")


def load_locales(launcher):
    """({'en': {...}, 'fr.backend': {...}, ...}, problems): the files that load; one problem for each that does not."""
    folder = locales_dir(launcher)
    tables, problems = {}, []
    names = [(lang, lang + ".json") for lang in LANGUAGES] + [(lang + ".backend", lang + ".backend.json") for lang in LANGUAGES]
    for name, filename in names:
        path = os.path.join(folder, filename)
        try:
            table = json.loads(read(path))
        except OSError:
            problems.append("%s: file not found" % filename)
            continue
        except ValueError as error:
            problems.append("%s: not valid JSON (%s)" % (filename, error))
            continue
        if not isinstance(table, dict) or not all(isinstance(v, str) for v in table.values()):
            problems.append("%s: must be one flat object of id -> text" % filename)
            continue
        tables[name] = table
    return tables, problems


# ---------------------------------------------------------------------------------------------------- used ids


def source_files(src):
    """The .ts, .svelte and .svelte.ts files of src; tests and vitest-setup.ts hold fixtures, not the app's ids."""
    for folder, dirs, files in os.walk(src):
        dirs[:] = sorted(d for d in dirs if d != "node_modules")
        for name in sorted(files):
            if name.endswith((".ts", ".svelte")) and not name.endswith(".test.ts") and name != "vitest-setup.ts":
                yield os.path.join(folder, name)


def scan_calls(src):
    """({id: 'file:line'} for the t() ids and the .one/.other of every tn() base, set of tn() bases)."""
    ids, bases = {}, set()
    for path in source_files(src):
        text = read(path)
        where = os.path.relpath(path, src).replace(os.sep, "/")
        for m in CALL.finditer(text):
            name = next(g for g in m.group(2, 3, 4) if g is not None)
            at = "src/%s:%d" % (where, text.count("\n", 0, m.start()) + 1)
            if m.group(1) == "tn":
                bases.add(name)
                ids.setdefault(name + ".one", at)
                ids.setdefault(name + ".other", at)
            else:
                ids.setdefault(name, at)
    return ids, bases


def static_ids(src):
    """{id: 'file:line'} of the ids the code asks for with t('id') and tn('base', n) (-> base.one, base.other)."""
    return scan_calls(src)[0]


def used_ids(src, en_keys):
    """The en keys the code uses: the t()/tn() ids, every plural form of a tn() base, and any other quoted literal
    equal to a key (or to the base of a plural key)."""
    ids, bases = scan_calls(src)
    en_keys = set(en_keys)
    plural_bases = {plural_split(k)[0] for k in en_keys if plural_split(k)}
    used = set(ids)
    for key in en_keys:
        split = plural_split(key)
        if split and split[0] in bases:
            used.add(key)
    for path in source_files(src):
        for m in QUOTED_ID.finditer(read(path)):
            literal = m.group(2)
            if literal in en_keys:
                used.add(literal)
            if literal in plural_bases:
                used.update(k for k in en_keys if plural_split(k) and plural_split(k)[0] == literal)
    return used & (en_keys | set(ids))


def check_used_ids(launcher):
    tables, problems = load_locales(launcher)
    en = tables.get(SOURCE_LANGUAGE)
    if en is None:
        return problems
    src = os.path.join(launcher, "src")
    problems = []
    for key, where in static_ids(src).items():
        if key not in en:
            problems.append("en.json: missing %r (used at %s; message ids are dotted identifiers)" % (key, where))
    used = used_ids(src, en)
    for key in en:
        usual = usual_id(key)
        if usual not in en:
            problems.append("en.json: %r is for a Mac, and there is no %r" % (key, usual))
        elif not placeholders(en[key]) <= placeholders(en[usual]):
            problems.append("en.json: %r has a placeholder %r has not" % (key, usual))
        if usual not in used and not key.startswith(DYNAMIC_PREFIXES):
            problems.append("en.json: unused id %r" % key)
    return problems


# ---------------------------------------------------------------------------------------------------- Rust sources


def parse_settings(text):
    """[(key, [choice values])] for every entry of SETTINGS in settings.rs (Setting { .. } and untested(..))."""
    consts = {}
    for m in re.finditer(r"\bconst\s+([A-Z][A-Z0-9_]*):\s*&\[Choice\]\s*=\s*(&|numbers!)\[(.*?)\];", text, re.S):
        if m.group(2) == "&":
            consts[m.group(1)] = [unescape_rust(v) for v in re.findall(r"\bc\(\s*" + RUST_STR, m.group(3))]
        else:  # numbers![80, 100]: each one is its own text
            consts[m.group(1)] = re.findall(r"[-+]?\d+(?:\.\d+)?", m.group(3))
    names = dict(re.findall(r"\bconst\s+([A-Z][A-Z0-9_]*):\s*&str\s*=\s*" + RUST_STR, text))
    start = text.index("pub const SETTINGS")
    end = text.find("\n];", start)
    block = text[start : end if end >= 0 else len(text)]
    starts = [m.start() for m in re.finditer(r"(?m)^    (?:Setting \{|untested\()", block)] + [len(block)]
    entries = []
    for begin, stop in zip(starts, starts[1:]):
        entry = block[begin:stop]
        if entry.lstrip().startswith("untested("):
            spelled = re.match(r"\s*untested\(\s*(?:" + RUST_STR + r"|([A-Z][A-Z0-9_]*))", entry)
            key = spelled.group(1) or names[spelled.group(2)]
            name = re.search(r",\s*([A-Z][A-Z0-9_]*)\s*,\s*When::", entry)
        else:
            key_match = re.search(r"\bkey:\s*" + RUST_STR, entry)
            if not key_match:
                continue
            key = key_match.group(1)
            name = re.search(r"\bchoices:\s*([A-Z][A-Z0-9_]*)\s*,", entry)
        if name:
            values = consts.get(name.group(1), [])
        else:
            values = [unescape_rust(v) for v in re.findall(r"\bc\(\s*" + RUST_STR, entry)]
        entries.append((unescape_rust(key), values))
    return entries


def check_segments(text):
    """[(check id, whether that Check::new is followed by a .fix(..) before the next check or function)]."""
    news = list(re.finditer(r"Check::new\(\s*" + RUST_STR, text))
    fns = [m.start() for m in re.finditer(r"(?m)^[ \t]*(?:pub(?:\([a-z]+\))?\s+)?(?:const\s+)?fn\s", text)]
    stops = sorted([m.start() for m in news] + fns)
    out = []
    for m in news:
        after = [s for s in stops if s > m.start()]
        segment = text[m.start() : after[0] if after else len(text)]
        out.append((unescape_rust(m.group(1)), ".fix(" in segment))
    return out


def crash_variants(text):
    body = re.search(r"\benum\s+CrashReason\s*\{(.*?)\n\s*\}", text, re.S).group(1)
    body = re.sub(r"#\[[^\]]*\]|//[^\n]*", "", body)
    return re.findall(r"(?m)^\s*([A-Z]\w*)\s*(?:,|$)", body)


def snake_case(name):
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name).lower()


def required_ids(repo):
    """{id: 'where it comes from'}: the ids the Rust sources imply. Problems about the sources go to the second item."""
    required, problems = {}, []
    settings = read(os.path.join(repo, *SETTINGS_RS.split("/")))
    for key, values in parse_settings(settings):
        required["setting.%s.label" % key] = SETTINGS_RS
        required["setting.%s.hint" % key] = SETTINGS_RS
        seen = {}
        for value in values:
            cid = choice_id(key, value)
            if cid.endswith("."):
                problems.append("%s: setting %r choice %r gives an empty id" % (SETTINGS_RS, key, value))
            elif cid in seen and seen[cid] != value:
                problems.append("%s: setting %r choices %r and %r give the same id %r" % (SETTINGS_RS, key, seen[cid], value, cid))
            seen.setdefault(cid, value)
            required[cid] = SETTINGS_RS
    fixes = {}
    for cid, has_fix in check_segments(read(os.path.join(repo, *PCSETUP_RS.split("/")))):
        fixes[cid] = fixes.get(cid, False) or has_fix
    for cid, has_fix in fixes.items():
        required["check.%s.title" % cid] = PCSETUP_RS
        if has_fix:
            required["check.%s.fix" % cid] = PCSETUP_RS
    for variant in crash_variants(read(os.path.join(repo, *PROCESS_RS.split("/")))):
        required["crash.%s" % snake_case(variant)] = PROCESS_RS
    return required, problems


def check_dynamic_ids(launcher, repo):
    tables, problems = load_locales(launcher)
    required, problems = required_ids(repo)
    en = tables.get(SOURCE_LANGUAGE)
    if en is None:
        return problems
    for key, where in required.items():
        if key not in en:
            problems.append("en.json: missing %r (needed by %s)" % (key, where))
    return problems


def note_ids(launcher):
    """The keys of NOTE_PREFIXES in progress.ts, or None when the file (or the table) is not there."""
    try:
        text = read(os.path.join(launcher, *PROGRESS_TS.split("/")))
    except OSError:
        return None
    table = re.search(r"\bNOTE_PREFIXES\b[^=\n]*=\s*\{(.*?)\n\}", text, re.S)
    return re.findall(r"(?m)^\s*(\w+)\s*:", table.group(1)) if table else None


def check_unknown_dynamic_ids(launcher, repo):
    """An id under a dynamic prefix whose source is gone: a setting key that settings.rs does not define, a check id
    that no Check::new has, a crash code that is not a CrashReason variant (but the front end's own), a note id that is
    not a key of NOTE_PREFIXES (every note id is unknown while progress.ts is not there)."""
    tables, _ = load_locales(launcher)
    en = tables.get(SOURCE_LANGUAGE)
    if en is None:
        return []
    settings = {key for key, _ in parse_settings(read(os.path.join(repo, *SETTINGS_RS.split("/"))))}
    checks = {cid for cid, _ in check_segments(read(os.path.join(repo, *PCSETUP_RS.split("/"))))}
    crashes = {"crash." + snake_case(v) for v in crash_variants(read(os.path.join(repo, *PROCESS_RS.split("/"))))}
    notes = note_ids(launcher)
    problems = []
    for key in map(usual_id, en):
        parts = key.split(".")
        if key.startswith("setting.") and parts[1] not in settings:
            problems.append("en.json: %r: no setting %r in settings.rs" % (key, parts[1]))
        elif key.startswith("check.") and parts[1] not in checks:
            problems.append("en.json: %r: no Check::new with id %r in pcsetup.rs" % (key, parts[1]))
        elif key.startswith("crash.") and key not in crashes and key not in FRONT_END_CRASH_IDS:
            problems.append("en.json: %r: not a CrashReason variant in process.rs" % key)
        elif key.startswith("note.") and (notes is None or parts[1] not in notes):
            problems.append("en.json: %r: not a key of NOTE_PREFIXES in %s" % (key, PROGRESS_TS))
    return problems


def backend_texts(repo):
    """{English text: 'source'}: the backend text that has no stable id, as the old checker extracted it (the runtimes'
    details, the PC checks' fixed details and Measured / Expected templates, config.rs's NOT_SET and REFUSED, and why a mod's latest
    release was not read). Check titles and fixes, setting labels,
    hints and choices are message ids; layer_default values are shown as they are."""
    texts = {}
    runtimes = read(os.path.join(repo, *RUNTIMES_RS.split("/")))
    for m in re.finditer(r"\bdetail:\s*" + RUST_STR, runtimes):
        texts.setdefault(unescape_rust(m.group(1)), RUNTIMES_RS)
    pcsetup = read(os.path.join(repo, *PCSETUP_RS.split("/")))
    check = r"Check::new\(\s*" + RUST_STR + r",\s*(?:title|" + RUST_STR + r"),\s*Status::\w+,\s*" + RUST_STR
    for m in re.finditer(check, pcsetup):
        texts.setdefault(unescape_rust(m.group(3)), PCSETUP_RS)
    # (A Mac's power: what was measured and the detail, each time beside its status.)
    for m in re.finditer(r"\btold\(Status::\w+,\s*" + RUST_STR + r",\s*" + RUST_STR, pcsetup):
        for text in m.groups():
            texts.setdefault(unescape_rust(text), PCSETUP_RS)
    for m in re.finditer(r"\bfact\(\s*" + RUST_STR, pcsetup):
        text = unescape_rust(m.group(1))
        if re.search(r"[A-Za-z]", re.sub(r"\{\w+\}", "", text)):  # one made of placeholders only has nothing to translate
            texts.setdefault(text, PCSETUP_RS)
    config = read(os.path.join(repo, *CONFIG_RS.split("/")))
    exe = re.search(r"const GAME_EXE: &str = " + RUST_STR, config)
    # The paths never chosen, and those that were not taken.
    tables = re.findall(r"const (?:NOT_SET|REFUSED): [^=]*= &\[(.*?)\n\];", config, re.S)
    for m in re.finditer(RUST_STR + r",\s*" + RUST_STR, "\n".join(tables)):
        texts.setdefault(unescape_rust(m.group(2)).replace("{exe}", exe.group(1) if exe else "{exe}"), CONFIG_RS)
    # Why a mod's latest release was not read, or a profile not changed: the sentences of the program, not those of its
    # tests, nor the one about an address nobody types.
    for source in (RELEASES_RS, PROFILES_RS):
        path = os.path.join(repo, *source.split("/"))
        if not os.path.exists(path):
            continue
        for m in re.finditer(r"(?:: &str =\s*|=> )" + RUST_STR, read(path).split("#[cfg(test)]\nmod tests")[0]):
            text = unescape_rust(m.group(1))
            if text.endswith(".") and not text.startswith("Use owner/repo"):
                texts.setdefault(text, source)
    return texts


# ---------------------------------------------------------------------------------------------------- the checks


def extra_plural_keys(lang, en):
    """{key: the English .other it stands beside} of the plural forms lang needs and English does not have. A plural
    family is a .one with its .other: crash.other alone is no plural."""
    bases = [split[0] for split in map(plural_split, en) if split and split[1] == "one" and split[0] + ".other" in en]
    return {"%s.%s" % (base, form): base + ".other" for base in bases for form in EXTRA_PLURAL_FORMS.get(lang, ())}


def check_languages_share_keys(launcher):
    tables, problems = load_locales(launcher)
    en = tables.get(SOURCE_LANGUAGE)
    if en is None:
        return problems
    problems = [p for p in problems if not p.startswith("en.json")]
    for lang in TRANSLATIONS:
        table = tables.get(lang)
        if table is None:
            continue
        expected = set(en) | set(extra_plural_keys(lang, en))
        for key in sorted(expected - set(table)):
            problems.append("%s.json: missing %r" % (lang, key))
        for key in sorted(set(table) - expected):
            problems.append("%s.json: %r is not in en.json" % (lang, key))
    return problems


def same_placeholders(source_key, source, translated):
    """Equal {name} sets; a singular-like form (.one, .zero, .two) may add or drop {n}: 'One item' / '{n} Eintrag'."""
    a, b = placeholders(source), placeholders(translated)
    split = plural_split(source_key) if source_key else None
    if split and split[1] in ("zero", "one", "two"):
        a, b = a - {"n"}, b - {"n"}
    return a == b


def check_placeholders(launcher):
    tables, problems = load_locales(launcher)
    en = tables.get(SOURCE_LANGUAGE)
    if en is None:
        return []
    problems = []
    for lang in TRANSLATIONS:
        extra = extra_plural_keys(lang, en)
        for key, text in tables.get(lang, {}).items():
            split = plural_split(key)
            if split and split[1] == "one" and lang in EXTRA_PLURAL_FORMS and split[0] + ".other" in en:
                source = split[0] + ".other"
            else:
                source = extra.get(key, key)
            if source in en and not same_placeholders(source, en[source], text):
                problems.append("%s.json: placeholders differ for %r: %r -> %r" % (lang, key, en[source], text))
    return problems


def check_plural_forms(launcher):
    tables, _ = load_locales(launcher)
    problems = []
    for lang in LANGUAGES:
        table = tables.get(lang, {})
        for key in table:
            split = plural_split(key)
            if split and split[1] != "other" and split[0] + ".other" not in table:
                problems.append("%s.json: %r has no %r" % (lang, key, split[0] + ".other"))
    return problems


def check_backend_table(launcher, repo):
    tables, problems = load_locales(launcher)
    problems = [p for p in problems if ".backend.json" in p]
    texts = backend_texts(repo)
    for lang in LANGUAGES:
        table = tables.get(lang + ".backend")
        if table is None:
            continue
        name = lang + ".backend.json"
        for text, where in sorted(texts.items()):
            if text not in table:
                problems.append("%s: missing %r (sent by %s)" % (name, text, where))
        for text in sorted(set(table) - set(texts)):
            problems.append("%s: unused entry %r" % (name, text))
        for text, translated in table.items():
            if lang == SOURCE_LANGUAGE:
                if text in texts and translated != text:
                    problems.append("%s: %r must be the same text as its key (English is the identity)" % (name, text))
            elif text in texts and not same_placeholders(None, text, translated):
                problems.append("%s: placeholders differ for %r -> %r" % (name, text, translated))
    return problems


def french_problems(text):
    """What is wrong with the typography of one French text (an empty list when nothing is)."""
    found = []
    for i, ch in enumerate(text):
        before = text[i - 1] if i > 0 else ""
        after = text[i + 1] if i + 1 < len(text) else ""
        if ch == "'":
            found.append("ASCII apostrophe, use ’ (U+2019)")
        elif ch in ":;?!" and before and before not in ":;?!":
            if before == " ":
                found.append("ASCII space before %r, use U+00A0 or U+202F" % ch)
            elif before not in NO_BREAK_SPACES and (after == "" or after.isspace()):
                found.append("no no-break space before %r (U+00A0 or U+202F)" % ch)
        elif ch == "«" and after not in NO_BREAK_SPACES:
            found.append("« must be followed by U+00A0 or U+202F")
        elif ch == "»" and before not in NO_BREAK_SPACES:
            found.append("» must be preceded by U+00A0 or U+202F")
    return found


def check_french_typography(launcher):
    tables, _ = load_locales(launcher)
    problems = []
    for name in ("fr", "fr.backend"):
        for key, text in tables.get(name, {}).items():
            for what in french_problems(text):
                problems.append("%s.json: %r: %s" % (name, key, what))
    return problems


# ---------------------------------------------------------------------------------------------------- main


def run_checks(launcher, repo):
    """Every problem found, sorted and without duplicates."""
    tables, problems = load_locales(launcher)
    checks = (
        lambda: check_used_ids(launcher),
        lambda: check_dynamic_ids(launcher, repo),
        lambda: check_unknown_dynamic_ids(launcher, repo),
        lambda: check_languages_share_keys(launcher),
        lambda: check_placeholders(launcher),
        lambda: check_plural_forms(launcher),
        lambda: check_backend_table(launcher, repo),
        lambda: check_french_typography(launcher),
    )
    for check in checks:
        try:
            problems += check()
        except OSError as error:
            problems.append("cannot read %s" % (error.filename or error))
        except (ValueError, AttributeError, KeyError) as error:
            problems.append("cannot parse the Rust sources (%s); the checker's patterns need an update" % error)
    return sorted(set(problems))


def main(argv=None, launcher=LAUNCHER, repo=REPO):
    problems = run_checks(launcher, repo)
    if problems:
        for problem in problems:
            print(problem)
        return 1
    tables, _ = load_locales(launcher)
    print("i18n ok: %d ids, %d languages" % (len(tables[SOURCE_LANGUAGE]), len(LANGUAGES)))
    return 0


if __name__ == "__main__":
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main(sys.argv[1:]))
