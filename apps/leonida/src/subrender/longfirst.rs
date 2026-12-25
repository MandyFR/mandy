//! `LEONIDA_PHASES_LONG_FIRST` (on, `0` turns it off): the recording threads start the
//! longest render phases ahead of their turn.
//!
//! The title's render thread makes one task for each parallel phase, in the
//! order of its phase list, and puts it at the end of a ring; a recording
//! thread takes the ring's head, waits for what the phase waits for, records
//! it, and takes the next. The render thread waits for the tasks one by one
//! in the order they were made and submits each one's lists. A phase of 13
//! to 15 ms (lighting) that is taken late is recorded by one thread while the
//! others have nothing left, and the frame waits for it.
//!
//! **What changes.** Only which task a thread takes: under the ring's lock,
//! right before it takes the head, a long phase further back may be moved to
//! the head ([`choose`]). The rest keep their order, and so do the tasks'
//! records, which the render thread goes by: what is submitted, and in which
//! order, is the title's (`the_lists_are_submitted_in_the_titles_order`).
//!
//! **Which phase** ([`pick`]): the one that took longest in the last frames
//! ([`Times`]: a moving average by phase number and function; the earlier one
//! stays first unless the later is longer by more than an eighth, so that
//! near equals do not trade places from frame to frame). A phase not measured
//! yet weighs what [`guess`] says, nothing for most, and is taken to do all
//! that holds a phase back.
//!
//! **What holds it back:**
//!
//! - *What a phase waits for.* A phase may name a semaphore that a job of the
//!   title's or an earlier phase releases. One not released yet is never
//!   moved: in its turn its thread waits for it as before.
//! - *The batch.* The title ends a batch of tasks with one null per thread
//!   and begins the next (and any phase its render thread records itself)
//!   after every task is recorded and submitted. Nothing is moved past a
//!   null.
//! - *The order the title has anyway.* Two phases that name no semaphore run
//!   at the same time on two threads in the build, and a thread may be
//!   suspended between taking a task and its first instruction: each
//!   order of their starts is one the title has without us.
//! - *Command memory.* The title shares its transient pages among its oldest
//!   tasks, as many as there are recording threads, and keeps a fifth for
//!   all. A younger task has only that fifth: with it used up the task sleeps
//!   until it is among the oldest. So none is moved while few of the fifth's
//!   pages are left ([`floor`]).
//!   The oldest is never held (its share, and beyond it what the render
//!   thread allows the task it waits for), if a thread takes it. So at most
//!   [`most_ahead`] tasks run ahead of their turn at once, and at least two
//!   threads always take the head. The title's shares are left as they are.
//! - *The longest of all has a place of its own* (`LEONIDA_PHASES_LONGEST_PLACE`,
//!   on; [`Room`]): it may start with [`most_ahead`] others ahead already, as
//!   long as two threads are left to the head. The title puts its tasks in the
//!   ring one by one while the first are taken, and lighting is one of the
//!   later ones: when it came, four shorter ones ran ahead of their turn, and
//!   it stood behind them for 4 to 6 ms of every frame at the wheel ([`Watch`],
//!   RTX 4070 Laptop, 22 December), by which the frame ended later. Where the
//!   threads are few (the title's own five) the others leave that place free
//!   until it has started.
//! - *A phase in pieces* (`super::split`). In a frame that has one, up to all
//!   threads but two run ahead of their turn, on every card: there are more long
//!   tasks then, and none of them waits for the frame's longest any more. A piece
//!   weighs what is left of its phase from its beginning on (`super::split::rank`),
//!   so the pieces are started in their order and ahead of the rest, and one that
//!   would stand waiting for another is left where it is.
//! - *The distance.* No task is moved ahead of one [`REACH`] or more numbers
//!   older.
//! - *The view heap's buffer pass*, which the layer takes once a frame in the
//!   first list recorded that needs it, and which must not be submitted
//!   after a list that reads those buffers. `leonida_gpu::phaseorder` takes
//!   it again for a lower task, so the picture does not rest on this rule;
//!   but the pass takes milliseconds and is better not taken in the longest
//!   phase, nor twice: while it is due, a phase that asked for it in the
//!   frame before is not moved ahead of an earlier one that did.
//!   With `LEONIDA_PHASES_PASS_WAIT=1` (off) it is, once the earlier one is
//!   being recorded at its turn, and waits where it asks for the pass until
//!   that one has taken it (`leonida_gpu::phaseorder`).
//! - *Ray-tracing structures.* A top level is recorded from the layer's map
//!   of the bottom levels recorded so far: a phase that ever built structures
//!   is not moved ahead of an earlier one that ever did, in the ring or being
//!   recorded. (A phase that only traces may be: a structure is built
//!   in place, and what a list binds of it does not change with the build,
//!   `crate::rt` `instance_array` in leonida-gpu.)
//!
//! The line every 30 seconds ends with when the longest phase of all started,
//! and what it stood behind until then ([`Watch`]): the frame ends that much
//! later than it could.
//!
//! `LEONIDA_PHASE_PRIORITY=1` (off): a thread runs at above normal while it
//! records one of the two longest phases ([`Times::two_longest`]), and at
//! what it had after, however the phase ends ([`Raised`]).
//!
//! `LEONIDA_PHASE_CORES=1` (off): on a hybrid processor the recording threads
//! are bound to its performance cores with the rest of the title's threads
//! (`leonida_hle::modules::placement`), two to a core where there are fewer
//! cores than threads, while the efficiency cores idle. A thread that begins
//! a phase that is not one of the two longest may run on those too; one that
//! begins one of the two longest, or a phase not measured yet, is bound again.
//!
//! The moving average, the choice at the moment a thread takes a task and
//! the two threads that keep the order are adapted from skuza-oss/vodka
//! (v0.7.6, `apps/larp/src/subrender.rs`, `lpt_worker_lock_and_pick`,
//! `ema_blend`, `hoist_room`), GPL-3.0-or-later. Without its splits of
//! phases, its held wake-ups and its hashed slots; the margin between near
//! equals, the buffer pass's rule and the counts are ours.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

use leonida_game::subrender::{PLACES, PhaseQueue, Subrender};
use leonida_gpu::phaseorder::Noted;

/// A phase shorter than this is never moved.
const LONG_US: u32 = 3_000;
/// How many numbers ahead of the oldest task in the ring one is moved at
/// most: near the most tasks a batch was seen to have (61).
const REACH: u32 = 60;
/// Long phases ahead of their turn at once, unless a count is given.
const FEW: usize = 4;
/// A measured time above this counts as this: a stall, not the phase.
const MOST_US: u32 = 50_000;

