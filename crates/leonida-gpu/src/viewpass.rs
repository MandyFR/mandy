//! The pass over the buffer views shaders pick by index
//! (`crate::draw`, `State::heap_buffers`) looks at its slots on several
//! threads: the part of each look that writes nothing.
//!
//! One by one on the thread whose draw met the pass first, 5,000 to 8,000
//! slots took 16 to 33 ms of a frame in town in Yotikz (Kosko4578/yotikz,
//! GPL-3.0, `10f0735e7`, `draw.rs::look_at_slots`), which shares the looks
//! out to up to four threads with `thread::scope`, 512 slots at least
//! each, and puts what they found back in order. Here only the part of a
//! look that writes nothing goes to the threads: a slot whose look would
//! write something (make its view, make a host copy or a window, count a
//! miss) is said so, and looked at on the pass's own thread in its place
//! in the order ([`look_in_order`]). The state the pass leaves is the
//! one-thread pass's.
//!
//! Scoped threads, made for the pass and gone with it: no pool beside the
//! detiling workers of `leonida-formats`, which keep theirs.

use std::sync::OnceLock;

/// The threads at most (`LEONIDA_VIEW_PASS_THREADS`, 1 to 4): 4 by
/// default, 1 the pass on its own thread alone, as before. A diagnostics
/// build looks on one thread: its sweep takes the counts around each look.
pub(crate) fn threads() -> usize {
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

/// The slots each thread takes at least (`LEONIDA_VIEW_PASS_SHARE`, 512
/// by default): a pass of fewer than twice as many stays on its thread.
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
/// [`share`] by default.
pub(crate) const SHARE: usize = 512;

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

/// `probe` of each of `items`, in their order, on up to `threads` threads
/// with `share` items at least each: the pass's own thread the first
/// part, scoped threads the others. Empty where one thread would look at
/// them all (the caller then looks at every item itself). A panic of a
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
    let chunk = items.len().div_ceil(parts);
    let probe = &probe;
    std::thread::scope(|s| {
        let rest: Vec<_> = items[chunk..]
            .chunks(chunk)
            .map(|part| {
                std::thread::Builder::new()
                    .name("leonida-viewpass".into())
                    .spawn_scoped(s, move || part.iter().map(probe).collect::<Vec<R>>())
            })
            .collect();
        let mut out: Vec<R> = Vec::with_capacity(items.len());
        out.extend(items[..chunk].iter().map(probe));
        // A thread that could not be made: its part looked at here.
        let mut at = chunk;
        for part in rest {
            let end = (at + chunk).min(items.len());
            match part {
                Ok(handle) => out.extend(
                    handle
                        .join()
                        .unwrap_or_else(|e| std::panic::resume_unwind(e)),
                ),
                Err(_) => out.extend(items[at..end].iter().map(probe)),
            }
            at = end;
        }
        out
    })
}

