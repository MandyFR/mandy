//! The pass over the view heap's buffer views (`crate::draw`,
//! `State::heap_buffers`) looked at ahead of itself, on a thread of ours
//! (`LEONIDA_VIEW_PASS_AHEAD=1`, off by default; `check`: with the pass as
//! it was made beside it and the differences counted).
//!
//! What the pass costs (RTX 4070 Laptop, 1080p, the median of 42 lines of
//! one run): 8.6 ms a frame, on the recording thread whose draw met it
//! first, at the start of the frame. 4.0 ms of them do not go by the slots
//! looked at: finding the slots an event names, and asking the list for some
//! thousands of host copies one by one. The rest is the looks: some 3 us
//! for a slot written since the last pass, whose view and copy are made,
//! some 0.5 us for one already made.
//!
//! Here a thread with nothing else to do looks at what the title wrote as
//! the frame goes on ([`kick`]: at a present and when the title begins its
//! render phases; and every [`PACE`] after a pass), so that the pass finds
//! the views made, and makes the pass's asks of its list ahead
//! (`crate::host::HeapAsks`).
//!
//! The pass finds the slots a change of host copies names by an index of the
//! watched ranges ([`Watched`]): a look at each took some 2 ms for 60,000.
//!
//! # The order
//!
//! The pass stays where it was: the same list takes it, at the same draw
//! (`crate::phaseorder`), and the memory is read when that list is
//! submitted. Nothing is submitted ahead, and no list relies on a look made
//! ahead. At the pass, on its thread, with the heap's picks locked:
//!
//! - It looks at every slot the pass without this would look at: the slots
//!   written, with a view ended or with memory whose copies changed since
//!   the pass before. The looks ahead take these events off their logs as
//!   they go, so they note every slot they name (`Early::since`), also one
//!   they do not get to; the pass looks at all of those *again*, and at
//!   what was named since the last look ahead. What the title writes
//!   between a look ahead and the pass is so caught by its event, as ever;
//!   and for a slot looked at ahead also where no event tells of it.
//! - A slot the pass makes is named by its making, and the next pass looks
//!   at it once more. Such looks have found views no event had named, so
//!   they are not left out: a slot looked at ahead of one pass is looked at
//!   by that pass and by the next (`Early::again`).
//! - The asks made ahead are of the spans as they were then. From then on
//!   every copy whose span comes, goes or moves is noted
//!   (`Picks::span_moved`), left out of them, and asked as it is at the
//!   pass. An ask reads no title memory: it names a copy and a range, whose
//!   bytes are read at the submission, as before. The asks that look at
//!   something when they are made (a buffer object's open lock) are made at
//!   the pass.
//!
//! A look ahead holds the lock the pass needs. It stops at its next slot
//! when a thread of the title's wants it ([`Wanted`]), and what it did not
//! get to is the pass's.
//!
//! What does change: a view the title wrote is made on the host up to a
//! frame earlier than by the pass, never before the title's write, as a
//! draw that reads the slot through a table makes it at any time; and a copy
//! may be made for memory the title lets go before the pass.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// From a pass, and from one look to the next, while nothing asks for one.
const PACE: Duration = Duration::from_millis(12);
/// Looks at that pace after a pass: a frame's worth.
const PACED: u32 = 3;
/// Looks since the last pass after which there is no other until the next:
/// the title picks no buffers by index now.
pub(crate) const MOST_ROUNDS: u32 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off,
    On,
    Check,
}

/// [`Mode`] of the variable's value.
fn mode_of(value: Option<&std::ffi::OsStr>) -> Mode {
    if value.is_some_and(|v| v.to_string_lossy().trim().eq_ignore_ascii_case("check")) {
        Mode::Check
    } else if leonida_core::switch::value_on("LEONIDA_VIEW_PASS_AHEAD", value) {
        Mode::On
    } else {
        Mode::Off
    }
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mut mode = mode_of(std::env::var_os("LEONIDA_VIEW_PASS_AHEAD").as_deref());
        if mode != Mode::Off && cfg!(feature = "diagnostics") {
            tracing::warn!("LEONIDA_VIEW_PASS_AHEAD: not in a diagnostics build, whose pass sweeps the heap itself");
            mode = Mode::Off;
        }
        if mode != Mode::Off && !started() {
            mode = Mode::Off;
        }
        tracing::info!(?mode, "perf: heap buffer views looked at ahead of their pass (LEONIDA_VIEW_PASS_AHEAD)");
        mode
    })
}