/// `LEONIDA_PHASES_LONG_FIRST` (`text`): how many long phases may run ahead
/// of their turn at once; 0 is off. Unset, `1` and the words that turn a
/// switch on are [`FEW`], a count from 2 to 6 is that many.
fn few(text: Option<&str>) -> usize {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else { return FEW };
    match text.to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => 0,
        "1" | "on" | "true" | "yes" => FEW,
        other => match other.parse::<usize>() {
            Ok(n @ 2..=6) => n,
            _ => {
                tracing::warn!("long phases first: LEONIDA_PHASES_LONG_FIRST={text} is not 0, 1 or a count from 2 to 6; read as 1");
                FEW
            }
        },
    }
}

/// The largest card, in MiB of its own memory, the long phases go first on by default whatever paces the frames. On a
/// larger one they do while the steady pacer is on ([`leonida_gpu::frame::steady_now`]).
///
/// Measured on 16 December 2026: an RTX 4060, an RTX 4070 Laptop (8 GB) and an RTX 5070 Ti (16 GB) gain 4 to 9 % in
/// 1080p, where the recording is the limit, and lose no frame rate in 1440p. An RTX 5090 (32 GB) in 4K gains nothing
/// and its frames come less evenly: the change from one to the next has a 95th percentile of 7 to 8 ms for 4 ms.
///
/// Measured again on 25 December 2026, RTX 5090 (32 GB) in 4K, with that pacer: 2 to 3 % more frames, and that change
/// from 0.25 ms less to 0.5 ms more, 2.4 ms at most. Without the pacer it is 4.7 ms for 3.2.
const LARGEST_CARD_MB: u64 = 17_000;

/// Whether the default stands on a card with `mb` MiB of its own memory without the steady pacer.
fn stands_on(mb: u64) -> bool {
    mb <= LARGEST_CARD_MB
}

/// Whether `LEONIDA_PHASES_LONG_FIRST` (`text`) says nothing, so that the card decides ([`stands_on`]).
fn by_card(text: Option<&str>) -> bool {
    text.is_none_or(|t| t.trim().is_empty())
}

/// How many of `threads` recording threads may run a task ahead of its turn
/// at once: two always take the oldest.
fn most_ahead(few: usize, threads: usize) -> usize {
    few.min(threads.saturating_sub(2))
}

/// How many tasks may run ahead of their turn at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Room {
    /// Any of them ([`most_ahead`]).
    most: u32,
    /// With the longest phase of all among them: as many as leave two threads
    /// to the oldest. 0: it has no place of its own.
    all: u32,
}

impl From<u32> for Room {
    /// No place of its own for the longest.
    fn from(most: u32) -> Self {
        Self { most, all: 0 }
    }
}

/// Which tasks may be moved to the head now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moves {
    None,
    /// The longest phase of all only.
    Longest,
    Any,
}

impl Room {
    /// With `ahead` tasks ahead of their turn. `awaited`: the longest phase is
    /// known and has not started in this frame.
    fn moves(self, ahead: u32, awaited: bool) -> Moves {
        let kept = if awaited && self.all > 0 { self.most.min(self.all - 1) } else { self.most };
        if ahead < kept {
            Moves::Any
        } else if awaited && self.most > 0 && ahead < self.all {
            Moves::Longest
        } else {
            Moves::None
        }
    }
}

/// The fewest transient pages that must be left for all tasks for one to be
/// moved, with `pages` in the title's pool (0: not made yet): a third of what
/// the title leaves for all at a frame's start ([`PhaseQueue::reserve`]), 8
/// at most.
fn floor(pages: u32) -> u32 {
    const MOST: u32 = 8;
    if pages == 0 { MOST } else { (pages.saturating_sub(4) / 5 / 3).min(MOST) }
}

/// Whether a phase of `a` microseconds is longer than one of `b` by more
/// than an eighth.
fn longer(a: u32, b: u32) -> bool {
    a > b.saturating_add(b / 8)
}

/// A task in the ring, as a thread about to take one sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Queued {
    /// Its number among the frame's tasks.
    number: u32,
    /// What its phase waits for is there (or it waits for nothing).
    ready: bool,
    /// Its phase's time.
    us: u32,
    /// Its phase asked for the view heap's buffer pass the last time.
    asks: bool,
    /// Its phase built ray-tracing structures once.
    builds: bool,
}

/// What the tasks being recorded, and the frame so far, hold back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Now {
    /// The view heap's buffer pass is not taken yet this frame.
    pass_due: bool,
    /// A task that will ask for it, or that builds, is being recorded.
    asking: bool,
    building: bool,
    /// The lowest task that is about to take the pass, where one ahead of its
    /// turn may wait for that (`leonida_gpu::phaseorder::lowest_coming`).
    coming: Option<u32>,
}

/// What [`pick`] says: the place of the task to take (0: the head), and
/// whether a longer one was left for the buffer pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pick {
    at: usize,
    left: bool,
}

/// Which of `queue` (the ring from its head, up to the batch's end) to take:
/// the longest phase that is ready, at least [`LONG_US`] long, less than
/// [`REACH`] numbers behind the head and, if the head is ready too, longer
/// than it; else the head.
fn pick(queue: &[Queued], now: Now) -> Pick {
    let Some(head) = queue.first() else { return Pick::default() };
    let mut best = (0, if head.ready { head.us } else { 0 });
    let mut asked_before = now.asking || head.asks;
    let mut built_before = now.building || head.builds;
    let mut left = false;
    for (at, q) in queue.iter().enumerate().skip(1) {
        if q.number.saturating_sub(head.number) >= REACH {
            break;
        }
        if q.ready && q.us >= LONG_US && longer(q.us, best.1) && !(q.builds && built_before) {
            if now.pass_due && q.asks && asked_before && now.coming.is_none_or(|lower| lower >= q.number) {
                left = true;
            } else {
                best = (at, q.us);
            }
        }
        asked_before |= q.asks;
        built_before |= q.builds;
    }
    Pick { at: best.0, left }
}

/// In a phase's number, for [`Times`]: the first piece of it, in a frame it is
/// split in.
const FIRST_PIECE: u32 = 1 << 14;

/// A phase, for [`Times`]: its function's place in the title and its number
/// (several phases carry the same number). Never 0.
fn key(function: usize, id: u32) -> u64 {
    (function as u64) << 16 | u64::from(id & 0x7FFF) << 1 | 1
}

