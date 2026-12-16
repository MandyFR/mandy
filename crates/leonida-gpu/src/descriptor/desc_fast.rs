//! The descriptor paths without a lock (`LEONIDA_DESC_FAST`, off by default):
//! the log of host copy changes as a ring read by sequence numbers
//! ([`AtomicChangeRing`], `super::stage`), and the dynamic slots of a view
//! heap as a bitmap taken with atomic operations ([`AtomicSlotPool`],
//! `super::host`). Ported from a GPL-3.0 port (see docs/credits.md).

#![deny(unsafe_code)]

use std::sync::{
    Mutex, OnceLock,
    atomic::{
        AtomicU32, AtomicU64,
        Ordering::{Acquire, Relaxed, Release, SeqCst},
        fence,
    },
};

pub(crate) fn env_enabled() -> bool {
    crate::perf_flags::desc_fast()
}

pub(crate) fn enabled() -> bool {
    #[cfg(test)]
    match TEST_DESC_FAST_OVERRIDE.load(Relaxed) {
        1 => return false,
        2 => return true,
        _ => {}
    }
    env_enabled()
}

#[cfg(test)]
pub(crate) static TEST_DESC_FAST_OVERRIDE: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(0);

#[cfg(test)]
pub(crate) struct DescFastOverride {
    previous: u8,
    _guard: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl DescFastOverride {
    pub(crate) fn new(enabled: bool) -> Self {
        Self::set(if enabled { 2 } else { 1 })
    }

    pub(crate) fn use_env() -> Self {
        Self::set(0)
    }

    fn set(mode: u8) -> Self {
        static LOCK: Mutex<()> = Mutex::new(());
        let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let previous = TEST_DESC_FAST_OVERRIDE.swap(mode, Relaxed);
        Self { previous, _guard: guard }
    }
}

#[cfg(test)]
impl Drop for DescFastOverride {
    fn drop(&mut self) {
        TEST_DESC_FAST_OVERRIDE.store(self.previous, Relaxed);
    }
}

/// What the lock-free paths did, counted for the INFO line a minute.
#[derive(Clone, Copy)]
enum Stat {
    /// Changes published to the ring.
    Pushed,
    /// Questions "was this range changed since": asked, and answered
    /// "yes" for want of history (the ring had wrapped).
    Met,
    MetWrapped,
    /// Asks for the changes between two counts, and those the ring no
    /// longer had whole.
    Changes,
    ChangesLost,
    /// Slot runs taken by the bitmap, of which after a search across words;
    /// runs refused; runs given back.
    Taken,
    TakenAcross,
    Refused,
    Given,
}

const STATS: usize = Stat::Given as usize + 1;
const STRIPES: usize = 16;
/// How many counts of one stripe between two looks at the clock.
const LOOK_EVERY: u64 = 1024;
const REPORT_EVERY_MS: u64 = 60_000;

/// One stripe of counters on lines of its own, so recording threads that
/// count do not write the lines of each other.
#[repr(align(64))]
struct Stripe([AtomicU64; STATS]);

static COUNTS: [Stripe; STRIPES] = [const { Stripe([const { AtomicU64::new(0) }; STATS]) }; STRIPES];

/// Counts one `stat`, in the stripe the calling thread's stack falls in (no
/// thread-local, which would need a destructor), and says the minute's line
/// when it is due.
fn count(stat: Stat) {
    let marker = 0u8;
    let page = (std::ptr::addr_of!(marker) as usize) >> 12;
    let at = page.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (usize::BITS - 4);
    let now = COUNTS[at % STRIPES].0[stat as usize].fetch_add(1, Relaxed) + 1;
    if now % LOOK_EVERY == 0 {
        report_if_due();
    }
}

fn report_if_due() {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    static LAST_MS: AtomicU64 = AtomicU64::new(0);
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
    let last = LAST_MS.load(Relaxed);
    if now.saturating_sub(last) < REPORT_EVERY_MS || LAST_MS.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let mut total = [0u64; STATS];
    for stripe in &COUNTS {
        for (sum, one) in total.iter_mut().zip(&stripe.0) {
            *sum += one.swap(0, Relaxed);
        }
    }
    let of = |stat: Stat| total[stat as usize];
    tracing::info!(
        "perf: descriptors without a lock, last {} s: {} copy changes published; {} questions of which {} answered \
         yes for the ring's wrap; {} change lists asked of which {} lost; {} slot runs taken ({} by a search across \
         words), {} refused, {} given back (LEONIDA_DESC_FAST)",
        (now - last) / 1000,
        of(Stat::Pushed),
        of(Stat::Met),
        of(Stat::MetWrapped),
        of(Stat::Changes),
        of(Stat::ChangesLost),
        of(Stat::Taken),
        of(Stat::TakenAcross),
        of(Stat::Refused),
        of(Stat::Given),
    );
}

#[repr(align(64))]
struct CachePaddedCursor(AtomicU32);

/// Each claimed bit belongs to its allocator until that owner gives it back.
/// Bits acquired during a multiword claim stay private until the claim succeeds.
pub(crate) struct AtomicSlotPool {
    total: u32,
    bits: Box<[AtomicU64]>,
    kept_mask: Box<[AtomicU64]>,
    cursor: CachePaddedCursor,
    free: AtomicU32,
}

fn low_bits(len: u32) -> u64 {
    if len == 64 { u64::MAX } else { (1 << len) - 1 }
}

/// The mask of a nonempty interval within word `w`.
fn word_mask(w: usize, start: u32, end: u32) -> u64 {
    let base = w as u32 * 64;
    let first = start.saturating_sub(base);
    let last = (end - base).min(64);
    low_bits(last) & !low_bits(first)
}

impl AtomicSlotPool {
    pub(crate) fn new(total: u32) -> Self {
        let words = total.div_ceil(64) as usize;
        let padding = if total.is_multiple_of(64) { 0 } else { !low_bits(total % 64) };
        Self {
            total,
            bits: (0..words)
                .map(|w| AtomicU64::new(if w + 1 == words { padding } else { 0 }))
                .collect(),
            kept_mask: (0..words).map(|_| AtomicU64::new(0)).collect(),
            cursor: CachePaddedCursor(AtomicU32::new(0)),
            free: AtomicU32::new(total),
        }
    }

