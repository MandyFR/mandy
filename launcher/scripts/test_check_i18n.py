"""Tests of check_i18n.py: each one builds a temporary tree (launcher/src, the locale files, the Rust sources) and
calls the checker's functions on it.

    python -m unittest discover -s launcher/scripts -p "test_*.py"
"""

import contextlib
import io
import json
import os
import tempfile
import unittest

import check_i18n as ci

NB = "\u00a0"
NNB = "\u202f"
LANGS = ("en", "fr", "de", "es", "pt", "ru")
TRANSLATED = ("fr", "de", "es", "pt", "ru")

SETTINGS_RS = """
const fn c(text: &'static str, value: f64) -> Choice {
    Choice { text, value }
}

const SWITCH: &[Choice] = &[c("off", 0.0), c("on", 1.0)];
const QUALITY: &[Choice] = &[c("low", 0.0), c("high", 3.0)];

impl Target {
    pub const fn layer_default(self) -> Option<&'static str> {
        match self {
            Target::Field { .. } => None,
            Target::Upscaler => Some("DLSS where the card has it, else FSR"),
            Target::Sharpening => Some("off"),
            Target::HudScale => Some("100%"),
            Target::Exposure => Some("0.0 EV"),
        }
    }

    pub const fn in_block(self) -> bool {
        true
    }
}

pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "upscaler",
        page: Page::Picture,
        label: "Upscaler",
        about: "What upscales the picture.",
        target: Target::Upscaler,
        choices: &[
            c("off", 0.0),
            c("Native/DLAA", 1.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "reflex",
        page: Page::Picture,
        label: "Reflex",
        about: "Latency mode.",
        target: Target::Reflex,
        choices: SWITCH,
        when: When::Now,
        env: None,
    },
    untested("mirror_quality", "Mirror quality", "Quality of mirror reflections.", 0x4bc, Kind::I32, QUALITY, When::Reset),
    untested("desired_fps", "Desired frame rate", "A frame rate the title keeps.", 0x49c, Kind::U32, &[c("30", 30.0), c("1.5x", 1.5), c("-0.5", -0.5), c("0.5", 0.5)], When::Now),
];
"""

RUNTIMES_RS = """
const PACKAGES: &[Package] = &[
    Package {
        name: "D3D12",
        detail: "Microsoft’s Direct3D 12 runtime.",
    },
    Package {
        name: "SDL",
        detail: "Window and controller support.",
    },
];
"""

PCSETUP_RS = """
fn check_pagefile(facts: &Facts) -> Check {
    let title = "Windows pagefile";
    match facts.pagefile {
        Some(Pagefile::Managed) => Check::new("pagefile", title, Status::Ok, "System managed: Windows grows it."),
        Some(Pagefile::None) => Check::new("pagefile", title, Status::Bad, "Turned off. The game needs one.")
            .fix("Set to System Managed", true, true),
        None => Check::new("pagefile", title, Status::Info, format!("Custom, up to {} GB.", 4)),
    }
}

fn check_gpu(facts: &Facts) -> Check {
    let title = "Graphics card";
    Check::new(
        "gpu",
        title,
        Status::Info,
        "Could not be read.",
    )
}

fn hags_check(title: &'static str, mode: Option<u32>) -> Check {
    match mode {
        Some(2) => Check::new("hags", title, Status::Ok, "On.").facts(Some(fact("On", [])), expected),
        _ => Check::new("hags", title, Status::Ok, "Windows default.").facts(
            Some(fact("{used} of {total} GB used", [("used", a), ("total", b)])),
            expected,
        ),
    }
}
"""

PROCESS_RS = """
/// The cause of a failed run.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CrashReason {
    AccessViolation,
    /// Device lost.
    DeviceLost,
    OutOfMemory,
    Other,
}
"""

