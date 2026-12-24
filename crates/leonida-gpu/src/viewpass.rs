//! The pass over the buffer views shaders pick by index
//! (`crate::draw`, `State::heap_buffers`) looks at its slots on several
//! threads.
//!
//! One by one on the thread whose draw met the pass first, 5,000 to 8,000
//! slots took 16 to 33 ms of a frame in town (docs/credits.md says where that
//! was measured, and whose idea the threads are). What each slot was found to
//! read is put back in the slots' order ([`look_in_order`]).
//!
//! **A look that writes nothing** (the slot was made from the record it has
//! now, its memory has its copy) was all the threads made at first. The rest
//! stayed on the pass's own thread, one by one: at the wheel that is most of
//! them, 1,000 to 1,900 slots a frame at 5 us each, 7 of the pass's 11 ms, and
//! up to 50 ms of a frame that streams a lot (RTX 4070 Laptop, 22 December).
//!
//! **A look that writes** (makes the slot's view, a host copy, a window) is
//! made on the threads too with `LEONIDA_VIEW_PASS_WRITES` (on). It is the
//! look every recording thread makes of the slots its draws read, at the same
//! time as the others: a slot's making is judged and made under the slot's
//! lock from the record it has then, and a copy asked for by two is made
//! once. So a slot ends as the pass's own thread would leave it; what is not
//! kept is the order the slots are made in, which nothing reads.
//!
//! The threads are the pass's own ([`Crew`]): they sleep between passes. Made
//! anew for each pass, they took 2 to 4 ms to come and look at 600 slots.

use std::sync::atomic::AtomicUsize;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

/// The threads at most (`LEONIDA_VIEW_PASS_THREADS`, 1 to 4): 4 by
/// default, 1 the pass on its own thread alone, as before. A diagnostics
/// build looks on one thread: its sweep takes the counts around each look.
pub(crate) fn threads() -> usize {
    #[cfg(test)]
    if let Some((threads, _)) = tests::asked() {
        return threads;
    }
    static THREADS: OnceLock<usize> = OnceLock::new();
    *THREADS.get_or_init(|| {
        let asked = std::env::var("LEONIDA_VIEW_PASS_THREADS").ok();
        let n = threads_of(asked.as_deref());
        let n = if cfg!(feature = "diagnostics") { 1 } else { n };
        tracing::info!(
            threads = n,
            "perf: heap buffer views pass threads (LEONIDA_VIEW_PASS_THREADS)"
        );
        n
    })
}

/// Whether the threads make the looks that write too
/// (`LEONIDA_VIEW_PASS_WRITES`, on by default).
pub(crate) fn writes() -> bool {
    #[cfg(test)]
    if let Some((_, writes)) = tests::asked() {
        return writes;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_VIEW_PASS_WRITES");
        tracing::info!(
            on,
            "perf: heap buffer views made on the threads of their pass (LEONIDA_VIEW_PASS_WRITES)"
        );
        on
    })
}

/// The slots each thread takes at least (`LEONIDA_VIEW_PASS_SHARE`, 96 by
/// default): a pass of fewer than twice as many stays on its thread.
pub(crate) fn share() -> usize {
    static SHARE: OnceLock<usize> = OnceLock::new();
    *SHARE.get_or_init(|| {
        let asked = std::env::var("LEONIDA_VIEW_PASS_SHARE").ok();
        let n = share_of(asked.as_deref());
        tracing::info!(
            share = n,
            "perf: heap buffer views pass share (LEONIDA_VIEW_PASS_SHARE)"
        );
        n
    })
}

/// Most threads a pass is shared out to.
pub(crate) const MOST: usize = 4;
/// [`share`] by default: twice this is half a millisecond of looks that
/// write, for some 0.05 ms to wake the threads.
pub(crate) const SHARE: usize = 96;
/// The slots a thread takes at once: few, so that a thread the system holds
/// back keeps little from the others.
const TAKE: usize = 32;

/// [`threads`] of the variable's value: unset, empty or not a number, 4;
/// else the number from 1 to [`MOST`].
fn threads_of(value: Option<&str>) -> usize {
    value
        .map(str::trim)
        .and_then(|v| v.parse::<usize>().ok())
        .map_or(MOST, |n| n.clamp(1, MOST))
}

