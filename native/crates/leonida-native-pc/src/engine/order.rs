//! Which of a frame's recording jobs the engine's threads take first.
//!
//! The render thread cuts a frame into fifty to ninety jobs, a stretch of its draws and dispatches each, and puts them into a ring in the frame's order; the
//! recording threads take the oldest there is. On the console recording is cheap and no job stands out. On a PC one does: in the city (583 frames of a
//! drive on a Ryzen 7 7800X3D, 54 ms of recording a frame on eight threads) the lighting's took 9.6 ms. It stands so far back in the ring that it was
//! begun 3.9 ms after the first one, and in 572 of those frames it was the last one done, after 13.9 ms, while the other threads had nothing left.
//!
//! So a thread that comes for a job gets the longest one that waits, if the others would hardly be done with the rest before it ([`choice`]). All the
//! others keep the frame's order, in which the card runs their lists. For the jobs of those frames that comes to 10.0 ms, and 9.6 would be the least.
//!
//! Some jobs cannot begin at once: all are queued together, and the thread stands in such a one until the engine knows what is seen of it. Taken too
//! early it is done no sooner, and its thread is missing for the others. So none is taken ahead of its turn before it can begin ([`ready_at`]). That and
//! how long a job takes is measured whenever one is recorded, so the choice follows the place, the settings and the PC.
//!
//! The engine hands the memory for commands out in the jobs' order: the first one that is not done can always go on, one far behind it waits until those
//! before it are done. Were every thread in a job it took ahead of its turn, the first one could wait in the ring for them, and they for it. So half of
//! the threads keep the order.
//!
//! What keeps a job from going ahead, as in the usual engine (`apps/leonida/src/subrender/longfirst.rs`):
//!
//! * *What it waits for.* A job may name a semaphore that a job of the engine's releases. Its word says whether it was; nothing has to be learnt.
//! * *The memory for commands.* The oldest jobs have shares of its pages, a younger one only what is kept for all. With little of that left none goes ahead.
//! * *Structures for rays.* A structure of instances is recorded from what is known to be built by then (`render/rays.rs`): a job that ever built any does
//!   not go ahead of an earlier one that did, whether that waits or is being recorded.
//! * *The distance.* None goes ahead of one that is [`REACH`] or more places older (`LEONIDA_NATIVE_JOB_REACH`: another number of places).
//! * *The longest of all has a place of its own*: it may go ahead with half of the threads ahead already, as long as two keep the order.
//!
//! `LEONIDA_NATIVE_JOB_RULES=0` has none of these five, and learns when a job can begin ([`ready_at`]).
//!
//! `LEONIDA_NATIVE_JOB_FILL=1` (off: nobody has measured it in play): a thread that would stand in the oldest job, because what that waits for is not there,
//! takes the first one behind it that can begin, however short ([`past`]). It counts as one that went ahead, so the other half of the threads still keeps
//! the order, and one of them stands there as before. The later ones run beside a job that waits either way; here a thread more is at work meanwhile.
//! (origin: NOTICE.md)
//!
//! The engine wakes its recording threads with the first job it queues, and they find only what is queued by then. With `LEONIDA_NATIVE_PHASES_WAKE_LATE`
//! (on, `0`: as the engine has it) they are woken when all of them are: the usual engine's `wakes.rs`, as it stands there ([`crate::classic`]).
//!
//! Whoever records a job goes before the engine's other threads as long as it does ([`raise`]): the engine's workers stand above its recording
//! threads, and pushed the lighting's off its processor twelve times a frame. A short job is raised as well, for the card gets its list no sooner than
//! those before it, but no further than to the rank the engine's workers ask for. With twelve processors or fewer those stand one lower than they ask
//! (`system/threads.rs`), so whoever records any job stands above them; with more a short job is level with them and only a long one above. (origin:
//! NOTICE.md; `LEONIDA_NATIVE_JOB_SHORT_RAISED=0`: only the long ones.)
//!
//! `LEONIDA_NATIVE_JOB_ORDER=0` leaves all of it as the engine has it. What was measured is in the log either way.
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use leonida_game::subrender::PhaseQueue;
use leonida_native_game::hooks::{Hooks, PhaseRing};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY, THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_TIME_CRITICAL,
};

/// The engine numbers its kinds of jobs; there are fewer than so many. And no more than so many wait at once.
const KINDS: usize = 256;
const MOST: usize = 128;

/// The least a job has to take to go ahead of its turn (microseconds): a shorter one cannot hold the frame up by much, wherever it stands.
const LONG: u32 = 3_000;
/// The places a job goes ahead of at the most, where nobody says otherwise ([`reach`]): more than a frame was seen to have. (It was 60 when no frame had
/// more than 61 jobs. At the wheel one has 76 to 88 now, and 40 to 100 times a frame a long job that could begin was held back for it.)
const REACH: u32 = 120;
/// A kind that was not recorded for so many frames is not the longest of all.
const GONE: u32 = 8;
/// No kind of job.
const NO_KIND: u32 = u32::MAX;

/// What is known of a kind of job, in microseconds; moments are counted from when the frame's first job was queued.
#[derive(Default)]
struct Kind {
    /// How long it takes to record, on average (nought: none was recorded yet).
    takes: AtomicU32,
    /// When a thread took it last, and from when on it can begin.
    taken: AtomicU32,
    ready: AtomicU32,
    /// When it begins, on average: for the log.
    begins: AtomicU32,
    /// It built structures for rays once; and the frame it was recorded in last.
    builds: AtomicBool,
    frame: AtomicU32,
}

/// A job a thread took out of the ring.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Took {
    kind: usize,
    /// Others were before it.
    ahead: bool,
    /// It is one that builds structures for rays.
    builds: bool,
}

thread_local! {
    /// The job this thread is about to record.
    static TOOK: Cell<Option<Took>> = const { Cell::new(None) };
    /// What this thread records has built structures for rays.
    static BUILDS: Cell<bool> = const { Cell::new(false) };
    /// The last job it began ([`recorded`]).
    static RECORDS: Cell<Option<(usize, u32)>> = const { Cell::new(None) };
}

/// The job the calling thread records or was the last to: its kind (`names` of the build's render phases), and how many the thread had begun with it. None before the
/// first, and never on a thread that takes none.
pub(crate) fn recorded() -> Option<(usize, u32)> {
    RECORDS.get()
}

/// The calling thread records the building of structures for rays.
pub(crate) fn builds() {
    BUILDS.set(true);
}

/// How a job went ahead, or why it stayed where it was: what is counted ([`State::counts`]).
#[derive(Clone, Copy)]
enum What {
    Ahead,
    OwnPlace,
    FewPages,
    Builds,
    Far,
}

/// The frames since the last line in the log.
struct Tally {
    frames: u32,
    jobs: u64,
    /// How many were done within each tenth of a millisecond.
    done: [u32; 600],
    /// Until the next frame's first job was queued, all together (microseconds).
    rest: u64,
    /// How often each kind was the last one done.
    last: [u32; KINDS],
}

impl Tally {
    const NONE: Tally = Tally { frames: 0, jobs: 0, done: [0; 600], rest: 0, last: [0; KINDS] };

    /// So many of a hundred frames were done after so many milliseconds.
    fn within(&self, of_hundred: u32) -> f32 {
        let wanted = (self.frames * of_hundred).div_ceil(100);
        let mut seen = 0;
        let at = self.done.iter().position(|n| {
            seen += n;
            seen >= wanted
        });
        at.unwrap_or(self.done.len()) as f32 / 10.0
    }
}