/// What a phase not measured yet weighs, by its number: the long ones of
/// two runs of 12 December (RTX 4070 Laptop, Core Ultra 7 155H). Number 67
/// is several phases and left out. Used in the first frame only.
fn guess(id: u32) -> u32 {
    match id {
        1 => 13_300,
        78 => 9_500,
        65 => 8_200,
        11 => 6_900,
        69 => 6_200,
        25 => 5_300,
        _ => 0,
    }
}

/// An eighth of `us` into the average `old` (0: none yet, `us` is taken
/// whole).
fn blend(old: u32, us: u32) -> u32 {
    let us = us.clamp(1, MOST_US);
    if old == 0 { us } else { ((u64::from(old) * 7 + u64::from(us)) >> 3).max(1) as u32 }
}

const SLOTS: usize = 256;
/// In [`Slot::time`]: the phase asked for the buffer pass; the average.
const ASKS: u32 = 1 << 31;
const TIME: u32 = ASKS - 1;
/// A phase not recorded for this many frames is not one of the two longest.
const GONE: u32 = 8;

struct Slot {
    /// [`key`]; 0: free. Written once.
    key: AtomicU64,
    /// The average in microseconds, and [`ASKS`].
    time: AtomicU32,
    /// It built ray-tracing structures once: kept, as a phase that builds
    /// only now and then is not known to before it does.
    built: AtomicBool,
    /// The frame it was last recorded in.
    frame: AtomicU32,
}

/// The phases' times over the last frames, by [`key`].
struct Times {
    slots: [Slot; SLOTS],
}

impl Times {
    const fn new() -> Self {
        Self { slots: [const { Slot { key: AtomicU64::new(0), time: AtomicU32::new(0), built: AtomicBool::new(false), frame: AtomicU32::new(0) } }; SLOTS] }
    }

    /// `key`'s slot, taken for it if it has none (`make`) and one is free.
    fn slot(&self, key: u64, make: bool) -> Option<&Slot> {
        let home = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize;
        for n in 0..SLOTS {
            let slot = &self.slots[(home + n) % SLOTS];
            let mut held = slot.key.load(Ordering::Acquire);
            if held == 0 {
                if !make {
                    return None;
                }
                held = match slot.key.compare_exchange(0, key, Ordering::AcqRel, Ordering::Acquire) {
                    Ok(_) => key,
                    Err(other) => other,
                };
            }
            if held == key {
                return Some(slot);
            }
        }
        None
    }

    /// The phase's average, whether it asked for the buffer pass the last
    /// time and whether it ever built; `None` before its first time.
    fn get(&self, key: u64) -> Option<(u32, Noted)> {
        let slot = self.slot(key, false)?;
        let time = slot.time.load(Ordering::Relaxed);
        (time != 0).then_some((time & TIME, Noted { asked: time & ASKS != 0, built: slot.built.load(Ordering::Relaxed) }))
    }

    /// The phase took `us` in frame `frame`. (Two threads on one phase at
    /// once: the last one's average stays.) Whether it built for the first
    /// time.
    fn add(&self, key: u64, us: u32, noted: Noted, frame: u32) -> bool {
        let Some(slot) = self.slot(key, true) else { return false };
        // First: who finds the time finds this.
        let first = noted.built && !slot.built.swap(true, Ordering::AcqRel);
        let old = slot.time.load(Ordering::Relaxed) & TIME;
        slot.time.store(blend(old, us) | if noted.asked { ASKS } else { 0 }, Ordering::Release);
        slot.frame.store(frame, Ordering::Relaxed);
        first
    }

    /// The longest phase recorded in the last [`GONE`] frames, by [`key`]
    /// (0: none).
    fn longest(&self, frame: u32) -> u64 {
        self.slots
            .iter()
            .filter(|slot| slot.key.load(Ordering::Acquire) != 0 && frame.wrapping_sub(slot.frame.load(Ordering::Relaxed)) <= GONE)
            .map(|slot| (slot.time.load(Ordering::Relaxed) & TIME, slot.key.load(Ordering::Relaxed)))
            .max()
            .filter(|&(us, _)| us >= LONG_US)
            .map_or(0, |(_, key)| key)
    }

    /// The two longest phases recorded in the last [`GONE`] frames, by
    /// [`key`] (0: none): the two `held` until now stay unless another is
    /// longer by more than an eighth.
    fn two_longest(&self, held: [u64; 2], frame: u32) -> [u64; 2] {
        let time = |key: u64| {
            let slot = self.slot(key, false).filter(|_| key != 0)?;
            let time = slot.time.load(Ordering::Relaxed) & TIME;
            (time != 0 && frame.wrapping_sub(slot.frame.load(Ordering::Relaxed)) <= GONE).then_some(time)
        };
        let mut two = held.map(|key| time(key).map_or((0, 0), |us| (key, us)));
        for slot in &self.slots {
            let key = slot.key.load(Ordering::Acquire);
            if key == 0 || two.iter().any(|t| t.0 == key) {
                continue;
            }
            let Some(us) = time(key) else { continue };
            let shorter = if two[0].1 < two[1].1 { 0 } else { 1 };
            if longer(us, two[shorter].1) {
                two[shorter] = (key, us);
            }
        }
        two.map(|t| t.0)
    }
}

/// Where the title's ring and tasks are.
struct Places {
    /// [`PLACES`] task pointers; the index of the last one taken; how many
    /// are in it.
    ring: *mut usize,
    read: *const u32,
    count: *const u32,
    /// The tasks' records, one behind the other.
    tasks: usize,
    task_size: usize,
    /// In a task: its phase's record, and its number among the frame's.
    phase_at: usize,
    number_at: usize,
    /// In a phase's record: the semaphore it waits for (0: none; its first
    /// word is its count, below 0 when released ahead), its function, its
    /// number.
    waits_at: usize,
    function_at: usize,
    id_at: usize,
}

// SAFETY: addresses of the title's image (or a test's memory), used under
// the ring's lock.
unsafe impl Send for Places {}
// SAFETY: as above.
unsafe impl Sync for Places {}

/// A task's phase, read from the title's records.
struct Phase {
    ready: bool,
    function: usize,
    id: u32,
    /// A piece of a phase that is split this frame (`super::split`).
    piece: Option<super::split::Rank>,
}

impl Places {
    fn of(q: &PhaseQueue, base: usize) -> Self {
        Self {
            ring: (base + q.ring) as *mut usize,
            read: (base + q.read) as *const u32,
            count: (base + q.count) as *const u32,
            tasks: base + q.tasks,
            task_size: q.task_size,
            phase_at: q.phase_at,
            number_at: q.number_at,
            waits_at: q.waits_at,
            function_at: q.function_at,
            id_at: q.id_at,
        }
    }