/// [`share`] of the variable's value: unset, empty, 0 or not a number,
/// [`SHARE`].
fn share_of(value: Option<&str>) -> usize {
    value
        .map(str::trim)
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(SHARE)
}

/// How many threads look at `count` items: up to `threads`, each with
/// `share` at least; 1 means the pass's own thread alone.
pub(crate) fn parts(count: usize, threads: usize, share: usize) -> usize {
    (count / share.max(1)).clamp(1, threads.max(1))
}

/// What the [`Crew`] is to do: a function every thread of it calls once.
#[derive(Clone, Copy)]
struct Job(*const (dyn Fn() + Sync));

// SAFETY: [`Crew::run`] gives the address of a `Sync` function that it keeps
// until no thread is inside it.
unsafe impl Send for Job {}

#[derive(Default)]
struct Work {
    job: Option<Job>,
    /// Counts the jobs, so that a thread does each once.
    round: u64,
    /// How many of the crew may take this one.
    wanted: usize,
    /// Threads of the crew inside the job.
    inside: usize,
    /// What the first of them that panicked said.
    panic: Option<Box<dyn std::any::Any + Send>>,
}

/// The pass's threads. They sleep between passes, and a pass that is done
/// before one has woken does not wait for it.
struct Crew {
    /// One pass at a time.
    one: Mutex<()>,
    work: Mutex<Work>,
    wake: Condvar,
    left: Condvar,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Crew {
    const fn new() -> Self {
        Self {
            one: Mutex::new(()),
            work: Mutex::new(Work {
                job: None,
                round: 0,
                wanted: 0,
                inside: 0,
                panic: None,
            }),
            wake: Condvar::new(),
            left: Condvar::new(),
        }
    }

    /// The threads, made at the first pass that shares its slots out:
    /// [`MOST`] less the pass's own. How many there are.
    fn hands() -> usize {
        static MADE: OnceLock<usize> = OnceLock::new();
        *MADE.get_or_init(|| {
            (1..MOST)
                .filter(|n| {
                    let made = std::thread::Builder::new()
                        .name(format!("leonida-viewpass-{n}"))
                        .spawn(|| {
                            crate::host::frame_thread();
                            CREW.serve();
                        });
                    if let Err(e) = &made {
                        tracing::warn!(error = %e, "heap buffer views pass: a thread was not made, the others take its share");
                    }
                    made.is_ok()
                })
                .count()
        })
    }

    /// A thread of the crew, for good.
    fn serve(&self) -> ! {
        let mut done = 0;
        let mut work = locked(&self.work);
        loop {
            let Some(job) = work
                .job
                .filter(|_| work.round != done && work.inside < work.wanted)
            else {
                work = self.wake.wait(work).unwrap_or_else(|e| e.into_inner());
                continue;
            };
            done = work.round;
            work.inside += 1;
            drop(work);
            let said = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // SAFETY: `run` keeps the function while a thread is inside.
                unsafe { (*job.0)() }
            }));
            work = locked(&self.work);
            work.inside -= 1;
            if let Err(e) = said {
                work.panic.get_or_insert(e);
            }
            if work.inside == 0 {
                self.left.notify_all();
            }
        }
    }

    /// `job` on this thread and on up to `others` of the crew that wake before
    /// it is done here: over when none is inside any more. A panic of one is
    /// this thread's.
    fn run(&self, others: usize, job: &(dyn Fn() + Sync)) {
        /// No thread begins the job any more, and those inside have left it.
        struct Over<'a>(&'a Crew);
        impl Drop for Over<'_> {
            fn drop(&mut self) {
                let mut work = locked(&self.0.work);
                work.job = None;
                while work.inside != 0 {
                    work = self.0.left.wait(work).unwrap_or_else(|e| e.into_inner());
                }
            }
        }
        let _one = locked(&self.one);
        {
            let mut work = locked(&self.work);
            // SAFETY: the lifetime alone is changed. `Over` is dropped, on
            // every way out of here, before `job` goes.
            let job = unsafe {
                std::mem::transmute::<*const (dyn Fn() + Sync), *const (dyn Fn() + Sync + 'static)>(
                    std::ptr::from_ref(job),
                )
            };
            (work.job, work.wanted, work.panic) = (Some(Job(job)), others, None);
            work.round += 1;
        }
        let over = Over(self);
        for _ in 0..others {
            self.wake.notify_one();
        }
        job();
        drop(over);
        let said = locked(&self.work).panic.take();
        if let Some(said) = said {
            std::panic::resume_unwind(said);
        }
    }
}