struct State {
    ring: &'static PhaseRing,
    /// Where a phase's record has its number.
    phase_id: usize,
    names: &'static [(u32, &'static str)],
    /// The engine's function that locks the ring, and its count of recording threads.
    lock: usize,
    threads: usize,
    /// Whether anything is changed.
    on: bool,
    kinds: [Kind; KINDS],
    since: Instant,
    /// The frame under way: when its first job was queued (microseconds after `since`), how many there are, and which was done last, and when: that times
    /// 256, and its kind.
    began: AtomicU64,
    jobs: AtomicU32,
    last: AtomicU32,
    /// How many threads are in a job they took ahead of its turn.
    ahead: AtomicU32,
    /// The usual engine's rules, if they count, and what they need.
    rules: Option<Rules>,
    /// See [`fills`].
    fills: bool,
    /// How many jobs that build structures for rays are being recorded; the frames so far; the longest kind of all until it is taken ([`NO_KIND`]).
    building: AtomicU32,
    frame: AtomicU32,
    awaited: AtomicU32,
    /// By [`What`], since the last line.
    counts: [AtomicU64; 5],
    tally: Mutex<Tally>,
}

/// Where the engine has what the rules go by.
struct Rules {
    queue: &'static PhaseQueue,
    /// Its records of jobs; the pages for commands kept for all, and those there are.
    jobs: usize,
    reserve: usize,
    pages: usize,
}

impl Rules {
    fn of(queue: &'static PhaseQueue, base: usize) -> Rules {
        Rules { queue, jobs: base + queue.tasks, reserve: base + queue.reserve, pages: base + queue.pages }
    }

    fn is_job(&self, job: usize) -> bool {
        job.checked_sub(self.jobs).is_some_and(|at| at % self.queue.task_size == 0 && at / self.queue.task_size < MOST)
    }

    /// A job's place among the frame's, and whether what it waits for is there.
    ///
    /// # Safety
    /// A job that waits in the ring.
    unsafe fn look(&self, job: usize) -> (u32, bool) {
        let q = self.queue;
        // SAFETY: by contract; a phase's record stays as long as the engine's list of them, and its semaphore with it.
        unsafe {
            let number = ((job + q.number_at) as *const u32).read();
            let phase = ((job + q.phase_at) as *const usize).read();
            let waits = if phase == 0 { 0 } else { ((phase + q.waits_at) as *const usize).read() };
            // (Below nought: it was released, and nobody took that yet.)
            (number, waits == 0 || (*(waits as *const AtomicI32)).load(Acquire) < 0)
        }
    }

    /// Whether too few pages are left for all: a third of what the engine keeps for that at a frame's start, eight at the most.
    fn few_pages(&self) -> bool {
        // SAFETY: words of the engine's.
        let [left, all] = [self.reserve, self.pages].map(|at| unsafe { (at as *const u32).read_volatile() });
        left < few(all)
    }
}

/// With `pages` in all (nought: the engine has not made them yet), so many must be left.
fn few(pages: u32) -> u32 {
    if pages == 0 { 8 } else { (pages.saturating_sub(4) / 5 / 3).min(8) }
}

static STATE: OnceLock<State> = OnceLock::new();
/// The engine's functions these stand in for.
static RECORD: AtomicUsize = AtomicUsize::new(0);
static MADE: AtomicUsize = AtomicUsize::new(0);

/// A job that waits.
#[derive(Clone, Copy, Debug, Default)]
struct Waits {
    takes: u32,
    ready: bool,
    builds: bool,
}

/// Which jobs may go ahead of their turn now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum May {
    None,
    /// Only the longest of all.
    Longest,
    Any,
}

/// The same with `ahead` of `threads` in one already: half of them, and the longest of all (`awaited`: it is known, and nobody has it yet) as long as two
/// keep the order. Where the threads are few the others leave it its place.
fn may(ahead: u32, threads: u32, awaited: bool) -> May {
    let (half, all) = (threads / 2, threads.saturating_sub(2));
    let others = if awaited && all > 0 { half.min(all - 1) } else { half };
    if ahead < others {
        May::Any
    } else if awaited && ahead < all {
        May::Longest
    } else {
        May::None
    }
}

/// Those that may not go ahead of an earlier one, for both build structures for rays (`building`: one is being recorded). How many there were of them that
/// would have been long enough.
fn behind_builders(waits: &mut [Waits], building: bool) -> u64 {
    let mut before = building;
    let mut held = 0;
    for (k, w) in waits.iter_mut().enumerate() {
        if k > 0 && w.builds && before && w.ready {
            w.ready = false;
            held += u64::from(w.takes >= LONG);
        }
        before |= w.builds;
    }
    held
}

/// Which of the jobs that wait (the oldest first) one of `threads` threads is to record now: the oldest, unless there is one that can begin and takes at
/// least [`LONG`], and at least half as long as the rest would keep the others busy. (How long a job takes has in it what its thread stood, so the rest
/// looks longer than it is, and what begins just in time ends the frame.) The longest of those, if there are several.
fn choice(waits: &[Waits], threads: u32) -> usize {
    let all: u64 = waits.iter().map(|w| u64::from(w.takes)).sum();
    let others = 2 * u64::from(threads.max(2) - 1);
    let mut chosen = (0, LONG - 1);
    for (k, w) in waits.iter().enumerate() {
        if w.ready && w.takes > chosen.1 && u64::from(w.takes) * others >= all - u64::from(w.takes) {
            chosen = (k, w.takes);
        }
    }
    chosen.0
}

/// The first job that can begin where the oldest cannot; the oldest if it can, or if none can.
fn past(waits: &[Waits]) -> usize {
    waits.iter().position(|w| w.ready).unwrap_or(0)
}

/// Whether nobody is to stand in a job that waits while there is another ([`past`]).
fn fills() -> bool {
    std::env::var("LEONIDA_NATIVE_JOB_FILL").is_ok_and(|v| ["1", "on", "true", "yes"].contains(&v.trim().to_ascii_lowercase().as_str()))
}

/// From when on a job can begin, after one that was thought to at `before` was taken at `taken` and began at `began`. If its thread stood in between it could
/// not sooner. One that began at once may have been ready for longer: a little earlier is tried the next time.
fn ready_at(before: u32, taken: u32, began: u32) -> u32 {
    const STOOD: u32 = 300;
    if began > taken.saturating_add(STOOD) {
        if before == 0 { began } else { before - before / 4 + began / 4 }
    } else {
        let at = before.min(began);
        at - at.div_ceil(64)
    }
}

/// The places a job goes ahead of at the most: what `LEONIDA_NATIVE_JOB_REACH` says, else [`REACH`].
fn reach() -> u32 {
    static PLACES: OnceLock<u32> = OnceLock::new();
    *PLACES.get_or_init(|| reach_of(std::env::var("LEONIDA_NATIVE_JOB_REACH").ok().as_deref()))
}

/// [`reach`] with the variable saying `asked`.
fn reach_of(asked: Option<&str>) -> u32 {
    asked.and_then(|v| v.trim().parse().ok()).filter(|n| (1..=MOST as u32).contains(n)).unwrap_or(REACH)
}

/// The average `before` (nought: there is none) with another reading: an eighth of it, and one far longer than usual counts as four times that.
fn average(before: u32, now: u32) -> u32 {
    if before == 0 {
        return now;
    }
    let now = now.min(before.saturating_mul(4).max(1_000));
    (before - before / 8).saturating_add(now / 8)
}

