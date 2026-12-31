//! At which step of its work on structures for rays the card was, for the report on a lost card and on one that stands still ([`super::stood`]).
//!
//! All of that work in a list is one piece there, "structures for rays": programs of ours that unpack triangles, programs that note corners, builds, updates,
//! copies into less memory, up to sixty of them and more. An Arc A750 stood still in a list of which the report named nothing else, and Windows took another away
//! in such a one; the log could not say at what. So on Intel's cards the card notes each build by a number of its own, and each row of our programs or copies by
//! one. (Not noted: the program that writes the list of places, and two copies for the processor. Of a card that stands at one of those the step before is named.)
//!
//! As with the pieces, the number is written as the card's front end comes by ([`super::stood`] says what that is worth). Builds wait for nothing between them:
//! any of those behind the last wait may be the one it stands at, and the report names them, the last begun first.
//!
//! (What it costs: one write of four bytes a build and a row. One such number took an RTX 3090 between nothing and 0.5 us; between builds, and on a card of
//! Intel's, it was not measured. No other card writes any.)
//!
//! These writes stand between the builds, where those cards stood. Should one stand no longer, that may be their doing: `LEONIDA_NATIVE_CARD_STEPS=0` leaves them
//! out, and nothing else.
use std::fmt::Write;
use std::sync::OnceLock;

use super::card::Intel;

/// Whether the card notes its steps, by the maker of it and what was said.
pub(super) fn noted() -> bool {
    static SAID: OnceLock<Option<String>> = OnceLock::new();
    noted_on(super::card::intel(), SAID.get_or_init(|| std::env::var("LEONIDA_NATIVE_CARD_STEPS").ok()).as_deref())
}

fn noted_on(intel: Option<Intel>, said: Option<&str>) -> bool {
    intel.is_some() && said.is_none_or(|said| said.trim() != "0")
}

/// So many steps are named, the last begun first.
const NAMED: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Does {
    /// Programs of ours: triangles and corners in the console's formats are made plain, instances are put in order for the builder, corners are noted for whoever
    /// hits them.
    Triangles,
    Corners,
    Instances,
    Notes,
    /// Structures of geometry, new and brought up to date, and of instances.
    Builds,
    Updates,
    OfInstances,
    /// A structure goes into less memory; the size it needs goes to the processor.
    Smaller,
    Sizes,
}

impl Does {
    const ALL: [Does; 9] =
        [Does::Triangles, Does::Corners, Does::Instances, Does::Notes, Does::Builds, Does::Updates, Does::OfInstances, Does::Smaller, Does::Sizes];

    /// The card notes each of them, and not a row.
    fn alone(self) -> bool {
        matches!(self, Does::Builds | Does::Updates | Does::OfInstances)
    }

    /// One, more of them, and what [`Step::of`] counts.
    fn names(self) -> (&'static str, &'static str, &'static [[&'static str; 2]]) {
        const TRIANGLES: [&str; 2] = ["triangle", "triangles"];
        const INSTANCES: [&str; 2] = ["instance", "instances"];
        const GEOMETRIES: [&str; 2] = ["geometry", "geometries"];
        match self {
            Does::Triangles => ("an unpacking of triangles", "unpackings of triangles", &[TRIANGLES]),
            Does::Corners => ("an unpacking of corners", "unpackings of corners", &[["corner", "corners"]]),
            Does::Instances => ("a reading of instances", "readings of instances", &[INSTANCES]),
            Does::Notes => ("a note of corners", "notes of corners", &[TRIANGLES]),
            Does::Builds => ("a build", "builds", &[GEOMETRIES, TRIANGLES]),
            Does::Updates => ("an update", "updates", &[GEOMETRIES, TRIANGLES]),
            Does::OfInstances => ("a build of instances", "builds of instances", &[INSTANCES]),
            Does::Smaller => ("a copy into less memory", "copies into less memory", &[]),
            Does::Sizes => ("a size for the processor", "sizes for the processor", &[]),
        }
    }
}

/// A build, or a row of the same without a wait between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Step {
    pub(super) does: Does,
    /// So many commands.
    pub(super) commands: u32,
    /// How much there is in it, as [`Does::names`] has it.
    pub(super) of: [u64; 2],
    /// All before it was done.
    pub(super) waited: bool,
}

/// Those of a list, as they are recorded.
#[derive(Default)]
pub(super) struct Steps {
    pub(super) all: Vec<Step>,
    /// The next one waits for what is before it.
    pub(super) waits: bool,
}

impl Steps {
    /// One more command. `true`: it begins a step, which the card is to note.
    pub(super) fn takes(&mut self, does: Does, of: [u64; 2]) -> bool {
        let waited = std::mem::take(&mut self.waits);
        if let Some(last) = self.all.last_mut().filter(|last| !waited && !does.alone() && last.does == does) {
            last.commands += 1;
            (0..2).for_each(|i| last.of[i] += of[i]);
            return false;
        }
        self.all.push(Step { does, commands: 1, of, waited });
        true
    }
}

fn amount(of: [u64; 2], names: &[[&str; 2]]) -> String {
    let some: Vec<String> = names.iter().zip(of).map(|(name, n)| format!("{n} {}", name[usize::from(n != 1)])).collect();
    if some.is_empty() { String::new() } else { format!(" ({})", some.join(", ")) }
}

fn says(s: &Step) -> String {
    let (one, more, of) = s.does.names();
    let what = if s.commands == 1 { one.to_owned() } else { format!("{} {more} in a row", s.commands) };
    what + &amount(s.of, of)
}

