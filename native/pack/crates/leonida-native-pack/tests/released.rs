//! Whether who has the last release's pack gets every program that the converter makes otherwise since. Tests alone.
//!
//! A pack of the number before is gone on from: the next one takes from it every program that no line of `CHANGED` (`src/lib.rs`) names. So a program that comes out
//! otherwise and is not named stays as it was with everybody who had a pack already, for good, and nothing says so. Eleven programs behind the reflections
//! did on the way to 2.2.6 (8ef8bb0643 changed them and named none).
//!
//! No program of the game is in this repository, so nothing is translated here. It goes by the text of the converter's source, without its comments, its
//! blank lines and its tests, in two parts:
//!
//! - **By program.** The converter names programs by numbers of 64 bits, in tables of many forms. Every such number in `emit` is looked for, wherever it
//!   stands, so a table that comes later is watched as well. What goes with it is its entry of the table and the constants that the entry names. That is
//!   held against the converter of the last release, which git has: the newest `v` tag behind the commit, and the number of its packs as it stands there.
//!   So nothing has to be noted at a release. Until there is its tag, what is ahead of it may still be named for the number it brings; from then on that
//!   number is out, and a program that changes once more needs the next one. On the release's own commit it is held against the one before. Where git
//!   does not have the release (a copy of the sources without it, a clone without its tags) this cannot look: it says so and does not fail. The pack has
//!   such tables, too (`FOG`, `COUNTS`): they count as the converter's, and so do the programs we wrote ourselves (`shaders/replace`), with all that they
//!   include (`build.rs` lays headers in front of some that stand in none of them: such a one counts for all of ours): every pack that is made has them
//!   as they are now, but none is made without another number, so a changed text needs that and no name. One that is taken away leaves our old one in the
//!   packs: it needs a name. A program may be named for some kinds of card alone; whether those are all that its table is for, this does not know.
//!
//!   Nothing counts as named while the number of the packs (`PACK_IS`) is that of the release: nobody's pack is made again then.
//! - **The rest**, all the source without those entries. Which programs a change there alters, nobody can say from here: whoever changes it looks at two
//!   packs, and says so in `kept/looked_at.txt`. Which of the kinds of card takes an entry is said in code, so that is in here as well, and so are the
//!   tables that go by a program's code and not by its number ([`BY_CODE`]), and the steps of the pack through which a program goes ([`STEPS`]).
//!   Which kinds of card a change touches it does say, as far as that shows: by what each kind has switched on, and by some programs made up here
//!   that are translated for each ([`by_card`]).
//!
//! So a program that no table names by its number is never named here, and that the rest was looked at is somebody's word. Not watched at all: the crates
//! that the converter uses, how ours are compiled (`build.rs`), and what makes a pack of the programs behind [`STEPS`].
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use leonida_native_pack::{Anew, Card, is_made_anew, make, program, set_card};
use leonida_native_shader::{SWITCHES, emit};

#[path = "../../leonida-native-shader/tests/page_boundaries/page_boundary_input.rs"]
#[allow(dead_code)]
mod page_boundary_input;

/// The tables whose numbers are those of a program's code. (A file that is one table goes by its name.)
const BY_CODE: [&str; 7] = ["code.rs", "moved.rs", "lds_bytes.rs", "probes.rs", "rules.rs", "CABLES", "TAPS_TWICE"];
/// Numbers in `emit` that are no program's: what a digest begins with and goes on by.
const NO_PROGRAMS: [u64; 3] = [0xcbf2_9ce4_8422_2325, 0x0000_0100_0000_01b3, 0x517c_c1b7_2722_0a95];
/// Programs whose entry is another than in a release and whose translation is the same, by the number of that release's packs: a table that got another
/// name, say. Only where the two translations were held against each other.
const AS_BEFORE: &[(u32, u64)] = &[];
/// The kinds of card there are packs for, and that of a card without barycentrics, which gets programs of its own. (One without rays has a kind of its own as well.)
const CARDS: [&str; 7] = ["nvidia-32", "amd-64-rdna2", "amd-64-rdna3", "amd-64-later", "intel-32", "intel-32-without-barycentrics", "other-32"];
/// The files of the pack that have tables of programs of their own, by the names they have here.
const OF_THE_PACK: [(&str, &str); 3] =
    [("pack/lib.rs", "leonida-native-pack/src/lib.rs"), ("pack/ours.rs", "leonida-native-pack/src/ours.rs"), (BINDINGS, "leonida-native-pack/src/bindings.rs")];
/// What a program binds, written beside its code: all of it is a step.
const BINDINGS: &str = "pack/bindings.rs";
/// The functions and figures of the pack that say how a program is translated, and for which card.
const STEPS: [(&str, &str); 15] = [
    ("pack/lib.rs", "NULL_VIEW"),
    ("pack/lib.rs", "LAST_VIEW"),
    ("pack/lib.rs", "set_card"),
    ("pack/lib.rs", "native"),
    ("pack/lib.rs", "bound"),
    ("pack/lib.rs", "by_program"),
    ("pack/lib.rs", "by_program_on"),
    ("pack/lib.rs", "is_exact"),
    ("pack/lib.rs", "unknown_rows"),
    ("pack/lib.rs", "form"),
    ("pack/lib.rs", "too_much"),
    ("pack/lib.rs", "behind_meshes"),
    ("pack/lib.rs", "behind_meshes_that"),
    ("pack/ours.rs", "has"),
    ("pack/ours.rs", "has_for"),
];
/// The programs we wrote ourselves, a file each and more, by their numbers.
const REPLACED: &str = "native/pack/shaders/replace";
/// Held by who asks the converter for one card after the other: it has one card at a time.
static ONE_CARD: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// The pack's lists of programs that get a second form beside the usual one. Such forms are made for every pack: of the one before only the usual are taken.
const OF_SECOND_FORMS: [&str; 3] = ["REFUSED", "LANES", "STOPPED"];
/// The state that [`what_is_another_since_an_earlier_state`] and [`what_the_number_of_the_packs_touches`] go by: a name of git's. No other test asks for it.
const BASE: &str = "LEONIDA_PACK_BASE";
/// Set where a build is for the players (`scripts/build_native.ps1 -Release`): this fails then where it cannot look.
const MUST_LOOK: &str = "LEONIDA_PACK_MUST_LOOK";
/// In `kept/looked_at.txt` until somebody says it.
const SAY_HOW: &str = "SAY HERE HOW IT WAS LOOKED AT";

const NONE: usize = usize::MAX;

/// The words of Rust source, without comments and white space. A number is the same however it is written.
fn words(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    let is_word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80;
    let mut all = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let from = i;
        if at(i).is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b[i..].starts_with(b"//") {
            while i < b.len() && at(i) != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i..].starts_with(b"/*") {
            let mut deep = 0;
            loop {
                match (at(i), at(i + 1)) {
                    (b'/', b'*') => (deep, i) = (deep + 1, i + 2),
                    (b'*', b'/') => (deep, i) = (deep - 1, i + 2),
                    _ => i += 1,
                }
                if deep == 0 || i >= b.len() {
                    break;
                }
            }
            continue;
        }
        // Text: with a `b` or `c` before it, and as it stands with an `r`.
        let quote = i + usize::from(matches!(at(i), b'b' | b'c'));
        let raw = quote + usize::from(at(quote) == b'r');
        let marks = (raw..).take_while(|&k| at(k) == b'#').count();
        if raw > quote && at(raw + marks) == b'"' {
            i = raw + marks + 1;
            while i < b.len() && !(at(i) == b'"' && (1..=marks).all(|k| at(i + k) == b'#')) {
                i += 1;
            }
            i += 1 + marks;
        } else if at(quote) == b'"' {
            i = quote + 1;
            while i < b.len() && at(i) != b'"' {
                i += 1 + usize::from(at(i) == b'\\');
            }
            i += 1;
        } else if at(quote) == b'\'' {
            // A character, or a lifetime: that has no second mark behind its first letter.
            let letter = text[quote + 1..].chars().next().map_or(1, char::len_utf8);
            i = quote + 1;
            if at(i) == b'\\' {
                i += 2;
                while i < b.len() && at(i) != b'\'' {
                    i += 1;
                }
                i += 1;
            } else if at(i + letter) == b'\'' {
                i += letter + 1;
            } else {
                while is_word(at(i)) {
                    i += 1;
                }
            }
        } else if is_word(at(i)) {
            while is_word(at(i)) {
                i += 1;
            }
            if at(from).is_ascii_digit() {
                all.push(text[from..i].replace('_', "").to_ascii_lowercase());
                continue;
            }
        } else {
            i += 1;
        }
        all.push(text[from..i.min(b.len())].to_owned());
    }
    all
}

