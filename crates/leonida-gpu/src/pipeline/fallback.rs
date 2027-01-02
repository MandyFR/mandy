//! A pipeline the precompile gave up with a replacement program (`crate::shader_replace`) runs the program's own
//! translation instead of being left out: what the lines of `warm-bad.txt` say of a pipeline ([`read`],
//! [`Ends::standing`]), read alike by the precompile, by its processes and by the game.
//!
//! A replacement is one more program the driver's compiler can stop at or never come to the end of, on one driver among
//! all those of the players. Before, its pipelines were then out for good, and everything they draw was missing. What is
//! decided here is one pipeline's, under the translation and driver its lines name: nothing of it goes into the name of
//! another pipeline, nor into the first start's id, so no other is made again.
//!
//! The lines, each `<key> fp=<translation and driver> <why>`:
//! - `hung for 180 s`, or a second end with [`known::TWICE`]: the replacement is given up. (A process that never came
//!   back was not ended from outside, as one with an exit code may have been: no second try is needed to know.)
//! - `<why>` [`AS_TRANSLATED`], then with [`known::TWICE`] too: the translation ended a process as well, once, twice.
//!   Twice, it is out for good, as any pipeline.
//! - `<why>` [`MADE_AS_TRANSLATED`]: the precompile made it as translated. The game makes it so from then on, and
//!   not before: a compiler that does not come back would keep a thread of the game's for ever.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::known::{self, TWICE};

/// What a line of `warm-bad.txt` ends with (before [`TWICE`]) when its pipeline ended the process as translated.
pub const AS_TRANSLATED: &str = "(as translated)";

/// What a line of `warm-bad.txt` ends with when its pipeline was made as translated, its replacement given up.
pub const MADE_AS_TRANSLATED: &str = "(made as translated)";

/// `LEONIDA_SHADER_REPLACE_FALLBACK` (on unless `0`): off, such a pipeline is left out, as before.
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_SHADER_REPLACE_FALLBACK"))
}

/// Whether the precompile ended a process for `why` because it had said nothing for too long, or took too much memory
/// ([`GREW`]): either way the driver's compiler found no end.
pub fn hung(why: &str) -> bool {
    why.starts_with("hung for ") || why.starts_with(GREW)
}

/// How the reason of a process begins that the precompile ended for the memory it took.
pub const GREW: &str = "took ";

/// One line of `warm-bad.txt` as the precompile reads it under `fingerprint`: the key it lists and the reason it gives
/// ([`known::bad_why`]). Comments, an interrupted process's lines and another fingerprint's are none.
pub fn listed_entry<'a>(line: &'a str, fingerprint: Option<&str>) -> Option<(&'a str, &'a str)> {
    match fingerprint {
        Some(fingerprint) => known::bad_entry(line, fingerprint),
        None => {
            let why = known::bad_why(line);
            // (A blank line, or one that begins with a space, names no pipeline.)
            let key = line.split(' ').next().filter(|key| !key.is_empty())?;
            (!line.trim_start().starts_with('#') && !known::interrupted(why)).then_some((key, why))
        }
    }
}

/// Whether what `line` says beyond a first end counts under `fingerprint`: not of a line that names no translation and
/// driver, whose own are not known. Without a fingerprint (`LEONIDA_WARM_BAD_FP=0`) every line's does.
fn counts(line: &str, fingerprint: Option<&str>) -> bool {
    fingerprint.is_none() || known::bad_names_a_fingerprint(line)
}

/// Whether `line` of `warm-bad.txt`, whose reason is `why`, stays there whatever the precompile makes: a second end,
/// or a pipeline made as translated.
pub fn stays(line: &str, why: &str, fingerprint: Option<&str>) -> bool {
    counts(line, fingerprint) && (known::twice(why) || why.ends_with(MADE_AS_TRANSLATED))
}

/// What the lines of one pipeline say.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ends {
    /// Why it is listed, without the marks: what the last line that is not of its translation's end says.
    pub why: String,
    /// It ended a process twice.
    twice: bool,
    /// It ended one by never coming back ([`hung`]).
    hung: bool,
    /// As translated it ended one, two.
    translated_once: bool,
    translated_twice: bool,
    /// It was made as translated.
    made: bool,
}

/// How a listed pipeline stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// It is made as any other: the precompile made it with the programs it has now.
    Clear,
    /// It ended a process once: not in the game before the next precompile has made it again.
    Doubted,
    /// Out for good.
    Out,
    /// Its replacements are given up: it runs their programs' translations, in the game once the precompile has made it
    /// so (`proven`).
    Translated { proven: bool },
}

impl Ends {
    /// How the pipeline stands; `replaced`: a program of it has a file among the replacements
    /// (`crate::shader_replace::in_folder`), `on`: [`on`].
    pub fn standing(&self, replaced: bool, on: bool) -> Standing {
        let given_up = self.twice || self.hung || self.translated_once || self.made;
        let proven = self.made && !self.translated_once;
        if self.translated_twice {
            Standing::Out
        } else if on && replaced && given_up {
            Standing::Translated { proven }
        } else if on && proven {
            // The folder has no file for it any more: it runs its translation.
            Standing::Clear
        } else if self.twice && !(on && self.translated_once) {
            Standing::Out
        } else {
            Standing::Doubted
        }
    }

    /// Whether it ended a process as translated already.
    pub fn translated_ended(&self) -> bool {
        self.translated_once
    }