/// Whether the pass is looked at ahead.
#[inline]
pub(crate) fn on() -> bool {
    mode() != Mode::Off
}

/// Whether the pass as it was is made beside it.
#[inline]
pub(crate) fn checks() -> bool {
    mode() == Mode::Check
}

/// What the thread wakes for: a look asked for now, and the looks left to
/// make at [`PACE`].
struct Work {
    now: bool,
    paced: u32,
}

static WORK: Mutex<Work> = Mutex::new(Work { now: false, paced: 0 });
static WOKEN: Condvar = Condvar::new();

fn work() -> std::sync::MutexGuard<'static, Work> {
    WORK.lock().unwrap_or_else(|e| e.into_inner())
}

/// A look is worth making now: the title presents, or begins a frame's
/// render phases.
pub(crate) fn kick() {
    if on() {
        work().now = true;
        WOKEN.notify_one();
    }
}

/// A list took the pass.
pub(crate) fn passed() {
    work().paced = PACED;
    WOKEN.notify_one();
}

fn started() -> bool {
    let worker = || {
        crate::host::frame_thread();
        if std::panic::catch_unwind(serve).is_err() {
            crate::host::fail(format_args!("the thread that looks at the heap's buffer views ahead of their pass panicked"));
        }
    };
    match std::thread::Builder::new().name("leonida-viewahead".into()).spawn(worker) {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!(error = %e, "LEONIDA_VIEW_PASS_AHEAD: no thread for it, off");
            false
        }
    }
}

/// The thread.
fn serve() {
    loop {
        let mut w = work();
        while !w.now {
            if w.paced == 0 {
                w = WOKEN.wait(w).unwrap_or_else(|e| e.into_inner());
                continue;
            }
            let (next, waited) = WOKEN.wait_timeout(w, PACE).unwrap_or_else(|e| e.into_inner());
            w = next;
            if waited.timed_out() {
                w.paced = w.paced.saturating_sub(1);
                break;
            }
        }
        w.now = false;
        drop(w);
        let began = Instant::now();
        if let Some(slots) = crate::draw::look_ahead(&|| WANTED.load(Relaxed) != 0) {
            add(ROUNDS, 1);
            add(ROUND_US, began.elapsed().as_micros() as u64);
            add(ROUND_SLOTS, slots as u64);
        }
    }
}

/// Threads of the title's that wait for the heap's picks.
static WANTED: AtomicU32 = AtomicU32::new(0);

/// Held while a thread of the title's waits for the heap's picks.
pub(crate) struct Wanted(());

impl Wanted {
    pub(crate) fn new() -> Self {
        WANTED.fetch_add(1, Relaxed);
        Wanted(())
    }
}

impl Drop for Wanted {
    fn drop(&mut self) {
        WANTED.fetch_sub(1, Relaxed);
    }
}

/// Title memory watched by slots (`Picks::by_watch`'s ranges), in order by
/// where it begins: the ranges a few changes meet are found without a look
/// at each of some 60,000.
#[derive(Default)]
pub(crate) struct Watched {
    /// (class, start, end): a range of class `c` is `1 << c` bytes at most.
    ranges: std::collections::BTreeSet<(u32, u64, u64)>,
    /// How many ranges each class has.
    classes: std::collections::BTreeMap<u32, u32>,
}

impl Watched {
    fn class((start, end): (u64, u64)) -> u32 {
        u64::BITS - end.saturating_sub(start).saturating_sub(1).leading_zeros()
    }

    pub(crate) fn insert(&mut self, range: (u64, u64)) {
        let class = Self::class(range);
        if self.ranges.insert((class, range.0, range.1)) {
            *self.classes.entry(class).or_default() += 1;
        }
    }