# The ids the fixture sources above need.
DYNAMIC = [
    "setting.upscaler.label",
    "setting.upscaler.hint",
    "setting.upscaler.choice.off",
    "setting.upscaler.choice.native_dlaa",
    "setting.reflex.label",
    "setting.reflex.hint",
    "setting.reflex.choice.off",
    "setting.reflex.choice.on",
    "setting.mirror_quality.label",
    "setting.mirror_quality.hint",
    "setting.mirror_quality.choice.low",
    "setting.mirror_quality.choice.high",
    "setting.desired_fps.label",
    "setting.desired_fps.hint",
    "setting.desired_fps.choice.30",
    "setting.desired_fps.choice.1_5x",
    "setting.desired_fps.choice.minus_0_5",
    "setting.desired_fps.choice.0_5",
    "check.pagefile.title",
    "check.pagefile.fix",
    "check.gpu.title",
    "check.hags.title",
    "crash.access_violation",
    "crash.device_lost",
    "crash.out_of_memory",
    "crash.other",
]

CONFIG_RS = """
pub const GAME_EXE: &str = "game.exe";

const NOT_SET: &[(&str, &str)] = &[
    ("gameDir", "The game folder is not set: choose the one with {exe}."),
    ("cacheDir", "The cache folder is not set."),
];

const REFUSED: &[(&str, &str)] = &[
    ("gameDir", "The game is not there: no {exe}."),
];

const OTHER: &[(&str, &str)] = &[("a", "Not a text of the launcher.")];
"""

BACKEND = [
    "The game folder is not set: choose the one with game.exe.",
    "The cache folder is not set.",
    "The game is not there: no game.exe.",
    "Microsoft’s Direct3D 12 runtime.",
    "Window and controller support.",
    "System managed: Windows grows it.",
    "Turned off. The game needs one.",
    "Could not be read.",
    "On.",
    "On",
    "Windows default.",
    "{used} of {total} GB used",
]


class Tree:
    """A temporary repository: <root>/launcher/src, <root>/launcher/src-tauri/src, <root>/crates/..."""

    def __init__(self, test):
        self._dir = tempfile.TemporaryDirectory()
        test.addCleanup(self._dir.cleanup)
        self.repo = self._dir.name
        self.launcher = os.path.join(self.repo, "launcher")
        self.src = os.path.join(self.launcher, "src")
        self.locales = os.path.join(self.src, "lib", "i18n", "locales")

    def write(self, rel, text):
        path = os.path.join(self.repo, *rel.split("/"))
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)

    def source(self, name, text):
        self.write("launcher/src/" + name, text)

    def locale(self, lang, table):
        self.write("launcher/src/lib/i18n/locales/%s.json" % lang, json.dumps(table, ensure_ascii=False, indent=2))

    def backend(self, lang, table):
        self.write("launcher/src/lib/i18n/locales/%s.backend.json" % lang, json.dumps(table, ensure_ascii=False))

    def rust(self):
        self.write("crates/leonida-game/src/settings.rs", SETTINGS_RS)
        self.write("launcher/src-tauri/src/runtimes.rs", RUNTIMES_RS)
        self.write("launcher/src-tauri/src/pcsetup.rs", PCSETUP_RS)
        self.write("launcher/src-tauri/src/process.rs", PROCESS_RS)
        self.write("launcher/src-tauri/src/config.rs", CONFIG_RS)

    def all_locales(self, ids, fr=None):
        """Every language gets the same ids (text '<lang>:<id>'), and Russian the two more forms of each plural; fr can
        be given its own table."""
        for lang in LANGS:
            own = list(ids)
            if lang == "ru":
                own += [i[: -len("one")] + form for i in ids if i.endswith(".one") for form in ("few", "many")]
            self.locale(lang, {i: lang + ":" + i for i in own})
        if fr is not None:
            self.locale("fr", fr)

    def all_backends(self, keys):
        for lang in TRANSLATED:
            self.backend(lang, {k: lang + "~" + k.replace(":", NB + ":") for k in keys})
        self.backend("en", {k: k for k in keys})


def has(problems, *needles):
    return any(all(n in p for n in needles) for p in problems)