static CREW: Crew = Crew::new();

/// `probe` of each of `items`, in their order, on up to `threads` threads
/// with `share` items at least each: the pass's own and the [`Crew`]'s, each
/// taking the next [`TAKE`] until none are left. Empty where one thread would
/// look at them all (the caller then looks at every item itself). A panic of a
/// thread is the caller's.
pub(crate) fn spread<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    share: usize,
    probe: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let parts = parts(items.len(), threads, share);
    if parts <= 1 {
        return Vec::new();
    }
    let others = (parts - 1).min(Crew::hands());
    // (Few items to a thread: each takes no more than its share at once.)
    let take = TAKE.min(share.max(1));
    let next = AtomicUsize::new(0);
    let found: Mutex<Vec<(usize, Vec<R>)>> =
        Mutex::new(Vec::with_capacity(items.len().div_ceil(take)));
    CREW.run(others, &|| {
        loop {
            let from = next.fetch_add(take, Relaxed);
            let Some(part) = items.get(from..).filter(|rest| !rest.is_empty()) else {
                return;
            };
            let answers = part[..part.len().min(take)].iter().map(&probe).collect();
            locked(&found).push((from, answers));
        }
    });
    let mut found = found.into_inner().unwrap_or_else(|e| e.into_inner());
    found.sort_unstable_by_key(|part| part.0);
    let mut out = Vec::with_capacity(items.len());
    out.extend(found.into_iter().flat_map(|part| part.1));
    out
}

/// Each of `items` in their order, as the one-thread pass looks at them:
/// `apply(n, item, probed)` with `probed` what [`spread`]'s `probe` found
/// of it (`Some`), `None` where the caller must look at it itself, there, as
/// the one-thread pass does. On one thread (`threads` 1, or too few items)
/// every item is `None`.
pub(crate) fn look_in_order<T: Sync, P: Send>(
    items: &[T],
    threads: usize,
    share: usize,
    probe: impl Fn(&T) -> Option<P> + Sync,
    mut apply: impl FnMut(usize, &T, Option<P>),
) {
    let started = std::time::Instant::now();
    let mut probed = spread(items, threads, share, probe);
    let shared = !probed.is_empty();
    let spread_us = started.elapsed().as_micros() as u64;
    let answered = probed.iter().filter(|p| p.is_some()).count() as u64;
    for (n, item) in items.iter().enumerate() {
        apply(n, item, probed.get_mut(n).and_then(Option::take));
    }
    let total_us = started.elapsed().as_micros() as u64;
    let items = items.len() as u64;
    let add = |at: usize, n: u64| COUNTS[at].fetch_add(n, Relaxed);
    add(PASSES, 1);
    add(LOOK_US, total_us);
    if shared {
        add(SHARED, 1);
        add(SPREAD_US, spread_us);
        add(ANSWERED, answered);
        add(AGAIN, items - answered);
    } else {
        add(ALONE, items);
    }
}

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The passes' counts since the last line ([`line`]), at these indices.
static COUNTS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
/// Passes, and those shared out to threads.
const PASSES: usize = 0;
const SHARED: usize = 1;
/// Microseconds of the looks of every pass, and of the threads' part of
/// the shared ones (from the start until the last thread's answers are
/// in).
const LOOK_US: usize = 2;
const SPREAD_US: usize = 3;
/// Slots of shared passes answered by a thread, and those looked at again
/// on the pass's thread; slots of passes on one thread; of the answered, those
/// whose look wrote ([`wrote`]).
const ANSWERED: usize = 4;
const AGAIN: usize = 5;
const ALONE: usize = 6;
const WROTE: usize = 7;

/// `n` of the slots a thread answered were looked at with the writes.
pub(crate) fn wrote(n: u64) {
    COUNTS[WROTE].fetch_add(n, Relaxed);
}