    pub(crate) fn remove(&mut self, range: (u64, u64)) {
        let class = Self::class(range);
        if self.ranges.remove(&(class, range.0, range.1))
            && let Some(n) = self.classes.get_mut(&class)
        {
            *n -= 1;
            if *n == 0 {
                self.classes.remove(&class);
            }
        }
    }

    /// Whether to search `changes` ranges here is less work than to look at
    /// every range.
    pub(crate) fn pays(&self, changes: usize) -> bool {
        changes * self.classes.len() * 8 < self.ranges.len()
    }

    /// Each range that shares a byte with one of `changes` (apart and in
    /// order), once or more.
    pub(crate) fn meeting(&self, changes: &[(u64, u64)], mut each: impl FnMut((u64, u64))) {
        for &class in self.classes.keys() {
            let longest = 1u64.checked_shl(class).unwrap_or(u64::MAX);
            for &(from, to) in changes {
                // One that begins before `from` by its class's length or
                // more ends by `from`.
                let first = (class, from.saturating_sub(longest), 0);
                for &(_, start, end) in self.ranges.range(first..(class, to, 0)) {
                    if from < end {
                        each((start, end));
                    }
                }
            }
        }
    }
}

/// The counts since the last [`line`], at these indices.
static COUNTS: [AtomicU64; 23] = [const { AtomicU64::new(0) }; 23];
/// Passes, and the microseconds of their parts: the wait for a look ahead,
/// finding the slots, looking at them, asking the list.
const PASSES: usize = 0;
const WAIT_US: usize = 1;
const NAME_US: usize = 2;
const LOOK_US: usize = 3;
const ASK_US: usize = 4;
/// The slots they looked at, how many were named since the last look ahead
/// (or pass), and the copies asked.
const SLOTS: usize = 5;
const LATE: usize = 6;
const COPIES: usize = 7;
/// Looks ahead, their microseconds and slots.
const ROUNDS: usize = 8;
const ROUND_US: usize = 9;
const ROUND_SLOTS: usize = 10;
/// Check mode: passes compared, [`Found`], and the copies a list lacks.
const CHECKED: usize = 11;
const OLD_SLOTS: usize = 12;
const UNNAMED: usize = 13;
const STALE: usize = 14;
const UNJUDGED: usize = 15;
const MISSING: usize = 16;
/// The copies the pass asked its list for, by kind: brought up to date,
/// only held, buffer objects' (`crate::draw` `ask_copies`).
const ASKED: usize = 17;
/// Passes that built the snapshot of the copies' spans anew.
const REBUILT: usize = 20;
/// Slots the pass made (or made null) from a record other than the one
/// they were made from (`crate::descriptor::host::made_here`).
const MADE: usize = 21;
/// Passes that asked their list under one lock (`LEONIDA_HEAP_ASKS_ONCE`).
const ONCE: usize = 22;

fn add(at: usize, n: u64) {
    COUNTS[at].fetch_add(n, Relaxed);
}

/// The time of the pass's parts (`LEONIDA_PHASE_STATS=1`, or the switch on).
pub(crate) struct Parts(Option<Instant>);

impl Parts {
    pub(crate) fn begin(at: Instant) -> Self {
        Self((on() || crate::phasestats::on()).then_some(at))
    }

    fn part(&mut self, what: usize) {
        if let Some(at) = &mut self.0 {
            let now = Instant::now();
            add(what, now.duration_since(*at).as_micros() as u64);
            *at = now;
        }
    }

    /// The heap's picks are locked.
    pub(crate) fn waited(&mut self) {
        self.part(WAIT_US);
    }

    /// The slots are found: `late` named since the last look ahead, `all`
    /// to look at.
    pub(crate) fn named(&mut self, late: usize, all: usize) {
        self.part(NAME_US);
        add(LATE, late as u64);
        add(SLOTS, all as u64);
    }

    /// The slots are looked at, `made` of them made from a new record.
    pub(crate) fn looked(&mut self, made: u64) {
        if self.0.is_some() {
            self.part(LOOK_US);
            add(MADE, made);
        }
    }