    /// Whether `task` is one of the records.
    fn is_task(&self, task: usize) -> bool {
        task.checked_sub(self.tasks).is_some_and(|at| at % self.task_size == 0 && at / self.task_size < PLACES)
    }

    /// # Safety
    /// `task` is a task made and not done yet.
    unsafe fn number(&self, task: usize) -> u32 {
        // SAFETY: by contract.
        unsafe { ((task + self.number_at) as *const u32).read() }
    }

    /// The address of the task's phase.
    ///
    /// # Safety
    /// `task` is a task made and not done yet.
    unsafe fn phase_of(&self, task: usize) -> usize {
        // SAFETY: by contract.
        unsafe { ((task + self.phase_at) as *const usize).read() }
    }

    /// # Safety
    /// `task` is a task made and not done yet.
    unsafe fn phase(&self, task: usize) -> Option<Phase> {
        // SAFETY: by contract; a phase's record lives as long as the title's
        // phase list, and its semaphore as long as the record.
        unsafe {
            let phase = self.phase_of(task);
            if phase == 0 {
                return None;
            }
            let waits = ((phase + self.waits_at) as *const usize).read();
            let ready = waits == 0 || (*(waits as *const AtomicI32)).load(Ordering::Acquire) < 0;
            let function = ((phase + self.function_at) as *const usize).read();
            let id = ((phase + self.id_at) as *const u32).read();
            Some(Phase { ready, function, id, piece: super::split::rank(phase, function) })
        }
    }
}

/// What a thread took, until its task is done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Taken {
    /// It was moved to the head.
    ahead: bool,
    /// Its phase asked for the buffer pass the last time, or built once.
    asks: bool,
    builds: bool,
}

/// How the longest phase stands in the ring when a thread takes another task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stands {
    /// What it waits for is not there.
    Waits = 1,
    /// Left for the view heap's buffer pass.
    Pass,
    /// As many run ahead of their turn as may.
    Full,
    /// Too few transient pages are left.
    Pages,
    /// None of these: behind one as long, or a builder behind a builder.
    Behind,
}

/// When the longest phase starts, and what it stood behind from its first
/// sight in the ring. Written under the ring's lock, but for the start of a
/// frame, before its tasks are made.
struct Watch {
    /// Its [`key`]; 0: none known, or started already this frame.
    key: AtomicU64,
    /// Microseconds: when the render phases began, when it was last looked at.
    began: AtomicU64,
    looked: AtomicU64,
    /// How it stood then ([`Stands`]; 0: not seen in the ring yet).
    stood: AtomicU32,
    /// Since the last line: frames it started in, microseconds into the render
    /// phases to its first sight and to its start, and those behind each
    /// [`Stands`].
    sums: [AtomicU64; 3],
    behind: [AtomicU64; 5],
}

impl Watch {
    const fn new() -> Self {
        Self {
            key: AtomicU64::new(0),
            began: AtomicU64::new(0),
            looked: AtomicU64::new(0),
            stood: AtomicU32::new(0),
            sums: [const { AtomicU64::new(0) }; 3],
            behind: [const { AtomicU64::new(0) }; 5],
        }
    }

    /// The render phases begin at `now`; the longest phase known is `key`.
    fn begin(&self, key: u64, now: u64) {
        self.stood.store(0, Ordering::Relaxed);
        self.began.store(now, Ordering::Relaxed);
        self.key.store(key, Ordering::Relaxed);
    }

    /// It was looked at, at `now`: how it stands from here on, or (`None`) a
    /// thread takes it.
    fn look(&self, stands: Option<Stands>, now: u64) {
        let add = |sum: &AtomicU64, n: u64| sum.fetch_add(n, Ordering::Relaxed);
        let into = now.saturating_sub(self.began.load(Ordering::Relaxed));
        match self.stood.load(Ordering::Relaxed) {
            0 => {
                add(&self.sums[1], into);
            }
            stood => {
                add(&self.behind[stood as usize - 1], now.saturating_sub(self.looked.load(Ordering::Relaxed)));
            }
        }
        self.looked.store(now, Ordering::Relaxed);
        match stands {
            Some(stands) => self.stood.store(stands as u32, Ordering::Relaxed),
            None => {
                self.key.store(0, Ordering::Relaxed);
                add(&self.sums[0], 1);
                add(&self.sums[2], into);
            }
        }
    }

    /// What the line says, with what a task ahead waited for the pass
    /// (`leonida_gpu::phaseorder::waited`) over `frames` frames; nothing when
    /// it started in none.
    fn text(&self, [waits, waited_us, gave_up]: [u64; 3], frames: f64) -> Option<String> {
        let take = |sum: &AtomicU64| sum.swap(0, Ordering::Relaxed) as f64;
        let [started, seen_us, start_us] = self.sums.each_ref().map(take);
        let behind = self.behind.each_ref().map(take);
        (started > 0.0).then(|| {
            let ms = |us: f64| us / 1e3 / started;
            format!(
                "the longest phase was in the ring {:.2} ms into the phases and started {:.2} ms into them; between, {:.2} ms \
                 what it waits for was not there, {:.2} ms it was left for the buffer pass, {:.2} ms as many ran ahead as may, \
                 {:.2} ms too few pages were left, {:.2} ms none of these; phases started ahead waited {:.2} times for the pass, \
                 {:.2} ms, and gave up {:.2} times",
                ms(seen_us),
                ms(start_us),
                ms(behind[0]),
                ms(behind[1]),
                ms(behind[2]),
                ms(behind[3]),
                ms(behind[4]),
                waits as f64 / frames,
                waited_us as f64 / 1e3 / frames,
                gave_up as f64 / frames,
            )
        })
    }
}

/// None is coming to the pass, or nobody may wait for one.
fn none_coming() -> Option<u32> {
    None
}

/// The state behind the two replaced calls, apart from where they are.
struct Order {
    places: Places,
    /// The title's image, for a phase function's place in it.
    base: usize,
    times: Times,
    /// Tasks taken ahead of their turn that are not done, and tasks being
    /// recorded that are expected to ask for the buffer pass or to build.
    ahead: AtomicU32,
    asking: AtomicU32,
    building: AtomicU32,
    /// Runs of the render phases: frames, for [`Times`].
    frame: AtomicU32,
    /// Counted since the last line: taken ahead of a ready head, past a head
    /// that still waits, takes that left a longer one for the pass, takes
    /// that left one for want of transient pages, and starts of the longest
    /// phase at the place of its own.
    counts: [AtomicU64; 5],
    watch: Watch,
    /// What gives [`Now::coming`].
    coming: fn() -> Option<u32>,
}

