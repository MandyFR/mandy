//! Counts of descriptor writes, to tell a table that was not written since from one that was, without reading its
//! records (`LEONIDA_TABLE_WRITE_COUNTERS=1`).
//!
//! Counting the writes into the title's persistent table objects needs a front end that names them; here no
//! table is named, so a counter stands for each 16 slots (512 bytes of
//! a heap) by address, and a table is stamped with what the counters of its slots add up to. `State::tables` made
//! each fresh table's key by reading and hashing all its records at every bind; with the counters it reads none.
//!
//! What the stamp misses is a record the title writes as bytes, with no descriptor call: a key made of the stamp
//! would not change for it. Hence the switch is off by default, and the diagnostics builds can still hash the
//! records beside it (`LEONIDA_TABLE_WRITE_CHECK=1`): each stale hit is counted ([`stale_line`]).

use std::sync::atomic::{AtomicU64, Ordering};

/// A counter for each `1 << SHIFT` bytes of address: 16 slots of 32 bytes.
const SHIFT: u32 = 9;
/// Counters; the address bits above them fold in, so that distant heaps share some: a table then looks written
/// when another's slots were, never the other way round.
const BUCKETS: usize = 1 << 16;

/// The counters: plain data, no destructor.
pub(crate) struct Counters {
    buckets: [AtomicU64; BUCKETS],
    /// Every counter at once, for a write too long to go through them one by one.
    all: AtomicU64,
}

impl Counters {
    #[allow(clippy::declare_interior_mutable_const)]
    const fn new() -> Counters {
        Counters { buckets: [const { AtomicU64::new(0) }; BUCKETS], all: AtomicU64::new(0) }
    }

    /// The bytes `[at, at + len)` of a heap were written (called after the write).
    pub(crate) fn written(&self, at: u64, len: u64) {
        if len == 0 {
            return;
        }
        let first = at >> SHIFT;
        let last = at.saturating_add(len - 1) >> SHIFT;
        if last - first >= BUCKETS as u64 {
            self.all.fetch_add(1, Ordering::Release);
            return;
        }
        for b in first..=last {
            self.buckets[b as usize % BUCKETS].fetch_add(1, Ordering::Release);
        }
    }

    /// What the writes into `[at, at + len)` so far make: another number once any of them reached a slot of it
    /// (or of a slot sharing its counter).
    ///
    /// The address is in the stamp: two tables of one heap and one size that were each written once, in different
    /// places, stamp differently (as a key with `content_tables`, which has no address of its own, must).
    pub(crate) fn stamp(&self, at: u64, len: u64) -> u64 {
        let mut h = mix(self.all.load(Ordering::Acquire), at);
        if len == 0 {
            return h;
        }
        let first = at >> SHIFT;
        let last = at.saturating_add(len - 1) >> SHIFT;
        if last - first >= BUCKETS as u64 {
            // Every counter, once: past that they repeat.
            for c in &self.buckets {
                h = mix(h, c.load(Ordering::Acquire));
            }
            return h;
        }
        for b in first..=last {
            h = mix(h, self.buckets[b as usize % BUCKETS].load(Ordering::Acquire));
        }
        h
    }
}

fn mix(h: u64, v: u64) -> u64 {
    let p = u128::from(h ^ v.wrapping_mul(0xbf58_476d_1ce4_e5b9)) * 0x94d0_49bb_1331_11eb_u128;
    (p as u64 ^ (p >> 64) as u64).rotate_left(17)
}

static COUNTERS: Counters = Counters::new();

/// Whether the key of a fresh table is its stamp (`LEONIDA_TABLE_WRITE_COUNTERS=1`) and not the hash of its
/// records. Off by default: see the module's account of what it misses.
#[cfg(windows)]
pub(crate) fn on() -> bool {
    crate::asked!("LEONIDA_TABLE_WRITE_COUNTERS")
}

#[cfg(not(windows))]
pub(crate) fn on() -> bool {
    false
}

/// With the stamp as key, whether the records are hashed too, to count what the stamp would have missed
/// (`LEONIDA_TABLE_WRITE_CHECK=1`, diagnostics builds).
#[cfg(all(windows, feature = "diagnostics"))]
pub(crate) fn check() -> bool {
    crate::switch::on("LEONIDA_TABLE_WRITE_CHECK") && on()
}