class ChoiceId(unittest.TestCase):
    def test_slug(self):
        self.assertEqual(ci.choice_id("upscaler", "Native/DLAA"), "setting.upscaler.choice.native_dlaa")
        self.assertEqual(ci.choice_id("k", "1.5x"), "setting.k.choice.1_5x")

    def test_signed_values_do_not_collide(self):
        self.assertEqual(ci.choice_id("exposure", "-0.25"), "setting.exposure.choice.minus_0_25")
        self.assertEqual(ci.choice_id("exposure", "+0.25"), "setting.exposure.choice.plus_0_25")
        self.assertEqual(ci.choice_id("k", "-1"), "setting.k.choice.minus_1")
        self.assertEqual(ci.choice_id("k", "1"), "setting.k.choice.1")
        self.assertEqual(ci.choice_id("k", "a-b"), "setting.k.choice.a_b")  # only a LEADING sign is spelled out
        self.assertEqual(ci.choice_id("k", "1+"), "setting.k.choice.1")

    def test_runs_collapse_and_trim(self):
        self.assertEqual(ci.choice_id("k", "  2 levels -- down! "), "setting.k.choice.2_levels_down")
        self.assertEqual(ci.choice_id("k", "50%"), "setting.k.choice.50")


class StaticIds(unittest.TestCase):
    def test_static_ids_found(self):
        tree = Tree(self)
        tree.source("a.ts", "const x = t('a.b')\n")
        tree.source("b.svelte", "<p>{tn('c.d', n)}</p>\n")
        tree.source("c.svelte.ts", 'export const y = t("a.b", { n: 1 })\n')
        self.assertEqual(set(ci.static_ids(tree.src)), {"a.b", "c.d.one", "c.d.other"})

    def test_ignores_tests_other_calls_and_dynamic_ids(self):
        tree = Tree(self)
        tree.source("a.test.ts", "t('only.in.test')\n")
        tree.source("a.svelte.test.ts", "t('only.in.svelte.test')\n")
        tree.source("lib/vitest-setup.ts", "t('only.in.setup')\n")
        tree.source("d.ts", "format('x.y'); obj.t('m.n'); tId('p.q', 'raw'); t(`r.${s}`); t(name)\n")
        self.assertEqual(set(ci.static_ids(tree.src)), set())

    def test_literal_equal_to_an_en_key_counts_as_used(self):
        tree = Tree(self)
        tree.source("fields.ts", "export const rows = [{ label: 'tab.audio', other: 'not.a.key' }]\n")
        tree.source("n.ts", "const plural = 'c.d'\n")
        used = ci.used_ids(tree.src, {"tab.audio", "tab.video", "c.d.one", "c.d.other", "c.d.few"})
        self.assertEqual(used, {"tab.audio", "c.d.one", "c.d.other", "c.d.few"})

    def test_missing_id_fails(self):
        tree = Tree(self)
        tree.source("a.ts", "t('a.b'); tn('c.d', 2); t('A sentence, not an id')\n")
        tree.all_locales(["a.b", "c.d.one"])
        problems = ci.check_used_ids(tree.launcher)
        self.assertTrue(has(problems, "c.d.other"))
        self.assertTrue(has(problems, "A sentence, not an id"))
        self.assertFalse(has(problems, "'a.b'"))

    def test_unused_id_fails(self):
        tree = Tree(self)
        tree.source("a.ts", "t('a.b')\n")
        tree.all_locales(["a.b", "x.unused", "setting.k.label", "check.k.title", "crash.k", "note.k"])
        problems = ci.check_used_ids(tree.launcher)
        self.assertEqual(len(problems), 1)
        self.assertTrue(has(problems, "x.unused"))

    def test_plural_forms_of_a_used_base_are_used(self):
        tree = Tree(self)
        tree.source("a.ts", "tn('c.d', n)\n")
        tree.all_locales(["c.d.one", "c.d.other", "c.d.few"])
        self.assertEqual(ci.check_used_ids(tree.launcher), [])


class OfAMac(unittest.TestCase):
    def test_a_text_for_macs_goes_with_the_one_it_stands_in_for(self):
        self.assertEqual([ci.usual_id("a.b.mac"), ci.usual_id("a.b")], ["a.b", "a.b"])
        tree = Tree(self)
        tree.source("a.ts", "t('a.b')\n")
        tree.all_locales(["a.b"])
        tree.locale("en", {"a.b": "{n} on a PC", "a.b.mac": "On a Mac"})
        self.assertEqual(ci.check_used_ids(tree.launcher), [])
        tree.locale("en", {"a.b": "{n} on a PC", "a.b.mac": "{more}", "no.such.mac": "x"})
        problems = ci.check_used_ids(tree.launcher)
        self.assertTrue(has(problems, "there is no 'no.such'"), problems)
        self.assertTrue(has(problems, "'a.b.mac'", "placeholder"), problems)