/// `words` without what is there for tests alone.
fn without_tests(words: Vec<String>) -> Vec<String> {
    let is = |i: usize, what: &str| words.get(i).is_some_and(|w| w == what);
    let open = |i: usize| is(i, "(") || is(i, "[") || is(i, "{");
    let close = |i: usize| is(i, ")") || is(i, "]") || is(i, "}");
    let behind = |mut i: usize| {
        let mut deep = 0;
        while i < words.len() {
            deep += i32::from(open(i)) - i32::from(close(i));
            i += 1;
            if deep == 0 {
                break;
            }
        }
        i
    };
    let mut kept = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let attribute = is(i, "#") && is(i + 1, "[");
        let of_tests = attribute && matches!(words[i + 2..behind(i + 1) - 1].join(" ").as_str(), "test" | "cfg ( test )");
        if !of_tests {
            kept.push(words[i].clone());
            i += 1;
            continue;
        }
        while is(i, "#") && is(i + 1, "[") {
            i = behind(i + 1);
        }
        // What it stands before: up to its body's end, a `;`, or in a list to the `,` or the list's end.
        while i < words.len() && !close(i) {
            let body = is(i, "{");
            let ends = is(i, ";") || is(i, ",");
            i = if open(i) { behind(i) } else { i + 1 };
            if body || ends {
                break;
            }
        }
    }
    kept
}

/// One file of the converter.
struct Source {
    /// From `src` on.
    name: String,
    words: Vec<String>,
    /// The bracket each word stands in, and where it is closed.
    inside: Vec<usize>,
    closed: HashMap<usize, usize>,
}

impl Source {
    fn new(name: &str, text: &str) -> Source {
        // (Git may give the lines other ends here than there.)
        let words = without_tests(words(&text.replace("\r\n", "\n")));
        let (mut open, mut inside, mut closed) = (Vec::new(), Vec::with_capacity(words.len()), HashMap::new());
        for (i, word) in words.iter().enumerate() {
            if matches!(word.as_str(), ")" | "]" | "}") && let Some(from) = open.pop() {
                closed.insert(from, i);
            }
            inside.push(open.last().copied().unwrap_or(NONE));
            if matches!(word.as_str(), "(" | "[" | "{") {
                open.push(i);
            }
        }
        Source { name: name.to_owned(), words, inside, closed }
    }

    /// Where the item begins that the word `i`, or the bracket there, is in: at the word before its name for which `is` says so.
    fn item(&self, i: usize, is: impl Fn(usize) -> bool) -> Option<usize> {
        let level = self.inside[i];
        for k in (0..i).rev() {
            if k == level || self.inside[k] == level && matches!(self.words[k].as_str(), ";" | "}") {
                return None;
            }
            if self.inside[k] == level && is(k) {
                return Some(k);
            }
        }
        None
    }

    /// The `const` or `static` whose value the word `i`, or the bracket there, belongs to.
    fn constant(&self, i: usize) -> Option<usize> {
        self.item(i, |k| matches!(self.words[k].as_str(), "const" | "static") && self.words.get(k + 2).is_some_and(|w| w == ":"))
    }

    /// The word `i` and the brackets around it, from the inside out.
    fn around(&self, i: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(Some(i), |&k| Some(self.inside[k]).filter(|&k| k != NONE))
    }

    /// The constant that begins at `k`, whole.
    fn whole(&self, k: usize) -> &[String] {
        let end = (k..self.words.len()).find(|&i| self.inside[i] == self.inside[k] && self.words[i] == ";");
        &self.words[k..end.unwrap_or(self.words.len())]
    }

    /// The table the word `i` stands in, where it begins and by name, and its entry there from the first word up to behind the last one.
    fn entry(&self, i: usize) -> Option<(usize, String, std::ops::Range<usize>)> {
        // (Not what picks one out of a list.)
        let picks = |open: usize| open > 0 && self.words[open - 1].bytes().last().is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b')' | b']'));
        let table = self.around(i).find(|&open| self.words[open] == "[" && !picks(open))?;
        let ends = |k: usize| k == table || self.closed.get(&table) == Some(&k) || self.inside[k] == table && self.words[k] == ",";
        let from = (table..i).rev().find(|&k| ends(k)).unwrap_or(table) + 1;
        let to = (i..self.words.len()).find(|&k| ends(k)).unwrap_or(self.words.len());
        let file = self.name.rsplit('/').next().unwrap_or_default();
        let name = self.around(table).find_map(|open| self.constant(open));
        Some((table, name.map_or(file, |k| &self.words[k + 1]).to_owned(), from..to))
    }

    /// Whether the word `i` is how many a constant's list has, in its type: `N` of `[u64; N]`. The list says that itself.
    fn is_count(&self, i: usize) -> bool {
        let is = |k: usize, what: &str| self.words.get(k).is_some_and(|w| w == what);
        i > 0
            && is(i - 1, ";")
            && is(i + 1, "]")
            && self.words[i].bytes().all(|c| c.is_ascii_digit())
            && self.around(i).find_map(|open| self.constant(open)).is_some_and(|k| !self.words[k..i].iter().any(|w| w == "="))
    }

    /// The function or the constant `name`, whole.
    fn body(&self, name: &str) -> Option<&[String]> {
        let from = self.words.windows(2).position(|two| matches!(two[0].as_str(), "fn" | "const") && two[1] == name)?;
        if self.words[from] == "const" {
            return Some(self.whole(from));
        }
        let open = (from..self.words.len()).find(|&k| self.words[k] == "{" && self.inside[k] == self.inside[from])?;
        Some(&self.words[from..=*self.closed.get(&open)?])
    }

    /// The function the word `i` stands in.
    fn function(&self, i: usize) -> &str {
        let begins = self.around(i).find_map(|open| self.item(open, |k| self.words[k] == "fn"));
        begins.map_or(self.name.as_str(), |k| &self.words[k + 1])
    }
}

/// The program number `word` is, or could be.
fn number(word: &str) -> Option<u64> {
    let digits = word.strip_prefix("0x")?.trim_end_matches("u64");
    (digits.len() == 16).then(|| u64::from_str_radix(digits, 16).ok())?.filter(|n| !NO_PROGRAMS.contains(n))
}

fn digest(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex()[..16].to_owned()
}

/// What goes with a number: its digest, and the tables it stands in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Held {
    digest: String,
    tables: BTreeSet<String>,
}

/// The converter as it is held against another.
#[derive(Debug, Default)]
struct Converter {
    programs: BTreeMap<u64, Held>,
    codes: BTreeMap<u64, Held>,
    /// The files of ours, by their names ([`REPLACED`]).
    ours: BTreeMap<String, String>,
    /// Those of the lists by which `CHANGED` says what is another.
    said: BTreeSet<u64>,
    rest: String,
}

