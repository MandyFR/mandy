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
//!
//! **A task that waits for the pass, not for its start**
//! (`LEONIDA_PHASES_PASS_WAIT=1`, off by default). A long phase that asks for
//! the pass was not started ahead while a task at its turn was about to take
//! it: it would have taken the pass itself, and the other again. The free
//! threads took shorter phases meanwhile, and the longest one, which the
//! frame waits for, began milliseconds late. With the switch it starts, and
//! waits where it asks for the pass until the task of a lower number that is
//! coming to it ([`Coming`]) has taken it. Who asks then is served as before:
//! the pass is in a list submitted no later than its own. If the lower task
//! ends without asking, or takes longer than [`patience`], the one that waits
//! takes the pass itself, as it did before when it asked first, and the lower
//! one takes it again if it does ask.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Runs of the title's render phases begun.
static RUN: AtomicU64 = AtomicU64::new(0);
/// The pass over the view heap's buffer views.
pub(crate) static PASS: Gate = Gate::new();
/// Passes taken again for a lower task, since [`taken_again`] was asked.
static AGAIN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
pub(crate) struct Task {
    run: u64,
    number: u16,
    /// Which of the task's lists this is, from 1, where they are not carried
    /// out one after the other by one thread ([`Task::list`]); else 0.
    list: u8,
    /// It was started ahead of its turn: lower ones wait to be.
    ahead: bool,
    /// It is in [`Gate::coming`], until it asks or ends.
    coming: bool,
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

impl Task {
    /// Its place in the order the lists are submitted in: by the task's
    /// number, then by its list's.
    fn place(self) -> u32 {
        (self.number as u32) << 8 | self.list as u32
    }

    /// The same task for its list `n` (from 1), which another thread may carry
    /// out beside the lists before it: a pass that one of a higher number took
    /// is in a list submitted later, whoever began first.
    pub(crate) fn list(self, n: u32) -> Self {
        Self { list: n.clamp(1, 255) as u8, ahead: true, coming: false, ..self }
    }

    /// The same task on another thread, its lists one after the other there.
    pub(crate) fn elsewhere(self) -> Self {
        Self { coming: false, ..self }
    }
}

/// What this thread records, to be recorded by another in its name
/// ([`records`]).
pub(crate) fn here() -> Option<Task> {
    TASK.get()
}

/// This thread records for `task` from here on: what it recorded for before,
/// with what is noted of it.
pub(crate) fn records(task: Option<Task>) -> Option<Task> {
    TASK.replace(task)
}

/// A task as a test compares it: its number, its list's, whether it was started
/// ahead of its turn, whether one waits for it.
#[cfg(test)]
pub(crate) fn said_for_test(task: Task) -> (u16, u8, bool, bool) {
    (task.number, task.list, task.ahead, task.coming)
}

/// Whether a list of `task`'s asked for the pass.
pub(crate) fn asked(task: Option<Task>) -> bool {
    task.is_some_and(|t| t.noted.asked)
}

/// The place `at` ([`Task::place`]) of run `run` (from 1), as [`Gate`] keeps it.
const fn packed(run: u64, at: u32) -> u64 {
    run << 24 | at as u64
}

/// Whether the place `at` of run `run` is submitted before `carrier`, one
/// of the same run that took the pass.
const fn precedes(carrier: u64, run: u64, at: u32) -> bool {
    carrier != 0 && carrier >> 24 == run && (at as u64) < carrier & 0xFF_FFFF
}

/// The carrier to keep when the place `at` of run `run` takes the pass.
const fn kept(carrier: u64, run: u64, at: u32) -> u64 {
    if carrier >> 24 == run && carrier != 0 && carrier & 0xFF_FFFF <= at as u64 { carrier } else { packed(run, at) }
}

/// The title's render thread begins to run a frame's render phases: the
/// tasks are numbered from 0 again.
pub fn run_started() {
    RUN.fetch_add(1, Ordering::AcqRel);
    PASS.coming.clear();
    crate::viewahead::kick();
}

/// `LEONIDA_PHASES_PASS_WAIT`: a task started ahead of its turn waits for the
/// pass where it asks for it, and is not held back from starting.
pub fn waits_at_the_pass() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_PHASES_PASS_WAIT"))
}

/// How long a task that was started ahead waits for a lower one to take the
/// pass before it takes the pass itself: the lower one takes it at one of its
/// first draws. Shorter where the pass is looked at ahead: it is a small part
/// of what it was, and less than a long wait.
fn patience() -> Duration {
    if crate::viewahead::on() { Duration::from_millis(1) } else { Duration::from_millis(10) }
}