class DynamicIds(unittest.TestCase):
    def test_dynamic_ids_required(self):
        tree = Tree(self)
        tree.rust()
        tree.all_locales(DYNAMIC)
        self.assertEqual(ci.check_dynamic_ids(tree.launcher, tree.repo), [])

    def test_each_missing_dynamic_id_is_reported(self):
        tree = Tree(self)
        tree.rust()
        tree.all_locales([i for i in DYNAMIC if i not in (
            "setting.reflex.hint",
            "setting.upscaler.choice.native_dlaa",
            "setting.desired_fps.choice.1_5x",
            "check.pagefile.fix",
            "check.hags.title",
            "crash.device_lost",
        )])
        problems = ci.check_dynamic_ids(tree.launcher, tree.repo)
        for missing in ("setting.reflex.hint", "setting.upscaler.choice.native_dlaa", "setting.desired_fps.choice.1_5x",
                        "check.pagefile.fix", "check.hags.title", "crash.device_lost"):
            self.assertTrue(has(problems, missing), missing)
        self.assertEqual(len(problems), 6)

    def test_same_slug_for_two_choices_fails(self):
        tree = Tree(self)
        tree.write(
            "crates/leonida-game/src/settings.rs",
            'pub const SETTINGS: &[Setting] = &[\n    Setting {\n        key: "k",\n        label: "K",\n'
            '        about: "K.",\n        choices: &[c("1.5", 1.5), c("1 5", 2.0)],\n    },\n];\n',
        )
        tree.write("launcher/src-tauri/src/pcsetup.rs", "")
        tree.write("launcher/src-tauri/src/process.rs", "enum CrashReason {\n    Other,\n}\n")
        tree.all_locales(["setting.k.label", "setting.k.hint", "setting.k.choice.1_5", "crash.other"])
        self.assertTrue(has(ci.check_dynamic_ids(tree.launcher, tree.repo), "same id"))

    def test_a_key_and_its_choices_may_be_constants(self):
        text = (
            'pub const FAR: &str = "far_away";\nconst NITS: &[Choice] = numbers![\n    80, 100,\n    2.5,\n];\n'
            'pub const SETTINGS: &[Setting] = &[\n    Setting {\n        key: "k",\n        choices: NITS,\n    },\n'
            '    untested(FAR, "Far", "Far.", 0x1, Kind::F32, &[c("0.5", 0.5)], When::Now),\n];\n'
        )
        self.assertEqual(ci.parse_settings(text), [("k", ["80", "100", "2.5"]), ("far_away", ["0.5"])])


PROGRESS_TS = """export type NoteId = 'first_start' | 'made_again'

export const NOTE_PREFIXES: Record<NoteId, string> = {
  first_start: 'First start with this pipeline list',
  made_again: "The pipeline list's precompile",
  other: 'pipelines: the list was made before',
}

const NOTE_IDS = Object.keys(NOTE_PREFIXES) as NoteId[]
"""