    /// Includes in-flight allocations and releases until their accounting is
    /// complete. Callers use the bitmap itself to decide slot ownership.
    #[cfg(any(test, feature = "diagnostics"))]
    pub(crate) fn free(&self) -> u32 {
        let free = self.free.load(Relaxed);
        // A taker can debit a slot before its releaser credits it.
        if free <= self.total { free } else { 0 }
    }

    pub(crate) fn alloc(&self, n: u32) -> Option<u32> {
        let found = self.take(n);
        count(if found.is_some() { Stat::Taken } else { Stat::Refused });
        found
    }

    fn take(&self, n: u32) -> Option<u32> {
        if n == 0 || n > self.total {
            return None;
        }
        let words = self.bits.len();
        let cursor = self.cursor.0.load(Relaxed) as usize % words;
        for offset in 0..words {
            let w = (cursor + offset) % words;
            let word = &self.bits[w];
            let mut bits = word.load(Relaxed);
            match n {
                1 => {
                    while bits != u64::MAX {
                        let bit = (!bits).trailing_zeros();
                        let mask = 1 << bit;
                        let prev = word.fetch_or(mask, Acquire);
                        bits = prev | mask;
                        if prev & mask == 0 {
                            self.claimed(n, w, bits == u64::MAX);
                            return Some(w as u32 * 64 + bit);
                        }
                    }
                }
                64 => {
                    if bits == 0 && word.compare_exchange(0, u64::MAX, Acquire, Relaxed).is_ok() {
                        self.claimed(n, w, true);
                        return Some(w as u32 * 64);
                    }
                }
                _ if n < 64 => {
                    while let Some(bit) = zero_run(bits, n) {
                        let claimed = bits | (low_bits(n) << bit);
                        match word.compare_exchange_weak(bits, claimed, Acquire, Relaxed) {
                            Ok(_) => {
                                self.claimed(n, w, claimed == u64::MAX);
                                return Some(w as u32 * 64 + bit);
                            }
                            Err(current) => bits = current,
                        }
                    }
                }
                _ => break,
            }
        }
        if n == 1 {
            return None;
        }

        // Search from the physical start so a run through the cursor is seen.
        count(Stat::TakenAcross);
        let mut from = 0;
        while let Some(start) = self.find_run(from, n) {
            let end = start + n;
            let first = (start / 64) as usize;
            let last = ((end - 1) / 64) as usize;
            let mut w = first;
            while w <= last {
                let mask = word_mask(w, start, end);
                let old = self.bits[w].load(Relaxed);
                if old & mask != 0 || self.bits[w].compare_exchange(old, old | mask, Acquire, Relaxed).is_err() {
                    break;
                }
                w += 1;
            }
            if w > last {
                self.claimed(n, last, self.bits[last].load(Relaxed) == u64::MAX);
                return Some(start);
            }
            for claimed in first..w {
                self.bits[claimed].fetch_and(!word_mask(claimed, start, end), Release);
            }
            from = start + 1;
        }
        None
    }