    /// The list has the asks of `copies`, of which it was asked for `kinds`
    /// (brought up to date, only held, buffer objects'; the rest were left
    /// out this frame); `rebuilt`: the snapshot of their spans was built
    /// anew for them; `once`: under one lock (`LEONIDA_HEAP_ASKS_ONCE`).
    pub(crate) fn asked(&mut self, copies: usize, kinds: [u64; 3], rebuilt: bool, once: bool) {
        if self.0.is_some() {
            self.part(ASK_US);
            add(PASSES, 1);
            add(COPIES, copies as u64);
            for (at, n) in kinds.into_iter().enumerate() {
                add(ASKED + at, n);
            }
            add(REBUILT, u64::from(rebuilt));
            add(ONCE, u64::from(once));
        }
    }
}

/// What the pass as it was found, beside the one looked at ahead.
#[derive(Default)]
pub(crate) struct Found {
    /// The slots it looked at.
    pub(crate) slots: u64,
    /// Of them, not looked at by the other.
    pub(crate) unnamed: u64,
    /// With another answer than the other has.
    pub(crate) stale: u64,
    /// The same, with an event told of the slot since the other's look: the
    /// next pass's.
    pub(crate) unjudged: u64,
}

pub(crate) fn found(f: Found) {
    add(CHECKED, 1);
    for (at, n) in [(OLD_SLOTS, f.slots), (UNNAMED, f.unnamed), (STALE, f.stale), (UNJUDGED, f.unjudged)] {
        add(at, n);
    }
    static SAID: AtomicU32 = AtomicU32::new(0);
    if f.unnamed + f.stale != 0 && SAID.fetch_add(1, Relaxed) < 16 {
        tracing::warn!(
            unnamed = f.unnamed,
            stale = f.stale,
            "view pass ahead check: the pass as it was has slots the pass looked at ahead has not (the first 16 are said)"
        );
    }
}

/// The asks of a list: ranges brought up to date (copy, address, bytes) and
/// copies held.
pub(crate) type Asks = (Vec<(usize, usize, usize)>, Vec<usize>);

/// Check mode: the asks a list must have after the pass against those it has
/// (in order, each once).
pub(crate) fn compare(must: &Asks, has: &Asks) {
    let missing = lacking(must, has);
    add(MISSING, missing);
    static SAID: AtomicU32 = AtomicU32::new(0);
    if missing != 0 && SAID.fetch_add(1, Relaxed) < 16 {
        tracing::warn!(missing, "view pass ahead check: copies the pass's list was not asked for (the first 16 are said)");
    }
}

pub(crate) fn lacking(must: &Asks, has: &Asks) -> u64 {
    let ranges = must.0.iter().filter(|r| has.0.binary_search(r).is_err()).count();
    let held = must.1.iter().filter(|c| has.1.binary_search(c).is_err()).count();
    (ranges + held) as u64
}

/// With the logged report, over `frames` frames: the pass's parts, the looks
/// ahead and the check.
pub(crate) fn line(frames: f64) {
    let c: [f64; 23] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed) as f64);
    if c[PASSES] == 0.0 || frames <= 0.0 {
        return;
    }
    let ms = |at: usize| c[at] / 1e3 / frames;
    tracing::info!(
        "heap buffer views pass parts per frame: {:.2} passes; {:.2} ms waiting for a look ahead, {:.2} ms finding the slots, \
         {:.2} ms looking, {:.2} ms asking the list; slots {:.0}, named since the last look {:.0}, copies {:.0}; looks \
         ahead {:.1}, {:.2} ms, {:.0} slots; asked {:.0} brought up to date, {:.0} only held, {:.0} buffer objects; spans \
         snapshot built {:.2}; slots made {:.0}; passes under one lock {:.2}",
        c[PASSES] / frames,
        ms(WAIT_US),
        ms(NAME_US),
        ms(LOOK_US),
        ms(ASK_US),
        c[SLOTS] / frames,
        c[LATE] / frames,
        c[COPIES] / frames,
        c[ROUNDS] / frames,
        ms(ROUND_US),
        c[ROUND_SLOTS] / frames,
        c[ASKED] / frames,
        c[ASKED + 1] / frames,
        c[ASKED + 2] / frames,
        c[REBUILT] / frames,
        c[MADE] / frames,
        c[ONCE] / frames,
    );
    if c[CHECKED] > 0.0 {
        tracing::info!(
            "view pass ahead check: {} passes compared, {} slots of the pass as it was; {} not looked at by the pass, {} with \
             another answer, {} not judged (an event since); {} copies missing from the lists",
            c[CHECKED],
            c[OLD_SLOTS],
            c[UNNAMED],
            c[STALE],
            c[UNJUDGED],
            c[MISSING],
        );
    }
}

