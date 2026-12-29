//! What a list that the card began and did not finish had asked of it, for the report on a lost card.
//!
//! [`crate::standing`] says in which of the title's lists the card stood. Every RTX 50 report of a stop that names the lists
//! has the same mesh program in that one, and the only report with `LEONIDA_D3D12_DRED=1` stops at a direct mesh draw of it:
//! nothing said how many groups the draw had asked for, nor whether the program had just come into the picture or had been
//! drawn for minutes. So on a list with marks, and on no other:
//! - each direct mesh draw adds its number of groups to its program's ([`Asked::draws`]): numbers in place, no text;
//! - the frame a pipeline is first asked for is kept by its programs' names ([`first_asked`]), once a pipeline and run.
//!
//! A list with no mark is asked for one number, by the draw. The text is made for the report alone ([`Asked::said`]).

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};

/// Of a program's draws in a list, how many have their number of groups said each; of more the most is said.
const EACH: usize = 12;
/// The programs of a list that have the frames said, those first asked for last ahead.
const PROGRAMS: usize = 48;

/// The direct mesh draws of one pipeline in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Drawn {
    /// The host pipeline's address: the list keeps the pipeline, so no other has it while the list is.
    pipeline: usize,
    name: String,
    draws: u32,
    most: u32,
    groups: [u32; EACH],
}

/// What a list asked for since it was opened. Kept in the list, filled only where the card marks it.
#[derive(Default)]
pub(crate) struct Asked {
    /// The frame it was opened in.
    frame: AtomicU64,
    /// (One thread records a list: nobody waits here. The report takes it only where it is free.)
    drawn: Mutex<Vec<Drawn>>,
}

impl Asked {
    /// The list is opened in `frame`: what it asked for the time before counts no more.
    pub(crate) fn opens(&self, frame: u64) {
        self.frame.store(frame, Relaxed);
        self.drawn.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    /// A direct mesh draw of `groups` groups, as the title asked for them, with the host pipeline at `pipeline`, called
    /// `name` where the list has not drawn with it yet.
    pub(crate) fn draws(&self, pipeline: usize, groups: u32, name: impl FnOnce() -> String) {
        let mut drawn = self.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        // (The one drawn with last is the likeliest.)
        let at = drawn.iter().rposition(|d| d.pipeline == pipeline).unwrap_or_else(|| {
            drawn.push(Drawn { pipeline, name: name(), draws: 0, most: 0, groups: [0; EACH] });
            drawn.len() - 1
        });
        let d = &mut drawn[at];
        if let Some(place) = d.groups.get_mut(d.draws as usize) {
            *place = groups;
        }
        d.draws = d.draws.saturating_add(1);
        d.most = d.most.max(groups);
    }

    /// For the report: the groups of each direct mesh draw, and how many frames before the list was opened each of the
    /// programs it binds (`names`) was first asked for. Waits for no thread.
    pub(crate) fn said(&self, names: &BTreeSet<String>) -> String {
        let mut text = String::from("direct mesh draws, the groups each asked for: ");
        match at_once(&self.drawn) {
            None => text.push_str("not known, another thread holds them"),
            Some(drawn) if drawn.is_empty() => text.push_str("none"),
            Some(drawn) => {
                for (i, d) in drawn.iter().enumerate() {
                    let each = &d.groups[..EACH.min(d.draws as usize)];
                    let _ = write!(text, "{}{} {each:?}", if i == 0 { "" } else { ", " }, d.name);
                    if d.draws as usize > EACH {
                        let _ = write!(text, " and {} more, {} at most", d.draws as usize - EACH, d.most);
                    }
                }
            }
        }
        text.push_str("; programs first asked for, in frames before this list: ");
        match at_once(&FIRST) {
            None => text.push_str("not known, another thread holds them"),
            Some(first) => text.push_str(&ages(&first, names, self.frame.load(Relaxed))),
        }
        text
    }
}

/// The frames a program set was first asked for in: by its first pipeline, and by its latest (the same programs in another
/// state are another pipeline).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct First {
    first: u64,
    latest: u64,
}

/// By the pipeline's name. Filled only where the card marks lists.
static FIRST: Mutex<Option<HashMap<String, First>>> = Mutex::new(None);

/// A pipeline called `name` is asked for in `frame`, for the first time in this run.
pub(crate) fn first_asked(frame: u64, name: impl FnOnce() -> String) {
    if crate::standing::marks_lists() {
        note(&mut FIRST.lock().unwrap_or_else(PoisonError::into_inner), frame, name());
    }
}