class UnknownDynamicIds(unittest.TestCase):
    def tree(self, ids, progress=True):
        tree = Tree(self)
        tree.rust()
        if progress:
            tree.source("lib/state/progress.ts", PROGRESS_TS)
        tree.all_locales(ids)
        return tree

    def test_known_ids_pass(self):
        ids = DYNAMIC + ["crash.prepare.access_violation", "note.first_start", "note.made_again", "note.other"]
        tree = self.tree(ids)
        self.assertEqual(ci.check_unknown_dynamic_ids(tree.launcher, tree.repo), [])

    def test_ids_without_a_source_fail(self):
        ids = DYNAMIC + ["setting.nope.label", "setting.nope.choice.x", "check.nope.title", "crash.nope", "note.nope"]
        tree = self.tree(ids)
        problems = ci.check_unknown_dynamic_ids(tree.launcher, tree.repo)
        self.assertEqual(len(problems), 5)
        for unknown in ("setting.nope.label", "setting.nope.choice.x", "check.nope.title", "crash.nope", "note.nope"):
            self.assertTrue(has(problems, unknown), unknown)

    def test_only_the_front_end_crash_id_is_an_exception(self):
        tree = self.tree(DYNAMIC + ["crash.prepare.out_of_memory", "crash.access_violation.extra"])
        self.assertEqual(len(ci.check_unknown_dynamic_ids(tree.launcher, tree.repo)), 2)

    def test_note_ids_without_progress_ts_are_all_unknown(self):
        tree = self.tree(DYNAMIC + ["note.first_start", "note.made_again"], progress=False)
        problems = ci.check_unknown_dynamic_ids(tree.launcher, tree.repo)
        self.assertEqual(len(problems), 2)
        self.assertTrue(has(problems, "note.first_start", "NOTE_PREFIXES"))

    def test_no_note_ids_and_no_progress_ts_is_fine(self):
        tree = self.tree(DYNAMIC, progress=False)
        self.assertEqual(ci.check_unknown_dynamic_ids(tree.launcher, tree.repo), [])


class Languages(unittest.TestCase):
    def test_languages_share_keys(self):
        tree = Tree(self)
        tree.all_locales(["a", "b"])
        tree.locale("de", {"a": "x", "c": "y"})
        tree.locale("es", {"a": "x", "b": "y"})
        problems = ci.check_languages_share_keys(tree.launcher)
        self.assertTrue(has(problems, "de", "missing", "'b'"))
        self.assertTrue(has(problems, "de", "not in en", "'c'"))
        self.assertFalse(has(problems, "es.json"))
        self.assertFalse(has(problems, "fr.json"))
        self.assertFalse(has(problems, "pt.json"))

    def test_a_missing_locale_file_is_a_problem(self):
        tree = Tree(self)
        tree.all_locales(["a"])
        os.remove(os.path.join(tree.locales, "pt.json"))
        self.assertTrue(has(ci.check_languages_share_keys(tree.launcher), "pt.json"))

    def test_placeholders_match(self):
        tree = Tree(self)
        tree.all_locales(["a", "b", "c.one", "c.other"])
        tree.locale("en", {"a": "{n} of {total}", "b": "Hello", "c.one": "One item", "c.other": "{n} items"})
        tree.locale("de", {"a": "{n} von {total}", "b": "Hallo", "c.one": "{n} Eintrag", "c.other": "{n} Einträge"})
        tree.locale("es", {"a": "{n} de {totl}", "b": "Hola {x}", "c.one": "Uno", "c.other": "{n} cosas"})
        tree.locale("fr", {"a": "{n} sur {total}", "b": "Salut", "c.one": "{n} élément", "c.other": "Rien"})
        tree.locale("pt", {"a": "{n} de {total}", "b": "Olá", "c.one": "Um", "c.other": "{n} itens"})
        tree.locale("ru", {"a": "{n} из {total}", "b": "Привет", "c.one": "{n} пункт", "c.other": "{n} пункта"})
        problems = ci.check_placeholders(tree.launcher)
        self.assertTrue(has(problems, "es", "'a'"))
        self.assertTrue(has(problems, "es", "'b'"))
        self.assertTrue(has(problems, "fr", "'c.other'"))
        self.assertFalse(has(problems, "de.json"))  # {n} may come and go on a singular form
        self.assertFalse(has(problems, "'c.one'"))
        self.assertEqual(len(problems), 3)

    def test_russian_needs_few_and_many(self):
        tree = Tree(self)
        tree.all_locales(["a", "c.one", "c.other"])
        self.assertFalse(has(ci.check_languages_share_keys(tree.launcher), "'"))  # no key is missing or unknown
        tree.locale("ru", {"a": "x", "c.one": "x", "c.few": "x", "c.other": "x", "a.few": "x"})
        tree.locale("de", {"a": "x", "c.one": "x", "c.few": "x", "c.other": "x"})
        problems = [p for p in ci.check_languages_share_keys(tree.launcher) if "file not found" not in p]
        self.assertTrue(has(problems, "ru.json", "missing", "'c.many'"))
        self.assertTrue(has(problems, "ru.json", "not in en", "'a.few'"))
        self.assertTrue(has(problems, "de.json", "not in en", "'c.few'"))  # only where the language has the form
        self.assertEqual(len(problems), 3)

    def test_russian_plural_forms_all_carry_the_count(self):
        tree = Tree(self)
        tree.all_locales(["c.one", "c.other"])
        tree.locale("en", {"c.one": "One line", "c.other": "{n} lines"})
        for lang in ("fr", "de", "es", "pt"):
            tree.locale(lang, {"c.one": "x", "c.other": "{n} x"})
        good = {"c.one": "{n} строка", "c.few": "{n} строки", "c.many": "{n} строк", "c.other": "{n} строки"}
        tree.locale("ru", good)
        self.assertEqual(ci.check_placeholders(tree.launcher), [])
        tree.locale("ru", dict(good, **{"c.one": "Одна строка", "c.many": "{m} строк"}))
        problems = ci.check_placeholders(tree.launcher)
        self.assertTrue(has(problems, "ru.json", "'c.one'"))  # 21 is "one" too
        self.assertTrue(has(problems, "ru.json", "'c.many'"))
        self.assertEqual(len(problems), 2)

    def test_plural_needs_other(self):
        tree = Tree(self)
        tree.all_locales(["x.one", "x.other", "y.one", "y.other"])
        tree.locale("fr", {"x.one": "un", "y.one": "un", "y.other": "des"})
        tree.locale("en", {"x.one": "one", "y.one": "one", "y.other": "many"})
        problems = ci.check_plural_forms(tree.launcher)
        self.assertTrue(has(problems, "fr", "x.one", "x.other"))
        self.assertTrue(has(problems, "en", "x.one", "x.other"))
        self.assertEqual(len(problems), 2)