/// Each of `items` in their order, as the one-thread pass looks at them:
/// `apply(n, item, probed)` with `probed` what [`spread`]'s `probe` found
/// of it where it wrote nothing (`Some`), `None` where the caller must
/// look at it itself, there, as the one-thread pass does. On one thread
/// (`threads` 1, or too few items) every item is `None`.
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
static COUNTS: [AtomicU64; 17] = [const { AtomicU64::new(0) }; 17];
/// Passes, and those shared out to threads.
const PASSES: usize = 0;
const SHARED: usize = 1;
/// Microseconds of the looks of every pass, and of the threads' part of
/// the shared ones (from the start until the last thread's answers are
/// in).
const LOOK_US: usize = 2;
const SPREAD_US: usize = 3;
/// Slots of shared passes answered by a thread with nothing written, and
/// those looked at again on the pass's thread; slots of passes on one
/// thread.
const ANSWERED: usize = 4;
const AGAIN: usize = 5;
const ALONE: usize = 6;
/// Of the slots looked at on the pass's thread (those looked at again and
/// those of passes on one thread), the ones whose value in the picks
/// changed, and the ones that stayed the same.
const CHANGED: usize = 7;
const SAME: usize = 8;
/// Of the slots the pass is named, those named only by a making of our own
/// pass at the pass before.
const ECHOES: usize = 9;
/// Of the echoes `LEONIDA_VIEW_PASS_ECHO_CHECK` looked at, those whose view
/// changed and that a skip would have caught up the same pass (delayed).
const DELAYED: usize = 10;
/// The echoes the pass looks at again after its looks, those something else
/// named since it began ([`crate::draw`]'s `late_echoes`).
const REDONE: usize = 11;
/// Those whose view changed and that a skip would have missed (lost), by
/// cause: their copy was absent, their copy changed, another change.
const LOST: usize = 12;
/// Of the lost echoes of the passes before, those the normal path put right
/// (lost then fixed) and those still wrong after a few passes.
const FIXED: usize = 15;
const STILL: usize = 16;
/// The lost echoes of the check since the game began, never taken back
/// (every heap's together). What was lost is what was put right by the
/// normal path (`fixed`), still wrong for good, written again and looked at
/// (`written`), refused for want of room to watch it, forgotten with its heap,
/// or is still watched (`pending`, signed: kept as a sum of changes so that
/// it adds every heap's).
pub(crate) struct Totals {
    lost: AtomicU64,
    fixed: AtomicU64,
    still: AtomicU64,
    written: AtomicU64,
    no_room: AtomicU64,
    forgotten: AtomicU64,
    pending: std::sync::atomic::AtomicI64,
}

impl Totals {
    pub(crate) const fn new() -> Self {
        Self {
            lost: AtomicU64::new(0),
            fixed: AtomicU64::new(0),
            still: AtomicU64::new(0),
            written: AtomicU64::new(0),
            no_room: AtomicU64::new(0),
            forgotten: AtomicU64::new(0),
            pending: std::sync::atomic::AtomicI64::new(0),
        }
    }

    /// A pass of one heap: `added` lost echoes watched, `refused` lost with
    /// no room to watch them, and the watches it settled.
    pub(crate) fn step(&self, added: u64, refused: u64, fixed: u64, still: u64, written: u64) {
        self.lost.fetch_add(added + refused, Relaxed);
        self.no_room.fetch_add(refused, Relaxed);
        self.fixed.fetch_add(fixed, Relaxed);
        self.still.fetch_add(still, Relaxed);
        self.written.fetch_add(written, Relaxed);
        self.pending.fetch_add((added as i64) - (fixed + still + written) as i64, Relaxed);
    }

    /// A heap was forgotten with `n` watches pending.
    pub(crate) fn forget(&self, n: usize) {
        self.forgotten.fetch_add(n as u64, Relaxed);
        self.pending.fetch_sub(n as i64, Relaxed);
    }

    /// (lost, fixed, still, written, no room, forgotten, pending).
    pub(crate) fn read(&self) -> (u64, u64, u64, u64, u64, u64, i64) {
        (
            self.lost.load(Relaxed),
            self.fixed.load(Relaxed),
            self.still.load(Relaxed),
            self.written.load(Relaxed),
            self.no_room.load(Relaxed),
            self.forgotten.load(Relaxed),
            self.pending.load(Relaxed),
        )
    }
}

/// The totals of the line ([`line`]).
pub(crate) static TOTALS: Totals = Totals::new();
/// How many causes of a lost echo ([`LOST`] and the two after it).
pub(crate) const LOST_CAUSES: usize = 3;

/// Whether the slots only the pass's own making named are left out of its
/// next look (`LEONIDA_VIEW_PASS_ECHO_SKIP=1`), read once.
pub(crate) fn echo_skip() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_VIEW_PASS_ECHO_SKIP"))
}

/// Whether the echoes are looked at all the same, and those whose view
/// changed counted (`LEONIDA_VIEW_PASS_ECHO_CHECK=1`), read once.
pub(crate) fn echo_check() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_VIEW_PASS_ECHO_CHECK"))
}