impl Order {
    const fn new(places: Places, base: usize) -> Self {
        Self {
            places,
            base,
            times: Times::new(),
            ahead: AtomicU32::new(0),
            asking: AtomicU32::new(0),
            building: AtomicU32::new(0),
            frame: AtomicU32::new(0),
            counts: [const { AtomicU64::new(0) }; 5],
            watch: Watch::new(),
            coming: none_coming,
        }
    }

    fn key_of(&self, phase: &Phase) -> u64 {
        // The first piece has the record of the whole phase, and is another length.
        let piece = if phase.piece.is_some_and(|piece| piece.first) { FIRST_PIECE } else { 0 };
        key(phase.function.wrapping_sub(self.base), phase.id | piece)
    }

    fn weight(&self, key: u64, id: u32) -> (u32, Noted) {
        self.times.get(key).unwrap_or_else(|| (guess(id), Noted { asked: true, built: true }))
    }

    /// The number of the task at the ring's head, the one taken next.
    ///
    /// # Safety
    /// As for [`Order::choose`], which found a task there.
    unsafe fn head_number(&self) -> Option<u32> {
        let p = &self.places;
        // SAFETY: by contract.
        unsafe {
            let read = p.read.read_volatile() as usize;
            let head = p.ring.add((read + 1) % PLACES).read();
            (read < PLACES && p.is_task(head)).then(|| p.number(head))
        }
    }

    /// Whether the longest phase is in the ring from its `from`th place to its
    /// `count`th, up to the batch's end, and if what it waits for is there.
    ///
    /// # Safety
    /// As for [`Order::choose`].
    unsafe fn watched_from(&self, from: usize, count: usize, watched: u64) -> Option<bool> {
        let p = &self.places;
        // SAFETY: by contract; as in `choose`.
        unsafe {
            let read = p.read.read_volatile() as usize;
            for k in from..count {
                let task = p.ring.add((read + 1 + k) % PLACES).read();
                if task == 0 || !p.is_task(task) {
                    break;
                }
                let phase = p.phase(task)?;
                if self.key_of(&phase) == watched {
                    return Some(phase.ready);
                }
            }
        }
        None
    }

    /// The ring's head made the task to take now, if `room` has a place for
    /// one more ahead of its turn; `pass_due` is asked only if one may be
    /// moved, `few_pages` (too few transient pages are left to move one) only
    /// if one is to be. What the thread takes next is counted as being recorded until
    /// [`Order::until_done`]'s guard goes.
    ///
    /// # Safety
    /// The ring's lock is held by the thread that takes the head next, and
    /// [`Places`] names the title's ring.
    unsafe fn choose(&self, room: impl Into<Room>, pass_due: impl FnOnce() -> bool, few_pages: impl FnOnce() -> bool) -> Taken {
        let p = &self.places;
        // SAFETY: the ring and its indices, under its lock; every entry is a
        // null or a task made and not taken.
        unsafe {
            let (read, count) = (p.read.read_volatile() as usize, p.count.read_volatile() as usize);
            if count == 0 || count > PLACES || read >= PLACES {
                return Taken::default();
            }
            let place = |k: usize| p.ring.add((read + 1 + k) % PLACES);
            let head = place(0).read();
            if head == 0 || !p.is_task(head) {
                return Taken::default();
            }
            let mut tasks = [0usize; PLACES];
            let mut queue = [Queued::default(); PLACES];
            let mut n = 0;
            let watched = self.watch.key.load(Ordering::Relaxed);
            // The place in `queue` of the longest phase.
            let mut watched_at = None;
            let moves = room.into().moves(self.ahead.load(Ordering::Relaxed), watched != 0);
            let look = if moves == Moves::None { 1 } else { count };
            while n < look {
                let task = place(n).read();
                if task == 0 {
                    break;
                }
                let number = if p.is_task(task) { p.number(task) } else { 0 };
                if n > 0 && number <= queue[n - 1].number {
                    // Not the ring this is written for: the title's order.
                    n = 1;
                    break;
                }
                let Some(mut phase) = p.phase(task) else { break };
                // A piece of a split phase stays behind the one it waits for.
                phase.ready &= !phase.piece.is_some_and(|piece| piece.behind);
                let key = self.key_of(&phase);
                if watched != 0 && key == watched {
                    watched_at.get_or_insert(n);
                }
                let (mut us, noted) = self.weight(key, phase.id);
                if let Some(piece) = phase.piece {
                    // What is left of its phase: the pieces first, in their order.
                    us = piece.us;
                }
                if n > 0 && moves == Moves::Longest && key != watched {
                    // (It stays where it is; what it may do still holds the longest back.)
                    us = 0;
                }
                (tasks[n], queue[n]) = (task, Queued { number, ready: phase.ready, us, asks: noted.asked, builds: noted.built });
                n += 1;
            }
            let under_way = |c: &AtomicU32| c.load(Ordering::Relaxed) != 0;
            let Pick { mut at, left } = if n > 1 {
                let pass_due = pass_due();
                let now = Now {
                    pass_due,
                    asking: under_way(&self.asking),
                    building: under_way(&self.building),
                    coming: if pass_due { (self.coming)() } else { None },
                };
                pick(&queue[..n], now)
            } else {
                Pick::default()
            };
            let short = at > 0 && few_pages();
            if short {
                at = 0;
                self.counts[3].fetch_add(1, Ordering::Relaxed);
            }
            if watched != 0 {
                let stands = match watched_at {
                    Some(place) if place == at => Some(None),
                    Some(place) if !queue[place].ready => Some(Some(Stands::Waits)),
                    Some(_) if short => Some(Some(Stands::Pages)),
                    Some(place) if left && queue[place].asks => Some(Some(Stands::Pass)),
                    Some(_) => Some(Some(Stands::Behind)),
                    None if look < count => {
                        self.watched_from(n, count, watched).map(|ready| Some(if ready { Stands::Full } else { Stands::Waits }))
                    }
                    None => None,
                };
                if let Some(stands) = stands {
                    self.watch.look(stands, super::split::now_us());
                }
            }
            if at > 0 {
                // The rest keep their order.
                for k in (1..=at).rev() {
                    place(k).write(tasks[k - 1]);
                }
                place(0).write(tasks[at]);
                self.ahead.fetch_add(1, Ordering::Relaxed);
                self.counts[usize::from(!queue[0].ready)].fetch_add(1, Ordering::Relaxed);
                if moves == Moves::Longest {
                    self.counts[4].fetch_add(1, Ordering::Relaxed);
                }
            }
            if left {
                self.counts[2].fetch_add(1, Ordering::Relaxed);
            }
            let Queued { asks, builds, .. } = queue[at];
            self.asking.fetch_add(u32::from(asks), Ordering::Relaxed);
            self.building.fetch_add(u32::from(builds), Ordering::Relaxed);
            Taken { ahead: at > 0, asks, builds }
        }
    }

