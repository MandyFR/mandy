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
//!   ([`Gate::take`]). Every task that asks then has the pass in a
//!   list submitted no later than its own, whatever the order they were
//!   recorded in;
//! - but not behind a task that took it at its turn: every lower task had
//!   been started by then, as in the title's own order, where one that asks
//!   after a higher one has the pass a list late (the shortcut
//!   `heap_buffers` names). To take it again there too cost a tenth of the
//!   frames a wait of up to 14 ms for the first pass.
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
use std::sync::{Mutex, MutexGuard};

/// Runs of the title's render phases begun.
static RUN: AtomicU64 = AtomicU64::new(0);
/// The pass over the view heap's buffer views.
pub(crate) static PASS: Gate = Gate::new();
/// Passes taken again for a lower task, since [`taken_again`] was asked.
static AGAIN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
struct Task {
    run: u64,
    number: u16,
    /// It was started ahead of its turn: lower ones wait to be.
    ahead: bool,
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

/// Task `number` of run `run` (from 1), as [`Gate`] keeps it.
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
    crate::viewahead::kick();
}

/// A task being recorded by this thread, until it is dropped.
pub struct Recording {
    before: Option<Task>,
}

/// This thread records task `number` of the run under way, started `ahead`
/// of its turn or not.
pub fn recording(number: u32, ahead: bool) -> Recording {
    let run = RUN.load(Ordering::Acquire);
    let task = u16::try_from(number).ok().filter(|_| run != 0).map(|number| Task { run, number, ahead, noted: Noted::default() });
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
    !PASS.taken(crate::frame::current())
}

fn note(what: impl FnOnce(&mut Noted)) {
    if let Some(mut task) = TASK.get() {
        what(&mut task.noted);
        TASK.set(Some(task));
    }
}

/// A list of this thread builds or copies a ray-tracing structure.
pub(crate) fn builds() {
    note(|n| n.built = true);
}

/// Who takes the pass: once a frame, and again for a task submitted before
/// every one that took it.
pub(crate) struct Gate {
    /// Held while the pass is made: a later frame's copies do not overtake
    /// an earlier frame's. It keeps the room of the pass's asks from pass to
    /// pass ([`Pass::room`]).
    whole: Mutex<crate::host::AskRoom>,
    /// The last frame it was taken for, as
    /// `crate::draw::admit_heap_pass_frame` stamps it.
    frame: AtomicU64,
    /// The lowest task that took it in a run ([`packed`]; 0: none yet).
    carrier: AtomicU64,
}

/// The pass, taken by this thread's list until this is dropped.
pub(crate) struct Pass<'a> {
    /// Another list took it for this frame, one submitted later.
    pub(crate) again: bool,
    whole: MutexGuard<'a, crate::host::AskRoom>,
}

impl Gate {
    const fn new() -> Self {
        Self { whole: Mutex::new(crate::host::AskRoom::new()), frame: AtomicU64::new(0), carrier: AtomicU64::new(0) }
    }

    /// Whether a list took the pass for `frame`.
    fn taken(&self, frame: u64) -> bool {
        self.frame.load(Ordering::Acquire) >= frame.saturating_add(1)
    }

    /// Whether the list this thread records has the pass for `frame` in a
    /// list submitted no later: it was taken, and not only by tasks behind
    /// the one this thread records.
    fn served(&self, frame: u64) -> bool {
        self.taken(frame) && !TASK.get().is_some_and(|t| precedes(self.carrier.load(Ordering::Acquire), t.run, t.number))
    }

    /// A list of this thread needs the pass for `frame`: `None` if it is
    /// served, else the list is to take it.
    pub(crate) fn take(&self, frame: u64) -> Option<Pass<'_>> {
        note(|n| n.asked = true);
        if self.served(frame) {
            return None;
        }
        let whole = crate::phasestats::lock(&self.whole);
        if self.served(frame) {
            return None;
        }
        let again = self.taken(frame);
        // The carrier first: who finds the frame's pass taken finds by whom.
        if let Some(t) = TASK.get() {
            // (One at its turn counts as the lowest: no task is to be started that is behind it and submitted before it.)
            let number = if t.ahead { t.number } else { 0 };
            self.carrier.store(kept(self.carrier.load(Ordering::Relaxed), t.run, number), Ordering::Release);
        }
        crate::draw::admit_heap_pass_frame(&self.frame, frame);
        if again {
            AGAIN.fetch_add(1, Ordering::Relaxed);
        }
        Some(Pass { again, whole })
    }
}

impl Pass<'_> {
    /// Whether the pass leaves out a copy it would bring up to date: one
    /// whose memory is not write-watched is copied whole, once a frame
    /// (`due` takes this frame's turn), unless the pass is taken again: the
    /// turn went to a list submitted later.
    pub(crate) fn leaves_out(&self, unwatched: bool, due: impl FnOnce() -> bool) -> bool {
        unwatched && !due() && !self.again
    }

    /// The room of the pass's asks under one lock, kept from pass to pass
    /// (`crate::host::HeapAsks::all`): only the pass's holder has it.
    pub(crate) fn room(&mut self) -> &mut crate::host::AskRoom {
        &mut self.whole
    }
}