    fn take(&mut self, why: &str, counts: bool) {
        let twice = counts && known::twice(why);
        let bare = why.trim_end();
        let bare = if known::twice(bare) { bare.strip_suffix(TWICE).unwrap_or(bare).trim_end() } else { bare };
        if let Some(bare) = bare.strip_suffix(MADE_AS_TRANSLATED).filter(|_| counts) {
            self.made = true;
            self.why = bare.trim_end().to_owned();
        } else if bare.ends_with(AS_TRANSLATED) && counts {
            self.translated_once = true;
            self.translated_twice |= twice;
        } else {
            self.twice |= twice;
            self.hung |= counts && hung(bare);
            self.why = bare.to_owned();
        }
    }
}

/// What `warm-bad.txt` (`text`) says of each pipeline it lists under `fingerprint`.
pub fn read<'a>(text: &'a str, fingerprint: Option<&str>) -> HashMap<&'a str, Ends> {
    let mut all: HashMap<&str, Ends> = HashMap::new();
    for line in text.lines() {
        if let Some((key, why)) = listed_entry(line, fingerprint) {
            all.entry(key).or_default().take(why, counts(line, fingerprint));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "0123456789abcdef0123456789abcdef";
    const NOW: &str = "00000000000000aa";

    /// How `KEY` stands after the lines `whys`, with a replaced program and without.
    fn stands(whys: &[&str], on: bool) -> (Standing, Standing) {
        let text: String = whys.iter().map(|why| format!("{KEY} fp={NOW} {why}\n")).collect();
        let ends = &read(&text, Some(NOW))[KEY];
        (ends.standing(true, on), ends.standing(false, on))
    }

    const CRASH: &str = "exit code: 0xc0000005";
    const CRASH_TWICE: &str = "exit code: 0xc0000005 (twice)";
    const HUNG: &str = "hung for 180 s";
    const OWN_ONCE: &str = "hung for 180 s (as translated)";
    const OWN_TWICE: &str = "hung for 180 s (as translated) (twice)";
    const MADE: &str = "hung for 180 s (made as translated)";

    #[test]
    fn a_replacement_given_up_gives_way_to_its_translation() {
        use Standing::*;
        let to_try = Translated { proven: false };
        assert_eq!(stands(&[CRASH], true), (Doubted, Doubted), "it may have been ended from outside");
        assert_eq!(stands(&[CRASH, CRASH_TWICE], true), (to_try, Out));
        assert_eq!(stands(&[HUNG], true), (to_try, Doubted), "nobody else's doing");
        assert_eq!(stands(&["took 6.1 GB of memory (9.0 GB of RAM and 12.0 GB of commit left)"], true), (to_try, Doubted));
        assert_eq!(stands(&[HUNG, "hung for 180 s (twice)"], true), (to_try, Out), "as 2.2.1 wrote it");
        assert_eq!(stands(&[HUNG, MADE], true), (Translated { proven: true }, Clear));
        // The line of a first end goes once it is made.
        assert_eq!(stands(&[MADE], true), (Translated { proven: true }, Clear));
        assert_eq!(stands(&[CRASH_TWICE, MADE], true), (Translated { proven: true }, Clear));
    }

    #[test]
    fn a_translation_that_ends_its_process_twice_is_out_for_good() {
        use Standing::*;
        assert_eq!(stands(&[HUNG, OWN_ONCE], true), (Translated { proven: false }, Doubted));
        assert_eq!(stands(&[HUNG, OWN_ONCE, OWN_TWICE], true), (Out, Out));
        // Made once, and it ends a process since (`--again`): not in the game before it is made again.
        assert_eq!(stands(&[MADE, OWN_ONCE], true), (Translated { proven: false }, Doubted));
        assert_eq!(stands(&[MADE, OWN_ONCE, OWN_TWICE], true), (Out, Out));
    }

    #[test]
    fn switched_off_a_listed_pipeline_is_kept_out_as_before() {
        use Standing::*;
        for (whys, then) in [
            (&[CRASH][..], Doubted),
            (&[HUNG], Doubted),
            (&[HUNG, CRASH_TWICE], Out),
            // (The replacement is tried again, as an earlier version does with this line.)
            (&[MADE], Doubted),
            (&[CRASH_TWICE, MADE], Out),
        ] {
            assert_eq!(stands(whys, false), (then, then), "{whys:?}");
        }
    }

    #[test]
    fn the_lines_of_another_driver_or_of_none_decide_nothing() {
        let line = |fp: &str| format!("{KEY} {fp}hung for 180 s (twice)\n");
        assert!(read(&line("fp=00000000000000bb "), Some(NOW)).is_empty());
        let none = line("");
        let none_named = read(&none, Some(NOW));
        assert_eq!(none_named[KEY].standing(true, true), Standing::Doubted, "up to 2.1.4: with its replacement again");
        assert_eq!(read(&line(""), None)[KEY].standing(true, true), Standing::Translated { proven: false });
        assert!(read("# a comment\n\n", Some(NOW)).is_empty());
    }

    #[test]
    fn why_it_is_listed_is_told_without_the_marks() {
        let text = format!("{KEY} fp={NOW} {HUNG}\n{KEY} fp={NOW} exit code: 1 (as translated)\n{KEY} fp={NOW} {HUNG} (twice)\n");
        assert_eq!(read(&text, Some(NOW))[KEY].why, HUNG);
        assert_eq!(read(&format!("{KEY} fp={NOW} {MADE}\n"), Some(NOW))[KEY].why, HUNG);
        for (why, there) in [(MADE, true), (CRASH_TWICE, true), (OWN_TWICE, true), (HUNG, false), (OWN_ONCE, false)] {
            assert_eq!(stays(&format!("{KEY} fp={NOW} {why}"), why, Some(NOW)), there, "{why}");
        }
    }
}