impl Converter {
    fn of(sources: &[Source]) -> Converter {
        let is_name = |w: &str| w.len() > 2 && w.starts_with(|c: char| c.is_ascii_uppercase()) && w.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_');
        let by_code = |table: &str| BY_CODE.contains(&table);
        // Every constant by its name, for the entries that name one.
        let mut constants: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
        for (s, source) in sources.iter().enumerate() {
            for (k, two) in source.words.windows(3).enumerate() {
                if matches!(two[0].as_str(), "const" | "static") && is_name(&two[1]) && two[2] == ":" {
                    constants.entry(&two[1]).or_default().push((s, k));
                }
            }
        }
        let of_the_pack = |s: usize| sources[s].name.starts_with("pack/");
        // The constants of a name: of the same file, or where that has none of it, of all (the pack's and the converter's apart).
        let named = |s: usize, name: &str| {
            let all = constants.get(name).map_or(&[][..], Vec::as_slice);
            let here = all.iter().any(|c| c.0 == s);
            all.iter().copied().filter(move |c| c.0 == s || !here && of_the_pack(c.0) == of_the_pack(s))
        };
        // The program that the word `i` is, or that the constant is which it names.
        let program = |s: usize, i: usize| {
            let words = &sources[s].words;
            let of = |(s, k): (usize, usize)| match sources[s].whole(k) {
                [_, _, _, kind, _, one] if kind == "u64" => number(one),
                _ => None,
            };
            let is_its_own = i > 0 && matches!(words[i - 1].as_str(), "const" | "static");
            number(&words[i]).or_else(|| named(s, &words[i]).find_map(of).filter(|_| is_name(&words[i]) && !is_its_own))
        };
        // `words` with all that the constants in it say, each once.
        let told = |s: usize, words: &[String]| {
            let mut text = words.join(" ");
            let (mut seen, mut open) = (BTreeSet::new(), vec![(s, words.to_vec())]);
            while let Some((s, words)) = open.pop() {
                for name in words.iter().filter(|w| is_name(w)) {
                    for (of, k) in named(s, name) {
                        if seen.insert((of, k)) {
                            let whole = sources[of].whole(k);
                            _ = write!(text, " ; {}", whole.join(" "));
                            open.push((of, whole.to_vec()));
                        }
                    }
                }
            }
            text
        };
        let mut texts: [BTreeMap<u64, BTreeSet<(String, String)>>; 2] = Default::default();
        let mut said = BTreeSet::new();
        let mut rest = blake3::Hasher::new();
        for (s, source) in sources.iter().enumerate() {
            let mut left_out: Vec<bool> = (0..source.words.len()).map(|i| source.is_count(i)).collect();
            // (In the pack `CHANGED` and the lists it goes by say what is another, and make nothing so.)
            let says = (0..source.words.len()).find(|&k| of_the_pack(s) && source.words[k] == "CHANGED" && k > 0 && source.words[k - 1] == "const").map(|k| source.whole(k - 1));
            let only_says = |i: usize| {
                let list = source.around(i).find_map(|open| source.constant(open)).map(|k| &source.words[k + 1]);
                list.is_some_and(|list| says.is_some_and(|says| says.contains(list)) || OF_SECOND_FORMS.contains(&list.as_str()))
            };
            for i in 0..source.words.len() {
                let Some(program) = program(s, i).filter(|_| source.name.starts_with("emit/") || of_the_pack(s)) else {
                    continue;
                };
                if of_the_pack(s) && only_says(i) {
                    said.insert(program);
                    continue;
                }
                let (table, text) = if let Some((list, table, entry)) = source.entry(i) {
                    // (The `,` behind it goes, too, and not the list's end.)
                    let end = entry.end + usize::from(source.words.get(entry.end).is_some_and(|w| w == ","));
                    // (Not where its name does not tell the list from every other: a program that goes from one to the other has to change something.)
                    let is_alone = match source.constant(list) {
                        Some(k) => constants.get(source.words[k + 1].as_str()).is_some_and(|all| all.iter().filter(|c| of_the_pack(c.0) == of_the_pack(s)).count() == 1),
                        None => source.inside[list] == NONE,
                    };
                    if is_alone && !by_code(&table) {
                        left_out[entry.start..end].fill(true);
                    }
                    (table, told(s, &source.words[entry]))
                } else if let Some(k) = source.constant(i) {
                    (source.words[k + 1].clone(), told(s, source.whole(k)))
                } else {
                    (format!("{}, in code", source.function(i)), String::new())
                };
                // (The converter may have a list of the same name.)
                let is_code = by_code(&table);
                let table = if of_the_pack(s) { format!("pack/{table}") } else { table };
                texts[usize::from(is_code)].entry(program).or_default().insert((table, text));
            }
            if of_the_pack(s) && source.name != BINDINGS {
                for step in STEPS.iter().filter(|step| step.0 == source.name).filter_map(|step| source.body(step.1)) {
                    rest.update(step.join("\n").as_bytes());
                }
                continue;
            }
            rest.update(source.name.as_bytes());
            for (word, _) in source.words.iter().zip(&left_out).filter(|(_, out)| !**out) {
                rest.update(b"\n");
                rest.update(word.as_bytes());
            }
        }
        let [programs, codes] = texts.map(|of| {
            of.into_iter()
                .map(|(program, texts)| {
                    let digest = digest(&texts.iter().map(|(table, text)| format!("{table}: {text}")).collect::<Vec<_>>().join("\n"));
                    (program, Held { digest, tables: texts.into_iter().map(|t| t.0).collect() })
                })
                .collect()
        });
        Converter { programs, codes, ours: BTreeMap::new(), said, rest: rest.finalize().to_hex()[..16].to_owned() }
    }

    /// The one whose files these are, by their names from `src` on.
    fn of_files(files: BTreeMap<String, String>) -> Converter {
        let is_its_own = |name: &str| name.ends_with(".rs") && !name.ends_with("tests.rs") && !name.ends_with("revision.rs");
        Converter::of(&files.iter().filter(|(name, _)| is_its_own(name)).map(|(name, text)| Source::new(name, text)).collect::<Vec<_>>())
    }

    /// The one of this tree.
    fn here() -> &'static Converter {
        static HERE: std::sync::OnceLock<Converter> = std::sync::OnceLock::new();
        HERE.get_or_init(Converter::read)
    }

    fn read() -> Converter {
        let src = here("../leonida-native-shader/src");
        let (mut files, mut folders) = (BTreeMap::new(), vec![src.clone()]);
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display())) {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let name = path.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
                    files.insert(name, std::fs::read_to_string(&path).unwrap());
                }
            }
        }
        files.extend(OF_THE_PACK.map(|(name, path)| (name.to_owned(), std::fs::read_to_string(here("..").join(path)).unwrap())));
        let ours = std::fs::read_dir(here("../../../..").join(REPLACED)).unwrap().map(|entry| entry.unwrap().path());
        let text = |path: &Path| {
            let text = String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned();
            if text.contains('\r') { text.replace("\r\n", "\n") } else { text }
        };
        let ours = ours.filter(|path| path.is_file()).map(|path| (path.file_name().unwrap().to_string_lossy().into_owned(), text(&path)));
        let ours = ours.collect();
        files.extend([replaced(&ours)]);
        Converter { ours, ..Converter::of_files(files) }
    }
}

/// The program that `file` of ours is of: `<number>.<stage>.hlsl`, or what stands beside that.
fn of_ours(file: &str) -> Option<u64> {
    file.split_once('.').filter(|(of, _)| of.len() == 16).and_then(|(of, _)| u64::from_str_radix(of, 16).ok())
}

/// The programs whose files these are, as a list of the pack's.
fn replaced(files: &BTreeMap<String, String>) -> (String, String) {
    let ours: BTreeSet<u64> = files.keys().filter(|file| file.ends_with(".hlsl")).filter_map(|file| of_ours(file)).collect();
    let ours: Vec<String> = ours.iter().map(|hash| format!("0x{hash:016x}")).collect();
    ("pack/replaced.rs".to_owned(), format!("const REPLACED: &[u64] = &[{}];", ours.join(", ")))
}

/// Those of ours, here as in `was`, that are others by a file of theirs or by one they include, and not by a comment alone. A header that none of the files
/// includes is one that `build.rs` lays in front of some (`no_rays.hlsli`, `sound_rays.hlsli`): it counts for all.
fn with_other_texts(was: &BTreeMap<String, String>, is: &BTreeMap<String, String>) -> BTreeSet<u64> {
    // (They are 45 MB: only what differs is read into words.)
    let read = |text: &str| words(&text.replace("\r\n", "\n"));
    let is_same = |file: &String| match (was.get(file), is.get(file)) {
        (Some(was), Some(is)) => was == is || read(was) == read(is),
        _ => false,
    };
    let others: BTreeSet<&str> = was.keys().chain(is.keys()).filter(|file| !is_same(file)).map(String::as_str).collect();
    if others.is_empty() {
        return BTreeSet::new();
    }
    // What a file includes, as it is here; one that is gone from here stands in `others` itself.
    let named = |text: &str| -> Vec<String> { text.match_indices("#include").filter_map(|(at, _)| text[at..].split('"').nth(1)).map(str::to_owned).collect() };
    let includes: BTreeMap<&str, Vec<String>> = is.iter().map(|(file, text)| (file.as_str(), named(text))).collect();
    let included: BTreeSet<&str> = includes.values().flatten().map(String::as_str).collect();
    let in_front = |file: &str| file.ends_with(".hlsli") && !included.contains(file);
    let mut found = BTreeSet::new();
    for program in is.keys().filter_map(|file| of_ours(file)).collect::<BTreeSet<_>>() {
        let is_its_own = |file: &&str| of_ours(file) == Some(program) || in_front(file);
        let mut open: Vec<&str> = was.keys().chain(is.keys()).map(String::as_str).filter(is_its_own).collect();
        let mut seen = BTreeSet::new();
        while let Some(file) = open.pop() {
            if seen.insert(file) {
                open.extend(includes.get(file).into_iter().flatten().map(String::as_str));
            }
        }
        if seen.iter().any(|file| others.contains(file)) {
            found.insert(program);
        }
    }
    found
}

/// The number of the packs, of the engine's `play.rs`.
fn number_of_packs(play: &str) -> u32 {
    play.split_once("const PACK_IS: u32 = ").and_then(|(_, n)| n.split_once(';')).and_then(|(n, _)| n.parse().ok()).expect("`PACK_IS`, the number of the packs")
}

fn here(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// What git says of the repository at `root`, where there is one and it says something.
fn git(root: &Path, arguments: &[&str]) -> Option<Vec<u8>> {
    let mut git = std::process::Command::new("git");
    // (Set where this runs out of one of git's hooks, and they come before the folder.)
    ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"].iter().for_each(|name| _ = git.env_remove(name));
    // (Files with the ends of lines it keeps them with, whatever it is set to on this computer.)
    let said = git.arg("-C").arg(root).args(["-c", "core.autocrlf=false"]).args(arguments).output().ok()?;
    said.status.success().then_some(said.stdout)
}

/// Says that this looked at nothing, and why, where it is seen: what a test prints is shown only when it fails. That is no failure but for the players' build.
fn not_looked(why: &str) {
    assert!(std::env::var_os(MUST_LOOK).is_none(), "\nWhether who has the last release's pack gets every program that is another since was NOT LOOKED AT: {why}\n");
    _ = writeln!(std::io::stderr(), "NOT LOOKED AT, whether `CHANGED` names every program that is another since the last release: {why}");
}

/// The files of a `tar`, by name.
fn files_of(tar: &[u8]) -> BTreeMap<String, String> {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes.split(|&b| b == 0).next().unwrap_or_default()).into_owned();
    let (mut files, mut at) = (BTreeMap::new(), 0);
    while let Some(head) = tar.get(at..at + 512).filter(|head| head[0] != 0) {
        let size = usize::from_str_radix(text(&head[124..136]).trim(), 8).expect("a size");
        if matches!(head[156], b'0' | 0) {
            files.insert(text(&head[..100]), String::from_utf8_lossy(&tar[at + 512..at + 512 + size]).into_owned());
        }
        at += 512 + size.next_multiple_of(512);
    }
    files
}