fn note(first: &mut Option<HashMap<String, First>>, frame: u64, name: String) {
    first
        .get_or_insert_default()
        .entry(name)
        .and_modify(|f| *f = First { first: f.first.min(frame), latest: f.latest.max(frame) })
        .or_insert(First { first: frame, latest: frame });
}

/// `names` with their frames before `frame`, the newest ahead.
fn ages(first: &Option<HashMap<String, First>>, names: &BTreeSet<String>, frame: u64) -> String {
    let mut known: Vec<(First, &String)> =
        names.iter().filter_map(|name| Some((*first.as_ref()?.get(name)?, name))).collect();
    if known.is_empty() {
        return "none known".to_owned();
    }
    known.sort_by_key(|(f, _)| std::cmp::Reverse(f.latest));
    let mut text = String::new();
    for (i, (f, name)) in known.iter().take(PROGRAMS).enumerate() {
        // (Another list of the same frame, recorded at the same time, may have asked a frame later.)
        let _ = write!(text, "{}{name} {}", if i == 0 { "" } else { ", " }, frame.saturating_sub(f.first));
        if f.latest != f.first {
            let _ = write!(text, " (in its latest state {})", frame.saturating_sub(f.latest));
        }
    }
    if known.len() > PROGRAMS {
        let _ = write!(text, ", and {} asked for earlier", known.len() - PROGRAMS);
    }
    text
}

fn at_once<T>(held: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match held.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "[mesh 0000000000000a11, pixel 0000000000000b22]";
    const OTHER: &str = "[mesh 0000000000000a12, pixel 0000000000000b22]";
    const COMPUTE: &str = "[compute 0000000000000c33]";

    fn names(of: &[&str]) -> BTreeSet<String> {
        of.iter().map(|&n| n.to_owned()).collect()
    }

    #[test]
    fn each_draws_groups_are_kept_and_named_once_a_list() {
        let asked = Asked::default();
        asked.opens(100);
        asked.draws(8, 12, || ONE.to_owned());
        asked.draws(16, 70_000, || OTHER.to_owned());
        asked.draws(8, 40, || panic!("no text for a pipeline the list has drawn with"));
        let text = asked.said(&names(&[]));
        assert!(text.contains(&format!("each asked for: {ONE} [12, 40], {OTHER} [70000];")), "{text}");
        // The two have a pixel program in common, and are told apart.
        asked.opens(101);
        assert!(asked.said(&names(&[])).contains("each asked for: none;"), "opened again");
    }

    #[test]
    fn of_many_draws_the_most_is_said() {
        let asked = Asked::default();
        for n in 0..20 {
            asked.draws(8, if n == 15 { 9_999 } else { n }, || ONE.to_owned());
        }
        let text = asked.said(&names(&[]));
        assert!(text.contains("[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11] and 8 more, 9999 at most"), "{text}");
    }

    #[test]
    fn a_program_that_just_came_is_told_from_one_drawn_for_long() {
        let mut first = None;
        note(&mut first, 90, ONE.to_owned());
        note(&mut first, 10, COMPUTE.to_owned());
        note(&mut first, 20, OTHER.to_owned());
        note(&mut first, 101, OTHER.to_owned());
        let of = |n: &[&str]| ages(&first, &names(n), 100);
        assert_eq!(of(&[ONE, COMPUTE]), format!("{ONE} 10, {COMPUTE} 90"), "the newest ahead");
        assert_eq!(of(&[OTHER]), format!("{OTHER} 80 (in its latest state 0)"), "asked for a frame later: 0");
        assert_eq!(of(&["[layer: position copies]"]), "none known");
        assert_eq!(ages(&None, &names(&[ONE]), 100), "none known");
        let many: Vec<String> = (0..PROGRAMS + 3).map(|n| format!("[compute {n:016x}]")).collect();
        for name in &many {
            note(&mut first, 5, name.clone());
        }
        let many = ages(&first, &many.into_iter().collect(), 100);
        assert!(many.ends_with(", and 3 asked for earlier"), "{many}");
    }

    /// The report waits for no thread, not even one that stopped with the list's numbers held.
    #[test]
    fn the_report_waits_for_nobody() {
        let asked = Asked::default();
        let _held = asked.drawn.lock().unwrap();
        assert!(asked.said(&names(&[])).contains("not known, another thread holds them;"));
    }
}
