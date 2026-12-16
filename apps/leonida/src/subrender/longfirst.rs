//! `LEONIDA_PHASES_LONG_FIRST=1` (off): the recording threads start the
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
//! - *Command memory.* The title shares its transient pages among the five
//!   oldest tasks and keeps a fifth for all. A younger task has only that
//!   fifth: with it used up the task sleeps until it is among the oldest.
//!   The oldest is never held (its share, and beyond it what the render
//!   thread allows the task it waits for), if a thread takes it. So at most
//!   [`most_ahead`] tasks run ahead of their turn at once, and at least two
//!   threads always take the head. The title's shares are left as they are.
//! - *The distance.* No task is moved ahead of one [`REACH`] or more numbers
//!   older.
//! - *The view heap's buffer pass*, which the layer takes once a frame in the
//!   first list recorded that needs it, and which must not be submitted
//!   after a list that reads those buffers. `leonida_gpu::phaseorder` takes
//!   it again for a lower task, so the picture does not rest on this rule;
//!   but the pass takes milliseconds and is better not taken in the longest
//!   phase, nor twice: while it is due, a phase that asked for it in the
//!   frame before is not moved ahead of an earlier one that did.
//! - *Ray-tracing structures.* A top level is recorded from the layer's map
//!   of the bottom levels recorded so far: a phase that built structures the
//!   last time is not moved ahead of an earlier one that did, in the ring or
//!   being recorded. (A phase that only traces may be: a structure is built
//!   in place, and what a list binds of it does not change with the build,
//!   `crate::rt` `instance_array` in leonida-gpu.)
//!
//! The moving average, the choice at the moment a thread takes a task and
//! the two threads that keep the order are adapted from skuza-oss/vodka
//! (v0.7.6, `apps/larp/src/subrender.rs`, `lpt_worker_lock_and_pick`,
//! `ema_blend`, `hoist_room`), GPL-3.0-or-later. Without its splits of
//! phases, its held wake-ups and its hashed slots; the margin between near
//! equals, the buffer pass's rule and the counts are ours.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

use leonida_game::subrender::{PhaseQueue, Subrender};
use leonida_gpu::phaseorder::Noted;

/// Tasks in the title's ring.
const PLACES: usize = 128;
/// A phase shorter than this is never moved.
const LONG_US: u32 = 3_000;
/// How many numbers ahead of the oldest task in the ring one is moved at
/// most: near the most tasks a batch was seen to have (61).
const REACH: u32 = 60;
/// Long phases ahead of their turn at once, with `=1`.
const FEW: usize = 4;
/// A measured time above this counts as this: a stall, not the phase.
const MOST_US: u32 = 50_000;

/// `LEONIDA_PHASES_LONG_FIRST` (`text`): how many long phases may run ahead
/// of their turn at once; 0 is off. `1` and the words that turn a switch on
/// are [`FEW`], a count from 2 to 6 is that many.
fn few(text: Option<&str>) -> usize {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else { return 0 };
    match text.to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => 0,
        "1" | "on" | "true" | "yes" => FEW,
        other => match other.parse::<usize>() {
            Ok(n @ 2..=6) => n,
            _ => {
                tracing::warn!("long phases first: LEONIDA_PHASES_LONG_FIRST={text} is not 0, 1 or a count from 2 to 6; off");
                0
            }
        },
    }
}