    /// A task's end, as a guard: counted however it ends.
    fn until_done(&self, taken: Taken) -> Running<'_> {
        Running { order: self, taken }
    }
}

struct Running<'a> {
    order: &'a Order,
    taken: Taken,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.order.ahead.fetch_sub(u32::from(self.taken.ahead), Ordering::Relaxed);
        self.order.asking.fetch_sub(u32::from(self.taken.asks), Ordering::Relaxed);
        self.order.building.fetch_sub(u32::from(self.taken.builds), Ordering::Relaxed);
    }
}

/// The thread's priority above normal until this is dropped: at the end of
/// the phase and on every other way out of it.
struct Raised {
    before: i32,
}

impl Raised {
    /// `None` if the thread has that or more already, or it cannot be read
    /// or set.
    fn now() -> Option<Self> {
        use windows_sys::Win32::System::Threading as t;
        // What GetThreadPriority returns when it fails.
        const FAILED: i32 = i32::MAX;
        // SAFETY: the calling thread's own pseudo-handle.
        unsafe {
            let before = t::GetThreadPriority(t::GetCurrentThread());
            (before != FAILED
                && before < t::THREAD_PRIORITY_ABOVE_NORMAL
                && t::SetThreadPriority(t::GetCurrentThread(), t::THREAD_PRIORITY_ABOVE_NORMAL) != 0)
                .then_some(Self { before })
        }
    }
}

impl Drop for Raised {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading as t;
        // SAFETY: the calling thread's own pseudo-handle (`Raised` is not
        // sent to another: it is a local of the phase's call).
        unsafe { t::SetThreadPriority(t::GetCurrentThread(), self.before) };
    }
}

struct Live {
    order: Order,
    /// The functions the two replaced calls named.
    lock: usize,
    exec: usize,
    /// Tasks ahead of their turn at most (0: the order is the title's).
    most: u32,
    /// [`Room::all`]: with the longest phase's own place (0: it has none).
    all: u32,
    /// [`Live::most`], or 0 until the card says the default stands on it
    /// ([`Live::ask_card`]), and where it does not or not without the steady
    /// pacer ([`Live::follow_the_pacer`]).
    now: AtomicU32,
    /// The card is still to be asked.
    asks_card: AtomicBool,
    /// The default stands on this card only with the steady pacer ([`stands_on`]).
    with_the_pacer: AtomicBool,
    /// Tasks ahead of their turn in a frame that has a phase in pieces, on every
    /// card: all threads but two (0: the order is the title's); and whether this
    /// frame is one.
    with_pieces: u32,
    in_pieces: AtomicBool,
    priority: bool,
    /// All phases but the two longest may run on the efficiency cores too.
    cores: bool,
    /// One ahead of its turn may wait for a lower one to take the view heap's
    /// buffer pass (`LEONIDA_PHASES_PASS_WAIT`).
    waits: bool,
    /// The transient pages left for every task, and those of the pool.
    reserve: *const u32,
    pages: *const u32,
    /// The two longest phases, with `priority` or `cores`.
    longest: [AtomicU64; 2],
    /// Phases run above normal, and the fewest pages left for all while a
    /// task ran ahead of its turn (looked at whenever a task is taken, and at
    /// the end of each that ran ahead), since the last line.
    raised: AtomicU64,
    fewest_pages: AtomicU32,
    /// Threads let onto the efficiency cores or bound again, since the last
    /// line.
    moved: AtomicU64,
}

// SAFETY: `reserve` and `pages` are words of the title's image, read only.
unsafe impl Send for Live {}
// SAFETY: as above.
unsafe impl Sync for Live {}

static LIVE: OnceLock<Live> = OnceLock::new();

thread_local! {
    /// What this thread took and has not begun.
    static TAKEN: Cell<Taken> = const { Cell::new(Taken { ahead: false, asks: false, builds: false }) };
    /// Whether this thread may run on the efficiency cores too
    /// (`LEONIDA_PHASE_CORES`); it starts bound.
    static WIDE: Cell<bool> = const { Cell::new(false) };
}

/// Whether a thread may run on every core while it records the phase `key`
/// (none: not known, or not measured yet).
fn goes_wide(key: Option<u64>, longest: [u64; 2]) -> bool {
    // (Before anything is measured the two are 0, which is no phase's key.)
    longest != [0; 2] && key.is_some_and(|key| !longest.contains(&key))
}

/// In place of the recording threads' lock of the ring before they take its
/// head: the lock, then the choice of the head.
extern "system" fn lock_and_choose(mutex: usize) -> usize {
    // Placed only with the state there.
    let Some(live) = LIVE.get() else { std::process::abort() };
    // SAFETY: the function the title's call named.
    let lock: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(live.lock) };
    let locked = lock(mutex);
    // SAFETY: this thread holds the ring's lock and takes its head next.
    let taken = unsafe { live.order.choose(live.room(), leonida_gpu::phaseorder::pass_due, || live.few_pages()) };
    // Before the lock goes: who takes the next task finds it coming.
    if live.waits && taken.asks && !taken.ahead && live.ahead() > 0 && leonida_gpu::phaseorder::pass_due() {
        // SAFETY: as above.
        if let Some(number) = unsafe { live.order.head_number() } {
            leonida_gpu::phaseorder::comes(number);
        }
    }
    if live.order.ahead.load(Ordering::Relaxed) != 0 {
        live.see_pages();
    }
    TAKEN.set(taken);
    locked
}