/// Puts one of the pointers a ring of `len` at `slots` holds behind `read`, the one last taken, in front of the others there, which keep their order.
///
/// # Safety
/// `slots` points to `len` pointers that nobody else touches now, and `read` and `chosen` are below `len`.
unsafe fn put_first(slots: *mut usize, len: usize, read: usize, chosen: usize) {
    // SAFETY (all of it): below `len`, by contract.
    let at = |k: usize| unsafe { slots.add((read + 1 + k) % len) };
    unsafe {
        let job = at(chosen).read();
        for k in (0..chosen).rev() {
            at(k + 1).write(at(k).read());
        }
        at(0).write(job);
    }
}

/// The rank of a thread that goes before the engine's. (Where there are few processors the driver's own threads need one too, and the engine's stand lower.)
pub(crate) fn above_the_rest() -> THREAD_PRIORITY {
    static RANK: OnceLock<THREAD_PRIORITY> = OnceLock::new();
    *RANK.get_or_init(|| if std::thread::available_parallelism().map_or(1, |n| n.get()) > 12 { THREAD_PRIORITY_TIME_CRITICAL } else { THREAD_PRIORITY_HIGHEST })
}

/// Whether who records a short job is raised too.
fn short_too() -> bool {
    crate::render::ab::ab_on!("LEONIDA_NATIVE_JOB_SHORT_RAISED")
}

/// The calling thread is raised from now on: above the engine's workers for a `long` job, for a short one to the rank they ask for. What it was before, if it
/// has to be put back.
fn raise(long: bool) -> Option<i32> {
    let rank = if long { above_the_rest() } else { THREAD_PRIORITY_HIGHEST };
    // SAFETY: the calling thread's own.
    unsafe {
        let me = GetCurrentThread();
        let own = GetThreadPriority(me);
        ((-15..rank.0).contains(&own) && SetThreadPriority(me, rank).is_ok()).then_some(own)
    }
}