/// Whether the counters are kept at all: for the stamp as key ([`on`]), or for the versions of
/// `LEONIDA_TABLES_UNCHANGED` (`crate::tables_unchanged`), which read the same counters. Neither on: every hook
/// here does nothing, as before.
#[inline]
pub(crate) fn feeding() -> bool {
    on() || crate::tables_unchanged::wanted()
}

/// Writes seen since the last line: by our copy and view calls, and by the title itself (its own stores and
/// `memcpy` into its heap, and the records the sync found changed with no call), in slots.
static SEEN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The descriptor bytes `[at, at + len)` were written through a device call.
pub(crate) fn written(at: u64, len: u64) {
    if feeding() {
        COUNTERS.written(at, len);
        if on() {
            SEEN[0].fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Whether anything listens to the title's own writes: the hooks in `port_descriptors` do nothing when not.
#[inline]
pub(crate) fn listening() -> bool {
    feeding()
}

/// The title wrote `count` slots from `first` of the heap that starts at `start` itself (a `memcpy` of its own into
/// the heap, or stores `port_descriptors` was told of): their counters move. Does nothing unless the counters are on.
pub(crate) fn title_slots(start: u64, first: u32, count: u32) {
    if feeding() {
        title_slots_into(&COUNTERS, &SEEN[1], start, first, count);
    }
}

/// Same, at the moment of the title's `memcpy`, before the marks are taken: the counters move, the count waits for
/// the taking (which sees the same slots).
pub(crate) fn title_moved(start: u64, slot: u32) {
    if feeding() {
        COUNTERS.written(start + u64::from(slot) * 32, 32);
    }
}

/// The title's `memcpy` or `memmove` put bytes `[at, at + len)` into the marked heap, whatever they are: the
/// counters over them move, a record only partly covered (the second half of one, or 8 bytes of its words) too.
/// Only for `LEONIDA_TABLES_UNCHANGED`: the stamp as key keeps what it did.
pub(crate) fn title_bytes(at: u64, len: u64) {
    if crate::tables_unchanged::wanted() {
        COUNTERS.written(at, len);
    }
}

/// The marks of `count` slots from `first` of the heap at `start` are about to be cleared
/// (`port_descriptors::take`): their counters move first, so that a table found with no mark over it also finds
/// its version moved. Only for `LEONIDA_TABLES_UNCHANGED`.
pub(crate) fn title_marked(start: u64, first: u32, count: u32) {
    if crate::tables_unchanged::wanted() {
        COUNTERS.written(start + u64::from(first) * 32, u64::from(count) * 32);
    }
}

/// Something of a heap changed that no write told of (a marked heap came or went): every counter moves.
pub(crate) fn everything() {
    if feeding() {
        COUNTERS.all.fetch_add(1, Ordering::Release);
    }
}

fn title_slots_into(counters: &Counters, seen: &AtomicU64, start: u64, first: u32, count: u32) {
    counters.written(start + u64::from(first) * 32, u64::from(count) * 32);
    seen.fetch_add(u64::from(count), Ordering::Relaxed);
}

/// With the frame line: the writes seen per frame, by copy call and by the title (`LEONIDA_TABLE_WRITE_COUNTERS=1`).
pub(crate) fn line(frames: f64) {
    if !on() {
        return;
    }
    let [by_call, by_title] = [0, 1].map(|i| SEEN[i].swap(0, Ordering::Relaxed));
    if by_call + by_title == 0 {
        return;
    }
    let f = frames.max(1.0);
    tracing::info!(
        "table write counters (LEONIDA_TABLE_WRITE_COUNTERS), per frame: {:.0} writes seen by our copy and view calls, {:.0} slots by the title itself",
        by_call as f64 / f,
        by_title as f64 / f
    );
}

/// `sync_heaps` found these records (slot numbers of the heap that starts at `start`, `step` bytes each) changed
/// in the title's memory with no descriptor call: their counters move.
pub(crate) fn synced(start: u64, step: u64, changed: &[u32]) {
    if feeding() {
        synced_into(&COUNTERS, start, step, changed);
        if on() {
            SEEN[1].fetch_add(changed.len() as u64, Ordering::Relaxed);
        }
    }
}

pub(crate) fn synced_into(counters: &Counters, start: u64, step: u64, changed: &[u32]) {
    for &index in changed {
        counters.written(start + u64::from(index) * step, step);
    }
}

/// The stamp of the slots `[at, at + len)` ([`Counters::stamp`]).
pub(crate) fn stamp(at: u64, len: u64) -> u64 {
    COUNTERS.stamp(at, len)
}

/// Stale hits found by the check, and tables checked, since the last frame line.
#[cfg(all(windows, feature = "diagnostics"))]
static CHECKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A table found again by its stamp: `same` is whether its records still hash as they did.
#[cfg(all(windows, feature = "diagnostics"))]
pub(crate) fn checked(same: bool) {
    CHECKED[0].fetch_add(1, Ordering::Relaxed);
    if !same {
        CHECKED[1].fetch_add(1, Ordering::Relaxed);
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tracing::warn!(
                "LEONIDA_TABLE_WRITE_COUNTERS: a table's stamp was the same and its records were not (a record written \
                 without a descriptor call; said once, counted)"
            );
        });
    }
}

/// For the frame lines: the tables the check looked at and the stale ones, if it ran.
#[cfg(all(windows, feature = "diagnostics"))]
pub(crate) fn stale_line(frames: f64) {
    let [looked, stale] = [0, 1].map(|i| CHECKED[i].swap(0, Ordering::Relaxed));
    if looked == 0 {
        return;
    }
    let f = frames.max(1.0);
    tracing::info!(
        "table write counters (LEONIDA_TABLE_WRITE_COUNTERS), per frame: {:.1} tables found by stamp, {:.1} of them stale \
         (records changed with no descriptor call)",
        looked as f64 / f,
        stale as f64 / f
    );
}

/// A set of counters of its own, all zero, for the tests of `crate::tables_unchanged`.
#[cfg(test)]
pub(crate) fn counters_for_tests() -> Box<Counters> {
    // SAFETY: all zero is a valid `Counters` (atomics); boxed from zeroed memory, not built on the stack.
    unsafe {
        let layout = std::alloc::Layout::new::<Counters>();
        let p = std::alloc::alloc_zeroed(layout).cast::<Counters>();
        assert!(!p.is_null());
        Box::from_raw(p)
    }
}

#[cfg(test)]
mod tests {
    use super::{BUCKETS, Counters};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn counters() -> Box<Counters> {
        // SAFETY: all zero is a valid `Counters` (atomics); boxed from zeroed memory, not built on the stack.
        unsafe {
            let layout = std::alloc::Layout::new::<Counters>();
            let p = std::alloc::alloc_zeroed(layout).cast::<Counters>();
            assert!(!p.is_null());
            Box::from_raw(p)
        }
    }

    fn hash(records: &[[u32; 3]]) -> u64 {
        records.iter().fold(0xcbf2_9ce4_8422_2325, |h, r| {
            r.iter().fold(h, |h, &w| (h ^ u64::from(w)).wrapping_mul(0x100_0000_01b3))
        })
    }

    /// Whatever is written through the counters, a table whose stamp is the same holds the same records, and one
    /// whose records changed has another stamp: the counters give the answer the hash gave.
    #[test]
    fn stamp_agrees_with_the_hash_of_the_records() {
        let c = counters();
        let base = 0x7000_0000_0000u64;
        let slots = 200usize;
        let mut heap = vec![[0u32; 3]; slots];
        let mut seed = 0x1234_5678_9abc_def1u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        // Tables as the title binds them: a start and a length in slots.
        let tables = [(0usize, 7usize), (3, 40), (16, 16), (100, 100), (150, 50)];
        let mut seen: Vec<Vec<(u64, u64)>> = vec![Vec::new(); tables.len()];
        for step in 0..4000 {
            // A write of some slots, or none this step.
            if next() % 3 != 0 {
                let at = (next() % slots as u64) as usize;
                let len = 1 + (next() % 20) as usize;
                let len = len.min(slots - at);
                for r in &mut heap[at..at + len] {
                    *r = [next() as u32 % 7, next() as u32 % 7, next() as u32 % 7];
                }
                c.written(base + at as u64 * 32, len as u64 * 32);
            }
            for (t, &(first, n)) in tables.iter().enumerate() {
                let stamp = c.stamp(base + first as u64 * 32, n as u64 * 32);
                let h = hash(&heap[first..first + n]);
                for &(s, old) in &seen[t] {
                    if s == stamp {
                        assert_eq!(old, h, "stale stamp, step {step}, table {t}");
                    }
                }
                if !seen[t].contains(&(stamp, h)) {
                    seen[t].push((stamp, h));
                }
            }
        }
    }

    /// A write reaches the counters of each slot it covers, and a write elsewhere does not move a table's stamp.
    #[test]
    fn a_write_elsewhere_leaves_the_stamp() {
        let c = counters();
        let base = 0x7000_0000_0000u64;
        let before = c.stamp(base, 32 * 16);
        c.written(base + 32 * 16, 32 * 16);
        assert_eq!(c.stamp(base, 32 * 16), before);
        c.written(base + 32 * 15, 32);
        assert_ne!(c.stamp(base, 32 * 16), before);
    }

    /// Two tables of one heap and one size, each written once in a place of its own, do not share a stamp.
    #[test]
    fn two_tables_of_one_heap_and_size_stamp_apart() {
        let c = counters();
        let base = 0x7000_0000_0000u64;
        c.written(base, 32);
        c.written(base + 32 * 64, 32);
        let (a, b) = (c.stamp(base, 32 * 16), c.stamp(base + 32 * 64, 32 * 16));
        assert_ne!(a, b);
        // Not written at all, they differ too.
        let c = counters();
        assert_ne!(c.stamp(base, 32 * 16), c.stamp(base + 32 * 64, 32 * 16));
    }

    /// A record changed as bytes and found by the sync moves the stamp of the tables over it, and only those.
    #[test]
    fn a_record_found_by_the_sync_moves_the_stamp() {
        let c = counters();
        let start = 0x7000_0000_0000u64;
        let (over, beside) = (c.stamp(start, 32 * 16), c.stamp(start + 32 * 32, 32 * 16));
        super::synced_into(&c, start, 32, &[5, 6]);
        assert_ne!(c.stamp(start, 32 * 16), over);
        assert_eq!(c.stamp(start + 32 * 32, 32 * 16), beside);
        // Records either side of a counter's range move both.
        let (a, b) = (c.stamp(start + 32 * 64, 32 * 16), c.stamp(start + 32 * 80, 32 * 16));
        super::synced_into(&c, start, 32, &[79, 80]);
        assert_ne!(c.stamp(start + 32 * 64, 32 * 16), a);
        assert_ne!(c.stamp(start + 32 * 80, 32 * 16), b);
    }

    /// Slots the title wrote itself move the stamp of the tables over them, and are counted apart from calls.
    #[test]
    fn a_title_write_moves_the_stamp_and_is_counted() {
        let c = counters();
        let seen = AtomicU64::new(0);
        let start = 0x7000_0000_0000u64;
        let (over, beside) = (c.stamp(start + 32 * 16, 32 * 16), c.stamp(start + 32 * 64, 32 * 16));
        super::title_slots_into(&c, &seen, start, 20, 3);
        assert_ne!(c.stamp(start + 32 * 16, 32 * 16), over);
        assert_eq!(c.stamp(start + 32 * 64, 32 * 16), beside);
        assert_eq!(seen.load(Ordering::Relaxed), 3);
    }

    /// With the counters off (the test's environment), the hooks do nothing at all.
    #[test]
    fn nothing_is_done_when_nobody_listens() {
        assert!(!super::listening());
        let before = super::stamp(0x1000, 32);
        super::title_slots(0, 0, 100);
        super::written(0x1000, 32);
        assert_eq!(super::stamp(0x1000, 32), before);
        assert_eq!(super::SEEN[0].load(Ordering::Relaxed) + super::SEEN[1].load(Ordering::Relaxed), 0);
    }

    /// A write longer than the counters go through moves every stamp.
    #[test]
    fn a_very_long_write_moves_everything() {
        let c = counters();
        let before = c.stamp(0x1000, 32);
        c.written(0, (BUCKETS as u64 + 1) << 9);
        assert_ne!(c.stamp(0x1000, 32), before);
    }
}