/// In place of the recording threads' call that records a task: the same
/// call, timed, its place in the order told to the layer, and above normal
/// for the two longest phases (`LEONIDA_PHASE_PRIORITY`).
extern "system" fn exec(task: usize, context: usize, compute: usize) -> u64 {
    let Some(live) = LIVE.get() else { std::process::abort() };
    let order = &live.order;
    // SAFETY: the function the title's call named.
    let original: extern "system" fn(usize, usize, usize) -> u64 = unsafe { std::mem::transmute(live.exec) };
    let taken = TAKEN.take();
    let _running = order.until_done(taken);
    // SAFETY: the title's task, which it is about to read.
    let (number, phase, at) = unsafe { (order.places.number(task), order.places.phase(task), order.places.phase_of(task)) };
    let part = phase.as_ref().and_then(|p| super::split::begin(at, p.function.wrapping_sub(order.base), context, compute));
    // (The lists of this phase may be recorded by a thread of the layer's: `LEONIDA_LISTS_NOTED`.)
    let id = phase.as_ref().map(|p| p.id);
    let key = phase.map(|p| order.key_of(&p));
    // Told only where the order changes: else the layer's once a frame work
    // stays as it was.
    let recording = (live.ahead() > 0).then(|| leonida_gpu::phaseorder::recording(number, taken.ahead));
    let longest = live.longest.each_ref().map(|l| l.load(Ordering::Relaxed));
    let long = live.priority && key.is_some_and(|key| longest.contains(&key));
    if live.cores {
        let wide = goes_wide(key, longest);
        // A bind the host refused is asked again at the next phase.
        if wide != WIDE.get() && leonida_hle::modules::placement::spread(wide) {
            WIDE.set(wide);
            live.moved.fetch_add(1, Ordering::Relaxed);
        }
    }
    let raised = if long { Raised::now() } else { None };
    if raised.is_some() {
        live.raised.fetch_add(1, Ordering::Relaxed);
    }
    let noted_lists = id.and_then(leonida_gpu::notes::phase);
    let began = Instant::now();
    let result = original(task, context, compute);
    let blocked = part.as_ref().map_or(0, super::split::Part::blocked_us);
    let us = began.elapsed().as_micros().min(u128::from(MOST_US)) as u32;
    let us = us.saturating_sub(blocked);
    leonida_gpu::turns::recorded(u64::from(us));
    drop(part);
    drop(raised);
    // A phase whose lists others record is still the one the frame waits for, and asks for the pass where they do.
    let (us, asks) = match &noted_lists {
        Some(lists) => (us.max(leonida_gpu::notes::COUNTS_AS_US), lists.asks()),
        None => (us, false),
    };
    drop(noted_lists);
    if let Some(key) = key {
        let mut noted = recording.as_ref().map_or_else(Noted::default, |r| r.noted());
        noted.asked |= asks;
        if order.times.add(key, us, noted, order.frame.load(Ordering::Relaxed)) {
            tracing::info!(
                "long phases first: phase {} builds ray-tracing structures; from now on it starts after earlier ones that do",
                key >> 1 & 0x7FFF
            );
        }
    }
    if taken.ahead {
        live.see_pages();
    }
    result
}

/// The render thread begins a frame's render phases.
pub(super) fn run_started() {
    let Some(live) = LIVE.get() else { return };
    let frame = live.order.frame.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    live.ask_card(leonida_gpu::cardmem::card_mb);
    live.follow_the_pacer(leonida_gpu::frame::steady_now);
    live.in_pieces.store(super::split::splits_now(), Ordering::Relaxed);
    if live.ahead() > 0 {
        leonida_gpu::phaseorder::run_started();
    }
    live.order.watch.begin(live.order.times.longest(frame), super::split::now_us());
    if live.priority || live.cores {
        let held = live.longest.each_ref().map(|l| l.load(Ordering::Relaxed));
        for (l, key) in live.longest.iter().zip(live.order.times.two_longest(held, frame)) {
            l.store(key, Ordering::Relaxed);
        }
    }
    live.report();
}

impl Live {
    /// What `threads` recording threads do in the image at `base`, with `few`
    /// long phases ahead of their turn at once if the threads allow it.
    fn new(q: &PhaseQueue, base: usize, few: usize, threads: usize, priority: bool) -> Self {
        Self {
            order: Order::new(Places::of(q, base), base),
            lock: base + q.lock_to_take.target,
            exec: base + q.exec.target,
            most: most_ahead(few, threads) as u32,
            all: 0,
            now: AtomicU32::new(most_ahead(few, threads) as u32),
            asks_card: AtomicBool::new(false),
            with_the_pacer: AtomicBool::new(false),
            with_pieces: if most_ahead(few, threads) > 0 { threads.saturating_sub(2) as u32 } else { 0 },
            in_pieces: AtomicBool::new(false),
            priority,
            cores: false,
            waits: false,
            reserve: (base + q.reserve) as *const u32,
            pages: (base + q.pages) as *const u32,
            longest: [const { AtomicU64::new(0) }; 2],
            raised: AtomicU64::new(0),
            fewest_pages: AtomicU32::new(u32::MAX),
            moved: AtomicU64::new(0),
        }
    }

    /// One ahead of its turn waits for the buffer pass where it asks for it.
    fn waiting_at_the_pass(mut self) -> Self {
        self.waits = true;
        self.order.coming = leonida_gpu::phaseorder::lowest_coming;
        self
    }

    /// The longest phase has a place of its own beside the others' ([`Room`]),
    /// where any is moved.
    fn a_place_for_the_longest(self, threads: usize) -> Self {
        let all = if self.most > 0 { threads.saturating_sub(2) as u32 } else { 0 };
        Self { all, ..self }
    }

    /// How many tasks may run ahead of their turn in this frame.
    fn ahead(&self) -> u32 {
        let now = self.now.load(Ordering::Relaxed);
        if self.in_pieces.load(Ordering::Relaxed) { now.max(self.with_pieces) } else { now }
    }

    /// The places ahead of their turn there are now.
    fn room(&self) -> Room {
        let most = self.ahead();
        Room { most, all: if most > 0 { self.all } else { 0 } }
    }

    /// The title's order until the card is known, then the long phases first
    /// only where that stands by default: for a switch that says nothing.
    fn left_to_the_card(self) -> Self {
        Self { now: AtomicU32::new(0), asks_card: AtomicBool::new(self.most > 0), ..self }
    }

    /// Between two runs of the render phases, on the render thread: `card`
    /// (the card's memory in MiB) is asked until it is known, once.
    fn ask_card(&self, card: impl FnOnce() -> Option<u64>) {
        if !self.asks_card.load(Ordering::Relaxed) {
            return;
        }
        let Some(mb) = card() else { return };
        self.asks_card.store(false, Ordering::Relaxed);
        let on = stands_on(mb);
        self.now.store(if on { self.most } else { 0 }, Ordering::Relaxed);
        self.with_the_pacer.store(!on, Ordering::Relaxed);
        tracing::info!(
            card_mb = mb,
            "long phases first: on by default on this card{} (LEONIDA_PHASES_LONG_FIRST=1 or 0 chooses)",
            if on { "" } else { " while the steady frame pacer is on" },
        );
    }