/// The converter of a release, or of another state.
struct Released {
    name: String,
    /// The number of its packs.
    number: u32,
    converter: Converter,
}

/// The names of the releases that the repository at `root` is to be held against, or why there is none to be had: the last one; where that is this very
/// commit, the one before it, and the last one as well if something of the pack is changed here since.
fn releases(root: &Path) -> Result<Vec<String>, String> {
    // (A copy that lies in some other repository is none of its.)
    if !root.join(".git").exists() {
        return Err("these sources are a copy without git".to_owned());
    }
    let line = |said: Vec<u8>| String::from_utf8_lossy(&said).trim().to_owned();
    // (With a `-` they are no releases but builds for a test.)
    let behind = |of: &str| git(root, &["describe", "--tags", "--abbrev=0", "--match", "v[0-9]*", "--exclude", "*-*", of]).map(line);
    let commit = |of: &str| git(root, &["rev-parse", &format!("{of}^{{commit}}")]).map(line);
    let last = behind("HEAD").ok_or("git has no release behind this state (`git fetch --tags`, a shallow clone with `--unshallow`)")?;
    if commit(&last) != commit("HEAD") {
        return Ok(vec![last]);
    }
    let before = behind("HEAD^").ok_or_else(|| format!("this is {last} itself, and git has no release before it"))?;
    let is_changed = git(root, &["status", "--porcelain", "--", "native/pack/crates", REPLACED]).is_none_or(|said| !said.is_empty());
    Ok(if is_changed { vec![last, before] } else { vec![before] })
}

/// The converter of `name`, a release or another state of the repository at `root`, or why it is not to be had.
fn converter_of(root: &Path, name: &str) -> Result<Released, String> {
    let there = |said: Option<Vec<u8>>| said.ok_or_else(|| format!("git does not have the native engine of {name}"));
    let text = |said: Vec<u8>| String::from_utf8_lossy(&said).into_owned();
    let play = there(git(root, &["show", &format!("{name}:native/apps/game/src/play.rs")])).map(text)?;
    let ours = there(git(root, &["archive", "--format=tar", &format!("{name}:{REPLACED}")]))?;
    let tree = format!("{name}:native/pack/crates");
    let paths = OF_THE_PACK.map(|of| of.1);
    let tar = there(git(root, &[&["archive", "--format=tar", &tree, "leonida-native-shader/src"], &paths[..]].concat()))?;
    let name_here = |path: String| OF_THE_PACK.iter().find(|of| of.1 == path).map_or_else(|| path.replacen("leonida-native-shader/src/", "", 1), |of| of.0.to_owned());
    let mut files: BTreeMap<String, String> = files_of(&tar).into_iter().map(|(path, text)| (name_here(path), text)).collect();
    let ours = files_of(&ours);
    files.extend([replaced(&ours)]);
    Ok(Released { number: number_of_packs(&play), converter: Converter { ours, ..Converter::of_files(files) }, name: name.to_owned() })
}

/// What this is to be held against; nothing where it is not to be had, and that is said.
fn released() -> Vec<Released> {
    let root = here("../../../..");
    let all = releases(&root).and_then(|names| names.iter().map(|name| converter_of(&root, name)).collect());
    all.unwrap_or_else(|why| {
        not_looked(&why);
        Vec::new()
    })
}

/// The numbers whose entries are others in `is` than in `was`, and how.
fn others(was: &BTreeMap<u64, Held>, is: &BTreeMap<u64, Held>) -> Vec<(u64, String)> {
    let all: BTreeSet<u64> = was.keys().chain(is.keys()).copied().collect();
    let tables = |held: &Held| held.tables.iter().cloned().collect::<Vec<_>>().join(", ");
    all.into_iter()
        .filter_map(|number| match (was.get(&number), is.get(&number)) {
            (Some(was), Some(is)) if was.digest == is.digest => None,
            (Some(_), Some(is)) => Some((number, format!("another entry ({})", tables(is)))),
            (None, Some(is)) => Some((number, format!("new ({})", tables(is)))),
            (was, None) => Some((number, format!("in no table any more ({})", was.map(tables).unwrap_or_default()))),
        })
        .collect()
}

/// Whether a switch of the converter is set where this runs: what it makes goes by those, too.
fn is_switched() -> bool {
    SWITCHES.iter().any(|name| std::env::var_os(name).is_some())
}

/// A compute program made up here, of `code` between what fetches its buffer and what adds to it.
fn made_up(code: &[u32], threads: [u32; 3]) -> Vec<u8> {
    let begin = [
        0xBE80_0000 | 5 << 16 | 3 << 8 | 0x80,        // s_mov_b32 s5, 0
        0x3D << 26 | 2 << 18 | 8 << 6 | 2, 125 << 25, // s_load_dwordx4 s[8:11], s[4:5], null
        0x7E00_0000 | 1 << 17 | 1 << 9,               // v_mov_b32 v1, s0
    ];
    let end = [0x38 << 26 | 0x32 << 18 | 1 << 13, 0x80 << 24 | 2 << 16 | 1, 0xBF81_0000]; // buffer_atomic_add v0, v1, s[8:11], 0 idxen; s_endpgm
    let layout = [[0, 0, 4, 0, 0], [3, 0, 1, 0, 4 | 1 << 8]]; // s[0:3] constants, s4 a table (the root's second)
    let used = [[3 | 3 << 8, 0, 0, 4, 4 | 4 << 8 | 1 << 16]]; // an unordered buffer, first in the table, at register 0, of 4 bytes each
    page_boundary_input::container_of(&[&begin, code, &end].concat(), 4, 5 << 1, threads, &layout, &used)
}

/// What each kind of card gets of the converter, a line each: its name, a digest of what three made-up programs are for it, and what it has switched on. The
/// programs: one that divides by way of a reciprocal, bounds and masks; one of those with a group of 64 threads; one that adds for the first lane alone.
fn by_card() -> Vec<String> {
    let divide = [
        0x7E00_0000 | 6 << 9 | 1,                  // v_cvt_f32_u32 v0, s1
        0x7E00_0000 | 2 << 17 | 6 << 9,            // v_cvt_f32_u32 v2, s0
        0x7E00_0000 | 3 << 17 | 0x2A << 9 | 0x102, // v_rcp_f32 v3, v2
        0x08 << 25 | 0x103,                        // v_mul_f32 v0, v3, v0
        0x10 << 25 | 2 << 9 | 0x100,               // v_max_f32 v0, v0, v2
        0x7E00_0000 | 7 << 9 | 0x100,              // v_cvt_u32_f32 v0, v0
        0x1B << 25 | 0x80 + 31,                    // v_and_b32 v0, 31, v0
    ];
    let first = [
        0x7E00_0000 | 1 << 9 | 1,               // v_mov_b32 v0, s1
        0x7E00_0000 | 6 << 17 | 2 << 9 | 0x100, // v_readfirstlane_b32 s6, v0
        0x7E00_0000 | 1 << 9 | 6,               // v_mov_b32 v0, s6
    ];
    let programs = [made_up(&divide, [1, 1, 1]), made_up(&divide, [8, 8, 1]), made_up(&first, [8, 8, 1])];
    let _one = ONE_CARD.lock().unwrap_or_else(|e| e.into_inner());
    let line = |kind: &&str| {
        set_card(kind.parse().expect("a kind of card"));
        let on = [
            ("nvidia", emit::host_nvidia()),
            ("amd", emit::host_amd()),
            ("lean", emit::lean()),
            ("waves-of-32", emit::host_uses_wave32()),
            ("rays", emit::host_ray_queries()),
            ("sparing-barycentrics", emit::host_sparing_barycentrics()),
            ("no-barycentrics", !emit::host_barycentrics()),
            ("mesh-rows-unknown", emit::mesh_rows_unknown()),
            ("layer-gradients", emit::layer_gradients()),
            ("helper-at-entry", emit::helper_at_entry()),
            ("fog-translated", emit::fog_translated()),
            ("fog-exact", emit::fog_exact()),
            // (Each of programs of its own: one of them.)
            ("whole-waves", emit::whole_waves(0x8cb2_7ccf_2d50_c606)),
            ("joined-additions", emit::joins_additions(0xcb6a_dcc6_da26_13ff)),
            ("endless-light", emit::has_whole_products(0x7188_3e40_620a_567a)),
        ];
        let mut code = blake3::Hasher::new();
        for made in programs.iter().flat_map(|container| program(1, container, false)) {
            let made = made.unwrap_or_else(|missing| panic!("{kind}: {}", missing.why));
            code.update(&made.bindings).update(&made.code);
        }
        let on: String = on.iter().filter(|on| on.1).map(|on| format!(" {}", on.0)).collect();
        format!("{kind} {}{on}", &code.finalize().to_hex()[..16])
    };
    CARDS.iter().map(line).collect()
}