#[cfg(test)]
impl Pass<'static> {
    /// Tests: a pass with a lock of its own, taken again (`again`) or at
    /// the frame's first turn.
    pub(crate) fn for_tests(again: bool) -> Pass<'static> {
        let whole: &'static Mutex<crate::host::AskRoom> = Box::leak(Box::new(Mutex::new(crate::host::AskRoom::new())));
        Pass { again, whole: whole.lock().unwrap_or_else(|e| e.into_inner()) }
    }
}

/// How often the pass was taken again for a lower task since the last call.
pub fn taken_again() -> u64 {
    AGAIN.swap(0, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What this thread records: a task of a run of the test's own, started
    /// ahead of its turn.
    fn records(run: u64, number: u16) {
        TASK.set(Some(Task { run, number, ahead: true, noted: Noted::default() }));
    }

    #[test]
    fn behind_a_task_at_its_turn_the_pass_is_not_taken_again() {
        // Tasks that ask, in this order: the number, and whether it was started ahead.
        let takes = |asked: &[(u16, bool)]| {
            let gate = Gate::new();
            let took: Vec<u16> = asked
                .iter()
                .filter(|&&(number, ahead)| {
                    TASK.set(Some(Task { run: 3, number, ahead, noted: Noted::default() }));
                    gate.take(10).is_some()
                })
                .map(|t| t.0)
                .collect();
            TASK.set(None);
            took
        };
        // All at their turn, however they ask: once, as before.
        assert_eq!(takes(&[(6, false), (4, false), (5, false)]), [6]);
        // One started ahead took it: the first lower one that asks takes it again, and if that one was at its turn no other.
        assert_eq!(takes(&[(40, true), (9, false), (4, false)]), [40, 9]);
        assert_eq!(takes(&[(40, true), (9, true), (4, false), (2, false)]), [40, 9, 4]);
        // One ahead behind one at its turn: served.
        assert_eq!(takes(&[(9, false), (3, true)]), [9]);
    }

    /// The tasks that take the pass when tasks ask in this order in run
    /// `run`, for frame `frame`, each twice (a task has several lists).
    fn carriers(gate: &Gate, run: u64, frame: u64, asked: &[u16]) -> Vec<u16> {
        let mut out = Vec::new();
        for &number in asked {
            records(run, number);
            if let Some(pass) = gate.take(frame) {
                assert_eq!(pass.again, !out.is_empty(), "again after the frame's first");
                out.push(number);
            }
            assert!(gate.take(frame).is_none(), "a task takes it once");
        }
        TASK.set(None);
        out
    }

    #[test]
    fn in_the_titles_order_the_pass_is_taken_once() {
        let gate = Gate::new();
        assert_eq!(carriers(&gate, 3, 10, &[4, 5, 9, 40]), [4]);
        assert_eq!(carriers(&gate, 4, 11, &[9, 12, 40]), [9], "the carrier of the run before counts for nothing");
    }

    #[test]
    fn a_lower_task_that_asks_later_takes_it_again() {
        assert_eq!(carriers(&Gate::new(), 3, 10, &[40, 4, 9, 2, 3]), [40, 4, 2]);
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
        let gate = Gate::new();
        orders(vec![0, 1, 5, 17, 40, 60], Vec::new(), &mut |asked| {
            seen += 1;
            let took = carriers(&gate, seen, seen, asked);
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
        let gate = Gate::new();
        records(3, 40);
        assert!(gate.take(10).is_some());
        TASK.set(None);
        assert!(gate.take(10).is_none());
        assert!(TASK.get().is_none());
        assert!(gate.take(11).is_some_and(|pass| !pass.again), "but the next frame's");
    }

    #[test]
    fn who_waited_for_the_pass_looks_again() {
        let gate = Gate::new();
        let whole = gate.whole.lock().unwrap();
        std::thread::scope(|s| {
            let waits = s.spawn(|| gate.take(10).is_none());
            std::thread::sleep(std::time::Duration::from_millis(50));
            // Taken for the frame while the other waits for the lock.
            crate::draw::admit_heap_pass_frame(&gate.frame, 10);
            drop(whole);
            assert!(waits.join().unwrap());
        });
    }

    #[test]
    fn a_pass_taken_again_leaves_no_copy_out() {
        let gate = Gate::new();
        records(3, 40);
        let first = gate.take(10).unwrap();
        // Copied whole this frame by another: left out; due, or watched: not.
        assert!(first.leaves_out(true, || false));
        assert!(!first.leaves_out(true, || true) && !first.leaves_out(false, || false));
        drop(first);
        records(3, 4);
        let again = gate.take(10).unwrap();
        TASK.set(None);
        assert!(!again.leaves_out(true, || false), "its turn went to the later list");
    }

    #[test]
    fn a_recording_ends_with_its_guard_even_by_a_panic() {
        run_started();
        {
            let outer = recording(12, false);
            assert_eq!(outer.noted(), Noted::default());
            note(|n| n.asked = true);
            assert_eq!(outer.noted(), Noted { asked: true, built: false });
            let unwound = std::panic::catch_unwind(|| {
                let inner = recording(3, true);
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
        let _odd = recording(70_000, false);
        assert!(TASK.get().is_none());
    }
}
