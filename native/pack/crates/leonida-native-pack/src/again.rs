//! A step of the converter for one program, and what becomes of a panic in it.
//!
//! The converter refuses a program by saying why. That is its answer, and it is asked once. A panic is no answer: a program that comes through every time was
//! given up once, in one of many runs of a trial maker over the game's 2,682 compute programs (2 January 2027). A count had gone wrong that the converter's
//! own code keeps right, by reading in `opt/more/values.rs`; why is not known. A player whose pack is made at such a moment would be without that program
//! until the next pack. So the step is done once more, and only then is the program left out.
//!
//! The second try begins as the first did. What a thread is told about a program (`with_…`) is put back behind a panic (`switched.rs` of the converter), and
//! what a translation notes for itself it empties before it begins.
//!
//! The place of each panic is said, with the program: as it happens, and once more at the end of the pack ([`lines`]), where it reaches the player's log.
use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, Once};

use super::{Missing, hash};

/// A step that was done a second time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Again {
    pub hash: u64,
    /// Where the first try ended, and what was said there.
    pub at: String,
    pub said: String,
    pub then: Then,
}

/// What the second try came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    Made,
    /// An answer too: the converter said why not.
    Refused,
    GaveUp,
}

static AGAIN: Mutex<Vec<Again>> = Mutex::new(Vec::new());

/// Every step of this process that was done twice.
pub fn asked_again() -> Vec<Again> {
    AGAIN.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// What is said at the end of a pack: how many programs are in it by a second try, how many the converter gave up at twice, and each with its place.
pub fn lines(again: &[Again], missing: &[Missing]) -> Vec<String> {
    let mut programs: BTreeMap<u64, (&Again, bool)> = BTreeMap::new();
    for one in again {
        let gave_up = one.then == Then::GaveUp;
        let named = programs.entry(one.hash).or_insert((one, gave_up));
        if gave_up && !named.1 {
            *named = (one, true);
        }
    }
    let is_left_out = |hash: u64| missing.iter().any(|m| m.hash == hash);
    let twice = programs.values().filter(|p| p.1).count();
    let made = programs.values().filter(|p| !p.1 && !is_left_out(p.0.hash)).count();
    let mut lines = vec![format!("{made} made at the second try, {twice} given up twice")];
    lines.extend(programs.values().map(|&(one, gave_up)| {
        let end = match (is_left_out(one.hash), gave_up) {
            (true, _) => "left out",
            (false, true) => "made without that step",
            (false, false) => "made at the second try",
        };
        format!("  {:016x}: the converter gave up at {}: {} ({end})", one.hash, one.at, one.said)
    }));
    lines
}

thread_local! {
    /// This thread does a step of the converter: a panic in it is noted and not printed.
    static INSIDE: Cell<bool> = const { Cell::new(false) };
    /// The file and line of the last one.
    static PLACE: Cell<Option<String>> = const { Cell::new(None) };
}

/// Only who is told of a panic as it happens knows its place. (Any other panic is said as it was before.)
fn note_places() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            if INSIDE.try_with(Cell::get).unwrap_or(false) {
                PLACE.set(panic.location().map(ToString::to_string));
            } else {
                before(panic);
            }
        }));
    });
}

/// Does `step` once. An error: where it panicked, and what it said there.
fn tried<T>(step: &impl Fn() -> T) -> Result<T, (String, String)> {
    note_places();
    let outside = INSIDE.replace(true);
    let came = catch_unwind(AssertUnwindSafe(step));
    INSIDE.set(outside);
    came.map_err(|e| {
        let said = e.downcast_ref::<String>().map(String::as_str).or_else(|| e.downcast_ref::<&str>().copied());
        (PLACE.take().unwrap_or_else(|| "a place nobody noted".to_owned()), said.unwrap_or("no reason").replace('\n', " "))
    })
}