/// What `kept/looked_at.txt` says: the digest of the rest, how it was looked at, and the lines of [`by_card`].
fn looked_at(text: &str) -> (&str, &str, Vec<&str>) {
    let mut lines = text.lines().filter(|line| !line.starts_with('#'));
    let (rest, how) = lines.next().and_then(|line| line.split_once(' ')).unwrap_or_default();
    (rest, how, lines.collect())
}

/// The kinds of card whose line is another, and how.
fn touched(was: &[&str], is: &[String]) -> String {
    let was: HashMap<&str, &str> = was.iter().filter_map(|line| line.split_once(' ')).collect();
    let is = is.iter().filter_map(|line| line.split_once(' ')).map(|(kind, is)| (kind, was.get(kind).copied().unwrap_or("nothing"), is));
    is.filter(|(_, was, is)| was != is).map(|(kind, was, is)| format!("  {kind}\n    was {was}\n    is  {is}\n")).collect()
}

/// Whether a program needs no name more: every kind of card makes it anew, or it is said of some kinds that they do. One kind that takes it from the pack
/// before is enough for no, where nothing is said of kinds. And the packs have another number than the release's (`is_raised`): else none is made again.
fn is_named(kinds: impl Iterator<Item = Anew> + Clone, is_raised: bool) -> bool {
    is_raised && (kinds.clone().all(|kind| kind.ours || kind.named || kind.all) || kinds.clone().any(|kind| kind.named_here))
}

/// The number of the packs here.
fn number_now() -> u32 {
    number_of_packs(&std::fs::read_to_string(here("../../../apps/game/src/play.rs")).unwrap())
}

/// What is said of `programs` behind packs of number `since`, for each kind of card.
fn on_every_card(programs: &[u64], since: u32) -> Vec<Vec<Anew>> {
    let _one = ONE_CARD.lock().unwrap_or_else(|e| e.into_inner());
    let of = |kind: &&str| {
        let card: Card = kind.parse().expect("a kind of card");
        set_card(card);
        programs.iter().map(|&program| is_made_anew(program, card, since)).collect()
    };
    CARDS.iter().map(of).collect()
}

/// What number `now` of the packs brings so far to who has that of `was` (number `since`): the kinds of card, then the `programs` and where they stand.
fn touches(was: &str, since: u32, now: u32, programs: &[(u64, String)], on: &[Vec<Anew>]) -> String {
    if now <= since {
        return format!("Number {since} is out with {was}, and the packs have no later one: nothing is made anew so far.\n");
    }
    let is = |of: &Anew| of.named || of.named_here;
    let mut text = format!("Number {now} so far, for who has the pack of {was} (number {since}):\n");
    for (kind, of) in CARDS.iter().zip(on) {
        let named = of.iter().filter(|of| is(of)).count();
        _ = writeln!(text, "  {kind}: {}", if of.iter().any(|of| of.all) { "every program".to_owned() } else { format!("{named} programs by name") });
    }
    for (n, (program, tables)) in programs.iter().enumerate() {
        let kinds: Vec<&str> = CARDS.iter().zip(on).filter(|(_, of)| is(&of[n])).map(|(kind, _)| *kind).collect();
        if !kinds.is_empty() {
            _ = writeln!(text, "  {program:016x}: {}{tables}", if kinds.len() == CARDS.len() { "every kind of card".to_owned() } else { kinds.join(", ") });
        }
    }
    text + "Not in here: what `make` tells from a program's code, and ours, which every pack has anew.\n"
}

/// What to do about programs that are not named, for whoever reads that the test failed. `newest`: the number of the packs now.
fn said(unnamed: &[(u64, String)], name: &str, number: u32, newest: u32) -> String {
    let list: String = unnamed.iter().map(|(program, how)| format!("  {program:016x}: {how}\n")).collect();
    let line = if newest > number {
        format!("Name them in the line of number {newest} of `CHANGED` (src/lib.rs): it is not out yet.")
    } else {
        let next = number + 1;
        format!(
            "Number {number} is out with {name}. So: a line for number {next} in `CHANGED` (src/lib.rs) that names them, and `PACK_IS` = {next} in \
             native/apps/game/src/play.rs: without that nobody's pack is made again, whatever is named. Another text of ours needs no name, but the number. (Not \
             another word behind the number, `AGAIN`: with that every player's whole pack is made again.)"
        )
    };
    format!(
        "\nThe converter holds these programs otherwise than {name} did, whose packs are number {number}, and `CHANGED` does not name them. Who has such a \
         pack would keep them as they were, for good:\n{list}{line}\nOf some kinds of card alone: `anew_on_this_card`. If one comes out the same all the same, and that was looked at: `AS_BEFORE` \
         (tests/released.rs). A number that is no program's: `NO_PROGRAMS` there.\n"
    )
}

/// Fails where a program has another entry than in `was` and is not named.
fn hold_against(was: &Released) {
    if is_switched() {
        return not_looked("a switch of the converter is set (`SWITCHES` of its `lib.rs`), and what is made anew goes by those");
    }
    let all = others(&was.converter.programs, &Converter::here().programs);
    let on = on_every_card(&all.iter().map(|(program, _)| *program).collect::<Vec<_>>(), was.number);
    let now = number_now();
    let taken: BTreeSet<u64> = (0..all.len()).filter(|&n| is_named(on.iter().map(|kind| kind[n]), now > was.number)).map(|n| all[n].0).collect();
    let named = |program: u64| taken.contains(&program) || AS_BEFORE.contains(&(was.number, program));
    println!("{} programs have another entry than in {} (packs of number {}):", all.len(), was.name, was.number);
    all.iter().for_each(|(program, how)| println!("  {program:016x}: {how}{}", if named(*program) { "" } else { ", NOT NAMED" }));
    let mut unnamed: Vec<_> = all.into_iter().filter(|(program, _)| !named(*program)).collect();
    // Ours are in every pack that is made, so another text needs another number alone. (A card that runs the translation there has nothing of it. What is new
    // or gone stands among the programs.)
    let texts = with_other_texts(&was.converter.ours, &Converter::here().ours);
    let texts: Vec<_> = texts.into_iter().filter(|program| !named(*program)).map(|program| (program, "another text of ours".to_owned())).collect();
    println!("{} of ours have another text", texts.len());
    if now <= was.number {
        unnamed.extend(texts);
    }
    assert!(unnamed.is_empty(), "{}", said(&unnamed, &was.name, was.number, now));
}

#[test]
fn who_has_the_last_releases_pack_gets_every_program_that_is_another() {
    released().iter().for_each(hold_against);
}

/// The same since any other state, for whoever wants to know: LEONIDA_PACK_BASE=<a tag or a commit>.
#[test]
#[ignore = "goes by LEONIDA_PACK_BASE"]
fn what_is_another_since_an_earlier_state() {
    let base = std::env::var(BASE).unwrap_or_else(|_| panic!("{BASE}: which state?"));
    hold_against(&converter_of(&here("../../../.."), &base).unwrap_or_else(|why| panic!("{why}")));
}

/// For whoever prepares a release: which programs the number of the packs makes anew so far and on which kinds of card, for who has the last release's. (Or
/// that of another state: LEONIDA_PACK_BASE.)
#[test]
#[ignore = "tells what the number of the packs brings so far"]
fn what_the_number_of_the_packs_touches() {
    assert!(!is_switched(), "a switch of the converter is set (`SWITCHES` of its `lib.rs`), and what is made anew goes by those");
    let of = |base: String| vec![converter_of(&here("../../../.."), &base).unwrap_or_else(|why| panic!("{why}"))];
    let is = Converter::here();
    let known: BTreeSet<u64> = is.programs.keys().chain(&is.said).copied().collect();
    let tables = |program: &u64| is.programs.get(program).map_or_else(String::new, |held| format!(" ({})", held.tables.iter().cloned().collect::<Vec<_>>().join(", ")));
    let programs: Vec<(u64, String)> = known.iter().map(|program| (*program, tables(program))).collect();
    let now = number_now();
    for was in std::env::var(BASE).map_or_else(|_| released(), of) {
        let on = on_every_card(&known.iter().copied().collect::<Vec<_>>(), was.number);
        // (Past what keeps a test's words back until it fails.)
        _ = write!(std::io::stdout(), "\n{}", touches(&was.name, was.number, now, &programs, &on));
    }
}