/// Under the lock of the title's ring: task `number` is taken at its turn and
/// asked for the pass the last time it was recorded, so a task started ahead
/// may wait for it to take the pass. Until it asks, or its
/// [`Recording`] goes.
pub fn comes(number: u32) {
    PASS.coming.add(number);
}

/// The lowest task being recorded at its turn that is about to ask for the
/// pass, where one started ahead may wait for it ([`waits_at_the_pass`]).
pub fn lowest_coming() -> Option<u32> {
    PASS.coming.lowest()
}

/// A task being recorded by this thread, until it is dropped.
pub struct Recording {
    before: Option<Task>,
}

/// This thread records task `number` of the run under way, started `ahead`
/// of its turn or not.
pub fn recording(number: u32, ahead: bool) -> Recording {
    let run = RUN.load(Ordering::Acquire);
    let coming = !ahead && PASS.coming.has(number);
    let task = u16::try_from(number)
        .ok()
        .filter(|_| run != 0)
        .map(|number| Task { run, number, list: 0, ahead, coming, noted: Noted::default() });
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
        PASS.came();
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
    /// an earlier frame's.
    whole: Mutex<()>,
    /// The last frame it was taken for, as
    /// `crate::draw::admit_heap_pass_frame` stamps it.
    frame: AtomicU64,
    /// The lowest task that took it in a run ([`packed`]; 0: none yet).
    carrier: AtomicU64,
    /// The tasks at their turn that are about to ask for it.
    coming: Coming,
    /// Who waits for one of those sleeps here.
    asleep: Mutex<()>,
    woken: Condvar,
    /// Since the last line: waits, their microseconds, and those given up
    /// ([`waited`]).
    waits: [AtomicU64; 3],
}

/// Tasks of the run under way by number, a bit each. A number past them is
/// never in it: nothing waits for such a task.
struct Coming([AtomicU64; 2]);

impl Coming {
    fn place(number: u32) -> Option<(usize, u64)> {
        (number < 128).then(|| ((number / 64) as usize, 1u64 << (number % 64)))
    }

    fn add(&self, number: u32) {
        if let Some((word, bit)) = Self::place(number) {
            self.0[word].fetch_or(bit, Ordering::AcqRel);
        }
    }

    /// Whether `number` was in it.
    fn remove(&self, number: u32) -> bool {
        Self::place(number).is_some_and(|(word, bit)| self.0[word].fetch_and(!bit, Ordering::AcqRel) & bit != 0)
    }

    fn has(&self, number: u32) -> bool {
        Self::place(number).is_some_and(|(word, bit)| self.0[word].load(Ordering::Acquire) & bit != 0)
    }

    fn lowest(&self) -> Option<u32> {
        (0u32..).zip(&self.0).find_map(|(word, bits)| {
            let bits = bits.load(Ordering::Acquire);
            (bits != 0).then(|| word * 64 + bits.trailing_zeros())
        })
    }

    fn clear(&self) {
        self.0.iter().for_each(|word| word.store(0, Ordering::Release));
    }
}

/// The pass, taken by this thread's list until this is dropped.
pub(crate) struct Pass<'a> {
    /// Another list took it for this frame, one submitted later.
    pub(crate) again: bool,
    _whole: MutexGuard<'a, ()>,
}

impl Gate {
    const fn new() -> Self {
        Self {
            whole: Mutex::new(()),
            frame: AtomicU64::new(0),
            carrier: AtomicU64::new(0),
            coming: Coming([const { AtomicU64::new(0) }; 2]),
            asleep: Mutex::new(()),
            woken: Condvar::new(),
            waits: [const { AtomicU64::new(0) }; 3],
        }
    }

    /// Whether a list took the pass for `frame`.
    fn taken(&self, frame: u64) -> bool {
        self.frame.load(Ordering::Acquire) >= frame.saturating_add(1)
    }

    /// Whether the list this thread records has the pass for `frame` in a
    /// list submitted no later: it was taken, and not only by tasks behind
    /// the one this thread records.
    fn served(&self, frame: u64) -> bool {
        self.taken(frame) && !TASK.get().is_some_and(|t| precedes(self.carrier.load(Ordering::Acquire), t.run, t.place()))
    }