class BackendTable(unittest.TestCase):
    def test_backend_texts_extracted_from_rust(self):
        tree = Tree(self)
        tree.rust()
        self.assertEqual(sorted(ci.backend_texts(tree.repo)), sorted(BACKEND))

    def test_backend_table(self):
        tree = Tree(self)
        tree.rust()
        tree.all_backends(BACKEND)
        self.assertEqual(ci.check_backend_table(tree.launcher, tree.repo), [])

    def test_missing_and_unused_entries_fail(self):
        tree = Tree(self)
        tree.rust()
        tree.all_backends(BACKEND)
        table = {k: k for k in BACKEND if k != "On."}
        table["Gone text."] = "x"
        tree.backend("de", table)
        problems = ci.check_backend_table(tree.launcher, tree.repo)
        self.assertTrue(has(problems, "de.backend.json", "missing", "'On.'"))
        self.assertTrue(has(problems, "de.backend.json", "unused", "'Gone text.'"))
        self.assertEqual(len(problems), 2)

    def test_backend_placeholders_match(self):
        tree = Tree(self)
        tree.rust()
        tree.all_backends(BACKEND)
        table = {k: "x" for k in BACKEND}
        table["{used} of {total} GB used"] = "{used} sur {all} Go"
        tree.backend("es", table)
        self.assertTrue(has(ci.check_backend_table(tree.launcher, tree.repo), "es.backend.json", "placeholders"))


    def test_english_backend_table_is_the_identity(self):
        tree = Tree(self)
        tree.rust()
        tree.all_backends(BACKEND)
        table = {k: k for k in BACKEND}
        table["On."] = "Turned on."
        tree.backend("en", table)
        problems = ci.check_backend_table(tree.launcher, tree.repo)
        self.assertTrue(has(problems, "en.backend.json", "'On.'", "same"))
        self.assertEqual(len(problems), 1)

    def test_english_backend_table_missing_and_unused_entries_fail(self):
        tree = Tree(self)
        tree.rust()
        tree.all_backends(BACKEND)
        table = {k: k for k in BACKEND if k != "On."}
        table["Gone text."] = "Gone text."
        tree.backend("en", table)
        problems = ci.check_backend_table(tree.launcher, tree.repo)
        self.assertTrue(has(problems, "en.backend.json", "missing", "'On.'"))
        self.assertTrue(has(problems, "en.backend.json", "unused", "'Gone text.'"))
        self.assertEqual(len(problems), 2)

    def test_english_backend_file_is_required(self):
        tree = Tree(self)
        tree.rust()
        tree.all_backends(BACKEND)
        os.remove(os.path.join(tree.locales, "en.backend.json"))
        self.assertTrue(has(ci.check_backend_table(tree.launcher, tree.repo), "en.backend.json", "not found"))