/// Diagnostics, the positive control of the stale count
/// (`LEONIDA_VIEW_PASS_ECHO_SKIP_WRONG=1`, with the skip on): the skip leaves
/// out slots it must not, so the count must rise. Off, it does nothing.
#[cfg(feature = "diagnostics")]
pub(crate) fn echo_skip_wrong() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_VIEW_PASS_ECHO_SKIP_WRONG"))
}

/// Of the slots a skip really left out, read again after the pass: those
/// compared, those whose view differs from the picks (stale), those that
/// could not be read without writing. Per line, and since the start.
#[cfg(feature = "diagnostics")]
static AFTER_SKIP: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
#[cfg(feature = "diagnostics")]
static AFTER_SKIP_TOTAL: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Counts the slots read again after a skip ([`AFTER_SKIP`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn tally_stale(compared: u64, stale: u64, unreadable: u64) {
    for (at, n) in [compared, stale, unreadable].into_iter().enumerate() {
        AFTER_SKIP[at].fetch_add(n, Relaxed);
        AFTER_SKIP_TOTAL[at].fetch_add(n, Relaxed);
    }
}

/// What the skip's part of the line says over `frames` frames.
#[cfg(feature = "diagnostics")]
fn skip_tail(redone: u64, frames: f64) -> String {
    let [compared, stale, unreadable] = std::array::from_fn(|i| AFTER_SKIP[i].swap(0, Relaxed));
    let total = std::array::from_fn::<u64, 3, _>(|i| AFTER_SKIP_TOTAL[i].load(Relaxed));
    format!(
        " ({:.2} looked at again late; stale after skip {:.2} of {:.2} compared per frame, {:.2} not readable \
         without writing; since the start stale after skip {} of {} compared, {} not readable{})",
        redone as f64 / frames,
        stale as f64 / frames,
        compared as f64 / frames,
        unreadable as f64 / frames,
        total[1],
        total[0],
        total[2],
        if echo_skip_wrong() { "; CONTROL ON: slots skipped wrongly on purpose" } else { "" },
    )
}

#[cfg(not(feature = "diagnostics"))]
fn skip_tail(redone: u64, frames: f64) -> String {
    format!(" ({:.2} looked at again late)", redone as f64 / frames)
}

/// Whether echoes are kept track of at all: one of the two switches is on.
/// Off, nothing of them is kept, counted or looked at.
pub(crate) fn echo_tracked() -> bool {
    echo_skip() || echo_check()
}

/// Counts the echoes whose view changed in a pass of the check, `delayed`
/// (caught up by the pass's late look) and `lost` by cause.
pub(crate) fn tally_echo_changes(delayed: u64, lost: [u64; LOST_CAUSES]) {
    COUNTS[DELAYED].fetch_add(delayed, Relaxed);
    for (n, count) in lost.into_iter().enumerate() {
        COUNTS[LOST + n].fetch_add(count, Relaxed);
    }
}

/// Counts the lost echoes put right by the normal path, and those that
/// stayed wrong.
pub(crate) fn tally_lost_fates(fixed: u64, still: u64) {
    COUNTS[FIXED].fetch_add(fixed, Relaxed);
    COUNTS[STILL].fetch_add(still, Relaxed);
}

/// Counts `n` echoes looked at again late (or, in the check, that would be).
pub(crate) fn tally_redone(n: usize) {
    COUNTS[REDONE].fetch_add(n as u64, Relaxed);
}

/// Counts `n` slots named only by our own making (`HostHeap::buffer_changes`).
pub(crate) fn tally_echoes(n: usize) {
    COUNTS[ECHOES].fetch_add(n as u64, Relaxed);
}

/// Counts a slot looked at on the pass's thread: its value in the picks
/// `changed`, or stayed the same.
pub(crate) fn tally_changed(changed: bool) {
    COUNTS[if changed { CHANGED } else { SAME }].fetch_add(1, Relaxed);
}

/// The line of the passes over `frames` frames (the logged report's, at
/// most every 5 s), the counts then taken back to 0: for the in-game A/B
/// of `LEONIDA_VIEW_PASS_THREADS`. The threads' part shows how long they
/// wait on each other (the view table's lock for views of objects, the
/// copy table's read lock); the slots looked at again, what stays on the
/// pass's thread.
pub(crate) fn line(frames: f64) {
    let [passes, shared, look_us, spread_us, answered, again, alone, changed, same, echoes, delayed, redone, lost0, lost1, lost2, fixed, still] =
        std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    if passes == 0 || frames <= 0.0 {
        return;
    }
    let totals = TOTALS.read();
    tracing::info!(
        "heap buffer views pass per frame ({} threads): {:.1} passes ({:.1} shared out), {:.2} ms looking ({:.2} ms \
         the threads' part); slots {:.0} answered on the threads, {:.0} looked at again on the pass's thread, {:.0} \
         in passes on one thread, of those {:.0} changed, {:.0} the same, {:.0} echoes of our own pass{}",
        threads(),
        passes as f64 / frames,
        shared as f64 / frames,
        look_us as f64 / 1e3 / frames,
        spread_us as f64 / 1e3 / frames,
        answered as f64 / frames,
        again as f64 / frames,
        alone as f64 / frames,
        changed as f64 / frames,
        same as f64 / frames,
        echoes as f64 / frames,
        if echo_check() {
            format!(
                " ({:.2} with a changed view: {:.2} delayed, {:.2} lost, of those {:.2} with no copy yet, {:.2} with \
                 another copy, {:.2} other; {:.2} looked at again late; lost then fixed by a later pass {:.2}, lost and still \
                 wrong {:.2}; totals since the start: lost {} = fixed {} + still {} + written again {} + no room {} + forgotten with their heap {} + pending {})",
                (delayed + lost0 + lost1 + lost2) as f64 / frames,
                delayed as f64 / frames,
                (lost0 + lost1 + lost2) as f64 / frames,
                lost0 as f64 / frames,
                lost1 as f64 / frames,
                lost2 as f64 / frames,
                redone as f64 / frames,
                fixed as f64 / frames,
                still as f64 / frames,
                totals.0,
                totals.1,
                totals.2,
                totals.3,
                totals.4,
                totals.5,
                totals.6,
            )
        } else if echo_skip() {
            skip_tail(redone, frames)
        } else {
            String::new()
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn variables() {
        assert_eq!(threads_of(None), 4);
        assert_eq!(threads_of(Some("")), 4);
        assert_eq!(threads_of(Some(" 1 ")), 1);
        assert_eq!(threads_of(Some("0")), 1);
        assert_eq!(threads_of(Some("3")), 3);
        assert_eq!(threads_of(Some("64")), 4);
        assert_eq!(threads_of(Some("off")), 4);
        assert_eq!(share_of(None), 512);
        assert_eq!(share_of(Some("0")), 512);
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

    /// The micro-bench: 8,000 slots of a look of about 2 microseconds that
    /// writes nothing, on one thread and on four.
    /// `cargo test -p leonida-gpu --lib viewpass::tests::bench -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench"]
    fn bench() {
        use std::time::Instant;
        let slots: Vec<u32> = (0..8000).collect();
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
        let run = |threads: usize| {
            let mut best = f64::MAX;
            let mut sum = 0u64;
            for _ in 0..20 {
                let started = Instant::now();
                look_in_order(&slots, threads, SHARE, look, |_, item, p: Option<u64>| {
                    sum = sum.wrapping_add(p.unwrap_or_else(|| look(item).unwrap()));
                });
                best = best.min(started.elapsed().as_secs_f64() * 1e3);
            }
            (best, sum)
        };
        let (one, a) = run(1);
        let (four, b) = run(4);
        assert_eq!(a, b);
        println!(
            "view pass, 8000 slots: 1 thread {one:.2} ms, 4 threads {four:.2} ms ({:.2}x)",
            one / four
        );
    }
}