    /// Between two runs of the render phases, after [`Live::ask_card`]: on a
    /// card where the default stands only with the steady pacer, whether it is
    /// on (`steady`) says it anew for each frame.
    fn follow_the_pacer(&self, steady: impl FnOnce() -> bool) {
        if self.with_the_pacer.load(Ordering::Relaxed) {
            self.now.store(if steady() { self.most } else { 0 }, Ordering::Relaxed);
        }
    }

    /// Whether too few transient pages are left for all to move a task.
    fn few_pages(&self) -> bool {
        // SAFETY: words of the title's image.
        unsafe { self.reserve.read_volatile() < floor(self.pages.read_volatile()) }
    }

    fn see_pages(&self) {
        // SAFETY: a word of the title's image.
        self.fewest_pages.fetch_min(unsafe { self.reserve.read_volatile() }, Ordering::Relaxed);
    }

    /// Every 30 seconds, one line of what was done per frame.
    fn report(&self) {
        // The render thread's alone.
        static LAST: std::sync::Mutex<Option<(Instant, u32)>> = std::sync::Mutex::new(None);
        let Ok(mut last) = LAST.try_lock() else { return };
        let frame = self.order.frame.load(Ordering::Relaxed);
        let Some((at, from)) = *last else {
            *last = Some((Instant::now(), frame));
            return;
        };
        if at.elapsed().as_secs() < 30 {
            return;
        }
        *last = Some((Instant::now(), frame));
        let frames = f64::from(frame.wrapping_sub(from).max(1));
        let per_frame = |n: u64| n as f64 / frames;
        let [ahead, past, left, short, own] = self.order.counts.each_ref().map(|c| per_frame(c.swap(0, Ordering::Relaxed)));
        let pages = self.fewest_pages.swap(u32::MAX, Ordering::Relaxed);
        let longest = self.longest.each_ref().map(|l| l.load(Ordering::Relaxed) >> 1 & 0x7FFF);
        let watched = self.order.watch.text(leonida_gpu::phaseorder::waited(), frames);
        tracing::info!(
            "long phases first, per frame over {frames:.0} frames: {:.2} started ahead of their turn ({ahead:.2} before a shorter \
             one, {past:.2} past one still waiting; the longest at its own place {own:.2}), {left:.2} times one was left for the view heap's buffer pass, that pass \
             taken again {:.2} times, {short:.2} times one was left for want of transient pages (under {} for all); fewest left \
             while one ran ahead: {}; {:.2} phases run above normal (the two longest: {} and {}), {:.2} changes of a thread's cores; \
             {}",
            ahead + past,
            per_frame(leonida_gpu::phaseorder::taken_again()),
            // SAFETY: a word of the title's image.
            floor(unsafe { self.pages.read_volatile() }),
            if pages == u32::MAX { "none was".to_string() } else { pages.to_string() },
            per_frame(self.raised.swap(0, Ordering::Relaxed)),
            longest[0],
            longest[1],
            per_frame(self.moved.swap(0, Ordering::Relaxed)),
            watched.as_deref().unwrap_or("no phase is known to be the longest"),
        );
    }
}

/// Replaces the recording threads' two calls, unless turned off, in the image at
/// `base` where `threads` of them run. Before the title runs, and with
/// `frame_run_render_phases` detoured ([`run_started`]). The call that records
/// a task is replaced for `splits` too (`super::split`); whether it is.
pub(super) fn install(s: &Subrender, base: usize, threads: usize, splits: bool) -> bool {
    let text = std::env::var("LEONIDA_PHASES_LONG_FIRST").ok();
    let few = few(text.as_deref());
    let priority = leonida_core::switch::on("LEONIDA_PHASE_PRIORITY");
    let cores = leonida_core::switch::on("LEONIDA_PHASE_CORES") && leonida_hle::modules::placement::spreads();
    if few == 0 && !priority && !cores && !splits && !leonida_gpu::notes::on() {
        return false;
    }
    let q = &s.phase_queue;
    let live = Live { cores, ..Live::new(q, base, few, threads, priority) };
    let waits = leonida_gpu::phaseorder::waits_at_the_pass();
    let live = if waits { live.waiting_at_the_pass() } else { live };
    let place = leonida_core::switch::on_by_default("LEONIDA_PHASES_LONGEST_PLACE");
    let live = if place { live.a_place_for_the_longest(threads) } else { live };
    let live = if by_card(text.as_deref()) { live.left_to_the_card() } else { live };
    let most = live.most;
    // Both calls are looked at before one is replaced: a task moved and not
    // counted when done would be ahead of its turn for good.
    // SAFETY: the table is for this exact image (its hash), mapped at `base`.
    let there = |site: &leonida_game::mips::CallSite| unsafe { site.stands(base) };
    if !there(&q.exec) || !there(&q.lock_to_take) {
        tracing::warn!("long phases first: the recording threads' calls are not this build's; the title's order and priorities stay");
        return false;
    }
    if LIVE.set(live).is_err() {
        return false;
    }
    // SAFETY: as above; `call_site` compares the bytes again, and no title
    // code runs yet.
    unsafe {
        if let Err(e) = leonida_loader::call_site(base + q.exec.rva, &q.exec.bytes(), exec as *const () as usize) {
            tracing::warn!("long phases first: the call that records a task not replaced: {e}; the title's order and priorities stay");
            return false;
        }
        if most > 0
            && let Err(e) = leonida_loader::call_site(base + q.lock_to_take.rva, &q.lock_to_take.bytes(), lock_and_choose as *const () as usize)
        {
            tracing::warn!("long phases first: the lock before a task is taken not replaced: {e}; the title's order stays");
            return true;
        }
    }
    tracing::info!(
        threads,
        "long phases first: {} (LEONIDA_PHASES_LONG_FIRST={few}); the longest {} (LEONIDA_PHASES_LONGEST_PLACE={}); one ahead {} (LEONIDA_PHASES_PASS_WAIT={}); the two longest phases {} (LEONIDA_PHASE_PRIORITY={}); the others {} (LEONIDA_PHASE_CORES={})",
        if most > 0 { format!("on, at most {most} ahead of their turn at once") } else { "off".to_string() },
        if place { "has a place of its own" } else { "takes one of these places" },
        u8::from(place),
        if waits { "waits for the buffer pass where it asks for it" } else { "is held back while the buffer pass is due" },
        u8::from(waits),
        if priority { "above normal" } else { "at the title's priority" },
        u8::from(priority),
        if cores { "on the efficiency cores too" } else { "where the title's threads are" },
        u8::from(cores),
    );
    true
}

#[cfg(test)]
mod tests;