/// How many of `threads` recording threads may run a task ahead of its turn
/// at once: two always take the oldest.
fn most_ahead(few: usize, threads: usize) -> usize {
    few.min(threads.saturating_sub(2))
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
    /// Its phase built ray-tracing structures the last time.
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
            if now.pass_due && q.asks && asked_before {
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
/// In [`Slot::time`]: the phase asked for the buffer pass; it built
/// ray-tracing structures; the average.
const ASKS: u32 = 1 << 31;
const BUILDS: u32 = 1 << 30;
const TIME: u32 = BUILDS - 1;
struct Slot {
    /// [`key`]; 0: free. Written once.
    key: AtomicU64,
    /// The average in microseconds, [`ASKS`] and [`BUILDS`].
    time: AtomicU32,
}

/// The phases' times over the last frames, by [`key`].
struct Times {
    slots: [Slot; SLOTS],
}

impl Times {
    const fn new() -> Self {
        Self { slots: [const { Slot { key: AtomicU64::new(0), time: AtomicU32::new(0) } }; SLOTS] }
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

    /// The phase's average and what it did the last time; `None` before its
    /// first time.
    fn get(&self, key: u64) -> Option<(u32, Noted)> {
        let time = self.slot(key, false)?.time.load(Ordering::Relaxed);
        (time != 0).then_some((time & TIME, Noted { asked: time & ASKS != 0, built: time & BUILDS != 0 }))
    }

    /// The phase took `us`. (Two threads on one phase at
    /// once: the last one's average stays.)
    fn add(&self, key: u64, us: u32, noted: Noted) {
        let Some(slot) = self.slot(key, true) else { return };
        let old = slot.time.load(Ordering::Relaxed) & TIME;
        let flags = if noted.asked { ASKS } else { 0 } | if noted.built { BUILDS } else { 0 };
        slot.time.store(blend(old, us) | flags, Ordering::Relaxed);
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

    /// # Safety
    /// `task` is a task made and not done yet.
    unsafe fn phase(&self, task: usize) -> Option<Phase> {
        // SAFETY: by contract; a phase's record lives as long as the title's
        // phase list, and its semaphore as long as the record.
        unsafe {
            let phase = ((task + self.phase_at) as *const usize).read();
            if phase == 0 {
                return None;
            }
            let waits = ((phase + self.waits_at) as *const usize).read();
            let ready = waits == 0 || (*(waits as *const AtomicI32)).load(Ordering::Acquire) < 0;
            let function = ((phase + self.function_at) as *const usize).read();
            let id = ((phase + self.id_at) as *const u32).read();
            Some(Phase { ready, function, id })
        }
    }
}

/// What a thread took, until its task is done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Taken {
    /// It was moved to the head.
    ahead: bool,
    /// Its phase asked for the buffer pass, or built, the last time.
    asks: bool,
    builds: bool,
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
    /// Runs of the render phases: frames.
    frame: AtomicU32,
    /// Counted since the last line: taken ahead of a ready head, past a head
    /// that still waits, and takes that left a longer one for the pass.
    counts: [AtomicU64; 3],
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
            counts: [const { AtomicU64::new(0) }; 3],
        }
    }

    fn weight(&self, phase: &Phase) -> (u32, Noted) {
        let key = key(phase.function.wrapping_sub(self.base), phase.id);
        self.times.get(key).unwrap_or_else(|| (guess(phase.id), Noted { asked: true, built: true }))
    }

    /// The ring's head made the task to take now, with fewer than `most`
    /// tasks ahead of their turn; `pass_due` is asked only if one may be
    /// moved. What the thread takes next is counted as being recorded until
    /// [`Order::done`].
    ///
    /// # Safety
    /// The ring's lock is held by the thread that takes the head next, and
    /// [`Places`] names the title's ring.
    unsafe fn choose(&self, most: u32, pass_due: impl FnOnce() -> bool) -> Taken {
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
            let look = if self.ahead.load(Ordering::Relaxed) < most { count } else { 1 };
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
                let Some(phase) = p.phase(task) else { break };
                let (us, noted) = self.weight(&phase);
                (tasks[n], queue[n]) = (task, Queued { number, ready: phase.ready, us, asks: noted.asked, builds: noted.built });
                n += 1;
            }
            let under_way = |c: &AtomicU32| c.load(Ordering::Relaxed) != 0;
            let Pick { at, left } = if n > 1 {
                pick(&queue[..n], Now { pass_due: pass_due(), asking: under_way(&self.asking), building: under_way(&self.building) })
            } else {
                Pick::default()
            };
            if at > 0 {
                // The rest keep their order.
                for k in (1..=at).rev() {
                    place(k).write(tasks[k - 1]);
                }
                place(0).write(tasks[at]);
                self.ahead.fetch_add(1, Ordering::Relaxed);
                self.counts[usize::from(!queue[0].ready)].fetch_add(1, Ordering::Relaxed);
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

struct Live {
    order: Order,
    /// The functions the two replaced calls named.
    lock: usize,
    exec: usize,
    /// Tasks ahead of their turn at most (0: the order is the title's).
    most: u32,
    /// The transient pages left for tasks that are not among the oldest.
    reserve: *const u32,
    /// The fewest pages left when a task was moved, since the last line.
    fewest_pages: AtomicU32,
}

// SAFETY: `reserve` is a word of the title's image, read only.
unsafe impl Send for Live {}
// SAFETY: as above.
unsafe impl Sync for Live {}

static LIVE: OnceLock<Live> = OnceLock::new();

thread_local! {
    /// What this thread took and has not begun.
    static TAKEN: Cell<Taken> = const { Cell::new(Taken { ahead: false, asks: false, builds: false }) };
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
    let taken = unsafe { live.order.choose(live.most, leonida_gpu::phaseorder::pass_due) };
    if taken.ahead {
        // SAFETY: a word of the title's image.
        live.fewest_pages.fetch_min(unsafe { live.reserve.read_volatile() }, Ordering::Relaxed);
    }
    TAKEN.set(taken);
    locked
}

/// In place of the recording threads' call that records a task: the same
/// call, timed, its place in the order told to the layer.
extern "system" fn exec(task: usize, context: usize, compute: usize) -> u64 {
    let Some(live) = LIVE.get() else { std::process::abort() };
    let order = &live.order;
    // SAFETY: the function the title's call named.
    let original: extern "system" fn(usize, usize, usize) -> u64 = unsafe { std::mem::transmute(live.exec) };
    let _running = order.until_done(TAKEN.take());
    // SAFETY: the title's task, which it is about to read.
    let (number, phase) = unsafe { (order.places.number(task), order.places.phase(task)) };
    let key = phase.map(|p| key(p.function.wrapping_sub(order.base), p.id));
    let recording = leonida_gpu::phaseorder::recording(number);
    let began = Instant::now();
    let result = original(task, context, compute);
    let us = began.elapsed().as_micros().min(u128::from(MOST_US)) as u32;
    if let Some(key) = key {
        order.times.add(key, us, recording.noted());
    }
    result
}

/// The render thread begins a frame's render phases.
pub(super) fn run_started() {
    let Some(live) = LIVE.get() else { return };
    live.order.frame.fetch_add(1, Ordering::Relaxed);
    leonida_gpu::phaseorder::run_started();
    live.report();
}

impl Live {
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
        let [ahead, past, left] = self.order.counts.each_ref().map(|c| per_frame(c.swap(0, Ordering::Relaxed)));
        let pages = self.fewest_pages.swap(u32::MAX, Ordering::Relaxed);
        tracing::info!(
            "long phases first, per frame over {frames:.0} frames: {:.2} started ahead of their turn ({ahead:.2} before a shorter \
             one, {past:.2} past one still waiting), {left:.2} times one was left for the view heap's buffer pass, that pass \
             taken again {:.2} times; fewest transient pages left for a task started ahead: {}",
            ahead + past,
            per_frame(leonida_gpu::phaseorder::taken_again()),
            if pages == u32::MAX { "none was".to_string() } else { pages.to_string() },
        );
    }
}

/// Replaces the recording threads' two calls, when asked, in the image at
/// `base` where `threads` of them run. Before the title runs, and with
/// `frame_run_render_phases` detoured ([`run_started`]).
pub(super) fn install(s: &Subrender, base: usize, threads: usize) {
    let few = few(std::env::var("LEONIDA_PHASES_LONG_FIRST").ok().as_deref());
    if few == 0 {
        return;
    }
    let q = &s.phase_queue;
    let named = |site: &leonida_game::mips::CallSite| {
        let rel = i32::from_le_bytes([site.bytes[1], site.bytes[2], site.bytes[3], site.bytes[4]]);
        (base + site.rva + 5).wrapping_add_signed(rel as isize)
    };
    let live = |most: usize| Live {
        order: Order::new(Places::of(q, base), base),
        lock: named(&q.lock_to_take),
        exec: named(&q.exec),
        most: most as u32,
        reserve: (base + q.reserve) as *const u32,
        fewest_pages: AtomicU32::new(u32::MAX),
    };
    let most = most_ahead(few, threads);
    // Both calls are looked at before one is replaced: a task moved and not
    // counted when done would be ahead of its turn for good.
    // SAFETY: the table is for this exact image (its hash), mapped at `base`.
    let there = |site: &leonida_game::mips::CallSite| unsafe {
        std::slice::from_raw_parts((base + site.rva) as *const u8, 5) == site.bytes
    };
    if !there(&q.exec) || !there(&q.lock_to_take) {
        tracing::warn!("long phases first: the recording threads' calls are not this build's; the title's order stays");
        return;
    }
    if LIVE.set(live(most)).is_err() {
        return;
    }
    // SAFETY: as above; `call_site` compares the bytes again, and no title
    // code runs yet.
    unsafe {
        if let Err(e) = leonida_loader::call_site(base + q.exec.rva, &q.exec.bytes, exec as *const () as usize) {
            tracing::warn!("long phases first: the call that records a task not replaced: {e}; the title's order stays");
            return;
        }
        if let Err(e) = leonida_loader::call_site(base + q.lock_to_take.rva, &q.lock_to_take.bytes, lock_and_choose as *const () as usize)
        {
            tracing::warn!("long phases first: the lock before a task is taken not replaced: {e}; the title's order stays");
            return;
        }
    }
    tracing::info!(threads, "long phases first: on, at most {most} ahead of their turn at once (LEONIDA_PHASES_LONG_FIRST={few})");
}

#[cfg(test)]
mod tests;