impl State {
    fn new(ring: &'static PhaseRing, names: &'static [(u32, &'static str)], lock: usize, threads: usize, on: bool, rules: Option<Rules>) -> State {
        State {
            ring,
            phase_id: 0,
            names,
            lock,
            threads,
            on,
            kinds: [const {
                Kind {
                    takes: AtomicU32::new(0),
                    taken: AtomicU32::new(0),
                    ready: AtomicU32::new(0),
                    begins: AtomicU32::new(0),
                    builds: AtomicBool::new(false),
                    frame: AtomicU32::new(0),
                }
            }; KINDS],
            since: Instant::now(),
            began: AtomicU64::new(0),
            jobs: AtomicU32::new(0),
            last: AtomicU32::new(0),
            ahead: AtomicU32::new(0),
            rules,
            fills: fills(),
            building: AtomicU32::new(0),
            frame: AtomicU32::new(0),
            awaited: AtomicU32::new(NO_KIND),
            counts: [const { AtomicU64::new(0) }; 5],
            tally: Mutex::new(Tally::NONE),
        }
    }

    fn clock(&self) -> u64 {
        self.since.elapsed().as_micros() as u64
    }

    /// Microseconds since the frame's first job was queued.
    fn now(&self) -> u32 {
        u32::try_from(self.clock().saturating_sub(self.began.load(Relaxed))).unwrap_or(u32::MAX)
    }

    fn count(&self, what: What, n: u64) {
        if n != 0 {
            self.counts[what as usize].fetch_add(n, Relaxed);
        }
    }

    /// The longest kind of all that the last frames had.
    fn longest(&self, frame: u32) -> u32 {
        let there = |k: &Kind| frame.wrapping_sub(k.frame.load(Relaxed)) <= GONE;
        let all = self.kinds.iter().enumerate().filter(|(_, k)| there(k)).map(|(n, k)| (k.takes.load(Relaxed), n as u32));
        all.max().filter(|&(takes, _)| takes >= LONG).map_or(NO_KIND, |(_, n)| n)
    }

    /// The first job of another frame is queued: all of the one before are done.
    fn begins(&self) {
        let frame = self.frame.fetch_add(1, Relaxed) + 1;
        if self.rules.is_some() {
            self.awaited.store(self.longest(frame), Relaxed);
        }
        let now = self.clock();
        let (before, last, jobs) = (self.began.swap(now, Relaxed), self.last.swap(0, Relaxed), self.jobs.swap(0, Relaxed));
        let done = last / 256;
        // (Not what lies between two worlds.)
        if done == 0 || now - before > 1_000_000 {
            return;
        }
        let mut t = self.tally.lock().unwrap_or_else(PoisonError::into_inner);
        t.frames += 1;
        t.jobs += u64::from(jobs);
        let slot = (done as usize / 100).min(t.done.len() - 1);
        t.done[slot] += 1;
        t.rest += (now - before).saturating_sub(u64::from(done));
        t.last[last as usize % 256] += 1;
    }

    /// A thread has locked the ring at `ring` to take a job: puts the one it is to take in front. That one, unless there is none.
    ///
    /// # Safety
    /// The engine's ring, locked by the calling thread, and its jobs.
    unsafe fn take(&self, ring: usize) -> Option<Took> {
        let r = self.ring;
        let now = self.now();
        // SAFETY (all of it): by contract. A job is a record that stays, with its kind's number in it.
        unsafe {
            let count = ((ring + r.count_at) as *const u32).read_volatile() as usize;
            let read = ((ring + r.read_at) as *const u32).read_volatile() as usize;
            if !(1..=r.len).contains(&count) || read >= r.len {
                return None;
            }
            let slots = (ring - r.slots_before) as *mut usize;
            let job = |k: usize| slots.add((read + 1 + k) % r.len).read();
            let kind = |job: usize| ((job + r.task_id) as *const u32).read() as usize;
            let threads = (self.threads as *const u32).read_volatile();
            let ahead = self.ahead.load(Relaxed);
            let awaited = self.awaited.load(Relaxed);
            let may = match &self.rules {
                _ if !self.on => May::None,
                Some(_) => may(ahead, threads, awaited != NO_KIND),
                None if ahead < threads / 2 => May::Any,
                None => May::None,
            };
            // Up to the first that is none: behind a frame's jobs there is one for each thread, which sends it to sleep until the next frame.
            let mut waits = [Waits::default(); MOST];
            let mut n = 0;
            let (mut first, mut before, mut far) = (0, None, 0);
            while n < count.min(MOST) && job(n) != 0 {
                let is = kind(job(n));
                if let Some(k) = self.kinds.get(is) {
                    waits[n] = Waits { takes: k.takes.load(Relaxed), ready: k.ready.load(Relaxed) <= now, builds: k.builds.load(Relaxed) };
                }
                if let Some(rules) = &self.rules {
                    let known = rules.is_job(job(n)).then(|| rules.look(job(n)));
                    let Some((number, ready)) = known.filter(|&(number, _)| before.is_none_or(|before| number > before)) else {
                        // (Not the ring this is written for: the engine's order.)
                        n = 1;
                        break;
                    };
                    before = Some(number);
                    if n == 0 {
                        first = number;
                    }
                    let w = &mut waits[n];
                    w.ready = ready;
                    if number - first >= reach() {
                        far += u64::from(w.ready && w.takes >= LONG);
                        w.ready = false;
                    }
                    // (Another stays where it is, and still keeps the others busy.)
                    w.ready &= may != May::Longest || is as u32 == awaited;
                    w.ready &= super::async_kept::may_go_ahead(is as u32);
                }
                n += 1;
            }
            if n == 0 {
                return None;
            }
            let mut chosen = 0;
            if may != May::None {
                if self.rules.is_some() {
                    self.count(What::Builds, behind_builders(&mut waits[..n], self.building.load(Relaxed) != 0));
                    self.count(What::Far, far);
                }
                chosen = choice(&waits[..n], threads);
                // (Whether the oldest can begin is only known by the rules; with half of the threads ahead the others stand in it.)
                if chosen == 0 && self.fills && self.rules.is_some() && may == May::Any {
                    chosen = past(&waits[..n]);
                }
                if chosen > 0 && self.rules.as_ref().is_some_and(Rules::few_pages) {
                    self.count(What::FewPages, 1);
                    chosen = 0;
                }
            }
            if chosen > 0 {
                put_first(slots, r.len, read, chosen);
                self.ahead.fetch_add(1, Relaxed);
                self.count(if may == May::Longest { What::OwnPlace } else { What::Ahead }, 1);
            }
            super::phases::takes(job(0));
            super::round::takes(job(0));
            let kind = kind(job(0));
            super::async_kept::taken(kind as u32, chosen > 0);
            let its = self.kinds.get(kind)?;
            its.taken.store(now, Relaxed);
            if kind as u32 == awaited {
                self.awaited.store(NO_KIND, Relaxed);
            }
            let builds = its.builds.load(Relaxed);
            self.building.fetch_add(u32::from(builds), Relaxed);
            Some(Took { kind, ahead: chosen > 0, builds })
        }
    }

    /// `job` was queued, as the frame's `index`th.
    ///
    /// # Safety
    /// A job the engine has filled in.
    unsafe fn queued(&self, job: usize, index: u32) {
        if index == 0 {
            self.begins();
        }
        self.jobs.fetch_add(1, Relaxed);
        // SAFETY: by contract.
        let kind = || unsafe { ((job + self.ring.task_id) as *const u32).read() };
        if super::round::on() {
            super::round::queues(job, kind(), index);
        }
        if super::phases::on() {
            super::phases::queues(job, kind(), index);
        }
    }

    /// A phase that was in no ring is run by `f`.
    ///
    /// # Safety
    /// `phase` is one of the engine's records of them.
    unsafe fn runs<T>(&self, phase: usize, f: impl FnOnce() -> T) -> T {
        // SAFETY: by contract: its number is in it.
        super::round::own(unsafe { ((phase + self.phase_id) as *const u32).read() }, f)
    }

    /// The job a thread took is recorded now, by `f`.
    fn record<T>(&self, took: Took, f: impl FnOnce() -> T) -> T {
        let kind = &self.kinds[took.kind];
        let began = self.now();
        kind.ready.store(ready_at(kind.ready.load(Relaxed), kind.taken.load(Relaxed), began), Relaxed);
        kind.begins.store(average(kind.begins.load(Relaxed), began.max(1)), Relaxed);
        let long = kind.takes.load(Relaxed) >= LONG;
        let own = if self.on && (long || short_too()) { raise(long) } else { None };
        let noted = crate::render::noted::job(took.kind);
        BUILDS.set(false);
        RECORDS.set(Some((took.kind, RECORDS.get().map_or(1, |(_, n)| n.wrapping_add(1)))));
        let answer = super::longest::records(took.kind, Duration::from_micros(began.into()), || super::round::records(|| super::phases::records(f)));
        if let Some(own) = own {
            // SAFETY: the calling thread's own.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY(own)) };
        }
        let ended = self.now();
        // (The frame waits for the last list of one whose lists another thread does the driver's part of.)
        let takes = ended.saturating_sub(began).max(1);
        let takes = noted.map_or(takes, |job| job.counts_as(takes));
        // (Two threads with jobs of the same kind may lose one of two readings: it is an average of many.)
        kind.takes.store(average(kind.takes.load(Relaxed), takes), Relaxed);
        kind.frame.store(self.frame.load(Relaxed), Relaxed);
        if BUILDS.take() {
            kind.builds.store(true, Relaxed);
        }
        self.last.fetch_max(ended.min(u32::MAX / 256) * 256 + took.kind as u32, Relaxed);
        if took.ahead {
            self.ahead.fetch_sub(1, Relaxed);
        }
        if took.builds {
            self.building.fetch_sub(1, Relaxed);
        }
        answer
    }

    fn name(&self, kind: usize) -> String {
        self.names.iter().find(|(id, _)| *id as usize == kind).map_or_else(|| format!("job {kind}"), |(_, name)| name.to_string())
    }

    fn line(&self) -> Option<String> {
        let t = std::mem::replace(&mut *self.tally.lock().unwrap_or_else(PoisonError::into_inner), Tally::NONE);
        if t.frames == 0 {
            return None;
        }
        let counts = self.counts.each_ref().map(|n| n.swap(0, Relaxed) as f64 / f64::from(t.frames));
        let mut last: Vec<_> = t.last.iter().enumerate().filter(|(_, n)| **n > 0).collect();
        last.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
        let last: Vec<_> = last.iter().take(4).map(|(k, n)| format!("{} {:.0} %", self.name(*k), f64::from(**n) * 100.0 / f64::from(t.frames))).collect();
        let ms = |us: &AtomicU32| f64::from(us.load(Relaxed)) / 1000.0;
        let mut long: Vec<_> = self.kinds.iter().enumerate().collect();
        long.sort_by_key(|(_, k)| std::cmp::Reverse(k.takes.load(Relaxed)));
        let long: Vec<_> = long.iter().take(6).map(|(n, k)| format!("{} {:.1} ms from {:.1}", self.name(*n), ms(&k.takes), ms(&k.begins))).collect();
        Some(format!(
            "recording{}: {} frames of {:.0} jobs; all done {:.1} ms after the first was queued (half of the frames; 9 of 10 {:.1}, 99 of 100 {:.1}), and {:.1} ms until the \
             next frame's; last done: {}; the longest: {}; in a frame {:.2} went ahead of their turn, and {:.2} the longest of all at its own place; kept from it: {:.2} for \
             want of pages, {:.2} behind another that builds structures, {:.2} too far back",
            if self.on { "" } else { " in the engine's order" },
            t.frames,
            t.jobs as f64 / f64::from(t.frames),
            t.within(50),
            t.within(90),
            t.within(99),
            t.rest as f64 / 1000.0 / f64::from(t.frames),
            last.join(", "),
            long.join(", "),
            counts[What::Ahead as usize],
            counts[What::OwnPlace as usize],
            counts[What::FewPages as usize],
            counts[What::Builds as usize],
            counts[What::Far as usize],
        ))
    }
}

/// How the recording of the frames since the last time went, for the log.
pub(crate) fn line() -> Option<String> {
    STATE.get()?.line()
}

/// What a kind of job is called.
pub(crate) fn name(kind: usize) -> String {
    STATE.get().map_or_else(|| format!("job {kind}"), |s| s.name(kind))
}

/// In place of the engine's `(job, record, number, index, count)`: a job is about to be queued, as the frame's `index`th.
extern "system" fn made(job: usize, record: usize, number: u32, index: u32, count: u32) {
    // SAFETY: the function this stands in for, with its arguments.
    unsafe { std::mem::transmute::<usize, extern "system" fn(usize, usize, u32, u32, u32)>(MADE.load(Acquire))(job, record, number, index, count) };
    if let Some(s) = STATE.get() {
        if index == 0 {
            super::object_room::look();
        }
        // SAFETY: the job the engine has just filled in.
        unsafe { s.queued(job, index) };
    }
}

/// In place of the call a recording thread locks the ring with to take a job.
extern "system" fn lock_to_take(ring: usize) -> usize {
    let s = STATE.get().expect("there before the engine runs");
    // SAFETY: the function the call was to, with its argument.
    let answer = unsafe { std::mem::transmute::<usize, extern "system" fn(usize) -> usize>(s.lock)(ring) };
    // SAFETY: the engine's ring, locked now.
    TOOK.set(unsafe { s.take(ring) });
    answer
}

/// In place of the engine's call of a job.
extern "system" fn record(what: usize) -> u64 {
    // SAFETY: the function this stands in for, with its argument.
    let engines = || unsafe { std::mem::transmute::<usize, extern "system" fn(usize) -> u64>(RECORD.load(Acquire))(what) };
    // (The render thread has some of its own, which never were in the ring.)
    match (STATE.get(), TOOK.take()) {
        (Some(s), Some(took)) => s.record(took, engines),
        // SAFETY: the phase's record.
        (Some(s), None) => unsafe { s.runs(what, engines) },
        _ => engines(),
    }
}

/// Whether the recording threads are to be woken once all of a frame's jobs are queued: for [`crate::classic::wakes`], which has to hear of the end of
/// each frame's phases. [`super::threads`] tells it, if there are more threads than the engine came with. (The tests have none of those, and look
/// whether all of it finds its places.)
pub(crate) fn wakes_late() -> bool {
    super::enabled("LEONIDA_NATIVE_PHASES_WAKE_LATE") && (super::threads::recording() > super::threads::BUILT || cfg!(test))
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize, hooks: &'static Hooks) -> Result<(), String> {
    const WHAT: &str = "the recording jobs' order";
    let phases = super::known(hooks.render_phases.as_ref(), WHAT)?;
    let ring = &phases.ring;
    let on = std::env::var("LEONIDA_NATIVE_JOB_ORDER").map_or(true, |v| v.trim() != "0");
    let to = i32::from_le_bytes(ring.take.bytes[1..].try_into().expect("four bytes"));
    let lock = (base + ring.take.rva + 5).wrapping_add_signed(to as isize);
    let usual = super::known(leonida_game::hooks::hooks(crate::title::BUILD).and_then(|h| h.subrender), WHAT)?;
    let queue = &usual.phase_queue;
    let rules = (on && super::enabled("LEONIDA_NATIVE_JOB_RULES")).then(|| Rules::of(queue, base));
    let ruled = rules.is_some();
    let _ = STATE.set(State { phase_id: phases.id, ..State::new(ring, phases.names, lock, base + ring.threads, on, rules) });
    super::phases::begin(base + queue.tasks, queue.task_size, ring.task_id);
    super::round::begin(base, queue);
    // SAFETY (all of it): by contract; ours take and give what the engine's do.
    unsafe {
        super::before(base, &phases.invoke, record as *const () as usize, &RECORD, WHAT)?;
        super::before(base, &ring.task_init, made as *const () as usize, &MADE, WHAT)?;
        leonida_native_loader::call_site(base + ring.take.rva, &ring.take.bytes, lock_to_take as *const () as usize)
            .map_err(|e| format!("the engine: {WHAT} at +{:#x}: {e}", ring.take.rva))?;
    }
    // (Both want the call by which the render thread waits for a job: the first goes on through the second's.)
    let late = crate::classic::wakes::install(usual, base);
    if !late && (super::phases::on() || super::longest::on() || super::round::on()) {
        let wait = &queue.wakes.wait;
        // SAFETY: as above.
        let placed = unsafe { leonida_native_loader::call_site(base + wait.rva, &wait.bytes(), super::phases::waits_through(base + wait.target)) };
        // (Only words in the log hang on it.)
        if let Err(e) = placed {
            tracing::warn!("the engine: {WHAT} at +{:#x}: {e}; nobody says for which job the render thread slept", wait.rva);
        }
    }
    tracing::info!(
        "the engine: {}{}{}; its recording threads are woken {}",
        if on { "the longest recording jobs go first" } else { "its recording jobs keep their order" },
        if ruled { ", by the usual engine's rules" } else { "" },
        if ruled && fills() { ", and a thread goes past one that waits (LEONIDA_NATIVE_JOB_FILL)" } else { "" },
        if late { "when all are queued" } else { "with the first" }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(takes: &[u32]) -> Vec<Waits> {
        takes.iter().map(|&takes| Waits { takes, ready: true, builds: false }).collect()
    }

    /// Eight threads that each take their next job when they are done with one: when the last is done, and when the first dozen of the ring are. Each job:
    /// how long it takes, and from when on it can begin.
    fn frame(jobs: &[(u32, u32)], order: bool) -> (u32, u32) {
        let mut waits: Vec<_> = jobs.iter().copied().enumerate().collect();
        // Until when each is busy, and whether with a job taken ahead of its turn.
        let mut threads = [(0u32, false); 8];
        let mut first = 0;
        while !waits.is_empty() {
            let free = (0..8).min_by_key(|&i| threads[i].0).unwrap();
            let now = threads[free].0;
            threads[free].1 = false;
            let asked: Vec<_> = waits.iter().map(|&(_, (takes, from))| Waits { takes, ready: from <= now, builds: false }).collect();
            let k = if order && threads.iter().filter(|t| t.1).count() < 4 { choice(&asked, 8) } else { 0 };
            let (place, (takes, from)) = waits.remove(k);
            threads[free] = (now.max(from) + takes, k > 0);
            if place < 12 {
                first = first.max(threads[free].0);
            }
        }
        (threads.iter().map(|t| t.0).max().unwrap(), first)
    }

    /// Each job that went ahead has a track, those with a context for the compute queue one more, and whoever has the turn wants two: if there were fewer, all would stand.
    #[test]
    fn the_jobs_ahead_leave_what_the_one_whose_turn_it_is_wants() {
        use crate::engine::async_kept::{MOST_AHEAD, TRACKS};
        for threads in crate::engine::threads::BUILT as u32 + 1..=8 {
            let most = (0..).find(|&ahead| may(ahead, threads, true) == May::None).unwrap() as usize;
            assert!(most + MOST_AHEAD.min(most) + 2 <= TRACKS, "{threads} threads: {most} ahead");
        }
        assert!(MOST_AHEAD < crate::engine::threads::BUILT);
    }

    #[test]
    fn the_lighting_no_longer_ends_the_frame() {
        // The city as measured (tenths of a millisecond), in the ring's order: the lighting (98) and the water (65), which can begin after 2.7 ms.
        let city = [
            20, 7, 2, 7, 8, 16, 31, 5, 10, 36, 19, 14, 11, 7, 5, 29, 23, 3, 2, 5, 5, 5, 5, 27, 11, 4, 23, 16, 98, 11, 65, 22, 21, 14, 17, 5,
        ];
        let jobs: Vec<_> = city.iter().map(|&t| (t * 100, if t == 65 { 2_700 } else { 0 })).collect();
        let ((before, first_before), (after, first_after)) = (frame(&jobs, false), frame(&jobs, true));
        assert!(before >= 12_000, "{before}");
        assert!(after <= 10_300, "{after}: no longer than its longest job, or hardly");
        assert!(first_after <= first_before + 1_500, "what the card runs first is not much later: {first_after} and {first_before}");
    }

    #[test]
    fn the_longest_goes_first_and_the_rest_keep_their_order() {
        let mut waits = ready(&[1_600, 500, 5_200, 900, 11_000, 1_200, 8_300, 2_700, 3_300]);
        for next in [11_000, 8_300, 5_200, 3_300] {
            let k = choice(&waits, 8);
            assert_eq!(waits.remove(k).takes, next);
        }
        assert_eq!(choice(&waits, 8), 0, "then the engine's own");
        // One that cannot begin yet is not taken for it.
        let mut waits = ready(&[1_600, 9_000, 4_000]);
        waits[1].ready = false;
        assert_eq!(choice(&waits, 8), 2);
    }

    #[test]
    fn nothing_is_moved_without_need() {
        let choice = |takes: &[u32], threads: u32| choice(&ready(takes), threads);
        assert_eq!(choice(&[], 8), 0);
        assert_eq!(choice(&[500], 8), 0);
        assert_eq!(choice(&[0, 0, 0], 8), 0, "nothing is known yet");
        assert_eq!(choice(&[200, 2_900], 8), 0, "short ones, however few there are");
        assert_eq!(choice(&[4_000; 16], 8), 0, "the others are busy for longer still");
        assert_eq!(choice(&[4_000, 4_000], 8), 0, "the oldest of equally long ones");
        assert_eq!(choice(&[100, 4_000, 4_000], 8), 1);
        assert_eq!(choice(&[100, 4_000], 0), 1, "a count of threads that cannot be");
    }

    #[test]
    fn when_a_job_can_begin_is_learnt() {
        assert_eq!(ready_at(0, 100, 150), 0, "it began when it was taken: no reason to think it has to wait");
        assert_eq!(ready_at(0, 100, 4_100), 4_100, "its thread stood for 4 ms");
        assert_eq!(ready_at(4_000, 100, 4_400), 4_100);
        let at = ready_at(4_000, 4_050, 4_100);
        assert!((3_900..4_000).contains(&at), "{at}: taken when it could begin: a little earlier next time");
        assert_eq!(ready_at(4_000, 9_000, 9_010), at);
        for start in [0, 9_000] {
            let mut ready = start;
            for _ in 0..200 {
                ready = ready_at(ready, ready, ready.max(4_000));
            }
            assert!((3_500..=4_000).contains(&ready), "{ready} from {start}: it settles near the moment it can");
        }
    }

    #[test]
    fn the_average_follows_and_one_hitch_does_not_throw_it() {
        assert_eq!((average(0, 5_000), average(8_000, 8_000), average(8_000, 1_000_000)), (5_000, 8_000, 11_000));
        let after = |from: u32, to: u32, n: u32| (0..n).fold(from, |a, _| average(a, to));
        assert!((9_500..=10_000).contains(&after(2_000, 10_000, 40)));
        assert!(after(1, 6_000, 60) > 5_000, "from next to nothing it still grows");
    }

    /// A ring as the engine has it, with its records of jobs, and phases that say no more than what they wait for.
    struct Ring {
        words: Vec<usize>,
        /// [`MOST`] records, how many were given out, and the phase and the semaphore of each.
        jobs: Vec<[u64; 6]>,
        given: usize,
        phases: Vec<[usize; 8]>,
        semaphores: Vec<AtomicI32>,
        /// The pages for commands: left for all, and in all.
        pages: Box<[AtomicU32; 2]>,
        state: State,
    }

    fn queue_of_the_build() -> &'static PhaseQueue {
        &leonida_game::hooks::hooks(crate::title::BUILD).unwrap().subrender.unwrap().phase_queue
    }

    impl Ring {
        /// `rules`: with the usual engine's.
        fn with(read: u32, on: bool, rules: bool) -> Ring {
            let phases = super::super::places().unwrap().render_phases.as_ref().unwrap();
            let threads = Box::leak(Box::new(8u32));
            let queue = queue_of_the_build();
            assert_eq!(queue.task_size, size_of::<[u64; 6]>());
            let jobs = vec![[0u64; 6]; MOST];
            let pages = Box::new([AtomicU32::new(40), AtomicU32::new(204)]);
            let rules = rules.then(|| Rules { queue, jobs: jobs.as_ptr() as usize, reserve: pages[0].as_ptr() as usize, pages: pages[1].as_ptr() as usize });
            let state = State::new(&phases.ring, phases.names, 0, std::ptr::from_ref(threads) as usize, on, rules);
            let semaphores = (0..MOST).map(|_| AtomicI32::new(-1)).collect();
            let mut ring = Ring { words: vec![0; phases.ring.len + 8], jobs, given: 0, phases: vec![[0; 8]; MOST], semaphores, pages, state };
            ring.set(phases.ring.read_at, read);
            ring
        }

        fn new(read: u32, on: bool) -> Ring {
            Ring::with(read, on, false)
        }

        fn lock(&self) -> usize {
            self.words.as_ptr() as usize + self.state.ring.slots_before
        }

        fn at(&self, offset: usize) -> u32 {
            // SAFETY: words of ours.
            unsafe { ((self.lock() + offset) as *const u32).read() }
        }

        fn set(&mut self, offset: usize, value: u32) {
            let at = (self.words.as_mut_ptr() as usize + self.state.ring.slots_before + offset) as *mut u32;
            // SAFETY: as above.
            unsafe { at.write(value) };
        }

        /// As the render thread queues them; `None`: a thread that takes it is to sleep.
        fn queue(&mut self, kinds: &[Option<u32>]) {
            let r = self.state.ring;
            for kind in kinds {
                let (read, count) = (self.at(r.read_at) as usize, self.at(r.count_at));
                self.words[(read + 1 + count as usize) % r.len] = kind.map_or(0, |kind| {
                    let (n, q) = (self.given, queue_of_the_build());
                    self.given += 1;
                    self.phases[n][q.waits_at / 8] = self.semaphores[n].as_ptr() as usize;
                    let job = self.jobs[n].as_mut_ptr().cast::<u8>();
                    // SAFETY: a record of ours, and places in it.
                    unsafe {
                        job.add(q.phase_at).cast::<usize>().write(self.phases[n].as_ptr() as usize);
                        job.add(r.task_id).cast::<u32>().write(kind);
                        job.add(q.number_at).cast::<u32>().write(n as u32);
                    }
                    job as usize
                });
                self.set(r.count_at, count + 1);
            }
        }

        /// What a thread of the engine's does once it has the lock: the kind of job it has then, and what we think it has.
        fn take(&mut self) -> (Option<u32>, Option<Took>) {
            let r = self.state.ring;
            // SAFETY: a ring of ours.
            let took = unsafe { self.state.take(self.lock()) };
            let read = (self.at(r.read_at) + 1) % r.len as u32;
            self.set(r.read_at, read);
            self.set(r.count_at, self.at(r.count_at) - 1);
            let job = self.words[read as usize];
            // SAFETY: a job of ours.
            ((job != 0).then(|| unsafe { ((job + r.task_id) as *const u32).read() }), took)
        }

        fn takes(&self, kinds: &[(usize, u32)]) {
            kinds.iter().for_each(|&(kind, us)| self.state.kinds[kind].takes.store(us, Relaxed));
        }
    }

    #[test]
    fn threads_get_the_longest_across_the_rings_end_and_never_one_of_the_next_frame() {
        for read in [0, 60, 124, 127] {
            let mut ring = Ring::new(read, true);
            ring.takes(&[(1, 10_000), (11, 7_000), (90, 400), (68, 700), (4, 3_100)]);
            ring.queue(&[Some(90), Some(68), Some(68), Some(11), Some(90), Some(1), Some(4), None, None, Some(1)]);
            let kinds: Vec<_> = (0..10).map(|_| ring.take()).collect();
            let took = |kind: usize, ahead| (Some(kind as u32), Some(Took { kind, ahead, builds: false }));
            assert_eq!(
                kinds,
                [took(1, true), took(11, true), took(4, true), took(90, false), took(68, false), took(68, false), took(90, false), (None, None), (None, None), took(1, false)],
                "from {read}"
            );
            assert_eq!(ring.state.ahead.load(Relaxed), 3);
        }
        // Switched off, nothing moves.
        let mut ring = Ring::new(3, false);
        ring.takes(&[(1, 10_000)]);
        ring.queue(&[Some(90), Some(1)]);
        assert_eq!([ring.take().0, ring.take().0], [Some(90), Some(1)]);
    }

    #[test]
    fn half_of_the_threads_keep_the_order() {
        let mut ring = Ring::new(9, true);
        ring.takes(&[(1, 9_000), (2, 8_000), (3, 7_000), (4, 6_000), (5, 5_000), (90, 10)]);
        ring.queue(&[Some(90), Some(90), Some(5), Some(4), Some(3), Some(2), Some(1)]);
        let took: Vec<_> = (0..4).map(|_| ring.take().1.unwrap()).collect();
        assert_eq!(took.iter().map(|t| t.kind).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert_eq!(ring.take().1, Some(Took { kind: 90, ahead: false, builds: false }), "four of eight are ahead");
        // One of them is done.
        ring.state.record(took[2], || ());
        assert_eq!(ring.take().1, Some(Took { kind: 5, ahead: true, builds: false }));
        assert_eq!(ring.take().1, Some(Took { kind: 90, ahead: false, builds: false }));
    }

    #[test]
    fn whoever_records_a_job_goes_before_others_until_it_is_done() {
        // SAFETY: the thread's own.
        let rank = || unsafe { GetThreadPriority(GetCurrentThread()) };
        let ring = Ring::new(0, true);
        ring.takes(&[(1, LONG), (2, LONG - 1)]);
        let own = rank();
        // (A kind that was never recorded has no length yet.)
        for (kind, raised) in [(1, above_the_rest()), (2, THREAD_PRIORITY_HIGHEST), (3, THREAD_PRIORITY_HIGHEST)] {
            assert_eq!(ring.state.record(Took { kind, ahead: false, builds: false }, rank), raised.0, "kind {kind}");
            assert_eq!(rank(), own, "kind {kind}");
        }
        let off = Ring::new(0, false);
        off.takes(&[(1, LONG)]);
        for kind in [1, 2] {
            assert_eq!(off.state.record(Took { kind, ahead: false, builds: false }, rank), own);
        }
    }

    #[test]
    fn a_short_job_lowers_nobody() {
        // SAFETY: the thread's own.
        let rank = || unsafe { GetThreadPriority(GetCurrentThread()) };
        // SAFETY: as above.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) }.unwrap();
        let ring = Ring::new(0, true);
        ring.takes(&[(2, LONG - 1)]);
        assert_eq!(ring.state.record(Took { kind: 2, ahead: false, builds: false }, rank), THREAD_PRIORITY_TIME_CRITICAL.0);
        assert_eq!(rank(), THREAD_PRIORITY_TIME_CRITICAL.0);
    }

    #[test]
    fn the_log_says_what_ended_the_frames() {
        let ring = Ring::new(0, true);
        let s = &ring.state;
        assert_eq!(s.line(), None);
        for _ in 0..4 {
            s.begins();
            s.jobs.store(2, Relaxed);
            s.record(Took { kind: 200, ahead: false, builds: false }, || ());
            s.record(Took { kind: 1, ahead: false, builds: false }, || std::thread::sleep(std::time::Duration::from_millis(3)));
        }
        s.begins();
        let line = s.line().unwrap();
        assert!(line.starts_with("recording: 4 frames of 2 jobs; all done "), "{line}");
        assert!(line.contains("last done: lighting 100 %; the longest: lighting "), "{line}");
        assert_eq!(s.line(), None);
    }

    #[test]
    fn a_job_goes_ahead_once_what_it_waits_for_is_there() {
        let mut ring = Ring::with(100, true, true);
        ring.takes(&[(1, 9_000), (2, 8_000), (90, 10)]);
        ring.semaphores[1].store(0, Relaxed);
        ring.queue(&[Some(90), Some(1), Some(2), Some(90)]);
        assert_eq!(ring.take().1, Some(Took { kind: 2, ahead: true, builds: false }), "nobody released the first one's");
        ring.semaphores[1].store(-1, Relaxed);
        assert_eq!(ring.take().1, Some(Took { kind: 1, ahead: true, builds: false }));
        // The oldest is taken whether it can begin or not: its thread waits for that, as the engine has it.
        ring.semaphores[0].store(0, Relaxed);
        assert_eq!([ring.take().0, ring.take().0], [Some(90), Some(90)]);
    }

    /// The oldest two wait for something: who comes goes past them, until half of the threads are ahead.
    #[test]
    fn nobody_stands_in_a_job_that_waits_while_another_can_begin() {
        let taken = |fills: bool, pages: u32| {
            let mut ring = Ring::with(100, true, true);
            ring.state.fills = fills;
            ring.pages[0].store(pages, Relaxed);
            ring.takes(&[(90, 10), (91, 20), (92, 30)]);
            ring.semaphores[..2].iter().for_each(|waits| waits.store(0, Relaxed));
            ring.queue(&[Some(90), Some(90), Some(91), Some(92), Some(91), Some(92), Some(91), None]);
            (0..7).map(|_| ring.take().1.unwrap()).map(|took| (took.kind, took.ahead)).collect::<Vec<_>>()
        };
        let (past, kept) = (|kind: usize| (kind, true), |kind: usize| (kind, false));
        assert_eq!(taken(true, 40), [past(91), past(92), past(91), past(92), kept(90), kept(90), kept(91)]);
        let order = [90, 90, 91, 92, 91, 92, 91].map(kept);
        assert_eq!(taken(false, 40), order);
        assert_eq!(taken(true, 7), order, "with few pages for commands none goes ahead");
        // Where the oldest can begin, or none can, nothing moves.
        assert_eq!([&ready(&[10, 20])[..], &[Waits::default(); 3], &[]].map(super::past), [0; 3]);
    }

    /// Two jobs that were queued, for the tests of the places a long frame's line hears of them at.
    fn two_jobs() -> Ring {
        use super::super::round;
        let q = queue_of_the_build();
        let mut ring = Ring::with(100, true, true);
        ring.state.phase_id = 0x1C;
        round::tests::begins_here(ring.jobs.as_ptr() as usize, q.task_size, q.phase_at, q.waits_at);
        round::ends_frame(|| ());
        ring.queue(&[Some(90), Some(91)]);
        // (They wait for no view.)
        ring.phases.iter_mut().for_each(|phase| phase[q.waits_at / 8] = 0);
        for i in 0..2 {
            // SAFETY: a job of ours, filled in.
            unsafe { ring.state.queued(ring.jobs[i].as_ptr() as usize, i as u32) };
        }
        ring
    }

    #[test]
    fn a_long_frame_hears_of_jobs_that_are_queued() {
        let _ring = two_jobs();
        assert_eq!(super::super::round::tests::under_way().0, 2);
        super::super::round::tests::ends_here();
    }

    #[test]
    fn a_long_frame_hears_of_a_job_that_is_taken_and_done() {
        use super::super::round;
        let naps = || std::thread::sleep(std::time::Duration::from_millis(2));
        let mut ring = two_jobs();
        let took = ring.take().1.unwrap();
        assert_eq!(round::tests::job_here(0), None, "it is taken and not done");
        naps();
        ring.state.record(took, naps);
        let [in_hand, worked] = round::tests::job_here(0).expect("it is done");
        assert!(in_hand >= 3.9 && (1.9..in_hand - 1.9).contains(&worked), "{in_hand} {worked}");
        round::tests::ends_here();
    }

    #[test]
    fn a_long_frame_hears_of_the_render_threads_own_phases() {
        use super::super::round;
        let ring = two_jobs();
        let mut phase = [0u32; 8];
        phase[0x1C / 4] = 62;
        // SAFETY: a record of ours.
        assert_eq!(unsafe { ring.state.runs(phase.as_ptr() as usize, || 5) }, 5);
        assert_eq!(round::tests::under_way().1, [62, 0, 0]);
        round::tests::ends_here();
    }

    #[test]
    fn the_longest_of_all_has_a_place_of_its_own() {
        for (ahead, threads, awaited, is) in [
            (0, 8, true, May::Any),
            (3, 8, false, May::Any),
            (4, 8, false, May::None),
            (4, 8, true, May::Longest),
            (5, 8, true, May::Longest),
            (6, 8, true, May::None),
            // With few threads the others leave it its place: two always keep the order.
            (1, 5, true, May::Any),
            (2, 5, true, May::Longest),
            (2, 6, true, May::Any),
            (3, 6, true, May::Longest),
            (4, 6, true, May::None),
            // (Of two, one: as without the place.)
            (0, 2, true, May::Any),
            (1, 2, true, May::None),
            (0, 0, true, May::None),
        ] {
            assert_eq!(may(ahead, threads, awaited), is, "{ahead} of {threads}, {awaited}");
        }
        let mut ring = Ring::with(9, true, true);
        ring.takes(&[(1, 9_000), (2, 8_000), (3, 7_000), (4, 6_000), (5, 5_000), (6, 4_900), (90, 10)]);
        ring.state.kinds[1].frame.store(1, Relaxed);
        ring.state.begins();
        ring.queue(&[Some(90), Some(90), Some(6), Some(5), Some(4), Some(3), Some(2)]);
        let took: Vec<_> = (0..4).map(|_| ring.take().0.unwrap()).collect();
        assert_eq!(took, [2, 3, 4, 5]);
        assert_eq!(ring.take().0, Some(90), "half of them are ahead");
        ring.queue(&[Some(1)]);
        assert_eq!(ring.take().1, Some(Took { kind: 1, ahead: true, builds: false }), "it came late, and is not kept waiting");
        assert_eq!(ring.take().0, Some(90));
        assert_eq!(ring.state.counts[What::OwnPlace as usize].load(Relaxed), 1);
    }

    #[test]
    fn who_builds_structures_stays_behind_who_builds_them() {
        let mut ring = Ring::with(0, true, true);
        ring.takes(&[(1, 9_000), (78, 8_000), (37, 4_000), (90, 10)]);
        // It is known from the first time on.
        let first = Took { kind: 78, ahead: false, builds: false };
        ring.state.record(first, builds);
        ring.state.record(Took { kind: 37, ..first }, builds);
        ring.state.record(Took { kind: 1, ..first }, || ());
        ring.takes(&[(1, 9_000), (78, 8_000), (37, 4_000), (90, 10)]);
        ring.queue(&[Some(90), Some(37), Some(78), Some(1), Some(90)]);
        assert_eq!(ring.take().0, Some(1), "it only traces");
        let took = ring.take().1.unwrap();
        assert_eq!(took, Took { kind: 37, ahead: true, builds: true }, "the first that builds");
        assert_eq!(ring.take().0, Some(90), "the other waits as long as it is being recorded");
        ring.queue(&[Some(90)]);
        ring.state.record(took, || ());
        assert_eq!(ring.take().1, Some(Took { kind: 78, ahead: false, builds: true }), "it is the oldest by now");
        assert_eq!(ring.state.building.load(Relaxed), 1);
    }

    #[test]
    fn with_few_pages_for_commands_none_goes_ahead() {
        assert_eq!([0, 4, 64, 124, 1_000].map(few), [8, 0, 4, 8, 8]);
        let mut ring = Ring::with(0, true, true);
        ring.takes(&[(1, 9_000), (90, 10)]);
        ring.pages[0].store(7, Relaxed);
        ring.queue(&[Some(90), Some(90), Some(1)]);
        assert_eq!(ring.take().0, Some(90));
        ring.pages[0].store(8, Relaxed);
        assert_eq!(ring.take().0, Some(1));
        assert_eq!(ring.state.counts[What::FewPages as usize].load(Relaxed), 1);
    }

    #[test]
    fn none_goes_ahead_of_one_that_is_far_older() {
        let mut ring = Ring::with(70, true, true);
        ring.takes(&[(1, 9_000), (90, 10)]);
        ring.queue(&[Some(90); REACH as usize]);
        ring.queue(&[Some(1)]);
        assert_eq!(ring.take().0, Some(90));
        assert_eq!(ring.take().0, Some(1), "one place less");
    }

    #[test]
    fn a_long_job_at_the_end_of_a_full_frame_goes_ahead() {
        let mut ring = Ring::with(70, true, true);
        ring.takes(&[(1, 9_000), (90, 10)]);
        ring.queue(&[Some(90); 87]);
        ring.queue(&[Some(1)]);
        assert_eq!(ring.take().0, Some(1));
    }

    #[test]
    fn how_far_a_job_goes_can_be_said() {
        assert_eq!([None, Some("60"), Some(" 1 "), Some("0"), Some("129"), Some("far")].map(reach_of), [REACH, 60, 1, REACH, REACH, REACH]);
    }

    #[test]
    fn another_ring_than_the_one_this_is_for_keeps_its_order() {
        let mut ring = Ring::with(0, true, true);
        ring.takes(&[(1, 9_000), (90, 10)]);
        ring.queue(&[Some(90), Some(90), Some(1)]);
        let number = queue_of_the_build().number_at / 4;
        // SAFETY: a record of ours.
        unsafe { ring.jobs[2].as_mut_ptr().cast::<u32>().add(number).write(1) };
        assert_eq!([ring.take().0, ring.take().0, ring.take().0], [Some(90), Some(90), Some(1)]);
    }

    /// Whatever goes first, the engine's records of the jobs, by which the render thread waits and hands the lists over, stay as they were, and every job is
    /// taken once.
    #[test]
    fn the_lists_are_handed_over_in_the_engines_order() {
        let mut ring = Ring::with(120, true, true);
        ring.takes(&[(1, 19_000), (69, 12_000), (11, 11_000), (78, 8_000), (65, 6_000), (90, 300)]);
        let frame: Vec<_> = (0..80).map(|n| Some([90, 65, 90, 69, 90, 78, 90, 1, 11, 90][n % 10])).collect();
        ring.queue(&frame);
        ring.queue(&[None; 8]);
        let records = ring.jobs.clone();
        let mut taken = [0; MOST];
        let first = ring.jobs.as_ptr() as usize;
        for _ in 0..80 {
            let took = ring.take().1.unwrap();
            let read = ring.at(ring.state.ring.read_at) as usize;
            taken[(ring.words[read] - first) / size_of::<[u64; 6]>()] += 1;
            ring.state.record(took, || ());
        }
        assert!(taken[..80].iter().all(|&n| n == 1) && taken[80..].iter().all(|&n| n == 0));
        assert!((0..8).all(|_| ring.take() == (None, None)));
        assert_eq!(ring.jobs, records);
        assert_eq!(ring.state.ahead.load(Relaxed), 0);
    }
}