    fn claimed(&self, n: u32, word: usize, full: bool) {
        self.free.fetch_sub(n, Relaxed);
        if full {
            self.cursor.0.store(((word + 1) % self.bits.len()) as u32, Relaxed);
        }
    }

    fn find_run(&self, mut at: u32, n: u32) -> Option<u32> {
        let mut len = 0;
        while at < self.total {
            let offset = at % 64;
            let bits = self.bits[(at / 64) as usize].load(Relaxed) >> offset;
            if bits & 1 != 0 {
                at += bits.trailing_ones().min(self.total - at);
                len = 0;
            } else {
                let clear = bits.trailing_zeros().min(64 - offset);
                let start = at - len;
                len += clear;
                if len >= n {
                    return Some(start);
                }
                at += clear;
            }
        }
        None
    }

    pub(crate) fn mark_kept(&self, rel_slot: u32) {
        if rel_slot < self.total {
            self.kept_mask[(rel_slot / 64) as usize].fetch_or(1 << (rel_slot % 64), Release);
        }
    }

    pub(crate) fn clear_kept(&self, rel_slot: u32) {
        if rel_slot < self.total {
            self.kept_mask[(rel_slot / 64) as usize].fetch_and(!(1 << (rel_slot % 64)), Release);
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_kept(&self, rel_slot: u32) -> bool {
        rel_slot < self.total
            && self.kept_mask[(rel_slot / 64) as usize].load(Acquire) & (1 << (rel_slot % 64)) != 0
    }

    /// Gives back slots from an owned allocation. The callback runs before
    /// the slot can be claimed again, so it can take the old resource safely.
    pub(crate) fn release_with(&self, at: u32, n: u32, mut on_taken_kept: impl FnMut(u32)) -> u32 {
        count(Stat::Given);
        let end = at.saturating_add(n).min(self.total);
        if at >= end {
            return 0;
        }
        let first = (at / 64) as usize;
        let mut freed = 0;
        for w in first..=((end - 1) / 64) as usize {
            let taken = self.bits[w].load(Acquire) & word_mask(w, at, end);
            if taken == 0 {
                continue;
            }
            let kept = self.kept_mask[w].load(Acquire) & taken;
            let mut pending = kept;
            while pending != 0 {
                let bit = pending.trailing_zeros();
                on_taken_kept(w as u32 * 64 + bit);
                pending &= pending - 1;
            }
            if kept != 0 {
                self.kept_mask[w].fetch_and(!kept, Release);
            }
            let prev = self.bits[w].fetch_and(!taken, Release);
            freed += (prev & taken).count_ones();
        }
        if freed != 0 && self.free.fetch_add(freed, Relaxed) == 0 {
            self.cursor.0.store(first as u32, Relaxed);
        }
        freed
    }
}

fn zero_run(mut bits: u64, n: u32) -> Option<u32> {
    let mut offset = 0;
    while offset <= 64 - n {
        let clear = bits.trailing_zeros().min(64 - offset);
        if clear >= n {
            return Some(offset);
        }
        bits >>= clear;
        let taken = bits.trailing_ones();
        offset += clear + taken;
        if taken == 64 {
            break;
        }
        bits >>= taken;
    }
    None
}

const CHANGE_RING_CAP: usize = 4096;

#[derive(Default)]
struct ChangeSlot {
    seq_before: AtomicU64,
    start: AtomicU64,
    end: AtomicU64,
    seq_after: AtomicU64,
}

pub(crate) struct AtomicChangeRing {
    slots: Box<[ChangeSlot]>,
    mask: usize,
    write_lock: Mutex<()>,
    head_seq: AtomicU64,
}

impl AtomicChangeRing {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn new() -> Self {
        Self::with_capacity(CHANGE_RING_CAP)
    }

    pub(crate) fn with_capacity(min_cap: usize) -> Self {
        let cap = min_cap.max(CHANGE_RING_CAP).next_power_of_two();
        Self {
            slots: (0..cap).map(|_| ChangeSlot::default()).collect(),
            mask: cap - 1,
            write_lock: Mutex::new(()),
            head_seq: AtomicU64::new(0),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn push(&self, start: u64, end: u64) -> u64 {
        self.publish(start, end, None)
    }

    /// Publishes the legacy sequence under the same writer lock as the head.
    pub(crate) fn push_with_seq(&self, start: u64, end: u64, published: &AtomicU64) {
        self.publish(start, end, Some(published));
    }

    fn publish(&self, start: u64, end: u64, published: Option<&AtomicU64>) -> u64 {
        count(Stat::Pushed);
        let _writer = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let seq = self.head_seq.load(Relaxed) + 1;
        let slot = &self.slots[seq as usize & self.mask];
        slot.seq_before.store(seq, Relaxed);
        fence(Release);
        slot.start.store(start, Relaxed);
        slot.end.store(end, Relaxed);
        slot.seq_after.store(seq, Release);
        self.head_seq.store(seq, SeqCst);
        if let Some(published) = published {
            published.store(seq, SeqCst);
        }
        seq
    }

    pub(crate) fn seq(&self) -> u64 {
        self.head_seq.load(SeqCst)
    }

    fn read(&self, seq: u64) -> Option<(u64, u64)> {
        let slot = &self.slots[seq as usize & self.mask];
        if slot.seq_after.load(Acquire) != seq {
            return None;
        }
        let start = slot.start.load(Relaxed);
        let end = slot.end.load(Relaxed);
        // If either payload load saw a newer write, these fences synchronize
        // through that atomic and make the newer seq_before visible here.
        fence(Acquire);
        (slot.seq_before.load(Relaxed) == seq).then_some((start, end))
    }

    pub(crate) fn met_since(&self, stamp: u64, range: (u64, u64)) -> bool {
        count(Stat::Met);
        let head = self.head_seq.load(Acquire);
        if head <= stamp {
            return false;
        }
        let cap = self.slots.len() as u64;
        if head - stamp >= cap {
            count(Stat::MetWrapped);
            return true;
        }
        (stamp + 1..=head).rev().any(|seq| {
            self.read(seq).is_none_or(|(start, end)| start < range.1 && range.0 < end)
        })
    }

    pub(crate) fn changes_in(&self, after: u64, upto: u64) -> Option<Vec<(u64, u64)>> {
        if upto <= after {
            return Some(Vec::new());
        }
        count(Stat::Changes);
        let cap = self.slots.len() as u64;
        if upto - after >= cap || upto > self.head_seq.load(Acquire) {
            count(Stat::ChangesLost);
            return None;
        }
        let found: Option<Vec<_>> = (after + 1..=upto).rev().map(|seq| self.read(seq)).collect();
        if found.is_none() {
            count(Stat::ChangesLost);
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Barrier, atomic::{AtomicBool, Ordering::AcqRel}};

    #[test]
    fn atomic_slot_pool_8thread_no_duplicates_and_exact_reclaim() {
        let total = 2048 + 13;
        let pool = AtomicSlotPool::new(total);
        let live: Vec<_> = (0..total).map(|_| AtomicBool::new(false)).collect();
        let barrier = Barrier::new(8);
        std::thread::scope(|scope| {
            for worker in 0..8 {
                let (pool, live, barrier) = (&pool, &live, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    for turn in 0..512 {
                        let n = [1, 16, 64, 128][(turn + worker) % 4];
                        let at = (0..1000).find_map(|_| {
                            let found = pool.alloc(n);
                            if found.is_none() {
                                std::thread::yield_now();
                            }
                            found
                        }).expect("room for all eight owners");
                        assert!(at + n <= total);
                        let mark = |slot: u32| (slot as usize + worker + turn).is_multiple_of(3);
                        for slot in at..at + n {
                            assert!(!live[slot as usize].swap(true, AcqRel), "overlap at {slot}");
                            assert!(!pool.is_kept(slot));
                            if mark(slot) {
                                pool.mark_kept(slot);
                            }
                        }

                        let mut next = (at..at + n).filter(|&slot| mark(slot));
                        for slot in at..at + n {
                            assert!(live[slot as usize].swap(false, AcqRel));
                        }
                        let freed = pool.release_with(at, n, |slot| {
                            assert_eq!(next.next(), Some(slot));
                            assert!(pool.is_kept(slot));
                            assert_ne!(pool.bits[(slot / 64) as usize].load(Acquire) & (1 << (slot % 64)), 0);
                        });
                        assert_eq!(freed, n);
                        assert_eq!(next.next(), None);
                    }
                });
            }
        });
        assert!(live.iter().all(|slot| !slot.load(Relaxed)));
        assert_eq!(pool.free(), total);
        assert_eq!(pool.alloc(total), Some(0));
        assert_eq!(pool.alloc(1), None);
        assert_eq!(pool.release_with(0, u32::MAX, |_| panic!("stale kept bit")), total);
        assert_eq!(pool.release_with(0, total, |_| panic!("already free")), 0);
        assert_eq!(pool.free(), total);

        let short = AtomicSlotPool::new(70);
        assert_eq!(short.alloc(1), Some(0));
        assert_eq!(short.alloc(64), Some(1), "64 slots across the word boundary");
        assert_eq!(short.alloc(16), None, "the last word is padded");
        short.mark_kept(2);
        short.clear_kept(2);
        assert_eq!(short.release_with(1, 64, |_| panic!("cleared kept bit")), 64);
    }

    /// A slot given back and taken again at once keeps what its new taker
    /// put there: the release takes the old resource before the slot reads
    /// free, never the new one after (one slot, two threads, many rounds).
    #[test]
    fn atomic_slot_pool_released_slot_taken_again_keeps_the_new_takers_resource() {
        const ROUNDS: usize = 20_000;
        let pool = AtomicSlotPool::new(1);
        let kept: Mutex<Option<usize>> = Mutex::new(None);
        let barrier = Barrier::new(2);
        let retired = std::thread::scope(|scope| {
            let releaser = scope.spawn(|| {
                let mut retired = Vec::new();
                for round in 0..ROUNDS {
                    // The slot is taken and keeps this round's old resource.
                    assert_eq!(pool.alloc(1), Some(0));
                    *kept.lock().unwrap() = Some(2 * round);
                    pool.mark_kept(0);
                    barrier.wait();
                    let freed = pool.release_with(0, 1, |_| retired.extend(kept.lock().unwrap().take()));
                    assert_eq!(freed, 1);
                    barrier.wait();
                    // The taker looks at the slot before the next round.
                    barrier.wait();
                }
                retired
            });
            let mut lost = 0;
            for round in 0..ROUNDS {
                barrier.wait();
                // Take the slot as soon as it reads free, and keep a new resource.
                while pool.alloc(1).is_none() {
                    std::hint::spin_loop();
                }
                let old = {
                    let mut slot = kept.lock().unwrap();
                    pool.mark_kept(0);
                    slot.replace(2 * round + 1)
                };
                assert_ne!(old, Some(2 * round + 1));
                barrier.wait();
                if *kept.lock().unwrap() != Some(2 * round + 1) {
                    lost += 1;
                }
                // Gives the slot back as the round's start expects it taken.
                pool.release_with(0, 1, |_| {
                    kept.lock().unwrap().take();
                });
                barrier.wait();
            }
            assert_eq!(lost, 0, "the new taker's resource was taken from it");
            releaser.join().unwrap()
        });
        assert!(retired.iter().all(|r| r % 2 == 0), "a new taker's resource was retired");
        assert!(retired.len() <= ROUNDS);
    }

    #[test]
    fn atomic_change_ring_8thread_no_missed_overlap_and_wrap_conservative() {
        let ring = AtomicChangeRing::new();
        let stamp = ring.seq();
        assert!(!ring.met_since(stamp, (0, 8)));
        assert_eq!(ring.push(0, 8), stamp + 1);
        assert_eq!(ring.push(16, 24), stamp + 2);
        assert!(!ring.met_since(stamp, (8, 16)));
        assert_eq!(ring.changes_in(stamp, stamp + 2), Some(vec![(16, 24), (0, 8)]));

        let barrier = Barrier::new(10);
        std::thread::scope(|scope| {
            for writer in 0..2 {
                let (ring, barrier) = (&ring, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    for i in 0..CHANGE_RING_CAP as u64 {
                        let start = (i * 2 + writer + 2) * 16;
                        ring.push(start, start + 8);
                    }
                });
            }
            for _ in 0..8 {
                let (ring, barrier) = (&ring, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    for _ in 0..2048 {
                        assert!(ring.met_since(stamp, (1, 2)));
                        let head = ring.seq();
                        if let Some(changes) = ring.changes_in(head - 1, head) {
                            let [(start, end)] = changes[..] else { panic!("one change per sequence") };
                            assert_eq!(start % 16, 0);
                            assert_eq!(end, start + 8);
                            assert!(ring.met_since(head - 1, (start, end)));
                        }
                    }
                });
            }
        });
        assert!(ring.met_since(stamp, (u64::MAX - 1, u64::MAX)));
        assert_eq!(ring.changes_in(stamp, ring.seq()), None);
        assert_eq!(ring.changes_in(stamp, stamp + 1), None);
    }

    #[test]
    fn atomic_change_ring_with_capacity_retains_streaming_bursts() {
        let ring = AtomicChangeRing::with_capacity(1 << 14);
        let before = ring.seq();
        for i in 0..8192u64 {
            let start = (i + 1) * 64;
            ring.push(start, start + 32);
        }
        let after = ring.seq();
        let changes = ring.changes_in(before, after).expect("burst within configured capacity must not overflow");
        assert_eq!(changes.len(), 8192);
        assert!(!ring.met_since(before, (0, 64)));
        assert!(ring.met_since(before, (64 * 4000, 64 * 4000 + 4)));
    }
}