/// Where the card was in them, by the number it wrote. Nothing for a list without any.
pub(super) fn told(all: &[Step], begun: u32) -> String {
    if all.is_empty() {
        return String::new();
    }
    // (What the memory cannot have in it is not believed.)
    let begun = &all[..(begun as usize).min(all.len())];
    let done = begun.iter().rposition(|s| s.waited).unwrap_or(0);
    let mut text = format!("; of its structures for rays {} of {} steps begun, {done} of them done before the last wait", begun.len(), all.len());
    if !begun.is_empty() {
        let names: Vec<String> = begun.iter().rev().take(NAMED).map(says).collect();
        let _ = write!(text, "; the last first: {}", names.join(", "));
        let more = begun.len().saturating_sub(NAMED);
        if more != 0 {
            let _ = write!(text, " and {more} before these");
        }
    }
    if let Some(next) = all.get(begun.len()) {
        let _ = write!(text, "; the next would have been {}", says(next));
    }
    let sums: Vec<String> = Does::ALL
        .iter()
        .filter_map(|&does| {
            let of = || all.iter().filter(move |s| s.does == does);
            let commands: u32 = of().map(|s| s.commands).sum();
            let sum = of().fold([0; 2], |sum, s| [sum[0] + s.of[0], sum[1] + s.of[1]]);
            let (one, more, names) = does.names();
            (commands != 0).then(|| if commands == 1 { one.to_owned() } else { format!("{commands} {more}") } + &amount(sum, names))
        })
        .collect();
    let _ = write!(text, "; in all of the list: {}", sums.join(", "));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_notes_its_steps_on_intels_cards_unless_told_not_to() {
        for intel in [Intel::First, Intel::Second, Intel::Other] {
            assert_eq!([None, Some(""), Some("1"), Some("0"), Some(" 0 ")].map(|said| noted_on(Some(intel), said)), [true, true, true, false, false], "{intel:?}");
        }
        assert_eq!([None, Some("1"), Some("0")].map(|said| noted_on(None, said)), [false; 3], "no other maker's");
    }

    fn row(commands: &[(Does, [u64; 2], bool)]) -> (Steps, usize) {
        let mut steps = Steps::default();
        let mut noted = 0;
        for &(does, of, waits) in commands {
            steps.waits |= waits;
            noted += usize::from(steps.takes(does, of));
        }
        (steps, noted)
    }

    /// The commands of a small batch: two unpackings, a wait, two notes, a build and an update, a wait, and the size of one.
    const BATCH: [(Does, [u64; 2], bool); 7] = [
        (Does::Triangles, [100, 0], true),
        (Does::Triangles, [50, 0], false),
        (Does::Notes, [100, 0], true),
        (Does::Notes, [50, 0], false),
        (Does::Builds, [2, 150], false),
        (Does::Updates, [1, 8], false),
        (Does::Sizes, [0, 0], true),
    ];

    #[test]
    fn a_row_is_one_step_and_each_build_is_one() {
        let (steps, noted) = row(&BATCH);
        let step = |does, commands, of, waited| Step { does, commands, of, waited };
        let all = [
            step(Does::Triangles, 2, [150, 0], true),
            step(Does::Notes, 2, [150, 0], true),
            step(Does::Builds, 1, [2, 150], false),
            step(Does::Updates, 1, [1, 8], false),
            step(Does::Sizes, 1, [0, 0], true),
        ];
        assert_eq!((&steps.all[..], noted), (&all[..], 5));
        // A wait begins a new row of the same; builds are never a row.
        let twice = [(Does::Smaller, [0, 0], false), (Does::Smaller, [0, 0], true), (Does::Updates, [1, 8], false), (Does::Updates, [1, 8], false)];
        assert_eq!(row(&twice).0.all.iter().map(|s| (s.commands, s.waited)).collect::<Vec<_>>(), [(1, false), (1, true), (1, false), (1, false)]);
    }

    #[test]
    fn the_report_says_which_steps_were_begun_and_which_are_done() {
        let all = row(&BATCH).0.all;
        assert_eq!(told(&[], 3), "");
        let sums = "; in all of the list: 2 unpackings of triangles (150 triangles), 2 notes of corners (150 triangles), a build (2 geometries, 150 triangles), an update (1 geometry, 8 \
                    triangles), a size for the processor";
        let at_the_builds = "; of its structures for rays 4 of 5 steps begun, 1 of them done before the last wait; the last first: an update (1 geometry, 8 triangles), a build (2 \
                             geometries, 150 triangles), 2 notes of corners in a row (150 triangles), 2 unpackings of triangles in a row (150 triangles); the next would have been a size for \
                             the processor";
        assert_eq!(told(&all, 4), format!("{at_the_builds}{sums}"));
        assert_eq!(told(&all, 0), format!("; of its structures for rays 0 of 5 steps begun, 0 of them done before the last wait; the next would have been 2 unpackings of triangles in a row (150 triangles){sums}"));
        // All were begun: it says so, and nothing of a next one. More than there are cannot be.
        assert!(told(&all, 5).starts_with("; of its structures for rays 5 of 5 steps begun, 4 of them done before the last wait; the last first: a size for the processor, an update"));
        assert!(!told(&all, 5).contains("would have been"));
        assert_eq!(told(&all, 99), told(&all, 5));
        // Of many the last ones are named, and how many there are before.
        let many = row(&[(Does::Updates, [1, 8], false); 40]).0.all;
        let said = told(&many, 30);
        assert_eq!(said.matches("an update (").count(), NAMED + 1, "{said}");
        assert!(said.contains(" and 18 before these; the next would have been an update") && said.ends_with("; in all of the list: 40 updates (40 geometries, 320 triangles)"), "{said}");
    }
}
