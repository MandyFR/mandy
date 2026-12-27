//! What holds the later pieces of a split phase, for the line in the log.
//!
//! A piece is held twice over: it is not begun while a piece ahead of it is not,
//! or while what it needed in its first moments the frame before is not there
//! (`super::rank`); and once begun it waits where it needs something
//! (`super::steps::wait`). Both are noted here by what was asked for ([`Why`]) and
//! by the step that had it last, and the line names the five worst.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use super::{now_us, steps};

/// What a piece needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Why {
    /// What is bound under a name.
    Name(u16),
    /// Its turn at a global block's shared table.
    Block(u16),
    /// What an earlier pass leaves in the title's own memory.
    Memory,
    /// A field of the draw state, for a draw.
    State(u16),
    /// The world matrix, for the composites made of it.
    World,
    /// Anything else of the viewport, at its beginning.
    Viewport,
    /// A shared table of a kind, at its beginning.
    Table(u16),
    /// Nothing any more: no thread took it.
    Thread,
}

impl Why {
    fn packed(self) -> u32 {
        let (kind, of) = match self {
            Self::Name(n) => (1, n),
            Self::Block(n) => (2, n),
            Self::Memory => (3, 0),
            Self::State(n) => (4, n),
            Self::World => (5, 0),
            Self::Viewport => (6, 0),
            Self::Table(n) => (7, n),
            Self::Thread => (8, 0),
        };
        kind << 16 | u32::from(of)
    }

    fn unpacked(from: u32) -> Self {
        let of = from as u16;
        match from >> 16 {
            1 => Self::Name(of),
            2 => Self::Block(of),
            4 => Self::State(of),
            5 => Self::World,
            6 => Self::Viewport,
            7 => Self::Table(of),
            8 => Self::Thread,
            _ => Self::Memory,
        }
    }
}

const STEPS: usize = 64;

/// By phase and step: what a piece last needed of it in its first moments, and
/// when the step was done.
static EARLY: [[AtomicU32; STEPS]; 2] = [const { [const { AtomicU32::new(0) }; STEPS] }; 2];
static DONE_AT: [[AtomicU64; STEPS]; 2] = [const { [const { AtomicU64::new(0) }; STEPS] }; 2];
/// By phase and piece: when it was begun.
static BEGUN_AT: [[AtomicU64; steps::PIECES]; 2] = [const { [const { AtomicU64::new(0) }; steps::PIECES] }; 2];

/// Phase, piece, whether it was not begun yet, for what, and the step that had it
/// last.
type Key = (u8, u8, bool, Why, u8);
/// Microseconds and how often, since the last line.
static HELD: Mutex<BTreeMap<Key, (u64, u64)>> = Mutex::new(BTreeMap::new());

fn note(key: Key, us: u64) {
    if us != 0 {
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        let sum = held.entry(key).or_default();
        *sum = (sum.0 + us, sum.1 + 1);
    }
}

fn bits(steps: u64) -> impl Iterator<Item = usize> {
    (0..STEPS).filter(move |step| steps & 1 << step != 0)
}

/// `steps` of a phase are done.
pub(super) fn done(phase: u8, steps: u64) {
    let now = now_us();
    bits(steps).for_each(|step| DONE_AT[usize::from(phase)][step].store(now, Relaxed));
}

/// A piece needs `steps` in its first moments, for `why`: it is not begun before
/// them in the next frame.
pub(super) fn early(phase: u8, steps: u64, why: Why) {
    bits(steps).for_each(|step| EARLY[usize::from(phase)][step].store(why.packed(), Relaxed));
}

/// A piece waited `us` for `steps`, begun already: the last of them is named.
pub(super) fn waited(phase: u8, piece: u8, steps: u64, why: Why, us: u64) {
    let last = steps.checked_ilog2().unwrap_or(0) as u8;
    note((phase, piece, false, why, last), us);
}

/// A piece is begun, which was not to be before `early` were done: how long after
/// the last of the pieces ahead of it, and for which of those steps, or for want
/// of a thread.
pub(super) fn begun(phase: u8, piece: u8, early: u64) {
    let (now, at) = (now_us(), &BEGUN_AT[usize::from(phase)]);
    at[usize::from(piece)].store(now, Relaxed);
    let Some(from) = at[..usize::from(piece)].iter().map(|at| at.load(Relaxed)).max() else { return };
    let last = bits(early).map(|step| (DONE_AT[usize::from(phase)][step].load(Relaxed), step)).max();
    let mut free = from;
    if let Some((done, step)) = last.filter(|&(done, _)| done > from && done <= now) {
        note((phase, piece, true, Why::unpacked(EARLY[usize::from(phase)][step].load(Relaxed)), step as u8), done - from);
        free = done;
    }
    note((phase, piece, true, Why::Thread, 0), now.saturating_sub(free));
}

/// The worst a line names.
const SAID: usize = 5;