class FrenchTypography(unittest.TestCase):
    def fr(self, text):
        tree = Tree(self)
        tree.locale("fr", {"k": text})
        tree.backend("fr", {"English": text})
        return ci.check_french_typography(tree.launcher)

    def test_french_typography(self):
        self.assertTrue(self.fr("Prêt :"))  # ASCII space before the colon
        self.assertEqual(self.fr("Prêt" + NB + ":"), [])
        self.assertEqual(self.fr("Prêt" + NNB + ":"), [])
        self.assertEqual(self.fr("Prêt" + NB + "!"), [])
        self.assertTrue(self.fr("Prêt!"))  # nothing before the exclamation mark
        self.assertTrue(self.fr("Prêt ?"))
        self.assertTrue(self.fr("Un ; deux"))
        self.assertEqual(self.fr("Un" + NB + "; deux"), [])
        self.assertTrue(self.fr("l'heure"))
        self.assertEqual(self.fr("l\u2019heure"), [])
        self.assertEqual(self.fr("« x »".replace(" ", NB)), [])
        self.assertEqual(self.fr("«" + NNB + "x" + NNB + "»"), [])
        self.assertTrue(self.fr("« x »"))
        self.assertTrue(self.fr("«x»"))
        self.assertTrue(self.fr("«" + NB + "x »"))

    def test_colon_inside_a_token_is_left_alone(self):
        self.assertEqual(self.fr("Il est 12:30 sur https://x.y et C:\\jeu"), [])
        self.assertEqual(self.fr("Vraiment" + NB + "?!"), [])
        self.assertEqual(self.fr("{n} sur {total}" + NB + ": ok"), [])

    def test_only_french_is_checked_and_both_files(self):
        tree = Tree(self)
        tree.locale("de", {"k": "Bereit :"})
        tree.backend("de", {"English": "Bereit :"})
        tree.locale("fr", {"k": "Bien"})
        tree.backend("fr", {"English": "Bien :"})
        problems = ci.check_french_typography(tree.launcher)
        self.assertEqual(len(problems), 1)
        self.assertTrue(has(problems, "fr.backend.json"))


class Main(unittest.TestCase):
    def run_main(self, tree):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = ci.main([], launcher=tree.launcher, repo=tree.repo)
        return code, out.getvalue()

    def good_tree(self):
        tree = Tree(self)
        tree.rust()
        tree.source("a.ts", "t('nav.play'); tn('play.after', n)\n")
        tree.all_locales(["nav.play", "play.after.one", "play.after.other"] + DYNAMIC)
        tree.all_backends(BACKEND)
        return tree

    def test_ok(self):
        tree = self.good_tree()
        code, out = self.run_main(tree)
        self.assertEqual(code, 0, out)
        self.assertEqual(out.strip(), "i18n ok: %d ids, 6 languages" % (3 + len(DYNAMIC)))

    def test_problems_are_printed_sorted_and_exit_1(self):
        tree = self.good_tree()
        tree.source("b.ts", "t('zzz.missing'); t('aaa.missing')\n")
        code, out = self.run_main(tree)
        lines = out.strip().splitlines()
        self.assertEqual(code, 1)
        self.assertEqual(lines, sorted(lines))
        self.assertEqual(len(lines), 2)
        self.assertNotIn("i18n ok", out)

    def test_unreadable_rust_source_is_a_problem(self):
        tree = self.good_tree()
        os.remove(os.path.join(tree.repo, "launcher", "src-tauri", "src", "process.rs"))
        code, out = self.run_main(tree)
        self.assertEqual(code, 1)
        self.assertIn("process.rs", out)


if __name__ == "__main__":
    unittest.main()