/// Tests: what the check found since the last line: slots not looked at,
/// slots with another answer, copies missing.
#[cfg(test)]
pub(crate) fn faults() -> [u64; 3] {
    [UNNAMED, STALE, MISSING].map(|at| COUNTS[at].load(Relaxed))
}

/// Tests: the looks made ahead since the last line.
#[cfg(test)]
pub(crate) fn rounds() -> u64 {
    COUNTS[ROUNDS].load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_unless_asked() {
        let of = |v: &str| mode_of(Some(std::ffi::OsStr::new(v)));
        assert_eq!(mode_of(None), Mode::Off);
        assert_eq!(["", "0", "off", "1", "on", " Check "].map(of), [Mode::Off, Mode::Off, Mode::Off, Mode::On, Mode::On, Mode::Check]);
    }

    #[test]
    fn the_index_finds_what_a_look_at_every_range_finds() {
        let mut state = 0x1234_5678_9abc_def1u64;
        let mut below = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 8) % n
        };
        let mut index = Watched::default();
        let mut all = std::collections::BTreeSet::new();
        for round in 0..4000u64 {
            let start = below(4096);
            let longest = [1, 8, 64, 5000][below(4) as usize];
            let range = (start, start + 1 + below(longest));
            if below(3) == 0 {
                let gone = all.iter().nth(below(all.len() as u64 + 1) as usize).copied().unwrap_or(range);
                all.remove(&gone);
                index.remove(gone);
            } else {
                all.insert(range);
                index.insert(range);
            }
            let from = below(4500);
            let change = (from, from + 1 + below(40));
            let changes = [change, (change.1 + 1 + below(50), change.1 + 100)];
            let mut found = std::collections::BTreeSet::new();
            index.meeting(&changes, |range| {
                found.insert(range);
            });
            let must: std::collections::BTreeSet<_> =
                all.iter().copied().filter(|r| changes.iter().any(|c| r.0 < c.1 && c.0 < r.1)).collect();
            assert_eq!(found, must, "round {round}: {changes:?}");
        }
        assert_eq!(index.classes.values().sum::<u32>() as usize, all.len());
    }

    /// The parts count, with their timing on, the copies asked by kind, the
    /// snapshots built, the slots made and the passes that asked under one
    /// lock; with it off, nothing.
    #[test]
    fn the_parts_count_the_asks_and_the_passes_under_one_lock() {
        let at = |i: usize| COUNTS[i].load(Relaxed);
        let before: Vec<u64> = (ASKED..=ONCE).map(at).collect();
        let mut parts = Parts(Some(Instant::now()));
        parts.looked(4);
        parts.asked(10, [5, 3, 1], true, true);
        let mut parts = Parts(Some(Instant::now()));
        parts.looked(1);
        parts.asked(10, [5, 3, 1], false, false);
        let mut parts = Parts(None);
        parts.looked(100);
        parts.asked(10, [100, 100, 100], true, true);
        let added: Vec<u64> = (ASKED..=ONCE).zip(before).map(|(i, b)| at(i) - b).collect();
        // Brought up to date, only held, objects; snapshots; slots made; under one lock.
        assert_eq!(added, [10, 6, 2, 1, 5, 1]);
    }

    #[test]
    fn the_check_counts_what_a_list_lacks() {
        let has = (vec![(1, 100, 50), (2, 0, 10)], vec![7, 9]);
        assert_eq!(lacking(&has, &has), 0);
        // Asked over less, not asked, not held; more asks are no fault.
        assert_eq!(lacking(&(vec![(1, 100, 60), (3, 0, 10)], vec![8, 9]), &has), 3);
        assert_eq!(lacking(&(vec![(2, 0, 10)], vec![]), &has), 0);
    }
}