/// What held the pieces of `phase` longest since the last line, over `frames`
/// split frames; `called` names what was asked for.
pub(super) fn says(phase: u8, frames: f64, called: impl Fn(Why) -> String) -> String {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let mut worst: Vec<(Key, (u64, u64))> = held.iter().filter(|(key, _)| key.0 == phase).map(|(key, sum)| (*key, *sum)).collect();
    held.retain(|key, _| key.0 != phase);
    drop(held);
    worst.sort_by_key(|&(key, (us, _))| (std::cmp::Reverse(us), key));
    let per = |n: u64| n as f64 / frames.max(1.0);
    let said: Vec<String> = worst
        .iter()
        .take(SAID)
        .map(|&((_, piece, not_begun, why, step), (us, times))| {
            let how = if not_begun { "not begun" } else { "waited" };
            let of = if why == Why::Thread { String::new() } else { format!(", last in {:x}", steps::place_of(phase, step)) };
            format!("piece {} {how} {:.2} for {}{of} ({:.2} times)", piece + 1, per(us) / 1e3, called(why), per(times))
        })
        .collect();
    if said.is_empty() { "nothing".to_string() } else { said.join("; ") }
}

/// Forgets everything, for a test.
#[cfg(test)]
pub(super) fn forget() {
    HELD.lock().unwrap_or_else(|e| e.into_inner()).clear();
    for phase in 0..2 {
        EARLY[phase].iter().for_each(|why| why.store(0, Relaxed));
        DONE_AT[phase].iter().chain(&BEGUN_AT[phase]).for_each(|at| at.store(0, Relaxed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worst_are_named_with_what_was_asked_for_and_where_it_was_last() {
        let _one = super::super::one_at_a_time();
        forget();
        for why in [Why::Name(3127), Why::Block(4), Why::Memory, Why::State(8), Why::World, Why::Viewport, Why::Table(3), Why::Thread] {
            assert_eq!(Why::unpacked(why.packed()), why);
        }
        let called = |why: Why| format!("{why:?}");
        assert_eq!(says(0, 2.0, called), "nothing");
        // Two frames: a name twice, and four shorter things, one of them too many for the line.
        waited(0, 2, 1 << 5 | 1 << 9, Why::Name(282), 3_000);
        waited(0, 2, 1 << 9, Why::Name(282), 5_000);
        waited(0, 1, 1 << 2, Why::State(6), 2_000);
        waited(0, 3, 1 << 40, Why::World, 1_500);
        waited(0, 3, 1 << 41, Why::Block(1), 1_000);
        waited(0, 3, 1 << 42, Why::Memory, 900);
        waited(0, 3, 1 << 43, Why::Table(0), 10);
        waited(1, 1, 1, Why::Memory, 9_000);
        let line = says(0, 2.0, called);
        let place = |step| format!("{:x}", steps::place_of(0, step));
        assert!(line.starts_with(&format!("piece 3 waited 4.00 for Name(282), last in {} (1.00 times); piece 2 waited 1.00 for State(6)", place(9))), "{line}");
        assert!(line.contains("for Memory") && !line.contains("Table"), "five: {line}");
        assert_eq!(says(0, 2.0, called), "nothing", "each line is about its own time");
        assert!(says(1, 1.0, called).contains("piece 2 waited 9.00 for Memory"));
    }

    #[test]
    fn a_piece_not_begun_was_held_by_the_last_step_it_needed_or_by_no_thread() {
        let _one = super::super::one_at_a_time();
        forget();
        let pause = || std::thread::sleep(std::time::Duration::from_millis(4));
        // The time each call took, from just before it to just after: a loaded
        // machine sleeps longer than asked.
        let around = |call: &dyn Fn()| {
            let before = std::time::Instant::now();
            call();
            (before, std::time::Instant::now())
        };
        let first = around(&|| begun(0, 0, 0));
        early(0, 1 << 3, Why::Name(6));
        early(0, 1 << 7, Why::Viewport);
        done(0, 1 << 3);
        pause();
        let last = around(&|| done(0, 1 << 7));
        pause();
        let start = around(&|| begun(0, 1, 1 << 3 | 1 << 7));
        let line = says(0, 1.0, |why| format!("{why:?}"));
        assert!(line.contains("Viewport") && line.contains("for Thread (1.00 times)"), "{line}");
        for (why, from, to) in [("Viewport", first, last), ("Thread", last, start)] {
            let part = line.split("; ").find(|part| part.contains(why)).expect("its part");
            assert!(part.starts_with("piece 2 not begun "), "{line}");
            let ms: f64 = part.split("not begun ").nth(1).and_then(|s| s.split(' ').next()).and_then(|s| s.parse().ok()).expect("its time");
            let (least, most) = (to.0.duration_since(from.1), to.1.duration_since(from.0));
            assert!((least.as_secs_f64() * 1e3 - 0.02..=most.as_secs_f64() * 1e3 + 0.02).contains(&ms), "{why} {least:?} {most:?}: {line}");
        }
        assert!(!line.contains("Name(6)"), "it was there before: {line}");
        // Steps of a frame before say nothing.
        begun(0, 2, 1 << 3);
        assert!(!says(0, 1.0, |why| format!("{why:?}")).contains("Name(6)"));
        forget();
    }
}
