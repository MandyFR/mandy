//! The place of what a thread records in the order the title submits it,
//! and what rests on it: the pass over the view heap's buffer views, taken
//! once a frame by the first list *recorded* that needs it
//! (`crate::draw::State::heap_buffers`).
//!
//! The pass brings the memory those views read up to date when the list that
//! took it is *submitted*. The title submits its recording threads' tasks by
//! their number, so a task started ahead of its turn
//! (`LEONIDA_PHASES_LONG_FIRST`) that took the pass would leave every list
//! of a lower number that reads such a buffer with the memory of the frame
//! before. So:
//!
//! - who records task `n` of a run of the title's render phases says so
//!   ([`recording`]);
//! - the pass is taken again, into the asking list, when the task that asks
//!   has a lower number than every task that took it in this run
//!   ([`before_the_carrier`]). Every task that asks then has the pass in a
//!   list submitted no later than its own, whatever the order they were
//!   recorded in.
//!
//! Recording ray-tracing structures also goes by the order of recording: a
//! build reads the layer's map of structures (`crate::rt`) as the builds
//! recorded so far left it. Which tasks build is noted here
//! ([`Recording::noted`]), for the order to keep builders behind builders.
//!
//! Where no thread says what it records (the switch is off, or the thread is
//! not a recording thread) nothing is taken again: the pass is as it was.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

/// Runs of the title's render phases begun.
static RUN: AtomicU64 = AtomicU64::new(0);
/// The lowest task that took the pass in a run ([`packed`]; 0: none yet).
static CARRIER: AtomicU64 = AtomicU64::new(0);
/// Passes taken again for a lower task, since [`taken_again`] was asked.
static AGAIN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
struct Task {
    run: u64,
    number: u16,
    noted: Noted,
}

/// What a task did that rests on the order of recording.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Noted {
    /// It asked for the pass (whether or not it took it).
    pub asked: bool,
    /// It recorded a build or a copy of a ray-tracing structure.
    pub built: bool,
}

thread_local! {
    static TASK: Cell<Option<Task>> = const { Cell::new(None) };
}

/// Task `number` of run `run` (from 1), as [`CARRIER`] keeps it.
const fn packed(run: u64, number: u16) -> u64 {
    run << 16 | number as u64
}

/// Whether task `number` of run `run` is submitted before `carrier`, a task
/// of the same run that took the pass.
const fn precedes(carrier: u64, run: u64, number: u16) -> bool {
    carrier != 0 && carrier >> 16 == run && number < (carrier & 0xFFFF) as u16
}

/// The carrier to keep when task `number` of run `run` takes the pass.
const fn kept(carrier: u64, run: u64, number: u16) -> u64 {
    if carrier >> 16 == run && carrier != 0 && (carrier & 0xFFFF) as u16 <= number { carrier } else { packed(run, number) }
}

/// The title's render thread begins to run a frame's render phases: the
/// tasks are numbered from 0 again.
pub fn run_started() {
    RUN.fetch_add(1, Ordering::AcqRel);
}

/// A task being recorded by this thread, until it is dropped.
pub struct Recording {
    before: Option<Task>,
}

/// This thread records task `number` of the run under way.
pub fn recording(number: u32) -> Recording {
    let run = RUN.load(Ordering::Acquire);
    let task = u16::try_from(number).ok().filter(|_| run != 0).map(|number| Task { run, number, noted: Noted::default() });
    Recording { before: TASK.replace(task) }
}

impl Recording {
    /// What the task did since it began.
    pub fn noted(&self) -> Noted {
        TASK.get().map_or_else(Noted::default, |t| t.noted)
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        TASK.set(self.before);
    }
}

/// Whether no list took the pass yet for the frame under way.
pub fn pass_due() -> bool {
    !crate::draw::heap_pass_taken(crate::frame::current())
}

fn note(what: impl FnOnce(&mut Noted)) {
    if let Some(mut task) = TASK.get() {
        what(&mut task.noted);
        TASK.set(Some(task));
    }
}

/// A list of this thread needs the pass.
pub(crate) fn asks() {
    note(|n| n.asked = true);
}