#[test]
fn the_rest_of_the_converter_was_looked_at() {
    let is = Converter::here();
    let cards = if is_switched() { Vec::new() } else { by_card() };
    let text = std::fs::read_to_string(here("kept/looked_at.txt")).unwrap_or_default();
    let (rest, how, before) = looked_at(&text);
    let touched = touched(&before, &cards);
    if rest == is.rest && touched.is_empty() {
        return assert!(!how.is_empty() && how != SAY_HOW, "kept/looked_at.txt does not say yet, in its first line, how it was looked at");
    }
    let was = released();
    let codes = was.iter().flat_map(|was| others(&was.converter.codes, &is.codes)).map(|(code, how)| format!("  the code {code:016x}: {how}\n")).collect::<BTreeSet<_>>();
    let codes: String = codes.into_iter().collect();
    panic!(
        "\nThe converter's code is another than when somebody last looked at what comes out otherwise ({how}).\n{}{}\
         Whoever changed it does this, once, with the change:\n\
         1. Does it alter a program? Where that is not plain: one pack that goes on from the last release's (`make-pack <game> <new> --before <that one> \
         --since <its number>`) and one made from nothing, held against it (`--against <new>`), for each kind of card. (`cargo build --release -p \
         leonida-native-pack` makes the program.)\n\
         2. Name what differs, for a number that is not out yet (`PACK_IS`): programs in `CHANGED` (src/lib.rs), those of some kinds of card alone in \
         `anew_on_this_card`, all of a kind of card in `anew_on`, and what only its code tells in `make`, where `before.since` has to go up to that number. \
         What alters no program needs no line.\n\
         3. `cargo test -p leonida-native-pack --test released note_what_was_looked_at -- --ignored` writes kept/looked_at.txt anew. Say there, in its first \
         line, how it was looked at: until then this fails.\n",
        match (is_switched(), touched.is_empty()) {
            (true, _) => "Which kinds of card get something else was not looked at: a switch of the converter is set.\n".to_owned(),
            (_, true) => "No kind of card has other switches, and what is made up here comes out the same for all. That is little: it does not say that nothing changed.\n".to_owned(),
            (_, false) => format!("These kinds of card get something else (their switches, or a digest of programs made up here; others may as well):\n{touched}"),
        },
        if codes.is_empty() { String::new() } else { format!("Tables that go by a program's code, since the last release; whose it is has to be looked up:\n{codes}") }
    );
}

/// Writes `kept/looked_at.txt` anew where it is not as the converter is now. How it was looked at stands in no variable, for one that stays set would say it
/// of the next change as well: it is said in the file, by whoever looked.
#[test]
#[ignore = "writes kept/looked_at.txt, for whoever looked at what a change of the converter alters"]
fn note_what_was_looked_at() {
    assert!(!is_switched(), "a switch of the converter is set (`SWITCHES` of its `lib.rs`), and what the cards get goes by those");
    let (is, cards, file) = (Converter::here(), by_card(), here("kept/looked_at.txt"));
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    if let (rest, _, before) = looked_at(&text)
        && rest == is.rest
        && touched(&before, &cards).is_empty()
    {
        return;
    }
    let head = "# The converter without the entries of its tables by program (tests/released.rs), as it was when somebody last looked at what a change of it alters:\n\
                # its digest, and how that was looked at. Then what each kind of card gets of it. Written by the test note_what_was_looked_at, but for the how.\n";
    std::fs::write(file, format!("{head}{} {SAY_HOW}\n{}\n", is.rest, cards.join("\n"))).unwrap();
}

/// How it reads a converter, on one made up here.
mod reading {
    use super::*;

    /// A converter of this test: a list, a table with a constant that two entries name, one in a file of its own by a program's code, and code.
    const RULES: &str = r#"
        /// Programs that ask twice.
        const TWICE: [u64; 2] = [0x1111_1111_1111_1111, 0x2222_2222_2222_2222];
        const FAR: u32 = 7;
        const REACH: &[(u64, u32)] = &[(0x3333_3333_3333_3333, FAR), (0x4444_4444_4444_4444, FAR), (0x5555_5555_5555_5555, 9)];
        const ONE: u64 = 0x6666_6666_6666_6666;
        pub fn asks(h: u64) -> bool { matches!(h, 0x7777_7777_7777_7777) || TWICE.contains(&h) }
    "#;
    const LOWER: &str = "pub fn lower<'a>(x: &'a u32) -> u32 { let mark = '\"'; let text = \"one\ntwo\"; x + 1 }";
    /// The pack: what it says is another, and two lists by which it makes programs otherwise, one with a program by its name.
    const PACK: &str = "const CHANGED: &[(u32, fn(u64) -> bool)] = &[(2, |h| SAID.contains(&h) || h == WET)];
        const SAID: [u64; 1] = [0xaaaa_aaaa_aaaa_aaaa]; const WET: u64 = 0xbbbb_bbbb_bbbb_bbbb;
        const EXACT: [u64; 2] = [0xcccc_cccc_cccc_cccc, WET]; fn make() -> u32 { 1 }
        const STOPPED: [u64; 1] = [0xdddd_dddd_dddd_dddd];
        pub fn set_card(card: u32) { if card > 7 { return } lean(card == 1) } fn behind() {}";
    const CODE: &str = "// By their code.\n&[Code { len: 4, fnv: 0x8888_8888_8888_8888, words: &[1, 2] }]";

    fn converter([rules, lower, code, pack]: [&str; 4]) -> Converter {
        let files = [("emit/by_hash.rs", rules), ("emit/lower.rs", lower), ("emit/by_hash/code.rs", code), ("pack/lib.rs", pack), ("emit/tests.rs", "not looked at")];
        Converter::of_files(files.into_iter().map(|(name, text)| (name.to_owned(), text.to_owned())).collect())
    }

    /// What is another where `from` is made `to`: programs, a program's code, and whether the rest is.
    fn with(from: &str, to: &str) -> (Vec<String>, Vec<String>, bool) {
        let texts = [RULES, LOWER, CODE, PACK];
        assert_eq!(texts.iter().filter(|text| text.contains(from)).count(), 1, "{from}");
        let changed = texts.map(|text| text.replace(from, to));
        let (was, is) = (converter(texts), converter([&changed[0], &changed[1], &changed[2], &changed[3]]));
        let told = |of: Vec<(u64, String)>| of.into_iter().map(|(number, how)| format!("{:x} {how}", number >> 60)).collect();
        (told(others(&was.programs, &is.programs)), told(others(&was.codes, &is.codes)), was.rest != is.rest)
    }