    /// A list of this thread needs the pass for `frame`: `None` if it is
    /// served, else the list is to take it.
    pub(crate) fn take(&self, frame: u64) -> Option<Pass<'_>> {
        self.take_within(frame, patience)
    }

    /// The task this thread records asks now, or ends: nobody is to wait for
    /// it any more.
    fn came(&self) {
        let Some(task) = TASK.get().filter(|t| t.coming) else { return };
        TASK.set(Some(Task { coming: false, ..task }));
        if self.coming.remove(u32::from(task.number)) {
            // (Who looked before the bit went is asleep by the time this
            // thread has the lock.)
            drop(self.asleep.lock().unwrap_or_else(|e| e.into_inner()));
            self.woken.notify_all();
        }
    }

    /// Whether a task of a lower number than `number` is about to ask.
    fn lower_comes(&self, number: u16) -> bool {
        self.coming.lowest().is_some_and(|lowest| lowest < u32::from(number))
    }

    /// The list of task `number`, started ahead of its turn, asks for the
    /// pass, which none took for `frame`: until a lower one that is about to
    /// ask has taken it, or none comes any more, or `patience` is over.
    fn wait_for_a_lower(&self, frame: u64, number: u16, patience: Duration) {
        if !self.lower_comes(number) {
            return;
        }
        let began = Instant::now();
        let mut asleep = self.asleep.lock().unwrap_or_else(|e| e.into_inner());
        while !self.served(frame) && self.lower_comes(number) {
            let left = patience.saturating_sub(began.elapsed());
            if left.is_zero() {
                self.waits[2].fetch_add(1, Ordering::Relaxed);
                break;
            }
            asleep = self.woken.wait_timeout(asleep, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        drop(asleep);
        self.waits[0].fetch_add(1, Ordering::Relaxed);
        self.waits[1].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
    }

    fn take_within(&self, frame: u64, patience: impl FnOnce() -> Duration) -> Option<Pass<'_>> {
        note(|n| n.asked = true);
        if self.served(frame) {
            self.came();
            return None;
        }
        if let Some(t) = TASK.get().filter(|t| t.ahead)
            && self.lower_comes(t.number)
        {
            self.wait_for_a_lower(frame, t.number, patience());
            // (Before the lock: who took the pass holds it for as long as
            // the pass is made.)
            if self.served(frame) {
                return None;
            }
        }
        let whole = crate::phasestats::lock(&self.whole);
        if self.served(frame) {
            self.came();
            return None;
        }
        let again = self.taken(frame);
        // The carrier first: who finds the frame's pass taken finds by whom.
        if let Some(t) = TASK.get() {
            // (One at its turn counts as the lowest: no task is to be started that is behind it and submitted before it.)
            let at = if t.ahead { t.place() } else { 0 };
            self.carrier.store(kept(self.carrier.load(Ordering::Relaxed), t.run, at), Ordering::Release);
        }
        crate::draw::admit_heap_pass_frame(&self.frame, frame);
        // (Only now: who waits for this task finds the frame's pass taken.)
        self.came();
        if again {
            AGAIN.fetch_add(1, Ordering::Relaxed);
        }
        Some(Pass { again, _whole: whole })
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
}

/// Since the last call: how often a task started ahead waited for a lower one
/// to take the pass, the microseconds, and how often it gave up.
pub fn waited() -> [u64; 3] {
    PASS.waits.each_ref().map(|w| w.swap(0, Ordering::Relaxed))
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
        TASK.set(Some(Task { run, number, list: 0, ahead: true, coming: false, noted: Noted::default() }));
    }

    #[test]
    fn behind_a_task_at_its_turn_the_pass_is_not_taken_again() {
        // Tasks that ask, in this order: the number, and whether it was started ahead.
        let takes = |asked: &[(u16, bool)]| {
            let gate = Gate::new();
            let took: Vec<u16> = asked
                .iter()
                .filter(|&&(number, ahead)| {
                    TASK.set(Some(Task { run: 3, number, list: 0, ahead, coming: false, noted: Noted::default() }));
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

    /// The lists of one task, carried out by several threads: one submitted before the list that took the pass takes it
    /// again, one behind it does not, and a task at its turn has them all behind it.
    #[test]
    fn a_list_of_the_task_submitted_before_the_one_that_took_it_takes_it_again() {
        let task = |number, ahead| Task { run: 3, number, list: 0, ahead, coming: false, noted: Noted::default() };
        let takes = |gate: &Gate, tasks: &[Task]| -> Vec<bool> {
            let took = tasks.iter().map(|&task| {
                let before = super::records(Some(task));
                let took = gate.take(10).is_some();
                assert!(asked(super::records(before)));
                took
            });
            took.collect()
        };
        let lists = [7, 9, 3, 3, 1, 2].map(|n| task(40, false).list(n));
        assert_eq!(takes(&Gate::new(), &lists), [true, false, true, false, true, false]);
        assert_eq!(takes(&Gate::new(), &[task(40, true).list(2), task(41, true), task(4, true), task(40, true).list(1)]), [
            true, false, true, false
        ]);
        assert_eq!(takes(&Gate::new(), &[task(41, true), task(40, true).list(9), task(40, true).list(300)]), [true, true, false]);
        assert_eq!(takes(&Gate::new(), &[task(41, false), task(40, true).list(1)]), [true, false]);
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

    /// This thread records task `number` of run 3, at its turn and about to
    /// ask for `gate`'s pass.
    fn comes_to(gate: &Gate, number: u16) {
        gate.coming.add(u32::from(number));
        TASK.set(Some(Task { run: 3, number, list: 0, ahead: false, coming: true, noted: Noted::default() }));
    }

    #[test]
    fn a_task_ahead_leaves_the_pass_to_the_lower_one_that_comes() {
        let gate = Gate::new();
        let long = Duration::from_secs(20);
        gate.coming.add(4);
        std::thread::scope(|s| {
            let ahead = s.spawn(|| {
                records(3, 40);
                gate.take_within(10, || long).is_none()
            });
            let lower = s.spawn(|| {
                comes_to(&gate, 4);
                std::thread::sleep(Duration::from_millis(50));
                let pass = gate.take_within(10, || unreachable!("one at its turn waits for nobody")).expect("it is the first");
                assert!(!pass.again && gate.coming.lowest().is_none());
                // The one that waited goes on while the pass is still made.
                let began = Instant::now();
                while gate.waits[0].load(Ordering::Relaxed) == 0 && began.elapsed() < long {
                    std::thread::yield_now();
                }
                assert_eq!(gate.waits[0].load(Ordering::Relaxed), 1);
            });
            assert!(ahead.join().unwrap(), "served by the lower one");
            lower.join().unwrap();
        });
        assert_eq!(gate.waits[2].load(Ordering::Relaxed), 0, "it did not give up");
    }

    #[test]
    fn a_lower_task_that_ends_without_asking_leaves_the_pass_to_who_waits() {
        let gate = Gate::new();
        gate.coming.add(4);
        std::thread::scope(|s| {
            let ahead = s.spawn(|| {
                records(3, 40);
                gate.take_within(10, || Duration::from_secs(20)).is_some()
            });
            comes_to(&gate, 4);
            std::thread::sleep(Duration::from_millis(30));
            // (What [`Recording`]'s end does on the gate of the pass.)
            gate.came();
            assert_eq!(gate.coming.lowest(), None);
            assert!(ahead.join().unwrap());
        });
        assert_eq!(gate.waits[2].load(Ordering::Relaxed), 0, "it did not give up");
        TASK.set(None);
    }

    #[test]
    fn who_waits_too_long_takes_the_pass_and_the_lower_one_takes_it_again() {
        let gate = Gate::new();
        comes_to(&gate, 4);
        records(3, 40);
        let pass = gate.take_within(10, || Duration::from_millis(5)).expect("nobody came");
        assert!(!pass.again);
        drop(pass);
        assert_eq!([0, 2].map(|i| gate.waits[i].load(Ordering::Relaxed)), [1, 1]);
        comes_to(&gate, 4);
        assert!(gate.take_within(10, || unreachable!()).is_some_and(|pass| pass.again));
        TASK.set(None);
    }

    #[test]
    fn only_a_lower_one_that_comes_is_waited_for() {
        let gate = Gate::new();
        gate.coming.add(50);
        gate.coming.add(300);
        records(3, 40);
        assert!(gate.take_within(10, || unreachable!("50 comes behind 40")).is_some());
        let coming = Coming([const { AtomicU64::new(0) }; 2]);
        for n in [127, 64, 63, 0, 128] {
            coming.add(n);
        }
        assert_eq!([127, 64, 63, 0, 128, 1].map(|n| coming.has(n)), [true, true, true, true, false, false]);
        assert!(coming.lowest() == Some(0) && coming.remove(0) && !coming.remove(0));
        assert!(coming.lowest() == Some(63) && coming.remove(63) && coming.lowest() == Some(64));
        coming.clear();
        assert_eq!(coming.lowest(), None);
        TASK.set(None);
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