/// The line of the passes over `frames` frames (the logged report's, at
/// most every 5 s), the counts then taken back to 0: for the in-game A/B
/// of `LEONIDA_VIEW_PASS_THREADS`. The threads' part shows how long they
/// wait on each other (the view table's lock for views of objects, the
/// copy table's read lock); the slots looked at again, what stays on the
/// pass's thread.
pub(crate) fn line(frames: f64) {
    let [
        passes,
        shared,
        look_us,
        spread_us,
        answered,
        again,
        alone,
        wrote,
    ] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    if passes == 0 || frames <= 0.0 {
        return;
    }
    tracing::info!(
        "heap buffer views pass per frame ({} threads): {:.1} passes ({:.1} shared out), {:.2} ms looking ({:.2} ms \
         the threads' part); slots {:.0} answered on the threads, {:.0} looked at again on the pass's thread, {:.0} \
         in passes on one thread; {:.0} of those answered were made there",
        threads(),
        passes as f64 / frames,
        shared as f64 / frames,
        look_us as f64 / 1e3 / frames,
        spread_us as f64 / 1e3 / frames,
        answered as f64 / frames,
        again as f64 / frames,
        alone as f64 / frames,
        wrote as f64 / frames,
    );
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// What a test asks of the passes in place of the environment: 0 nothing,
    /// else the threads, and 256 with their writes.
    static ASKED: AtomicUsize = AtomicUsize::new(0);

    pub(super) fn asked() -> Option<(usize, bool)> {
        let asked = ASKED.load(Ordering::Relaxed);
        (asked != 0).then_some((asked & 255, asked & 256 != 0))
    }

    /// The passes from here on, in this process: `None` as the environment
    /// says. (For a test that runs alone.)
    pub(crate) fn ask(what: Option<(usize, bool)>) {
        ASKED.store(
            what.map_or(0, |(threads, writes)| threads | usize::from(writes) << 8),
            Ordering::Relaxed,
        );
    }

    #[test]
    fn variables() {
        assert_eq!(threads_of(None), 4);
        assert_eq!(threads_of(Some("")), 4);
        assert_eq!(threads_of(Some(" 1 ")), 1);
        assert_eq!(threads_of(Some("0")), 1);
        assert_eq!(threads_of(Some("3")), 3);
        assert_eq!(threads_of(Some("64")), 4);
        assert_eq!(threads_of(Some("off")), 4);
        assert_eq!(share_of(None), SHARE);
        assert_eq!(share_of(Some("0")), SHARE);
        assert_eq!(share_of(Some("64")), 64);
    }

    #[test]
    fn parts_by_count() {
        assert_eq!(parts(0, 4, 512), 1);
        assert_eq!(parts(1023, 4, 512), 1);
        assert_eq!(parts(1024, 4, 512), 2);
        assert_eq!(parts(1536, 4, 512), 3);
        assert_eq!(parts(8000, 4, 512), 4);
        assert_eq!(parts(8000, 1, 512), 1);
        assert_eq!(parts(8000, 4, 0), 4);
    }

    /// Every item probed once, the answers in the items' order.
    #[test]
    fn spread_keeps_order() {
        for count in [
            0usize, 1, 511, 512, 1023, 1024, 1025, 2047, 4096, 8000, 10_007,
        ] {
            for threads in 1..=4 {
                for share in [1usize, 7, 512] {
                    let items: Vec<u32> = (0..count as u32)
                        .map(|i| i.wrapping_mul(2_654_435_761))
                        .collect();
                    let calls = AtomicUsize::new(0);
                    let out = spread(&items, threads, share, |&i| {
                        calls.fetch_add(1, Ordering::Relaxed);
                        u64::from(i) * 3
                    });
                    if parts(count, threads, share) <= 1 {
                        assert!(out.is_empty());
                        assert_eq!(calls.load(Ordering::Relaxed), 0);
                    } else {
                        assert_eq!(calls.load(Ordering::Relaxed), count);
                        assert_eq!(
                            out,
                            items.iter().map(|&i| u64::from(i) * 3).collect::<Vec<_>>()
                        );
                    }
                }
            }
        }
    }

    /// Passes from several threads at once, each with its own answers, whether
    /// or not the crew's threads wake in time for them.
    #[test]
    fn passes_at_once_keep_their_answers() {
        std::thread::scope(|s| {
            for salt in 0..4u64 {
                s.spawn(move || {
                    for count in (2..400usize).step_by(7) {
                        let items: Vec<u64> = (0..count as u64).collect();
                        let out = spread(&items, 4, 1, |&i| i * 1000 + salt);
                        assert_eq!(
                            out,
                            items.iter().map(|&i| i * 1000 + salt).collect::<Vec<_>>()
                        );
                    }
                });
            }
        });
    }

    /// Slow looks are shared: more than one thread makes them.
    #[test]
    fn the_crew_takes_its_part() {
        let items: Vec<u32> = (0..64).collect();
        // (Its threads may be late for one pass on a busy machine.)
        let shared = (0..20).any(|_| {
            let by = spread(&items, 4, 1, |_| {
                std::thread::sleep(std::time::Duration::from_millis(1));
                std::thread::current().id()
            });
            by.iter().any(|&id| id != by[0])
        });
        assert!(shared);
    }

    /// A look that panics is the pass's panic, on whatever thread it was, and
    /// the next pass is as if there had been none.
    #[test]
    fn a_panic_is_the_passs_and_the_crew_goes_on() {
        let items: Vec<u32> = (0..256).collect();
        for at in [0, 100, 255] {
            let said = std::panic::catch_unwind(|| {
                spread(&items, 4, 1, |&i| {
                    assert!(i != at, "this look");
                    std::thread::sleep(std::time::Duration::from_micros(20));
                    i
                })
            });
            assert!(said.is_err());
            assert_eq!(spread(&items, 4, 1, |&i| i), items);
        }
    }

    /// A synthetic slot: what its record names and what was made of it.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Slot {
        /// Made from the record it names, with a host copy: a look
        /// writes nothing.
        Made { view: u32, copy: u32 },
        /// Made, its memory with no copy yet: the look makes one.
        NoCopy { view: u32 },
        /// The title wrote it since: the look makes it.
        Written { view: u32 },
        /// Its view ended: the look makes it null.
        Ended,
        /// No handle: nothing to look at, nothing written.
        Empty,
    }

    /// What the pass keeps of a slot, as `Picked`.
    type Picked = Option<(u32, u32)>;

    /// The synthetic heap: the slots, the host copies (by view), and every
    /// write in its order.
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct World {
        slots: BTreeMap<u32, Slot>,
        copies: BTreeMap<u32, u32>,
        writes: Vec<(u32, &'static str)>,
        next_copy: u32,
    }

    impl World {
        fn new(n: u32, seed: u64) -> Self {
            let mut x = seed | 1;
            let mut slots = BTreeMap::new();
            let mut copies = BTreeMap::new();
            for i in 0..n {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                // Views shared by several slots, as a buffer is by its views.
                let view = (x >> 20) as u32 % (n / 3 + 1);
                let slot = match x % 10 {
                    0..=4 => {
                        copies.entry(view).or_insert(view + 1000);
                        Slot::Made {
                            view,
                            copy: view + 1000,
                        }
                    }
                    5 => Slot::NoCopy { view },
                    6 | 7 => Slot::Written { view },
                    8 => Slot::Ended,
                    _ => Slot::Empty,
                };
                slots.insert(i, slot);
            }
            Self {
                slots,
                copies,
                writes: Vec::new(),
                next_copy: 1 << 20,
            }
        }

        /// The copy of `view`, made at the first ask, as `shadow::found`.
        fn copy_of(&mut self, at: u32, view: u32) -> u32 {
            if let Some(&copy) = self.copies.get(&view) {
                return copy;
            }
            let copy = self.next_copy;
            self.next_copy += 1;
            self.copies.insert(view, copy);
            self.writes.push((at, "copy made"));
            copy
        }

        /// The whole look, as the one-thread pass makes it.
        fn look(&mut self, index: u32) -> Picked {
            match self.slots[&index] {
                Slot::Made { view, .. } => Some((view, self.copy_of(index, view))),
                Slot::NoCopy { view } => {
                    let copy = self.copy_of(index, view);
                    self.slots.insert(index, Slot::Made { view, copy });
                    Some((view, copy))
                }
                Slot::Written { view } => {
                    self.writes.push((index, "made"));
                    let copy = self.copy_of(index, view);
                    self.slots.insert(index, Slot::Made { view, copy });
                    Some((view, copy))
                }
                Slot::Ended => {
                    self.writes.push((index, "made null"));
                    self.slots.insert(index, Slot::Empty);
                    None
                }
                Slot::Empty => None,
            }
        }

        /// The look's part that writes nothing: `None` where it would write.
        fn probe(&self, index: u32) -> Option<Picked> {
            match self.slots[&index] {
                Slot::Made { view, .. } => self.copies.get(&view).map(|&copy| Some((view, copy))),
                Slot::Empty => Some(None),
                Slot::NoCopy { .. } | Slot::Written { .. } | Slot::Ended => None,
            }
        }
    }

    /// The pass over `slots` on `threads` threads: what it kept in order,
    /// and the world after it.
    fn pass(
        world: &World,
        slots: &[u32],
        threads: usize,
        share: usize,
    ) -> (Vec<(u32, Picked)>, World) {
        let mut after = world.clone();
        let mut kept = Vec::with_capacity(slots.len());
        let before = world.clone();
        look_in_order(
            slots,
            threads,
            share,
            |&index| before.probe(index),
            |n, &index, probed| {
                assert_eq!(slots[n], index);
                let now = match probed {
                    Some(now) => now,
                    None => after.look(index),
                };
                kept.push((index, now));
            },
        );
        (kept, after)
    }

    /// One thread and four give the same picks in the same order, and the
    /// same writes in the same order, whatever the slots' states.
    #[test]
    fn same_as_one_thread() {
        for (n, seed) in [
            (0u32, 1u64),
            (5, 2),
            (600, 3),
            (1100, 4),
            (2049, 5),
            (8000, 6),
            (20_000, 7),
        ] {
            let world = World::new(n, seed);
            // All the slots, and a named few of them (every third).
            let all: Vec<u32> = (0..n).collect();
            let named: Vec<u32> = (0..n).step_by(3).collect();
            for slots in [&all, &named] {
                let one = pass(&world, slots, 1, 512);
                for (threads, share) in [(2, 512), (4, 512), (4, 1), (3, 7)] {
                    let many = pass(&world, slots, threads, share);
                    assert_eq!(one.0, many.0, "picks: {n} slots, {threads} threads");
                    assert_eq!(one.1, many.1, "state: {n} slots, {threads} threads");
                }
            }
        }
    }

    /// A probe that writes nothing for no slot: the pass is the one-thread
    /// pass, every slot looked at on its own thread.
    #[test]
    fn all_written() {
        let items: Vec<u32> = (0..4096).collect();
        let mut seen = Vec::new();
        look_in_order(
            &items,
            4,
            512,
            |_| None::<()>,
            |n, &i, p| {
                assert!(p.is_none());
                seen.push((n, i));
            },
        );
        assert_eq!(
            seen,
            items
                .iter()
                .enumerate()
                .map(|(n, &i)| (n, i))
                .collect::<Vec<_>>()
        );
    }

    /// The micro-bench: slots of a look of about 2 microseconds, on one thread
    /// and on four, for passes of a few hundred to 8,000.
    /// `cargo test -p leonida-gpu --lib viewpass::tests::bench -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench"]
    fn bench() {
        use std::time::Instant;
        // A look: a hashed walk of a table of a megabyte, as a record read,
        // a view's shape and a copy's search are reads of memory far apart.
        let table: Vec<u64> = (0..(1u64 << 17))
            .map(|i| i.wrapping_mul(0x9E37_79B9_7F4A_7C15))
            .collect();
        let look = |&i: &u32| -> Option<u64> {
            let mut x = u64::from(i) | 1;
            for _ in 0..400 {
                x = table[(x as usize) & (table.len() - 1)] ^ x.rotate_left(7);
            }
            Some(x)
        };
        for count in [192u32, 600, 1500, 8000] {
            let slots: Vec<u32> = (0..count).collect();
            let run = |threads: usize| {
                let (mut times, mut sum) = (Vec::new(), 0u64);
                for _ in 0..60 {
                    let started = Instant::now();
                    look_in_order(&slots, threads, SHARE, look, |_, item, p: Option<u64>| {
                        sum = sum.wrapping_add(p.unwrap_or_else(|| look(item).unwrap()));
                    });
                    times.push(started.elapsed().as_secs_f64() * 1e3);
                    // (As between two frames' passes: the crew is asleep.)
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                times.sort_by(f64::total_cmp);
                (times[times.len() / 2], sum)
            };
            let (one, a) = run(1);
            let (four, b) = run(4);
            assert_eq!(a, b);
            println!(
                "view pass, {count} slots: 1 thread {one:.3} ms, 4 threads {four:.3} ms ({:.2}x), medians",
                one / four
            );
        }
    }
}