    #[test]
    fn every_number_is_found_with_what_goes_with_it() {
        let c = converter([RULES, LOWER, CODE, PACK]);
        assert_eq!(c.programs.keys().map(|p| p >> 60).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 7, 11, 12]);
        let table = |p: u64| c.programs[&(p * 0x1111_1111_1111_1111)].tables.iter().cloned().collect::<Vec<_>>().join("+");
        assert_eq!([1, 3, 6, 7, 11, 12].map(table), ["TWICE", "REACH", "ONE", "asks, in code", "pack/EXACT", "pack/EXACT"]);
        assert_eq!(c.codes.keys().copied().collect::<Vec<_>>(), [0x8888_8888_8888_8888]);
        assert!(c.said.contains(&0xaaaa_aaaa_aaaa_aaaa) && !c.said.contains(&0x1111_1111_1111_1111));
    }

    #[test]
    fn comments_blank_lines_tests_and_how_it_is_laid_out_change_nothing() {
        for (from, to) in [
            ("Programs that ask twice.", "Programs that ask once more, 0x9999_9999_9999_9999 not among them."),
            ("const FAR", "/* a /* nested */ one */ const\n\n\nFAR"),
            ("0x2222_2222_2222_2222]", "0x22222222_22222222,\n]"),
            ("// By their code.\n", ""),
            ("const FAR: u32 = 7;\n", "const FAR: u32 = 7;\r\n"),
            ("one\ntwo", "one\r\ntwo"),
            ("x + 1 }", "x + 1 // \"\n }\n#[cfg(test)]\nmod tests { const T: [u64; 1] = [0x9999_9999_9999_9999]; }\n#[test]\n#[ignore]\nfn t() { let a = [1, 2]; }"),
        ] {
            assert_eq!(with(from, to), (vec![], vec![], false), "{to}");
        }
    }

    #[test]
    fn a_program_whose_entry_is_another_is_told_by_its_number() {
        for (from, to, told) in [
            ("9)]", "8)]", vec!["5 another entry (REACH)"]),
            (", (0x5555_5555_5555_5555, 9)", "", vec!["5 in no table any more (REACH)"]),
            ("9)]", "9), (0x9999_9999_9999_9999, 9)]", vec!["9 new (REACH)"]),
            ("2] = [0x1111_1111_1111_1111,", "3] = [0x9999_9999_9999_9999, 0x1111_1111_1111_1111,", vec!["9 new (TWICE)"]),
        ] {
            assert_eq!(with(from, to), (told.into_iter().map(str::to_owned).collect(), vec![], false), "{to}: and nothing of the rest");
        }
        // A constant that two of them go by, a table that was not there before, and a number in code: the rest is another as well.
        for (from, to, told) in [
            ("FAR: u32 = 7", "FAR: u32 = 8", vec!["3 another entry (REACH)", "4 another entry (REACH)"]),
            ("const ONE", "static LATER: &[u64] = &[0x9999_9999_9999_9999]; const ONE", vec!["9 new (LATER)"]),
            ("matches!(h, ", "matches!(h, 0x9999_9999_9999_9999 | ", vec!["9 new (asks, in code)"]),
        ] {
            assert_eq!(with(from, to), (told.into_iter().map(str::to_owned).collect(), vec![], true), "{to}");
        }
    }

    #[test]
    fn a_line_of_code_and_a_table_by_code_are_the_rest() {
        assert_eq!(with("x + 1", "x + 2"), (vec![], vec![], true));
        assert_eq!(with("x + 1", "[x; 1][0]"), (vec![], vec![], true));
        assert_eq!(with("lean(card == 1)", "lean(card < 3)"), (vec![], vec![], true));
        assert_eq!(with("fn behind() {}", "fn behind() { () }"), (vec![], vec![], false));
        assert_eq!(with("&[1, 2]", "&[1, 3]"), (vec![], vec!["8 another entry (code.rs)".to_owned()], true));
    }

    /// Of the pack its lists count that make a program otherwise, by a name as well; not what it says is another, nor second forms, nor its code.
    #[test]
    fn the_packs_own_lists_are_read() {
        for (from, to, told) in [
            ("2] = [0xcccc_cccc_cccc_cccc, WET]", "1] = [0xcccc_cccc_cccc_cccc]", vec!["b in no table any more (pack/EXACT)"]),
            ("2] = [0xcccc_cccc_cccc_cccc, WET]", "1] = [WET]", vec!["c in no table any more (pack/EXACT)"]),
            ("1] = [0xaaaa_aaaa_aaaa_aaaa]", "2] = [0xaaaa_aaaa_aaaa_aaaa, 0xcccc_cccc_cccc_cccc]", vec![]),
            ("1] = [0xdddd_dddd_dddd_dddd]", "2] = [0xdddd_dddd_dddd_dddd, 0xcccc_cccc_cccc_cccc]", vec![]),
            ("u32 { 1 }", "u32 { 2 }", vec![]),
        ] {
            assert_eq!(with(from, to), (told.into_iter().map(str::to_owned).collect(), vec![], false), "{to}");
        }
    }

    /// Lists of one name, lists inside a list and lists without a name: a program that goes from one to the other is no other entry, so they stay in the rest.
    #[test]
    fn a_program_that_goes_to_another_list_of_the_same_name_is_seen() {
        let rest = |text: &str| Converter::of_files([("emit/x.rs".to_owned(), text.to_owned())].into()).rest;
        for text in [
            "fn a() { const SAME: &[u64] = &[0x1111_1111_1111_1111 GOES]; } fn b() { const SAME: &[u64] = &[0x3333_3333_3333_3333 COMES]; }",
            "const GROUPS: &[(u32, &[u64])] = &[(1, &[0x1111_1111_1111_1111 GOES]), (2, &[0x3333_3333_3333_3333 COMES])];",
            "fn a(h: u64) -> bool { [0x1111_1111_1111_1111 GOES].contains(&h) } fn b(h: u64) -> bool { [0x3333_3333_3333_3333 COMES].contains(&h) }",
        ] {
            let one = ", 0x2222_2222_2222_2222";
            assert_ne!(rest(&text.replace(" GOES", one).replace(" COMES", "")), rest(&text.replace(" GOES", "").replace(" COMES", one)), "{text}");
        }
    }

    /// One of ours that is taken away, or is another by its text, by what stands beside it or by what it includes, over a second file as well. A header that
    /// nobody includes tells all of them. Not a comment.
    #[test]
    fn a_program_of_ours_that_is_another_or_gone_is_told() {
        const FILES: [(&str, &str); 7] = [
            ("in_front.hlsli", "#define FRONT 1"),
            ("1111111111111111.compute.hlsl", "#include \"one.hlsli\"\nfloat a() { return 1; } // as it was"),
            ("1111111111111111.compute.views", "t0 1"),
            ("2222222222222222.pixel.hlsl", "float b() { return 2; }"),
            ("one.hlsli", "#include \"two.hlsli\"\n#define ONE 1"),
            ("two.hlsli", "#include \"one.hlsli\"\n#define TWO 2"),
            ("README.md", "of ours"),
        ];
        let of = |from: &str, to: &str| -> BTreeMap<String, String> {
            FILES.iter().filter(|(file, _)| to != "gone" || !file.starts_with(from)).map(|(file, text)| (file.to_string(), text.replace(from, to))).collect()
        };
        let was = of("", "");
        let told = |from: &str, to: &str| {
            let is = of(from, to);
            let programs = |files| Converter::of_files([replaced(files)].into()).programs;
            let texts = with_other_texts(&was, &is).into_iter().map(|program| (program, "another text".to_owned()));
            others(&programs(&was), &programs(&is)).into_iter().chain(texts).map(|(program, how)| format!("{:x} {how}", program >> 60)).collect::<Vec<_>>()
        };
        assert_eq!(told("1111111111111111", "gone"), ["1 in no table any more (pack/REPLACED)"]);
        for (from, to, program) in [("return 1", "return 3", 1), ("t0 1", "t0 2", 1), ("ONE 1", "ONE 3", 1), ("TWO 2", "TWO 3", 1), ("return 2", "return 3", 2)] {
            assert_eq!(told(from, to), [format!("{program} another text")], "{to}");
        }
        assert_eq!(told("FRONT 1", "FRONT 2"), ["1 another text", "2 another text"], "a header that none includes");
        assert!(told("as it was", "as it is").is_empty() && told("of ours", "of theirs").is_empty());
        assert!(told("ONE 1", "ONE \\\n1") == told("ONE 1", "ONE \\\r\n1") && told("\n", "\r\n").is_empty(), "lines with other ends");
    }

    /// What is said of single programs on some kinds of card (`is_made_anew`) is what a pack is made by, behind each number that is out: a rule for a later
    /// one that `make` did not ask for would be named here and never made.
    #[test]
    fn what_is_said_of_some_kinds_of_card_is_made_anew_there() {
        let programs = [(0x8cb2_7ccf_2d50_c606, made_up(&[0x7E00_0000 | 1 << 9 | 1], [8, 8, 1])), (0xcb6a_dcc6_da26_13ff, made_up(&[0x7E00_0000 | 1 << 9 | 1], [8, 8, 1])), (0x11, made_up(&[0x7E00_0000 | 1 << 9 | 1], [8, 8, 1]))];
        let at = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("anew-{}", std::process::id()));
        for kind in CARDS {
            let card: Card = kind.parse().expect("a kind of card");
            let of = |name: &str, before| {
                let work = at.join(format!("work-{name}"));
                std::fs::create_dir_all(&work).unwrap();
                let went = make(&programs, card, before, &work, &at.join(name), 1, &|_| Ok(()), &|_| ()).unwrap();
                assert!(went.missing.is_empty(), "{kind}: {}", went.missing.iter().map(|m| m.why.as_str()).collect::<Vec<_>>().join("; "));
                (at.join(name), went.taken)
            };
            let _one = ONE_CARD.lock().unwrap_or_else(|e| e.into_inner());
            let old = of("old", None).0;
            for since in 5..=number_now() {
                set_card(card);
                let anew = programs.iter().map(|(hash, _)| is_made_anew(*hash, card, since)).filter(|of| of.ours || of.named || of.named_here || of.all).count();
                assert_eq!(of("next", Some((old.as_path(), since))).1, programs.len() - anew, "{kind}, behind number {since}");
            }
            std::fs::remove_dir_all(&at).unwrap();
        }
    }

    /// The programs that leave endless light out are made anew behind a pack of number 6 on NVIDIA's cards, with rays and without, and on no other kind.
    #[test]
    fn what_leaves_endless_light_out_is_made_anew_on_nvidias_cards_alone() {
        let _one = ONE_CARD.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(emit::leave_endless_light_out().count(), 25);
        for kind in CARDS.into_iter().chain(["nvidia-32-without-rays"]) {
            let card: Card = kind.parse().expect("a kind of card");
            set_card(card);
            for hash in emit::leave_endless_light_out() {
                assert_eq!([6, 7].map(|since| is_made_anew(hash, card, since).named_here), [kind.starts_with("nvidia-"), false], "{hash:016x}, {kind}");
            }
        }
    }

    /// A kind of card whose line is another is named, with both.
    #[test]
    fn the_kinds_of_card_that_a_change_touches_are_named() {
        let text = "# head\n0123 two packs, held\nnvidia-32 aa nvidia lean\namd-64-later bb amd\n";
        let (rest, how, before) = looked_at(text);
        assert_eq!((rest, how, before.len()), ("0123", "two packs, held", 2));
        let is = ["nvidia-32 aa nvidia lean", "amd-64-later bb amd lean", "intel-32 cc"].map(str::to_owned);
        let said = touched(&before, &is);
        assert_eq!(said, "  amd-64-later\n    was bb amd\n    is  bb amd lean\n  intel-32\n    was nothing\n    is  cc\n");
        assert_eq!(touched(&before[..1], &is[..1]), "");
    }

    /// (Ours stands for a program on some cards, and is new in every pack; NVIDIA's have the translation, which is not.)
    #[test]
    fn a_program_is_named_for_every_kind_of_card_or_for_some() {
        let not = Anew::default();
        let (ours, named, here, all) = (Anew { ours: true, ..not }, Anew { named: true, ..not }, Anew { named_here: true, ..not }, Anew { all: true, ..not });
        let is = |kinds: [Anew; 3]| is_named(kinds.into_iter(), true);
        assert!(!is_named([named; 3].into_iter(), false) && !is_named([not, here, not].into_iter(), false), "the number is that of the release");
        assert!(is([named; 3]) && is([ours, named, all]) && is([not, here, not]));
        assert!(!is([not; 3]) && !is([ours, ours, not]) && !is([all, all, not]));
    }

    /// The kinds of card first, then each program with those it is another on.
    #[test]
    fn it_tells_what_a_number_touches_so_far() {
        let not = Anew::default();
        let (named, here, ours) = (Anew { named: true, ..not }, Anew { named_here: true, ..not }, Anew { ours: true, ..not });
        let programs = [(1, " (TWICE)".to_owned()), (2, String::new()), (3, " (REACH)".to_owned())];
        let mut on = vec![vec![named, not, ours]; CARDS.len()];
        on[4] = vec![named, here, not];
        on[1].iter_mut().for_each(|of| of.all = true);
        let text = touches("v1", 6, 7, &programs, &on);
        let want = "Number 7 so far, for who has the pack of v1 (number 6):\n  nvidia-32: 1 programs by name\n  amd-64-rdna2: every program\n  \
                    amd-64-rdna3: 1 programs by name\n  amd-64-later: 1 programs by name\n  intel-32: 2 programs by name\n  intel-32-without-barycentrics: 1 programs by name\n  \
                    other-32: 1 programs by name\n  \
                    0000000000000001: every kind of card (TWICE)\n  0000000000000002: intel-32\nNot in here";
        assert!(text.starts_with(want), "{text}");
        assert!(touches("v1", 6, 6, &programs, &on).starts_with("Number 6 is out with v1, and the packs have no later one"));
    }

    /// Before its release is out a number takes more names; behind it the next one does.
    #[test]
    fn it_says_which_number_to_name_them_for() {
        let one = [(0x1234, "new (TWICE)".to_owned())];
        let ahead = said(&one, "v1", 5, 6);
        assert!(ahead.contains("0000000000001234: new (TWICE)") && ahead.contains("in the line of number 6") && !ahead.contains("PACK_IS"), "{ahead}");
        let out = said(&one, "v2", 6, 6);
        assert!(out.contains("Number 6 is out with v2") && out.contains("a line for number 7") && out.contains("`PACK_IS` = 7"), "{out}");
    }

    #[test]
    fn the_files_of_a_tar_are_read() {
        let mut tar = Vec::new();
        for (name, kind, text) in [("pax_global_header", b'g', "of git's"), ("emit/", b'5', ""), ("emit/a.rs", b'0', "one"), ("b.rs", b'0', "")] {
            let mut head = [0u8; 512];
            head[..name.len()].copy_from_slice(name.as_bytes());
            head[124..135].copy_from_slice(format!("{:011o}", text.len()).as_bytes());
            head[156] = kind;
            tar.extend(head);
            tar.extend(text.bytes().chain(std::iter::repeat(0)).take(text.len().next_multiple_of(512)));
        }
        tar.extend([0; 1024]);
        let files: Vec<_> = files_of(&tar).into_iter().collect();
        assert_eq!(files, [("b.rs".to_owned(), String::new()), ("emit/a.rs".to_owned(), "one".to_owned())]);
    }

    /// A copy without git, a repository without a release and a shallow clone are no fault of the converter's: there is a reason, and no failure. With the
    /// release there, it is read.
    #[test]
    fn where_git_does_not_have_the_release_it_says_why() {
        let at = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("released-{}", std::process::id()));
        std::fs::create_dir_all(&at).unwrap();
        if git(&at, &["--version"]).is_none() {
            return not_looked("no git on this computer");
        }
        let all = |root: &Path| releases(root).and_then(|names| names.iter().map(|name| converter_of(root, name)).collect::<Result<Vec<_>, _>>());
        let why = |root: &Path| all(root).map(|was| was.len()).unwrap_err();
        let does = |arguments: &[&str]| {
            // (Nothing of what whoever runs this has set for all repositories.)
            let who = ["-c", "user.name=test", "-c", "user.email=test@localhost", "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false", "-c", "core.hooksPath=none"];
            assert!(git(&at, &[&who[..], arguments].concat()).is_some(), "git {arguments:?}");
        };
        assert!(why(&at).contains("without git"), "{}", why(&at));
        does(&["init", "-q"]);
        assert!(why(&at).contains("no release"), "{}", why(&at));
        does(&["commit", "-q", "--allow-empty", "-m", "before there was a native engine"]);
        assert!(why(&at).contains("no release"), "{}", why(&at));
        does(&["tag", "v0.9"]);
        assert!(why(&at).contains("v0.9 itself"), "{}", why(&at));
        does(&["commit", "-q", "--allow-empty", "-m", "behind it"]);
        assert!(why(&at).contains("native engine of v0.9"), "{}", why(&at));
        for (path, text) in [
            ("native/apps/game/src/play.rs", "const PACK_IS: u32 = 5;"),
            ("native/pack/crates/leonida-native-shader/src/emit/by_hash.rs", RULES),
            ("native/pack/crates/leonida-native-shader/src/emit/lower.rs", LOWER),
            ("native/pack/crates/leonida-native-shader/src/emit/by_hash/code.rs", CODE),
            ("native/pack/crates/leonida-native-pack/src/lib.rs", PACK),
            ("native/pack/crates/leonida-native-pack/src/ours.rs", ""),
            ("native/pack/crates/leonida-native-pack/src/bindings.rs", ""),
            ("native/pack/shaders/replace/eeeeeeeeeeeeeeee.compute.hlsl", "ours"),
            ("native/pack/shaders/replace/eeeeeeeeeeeeeeee.compute.views", "its views"),
            ("native/pack/shaders/replace/README.md", "of ours"),
        ] {
            std::fs::create_dir_all(at.join(path).parent().unwrap()).unwrap();
            std::fs::write(at.join(path), text).unwrap();
        }
        does(&["add", "native"]);
        does(&["commit", "-q", "-m", "a release"]);
        does(&["tag", "v1.0"]);
        does(&["commit", "-q", "--allow-empty", "-m", "behind it"]);
        let was = all(&at).unwrap_or_else(|why| panic!("{why}"));
        let mut is = converter([RULES, LOWER, CODE, PACK]);
        is.programs.insert(0xeeee_eeee_eeee_eeee, was[0].converter.programs[&0xeeee_eeee_eeee_eeee].clone());
        assert_eq!((was.len(), was[0].name.as_str(), was[0].number), (1, "v1.0", 5));
        assert_eq!((&was[0].converter.programs, &was[0].converter.codes), (&is.programs, &is.codes));
        // On a release itself: the one before. With something changed here it is no longer that, and is held against both. A build for a test is no release.
        let names = || releases(&at).unwrap();
        does(&["tag", "v1.1-test"]);
        does(&["commit", "-q", "--allow-empty", "-m", "behind the build for a test"]);
        assert_eq!(names(), ["v1.0"]);
        does(&["tag", "v1.1"]);
        assert_eq!(names(), ["v1.0"]);
        std::fs::write(at.join("native/pack/crates/leonida-native-pack/src/ours.rs"), "fn has() {}").unwrap();
        assert_eq!(names(), ["v1.1", "v1.0"]);
        let from = format!("file:///{}", at.to_string_lossy().replace('\\', "/").trim_start_matches('/'));
        does(&["clone", "-q", "--depth", "1", &from, "shallow"]);
        assert!(why(&at.join("shallow")).contains("v1.1 itself"), "{}", why(&at.join("shallow")));
        does(&["commit", "-q", "--allow-empty", "-m", "behind the release"]);
        does(&["clone", "-q", "--depth", "1", &from, "shallow-too"]);
        assert!(why(&at.join("shallow-too")).contains("no release behind"), "{}", why(&at.join("shallow-too")));
        std::fs::remove_dir_all(&at).unwrap();
    }

    /// The converter itself: the eleven of 8ef8bb0643 stand beside the files of tables, and are found all the same.
    #[test]
    fn the_converters_own_tables_are_read() {
        let c = Converter::here();
        let of = |table: &str| c.programs.values().filter(|held| held.tables.contains(table)).count();
        assert_eq!((of("UNTRACED_RAYS"), of("RAY_CHECKED_TAPS"), of("UNCOUNTED"), of("pack/FOG"), of("pack/LIGHTS"), of("pack/STOPPED")), (11, 1, 1, 2, 0, 0));
        let lib = Source::new("pack/lib.rs", &std::fs::read_to_string(here("src/lib.rs")).unwrap());
        let ours = Source::new("pack/ours.rs", &std::fs::read_to_string(here("src/ours.rs")).unwrap());
        let gone: Vec<_> = STEPS.into_iter().filter(|step| [&lib, &ours].iter().find(|of| of.name == step.0).is_none_or(|of| of.body(step.1).is_none())).collect();
        assert!(gone.is_empty(), "{gone:?}: renamed? They are to be watched all the same");
        assert!(of("pack/REPLACED") > 80);
        assert!(c.programs.len() > 300 && c.codes.len() > 50, "{} programs, {} codes", c.programs.len(), c.codes.len());
    }
}