/// Does a step of the converter for the program of `container`; a panic in it is that program's fault alone, and the step is done once more. Both are said
/// here, with the program's name: not everybody hands the error on (there is another way for some, and a question may be answered with the more careful of two
/// answers).
pub(crate) fn guarded<T>(container: &[u8], step: impl Fn() -> Result<T, String>) -> Result<T, String> {
    let (at, said) = match tried(&step) {
        Ok(answer) => return answer,
        Err(gave_up) => gave_up,
    };
    let hash = hash(container);
    // (`eprintln!` would panic itself where nobody reads it any more, and end the whole making.)
    let say = |what: &str| drop(writeln!(std::io::stderr(), "program {hash:016x}: {what}"));
    say(&format!("the converter gave up at {at}: {said}; once more"));
    let (answer, then) = match tried(&step) {
        Ok(Ok(made)) => {
            say("made at the second try");
            (Ok(made), Then::Made)
        }
        Ok(Err(why)) => (Err(why), Then::Refused),
        Err((at, said)) => {
            let why = format!("the converter gave up twice, at {at}: {said}");
            say(&why);
            (Err(why), Then::GaveUp)
        }
    };
    AGAIN.lock().unwrap_or_else(|e| e.into_inner()).push(Again { hash, at, said, then });
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Does a step that panics in its first `panics` tries and then answers: what comes of it, how often it was done, and what was noted of it.
    fn done(name: &str, panics: u32, answer: Result<u32, String>) -> (Result<u32, String>, u32, Vec<Again>) {
        let tries = Cell::new(0);
        let came = guarded(name.as_bytes(), || {
            tries.set(tries.get() + 1);
            assert!(tries.get() > panics, "on purpose, try {}", tries.get());
            answer.clone()
        });
        (came, tries.get(), asked_again().into_iter().filter(|again| again.hash == hash(name.as_bytes())).collect())
    }

    #[test]
    fn a_step_that_panics_once_is_done_again_and_comes_through() {
        let (came, tries, noted) = done("panics once", 1, Ok(7));
        assert_eq!((came, tries), (Ok(7), 2));
        let [one] = &noted[..] else { panic!("{noted:?}") };
        assert_eq!((one.said.as_str(), one.then), ("on purpose, try 1", Then::Made));
        assert!(one.at.contains("again.rs:"), "its file and line: {one:?}");
    }

    #[test]
    fn a_step_that_panics_twice_is_given_up_and_its_place_is_the_reason() {
        let (came, tries, noted) = done("panics twice", 2, Ok(7));
        let why = came.unwrap_err();
        assert_eq!((tries, noted.len()), (2, 1), "{why}");
        assert_eq!(noted[0].then, Then::GaveUp);
        assert!(why.starts_with("the converter gave up twice") && why.contains("again.rs:") && why.contains("on purpose, try 2"), "{why}");
    }

    /// A refusal is the converter's answer: nobody asks again, and nothing is noted.
    #[test]
    fn a_refusal_is_asked_for_once() {
        assert_eq!(done("refuses", 0, Err("it has no place for that".to_owned())), (Err("it has no place for that".to_owned()), 1, Vec::new()));
        assert_eq!(done("comes through", 0, Ok(1)), (Ok(1), 1, Vec::new()));
    }

    /// Nor is a refusal at the second try a program given up: its own reason stands.
    #[test]
    fn a_refusal_behind_a_panic_is_the_answer() {
        let (came, tries, noted) = done("panics and refuses", 1, Err("no".to_owned()));
        assert_eq!((came, tries, noted.iter().map(|n| n.then).collect::<Vec<_>>()), (Err("no".to_owned()), 2, vec![Then::Refused]));
    }

    #[test]
    fn the_end_of_a_pack_says_how_many_and_where() {
        let again = |hash, then| Again { hash, at: format!("lower.rs:{hash}:5"), said: "a number too many".to_owned(), then };
        let missing = |hash| Missing { hash, stage: None, why: String::new() };
        assert_eq!(lines(&[], &[missing(9)]), ["0 made at the second try, 0 given up twice"]);
        // (Two steps of program 1, one of them given up; 3 came through and is missing for another reason: it is not made.)
        let all = [again(1, Then::Made), again(2, Then::Made), again(1, Then::GaveUp), again(3, Then::Made), again(2, Then::Made), again(4, Then::Refused)];
        let said = lines(&all, &[missing(1), missing(3), missing(4)]);
        assert_eq!(said[0], "1 made at the second try, 1 given up twice");
        assert_eq!(said[1], "  0000000000000001: the converter gave up at lower.rs:1:5: a number too many (left out)");
        assert_eq!(said[2], "  0000000000000002: the converter gave up at lower.rs:2:5: a number too many (made at the second try)");
        assert_eq!(said.len(), 5, "{said:?}");
        // Of a program with two such steps the one that was given up is named, whichever was first.
        let at = |place: &str, then| Again { at: place.to_owned(), ..again(7, then) };
        for steps in [[at("a.rs:1:1", Then::Made), at("b.rs:2:2", Then::GaveUp)], [at("b.rs:2:2", Then::GaveUp), at("a.rs:1:1", Then::Made)]] {
            assert_eq!(lines(&steps, &[missing(7)])[1], "  0000000000000007: the converter gave up at b.rs:2:2: a number too many (left out)");
        }
    }
}