/// A list of this thread builds or copies a ray-tracing structure.
pub(crate) fn builds() {
    note(|n| n.built = true);
}

/// Whether this thread records a task submitted before every task that took
/// the pass in this run.
pub(crate) fn before_the_carrier() -> bool {
    TASK.get().is_some_and(|t| precedes(CARRIER.load(Ordering::Acquire), t.run, t.number))
}

/// This thread's list takes the pass. Called under the pass's lock, before
/// the pass is marked as taken: who sees the mark sees the carrier.
pub(crate) fn carries(again: bool) {
    if let Some(t) = TASK.get() {
        CARRIER.store(kept(CARRIER.load(Ordering::Relaxed), t.run, t.number), Ordering::Release);
    }
    if again {
        AGAIN.fetch_add(1, Ordering::Relaxed);
    }
}

/// How often the pass was taken again for a lower task since the last call.
pub fn taken_again() -> u64 {
    AGAIN.swap(0, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tasks that take the pass when tasks ask in this order in one run.
    fn carriers(run: u64, mut carrier: u64, asked: &[u16]) -> Vec<u16> {
        let mut taken = false;
        let mut out = Vec::new();
        for &number in asked {
            if !taken || precedes(carrier, run, number) {
                carrier = kept(carrier, run, number);
                taken = true;
                out.push(number);
            }
        }
        out
    }

    #[test]
    fn in_the_titles_order_the_pass_is_taken_once() {
        assert_eq!(carriers(3, 0, &[4, 5, 9, 40]), [4]);
        assert_eq!(carriers(3, packed(2, 1), &[4, 5, 9, 40]), [4], "a carrier of the run before counts for nothing");
    }

    #[test]
    fn a_lower_task_that_asks_later_takes_it_again() {
        assert_eq!(carriers(3, 0, &[40, 4, 9, 2, 3]), [40, 4, 2]);
    }

    #[test]
    fn every_task_that_asks_has_the_pass_no_later_than_itself() {
        // Every order of six tasks.
        fn orders(left: Vec<u16>, so_far: Vec<u16>, each: &mut impl FnMut(&[u16])) {
            if left.is_empty() {
                each(&so_far);
            }
            for i in 0..left.len() {
                let (mut l, mut s) = (left.clone(), so_far.clone());
                s.push(l.remove(i));
                orders(l, s, each);
            }
        }
        let mut seen = 0;
        orders(vec![0, 1, 5, 17, 40, 60], Vec::new(), &mut |asked| {
            seen += 1;
            let took = carriers(7, packed(6, 0), asked);
            for (at, n) in asked.iter().enumerate() {
                // Taken by the time it has asked, by itself or a lower one.
                assert!(took.iter().any(|c| c <= n && asked[..=at].contains(c)), "{asked:?}: {took:?}");
            }
            assert_eq!(*took.last().unwrap(), 0, "the lowest has it");
        });
        assert_eq!(seen, 720);
    }

    #[test]
    fn a_thread_that_says_nothing_never_takes_it_again() {
        let carrier = CARRIER.load(Ordering::Relaxed);
        assert!(!before_the_carrier());
        asks();
        assert!(TASK.get().is_none());
        assert!(!precedes(0, 0, 0) && !precedes(carrier, 0, 0));
    }

    #[test]
    fn a_recording_ends_with_its_guard_even_by_a_panic() {
        run_started();
        {
            let outer = recording(12);
            assert_eq!(outer.noted(), Noted::default());
            asks();
            assert_eq!(outer.noted(), Noted { asked: true, built: false });
            let unwound = std::panic::catch_unwind(|| {
                let inner = recording(3);
                assert_eq!(inner.noted(), Noted::default(), "another task did not ask");
                builds();
                assert_eq!(inner.noted(), Noted { asked: false, built: true });
                panic!("a task that unwinds");
            });
            assert!(unwound.is_err());
            assert_eq!(TASK.get().map(|t| (t.number, t.noted.asked, t.noted.built)), Some((12, true, false)));
        }
        assert!(TASK.get().is_none());
        // A number no batch has is not kept.
        let _odd = recording(70_000);
        assert!(TASK.get().is_none());
    }
}
