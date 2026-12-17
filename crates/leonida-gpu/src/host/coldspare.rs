//! The lists' scratch chunks no list holds, bounded and given back when cold
//! (`LEONIDA_BIND_SPARE_TRIM`, off by default).
//!
//! Without it up to 128 MiB of them are kept for the whole run
//! (`super::SPARE_MOST`), most of it in the card's memory. Here at most
//! 64 MiB are, 32 on a tight card ([`Spare::with_budget`]), and a chunk of
//! the card's that stayed unused through two windows of frames, or one while
//! the card is past its target, is released on a thread of its own, down to
//! 16 MiB kept (8 over the budget).
//!
//! **Why a released chunk is never read.** A chunk comes here when its list
//! gives its scratch back, at the list's reset or drop, which the layer does
//! once the submissions of the list have finished: no list names a chunk
//! kept here and nothing on the card reads it. That is already what lets the
//! next list write over it, and what lets one past the limit go at once.
//! Source: `docs/credits.md`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::{ALIVE, Chunk, SCRATCH_CHUNK, SCRATCH_FIRST};

/// The most bytes of chunks kept while no list holds them.
const SPARE_MOST: u64 = 64 << 20;
const SPARE_MOST_TIGHT: u64 = 32 << 20;

/// The two sizes handed out by HostList::scratch_at share one byte limit.
/// Keep the most recently returned chunk of each size at the end of its stack.
struct Spare<T> {
    first: Vec<T>,
    full: Vec<T>,
    bytes: u64,
    card_bytes: u64,
    is_card: fn(&T) -> bool,
    unused: [usize; 2],
    min_unused: [usize; 2],
    prev_min: [usize; 2],
    window_frame: u64,
    last_alloc_frame: [u64; 2],
    cap: u64,
}

impl<T> Spare<T> {
    #[cfg(test)]
    fn new() -> Self {
        Self::with_card(|_| false)
    }

    #[cfg(test)]
    fn with_card(is_card: fn(&T) -> bool) -> Self {
        Self::with_budget(is_card, false)
    }

    fn with_budget(is_card: fn(&T) -> bool, tight: bool) -> Self {
        // Preallocate both stacks so returns never grow them under the lock.
        let cap = if tight { SPARE_MOST_TIGHT } else { SPARE_MOST };
        Spare {
            first: Vec::with_capacity((cap / SCRATCH_FIRST) as usize),
            full: Vec::with_capacity((cap / SCRATCH_CHUNK) as usize),
            bytes: 0,
            card_bytes: 0,
            is_card,
            unused: [0; 2],
            min_unused: [0; 2],
            prev_min: [0; 2],
            window_frame: 0,
            last_alloc_frame: [0; 2],
            cap,
        }
    }

    fn take(&mut self, size: u64) -> Option<T> {
        let chunk = match size {
            SCRATCH_FIRST => self.first.pop()?,
            SCRATCH_CHUNK => self.full.pop()?,
            _ => return None,
        };
        self.bytes -= size;
        if (self.is_card)(&chunk) {
            self.card_bytes -= size;
            let bin = usize::from(size == SCRATCH_CHUNK);
            self.unused[bin] -= 1;
            self.min_unused[bin] = self.min_unused[bin].min(self.unused[bin]);
        }
        Some(chunk)
    }

    /// Admit chunks in return order. Leave the rest in the caller's vector
    /// so their resources can be freed after unlocking the pool.
    fn give(&mut self, chunks: &mut Vec<(T, u64)>) {
        let cap = self.cap;
        let kept = chunks.extract_if(.., |&mut (_, size)| {
            if !matches!(size, SCRATCH_FIRST | SCRATCH_CHUNK) || size > cap.saturating_sub(self.bytes) {
                return false;
            }
            self.bytes += size;
            true
        });
        for (chunk, size) in kept {
            if (self.is_card)(&chunk) {
                self.card_bytes += size;
                self.unused[usize::from(size == SCRATCH_CHUNK)] += 1;
            }
            if size == SCRATCH_FIRST {
                self.first.push(chunk);
            } else {
                self.full.push(chunk);
            }
        }
    }
}

static SPARE_CARD_BYTES: AtomicU64 = AtomicU64::new(0);

// Both pools pop the hot end. Extract only a bounded number from the cold
// end, preserving order and never releasing the removed resources here.
fn drain_cold<T>(bin: &mut Vec<T>, count: usize, eligible: fn(&T) -> bool, removed: &mut Vec<T>) {
    if count != 0 {
        removed.extend(bin.extract_if(.., |c| eligible(c)).take(count));
    }
}

const PRESSURE_WINDOW: u64 = 45;
const ALLOCATION_COOLDOWN: u64 = 90;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrimPressure {
    Calm,
    Target,
    OverBudget,
}

impl<T> Spare<T> {
    fn trim(&mut self, frame: u64, level: TrimPressure) -> Vec<T> {
        let pressure = level != TrimPressure::Calm;
        let window = if pressure { PRESSURE_WINDOW } else { 120 };
        let mut removed = Vec::new();
        if frame.saturating_sub(self.window_frame) < window {
            return removed;
        }
        let floor = if level == TrimPressure::OverBudget { 8 << 20 } else { 16 << 20 };
        let mut budget = self.card_bytes.saturating_sub(floor).min(4 * SCRATCH_CHUNK);
        for (i, bin, size) in [(1, &mut self.full, SCRATCH_CHUNK), (0, &mut self.first, SCRATCH_FIRST)] {
            let ready = frame.saturating_sub(self.last_alloc_frame[i]) >= ALLOCATION_COOLDOWN;
            let cold = self.prev_min[i].min(self.min_unused[i]);
            let unused = if pressure && ready { self.min_unused[i] } else { cold };
            let n = unused.saturating_sub(1).min((budget / size) as usize);
            drain_cold(bin, n, self.is_card, &mut removed);
            self.unused[i] -= n;
            self.min_unused[i] -= n;
            let bytes = n as u64 * size;
            self.bytes -= bytes;
            self.card_bytes -= bytes;
            budget -= bytes;
        }
        self.prev_min = self.min_unused;
        self.min_unused = self.unused;
        self.window_frame = frame;
        removed
    }
}

/// Chunks released cold since the start and their bytes; chunks asked for
/// that were not kept here, made.
static TRIMMED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static MISSED: AtomicU64 = AtomicU64::new(0);

/// For `crate::cardsave`: the card's bytes kept, the chunks released cold
/// and their bytes, and the chunks made because none was kept.
pub(crate) fn counts() -> [u64; 4] {
    [
        SPARE_CARD_BYTES.load(Ordering::Relaxed),
        TRIMMED[0].load(Ordering::Relaxed),
        TRIMMED[1].load(Ordering::Relaxed),
        MISSED.load(Ordering::Relaxed),
    ]
}

fn trim_scratch<T>(spare: &Mutex<Spare<T>>, alive: &[AtomicU64; 8], frame: u64, pressure: TrimPressure) {
    let removed = {
        let mut pool = spare.lock().unwrap_or_else(|e| e.into_inner());
        let before = pool.card_bytes;
        let removed = pool.trim(frame, pressure);
        if !removed.is_empty() {
            let bytes = before - pool.card_bytes;
            for i in [1, 3] {
                alive[i].fetch_sub(removed.len() as u64, Ordering::Relaxed);
                alive[i + 1].fetch_sub(bytes, Ordering::Relaxed);
            }
            SPARE_CARD_BYTES.store(pool.card_bytes, Ordering::Relaxed);
            TRIMMED[0].fetch_add(removed.len() as u64, Ordering::Relaxed);
            TRIMMED[1].fetch_add(bytes, Ordering::Relaxed);
        }
        removed
    };
    drop(removed);
}

/// Once a second, before a submission starts (`super::sweep`).
pub(super) fn trim_idle_bind_spares() {
    static PRESSURE: AtomicBool = AtomicBool::new(false);
    if !crate::perf_flags::bind_spare_trim() {
        return;
    }
    let figures = crate::cardmem::figures();
    let over = figures.is_some_and(|f| f.budget != 0 && f.used > f.target());
    let pressure = if !PRESSURE.swap(over, Ordering::Relaxed) || !over {
        TrimPressure::Calm
    } else if figures.is_some_and(|f| f.over_budget()) {
        TrimPressure::OverBudget
    } else {
        TrimPressure::Target
    };
    // Send only a pressure sample. If the worker is unavailable or busy,
    // skip the sweep, never fall back to releasing COM objects on Submit.
    static WORKER: OnceLock<Option<std::sync::mpsc::SyncSender<TrimPressure>>> = OnceLock::new();
    if let Some(worker) = WORKER.get_or_init(|| bind_trim_worker(trim_bind_on_worker)) {
        let _ = worker.try_send(pressure);
    }
}

fn bind_trim_worker(mut trim: impl FnMut(TrimPressure) + Send + 'static) -> Option<std::sync::mpsc::SyncSender<TrimPressure>> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("leonida-bind-trim".into())
        .spawn(move || {
            while let Ok(pressure) = rx.recv() {
                trim(pressure);
            }
        })
        .inspect_err(|e| tracing::warn!(error = %e, "could not start Bind trim worker"))
        .ok()?;
    Some(tx)
}

fn trim_bind_on_worker(pressure: TrimPressure) {
    trim_scratch(&SPARE, &ALIVE, crate::frame::current(), pressure);
}

/// Scratch chunks no list holds.
static SPARE: std::sync::LazyLock<Mutex<Spare<Chunk>>> =
    std::sync::LazyLock::new(|| Mutex::new(Spare::with_budget(|c: &Chunk| c.card, crate::cardmem::tight_budget())));

/// A chunk of `size` bytes kept here; `None`: to be made.
pub(super) fn take(size: u64) -> Option<Chunk> {
    let mut pool = SPARE.lock().unwrap_or_else(|e| e.into_inner());
    let chunk = pool.take(size);
    if chunk.is_none() && matches!(size, SCRATCH_FIRST | SCRATCH_CHUNK) {
        pool.last_alloc_frame[usize::from(size == SCRATCH_CHUNK)] = crate::frame::current();
        MISSED.fetch_add(1, Ordering::Relaxed);
    }
    SPARE_CARD_BYTES.store(pool.card_bytes, Ordering::Relaxed);
    chunk
}

/// `chunks`, given back by a list, kept here or released.
pub(super) fn give(mut chunks: Vec<(Chunk, u64)>) {
    let cap = if crate::cardmem::tight_budget() { SPARE_MOST_TIGHT } else { SPARE_MOST };
    SPARE.lock().unwrap_or_else(|e| e.into_inner()).cap = cap;
    give_chunks_to(&mut chunks, &SPARE, &ALIVE);
}

fn give_chunks_to<T>(chunks: &mut Vec<(T, u64)>, pool: &Mutex<Spare<T>>, alive: &[AtomicU64; 8]) {
    {
        let mut spare = pool.lock().unwrap_or_else(|e| e.into_inner());
        let (count, bytes) = (chunks.len(), spare.bytes);
        spare.give(chunks);
        SPARE_CARD_BYTES.store(spare.card_bytes, Ordering::Relaxed);
        if chunks.len() != count {
            alive[3].fetch_add((count - chunks.len()) as u64, Ordering::Relaxed);
            alive[4].fetch_add(spare.bytes - bytes, Ordering::Relaxed);
        }
    }
    if !chunks.is_empty() {
        alive[1].fetch_sub(chunks.len() as u64, Ordering::Relaxed);
        // Match the atomic counter's wrapping arithmetic even for rejected sizes.
        let released = chunks.iter().fold(0u64, |sum, c| sum.wrapping_add(c.1));
        alive[2].fetch_sub(released, Ordering::Relaxed);
    }
    // Drop rejected resources outside the pool lock. Keep at most four
    // empty slots per list (160 bytes on x64) for the next recording.
    if chunks.capacity() > 4 {
        *chunks = Vec::new();
    } else {
        chunks.clear();
    }
}

#[cfg(test)]
mod scratch_pool_tests {
    use super::*;

    #[test]
    fn spare_trim_preserves_lifo_hot_end_skips_pc_chunks_and_keeps_alive_exact() {
        use std::sync::{Arc, Weak};
        struct Probe(usize, bool, Weak<Mutex<Spare<Probe>>>);
        impl Drop for Probe {
            fn drop(&mut self) {
                if let Some(pool) = self.2.upgrade() {
                    assert!(pool.try_lock().is_ok());
                }
            }
        }
        let pool = Arc::new(Mutex::new(Spare::with_card(|c: &Probe| c.1)));
        let alive = [const { AtomicU64::new(0) }; 8];
        let mut chunks: Vec<_> = (0..10).map(|i| {
            (Probe(i, i != 1 && i != 8, Arc::downgrade(&pool)), if i < 7 { SCRATCH_CHUNK } else { SCRATCH_FIRST })
        }).collect();
        alive[1].store(10, Ordering::Relaxed);
        alive[2].store(7 * SCRATCH_CHUNK + 3 * SCRATCH_FIRST, Ordering::Relaxed);
        give_chunks_to(&mut chunks, &pool, &alive);
        trim_scratch(&pool, &alive, 45, TrimPressure::Target);
        trim_scratch(&pool, &alive, 90, TrimPressure::Target);
        let pool = pool.lock().unwrap();
        assert_eq!(pool.full.iter().map(|p| p.0).collect::<Vec<_>>(), [1, 3, 4, 5, 6]);
        assert_eq!(pool.first.iter().map(|p| p.0).collect::<Vec<_>>(), [8, 9]);
        assert_eq!(pool.card_bytes, 4 * SCRATCH_CHUNK + SCRATCH_FIRST);
        assert_eq!(pool.bytes, 5 * SCRATCH_CHUNK + 2 * SCRATCH_FIRST);
        for i in [1, 3] {
            assert_eq!(alive[i].load(Ordering::Relaxed), 7);
            assert_eq!(alive[i + 1].load(Ordering::Relaxed), pool.bytes);
        }
    }

    #[test]
    fn pressure_trim_protects_recent_allocations_and_hot_chunks() {
        let mut pool = Spare::with_card(|_: &usize| true);
        pool.give(&mut (0..10).map(|i| (i, SCRATCH_CHUNK)).collect());
        pool.last_alloc_frame[1] = 100;
        assert!(pool.trim(100, TrimPressure::Target).is_empty());
        assert!(pool.trim(145, TrimPressure::Target).is_empty());
        let mut hot: Vec<_> = (0..8).map(|_| (pool.take(SCRATCH_CHUNK).unwrap(), SCRATCH_CHUNK)).collect();
        pool.give(&mut hot);
        assert!(pool.trim(189, TrimPressure::Target).is_empty());
        assert_eq!(pool.trim(190, TrimPressure::Target), [0]);
        assert_eq!(pool.card_bytes, 9 * SCRATCH_CHUNK);
        assert!(pool.trim(191, TrimPressure::Target).is_empty());
    }

    #[test]
    fn pressure_trim_reclaims_two_window_cold_chunks_during_cooldown() {
        let mut pool = Spare::with_card(|_: &usize| true);
        pool.give(&mut (0..10).map(|i| (i, SCRATCH_CHUNK)).collect());
        pool.last_alloc_frame[1] = 100;
        assert!(pool.trim(100, TrimPressure::Target).is_empty());
        assert!(pool.trim(145, TrimPressure::Target).is_empty());
        // Simulate a fresh allocation resetting the cooldown while 4 chunks
        // stayed cold across two consecutive pressure windows.
        let mut hot: Vec<_> = (0..6).map(|_| (pool.take(SCRATCH_CHUNK).unwrap(), SCRATCH_CHUNK)).collect();
        pool.give(&mut hot);
        pool.last_alloc_frame[1] = 185;
        assert_eq!(pool.trim(190, TrimPressure::Target), [0, 1, 2]);
        assert_eq!(pool.card_bytes, 7 * SCRATCH_CHUNK);
    }

    #[test]
    fn first_bin_miss_does_not_block_full_bin_trim() {
        let mut pool = Spare::with_card(|_: &usize| true);
        pool.give(&mut (0..6).map(|i| (i, SCRATCH_CHUNK)).collect());
        pool.give(&mut (6..10).map(|i| (i, SCRATCH_FIRST)).collect());
        assert!(pool.trim(45, TrimPressure::Target).is_empty());
        pool.last_alloc_frame[0] = 89;
        assert_eq!(pool.trim(90, TrimPressure::Target), [0, 1]);
        assert_eq!(pool.first, [6, 7, 8, 9]);
        // Both bins cooling down. Only the two-window surplus can go.
        pool.last_alloc_frame = [130, 130];
        assert_eq!(pool.trim(135, TrimPressure::Target), [6, 7, 8]);
        assert_eq!(pool.first, [9]);
        assert_eq!(pool.full, [2, 3, 4, 5]);
    }

    #[test]
    fn full_bin_miss_does_not_block_first_bin_trim() {
        let mut pool = Spare::with_card(|_: &usize| true);
        pool.give(&mut (0..5).map(|i| (i, SCRATCH_CHUNK)).collect());
        pool.give(&mut (5..8).map(|i| (i, SCRATCH_FIRST)).collect());
        assert!(pool.trim(45, TrimPressure::Target).is_empty());
        pool.last_alloc_frame[1] = 89;
        assert_eq!(pool.trim(90, TrimPressure::Target), [5, 6]);
        assert_eq!(pool.full.len(), 5);
    }

    #[test]
    fn tight_budget_caps_spare_admission_at_32_mib() {
        for (tight, cap) in [(true, 32 << 20), (false, 64 << 20)] {
            let mut pool = Spare::with_budget(|_: &usize| true, tight);
            let mut returned = (0..17).map(|i| (i, SCRATCH_CHUNK)).collect();
            pool.give(&mut returned);
            assert_eq!(pool.card_bytes, cap);
            assert_eq!(returned.len(), 17 - (cap / SCRATCH_CHUNK) as usize);
            assert!(pool.trim(45, TrimPressure::OverBudget).is_empty());
            for frame in [90, 135, 180, 225] {
                pool.trim(frame, TrimPressure::OverBudget);
            }
            assert_eq!(pool.card_bytes, 8 << 20);
        }
    }

    #[test]
    fn pressure_trim_drops_resources_on_worker() {
        use std::sync::mpsc;
        struct Probe(mpsc::Sender<std::thread::ThreadId>);
        impl Drop for Probe {
            fn drop(&mut self) {
                let _ = self.0.send(std::thread::current().id());
            }
        }
        let (tx, rx) = mpsc::channel();
        let mut pool = Spare::with_card(|_: &Probe| true);
        pool.give(&mut (0..5).map(|_| (Probe(tx.clone()), SCRATCH_CHUNK)).collect());
        assert!(pool.trim(45, TrimPressure::Target).is_empty());
        let worker = bind_trim_worker(move |pressure| {
            let removed = pool.trim(90, pressure);
            assert_eq!(removed.len(), 1);
            drop(removed);
        }).unwrap();
        worker.try_send(TrimPressure::Target).unwrap();
        let dropper = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_ne!(dropper, std::thread::current().id());
        drop(worker);
    }

    #[test]
    fn spare_demand_requires_two_cold_windows_after_burst_reuse() {
        let mut pool = Spare::with_card(|_: &usize| true);
        pool.give(&mut (0..10).map(|i| (i, SCRATCH_CHUNK)).collect());
        assert!(pool.trim(120, TrimPressure::Calm).is_empty());
        assert!(pool.trim(240, TrimPressure::Calm).is_empty());
        let mut busy: Vec<_> = (0..9).map(|_| (pool.take(SCRATCH_CHUNK).unwrap(), SCRATCH_CHUNK)).collect();
        pool.give(&mut busy);
        assert!(pool.trim(360, TrimPressure::Calm).is_empty());
        assert!(pool.trim(480, TrimPressure::Calm).is_empty());
        assert_eq!(pool.trim(600, TrimPressure::Calm).len(), 4);
        assert_eq!(pool.card_bytes, 6 * SCRATCH_CHUNK);
    }

    #[test]
    fn takes_the_last_returned_chunk_of_the_requested_size() {
        let mut pool = Spare::new();
        let mut chunks = vec![(1, SCRATCH_FIRST), (2, SCRATCH_CHUNK)];
        pool.give(&mut chunks);
        assert!(chunks.is_empty());
        chunks.extend([(3, SCRATCH_FIRST), (4, SCRATCH_CHUNK)]);
        pool.give(&mut chunks);
        assert!(chunks.is_empty());
        assert_eq!(pool.take(SCRATCH_FIRST), Some(3));
        assert_eq!(pool.take(SCRATCH_FIRST), Some(1));
        assert_eq!(pool.take(SCRATCH_FIRST), None);
        assert_eq!(pool.bytes, 2 * SCRATCH_CHUNK);
        assert_eq!(pool.take(SCRATCH_CHUNK), Some(4));
        assert_eq!(pool.take(SCRATCH_CHUNK), Some(2));
        assert_eq!(pool.bytes, 0);
    }

    #[test]
    fn both_sizes_share_the_limit_and_a_smaller_chunk_can_still_fit() {
        let mut pool = Spare::new();
        let count = ((SPARE_MOST - SCRATCH_FIRST) / SCRATCH_FIRST) as usize;
        pool.give(&mut vec![(0, SCRATCH_FIRST); count]);
        let mut chunks = vec![(1, SCRATCH_CHUNK), (2, SCRATCH_FIRST), (3, SCRATCH_FIRST)];
        pool.give(&mut chunks);
        assert_eq!(chunks, [(1, SCRATCH_CHUNK), (3, SCRATCH_FIRST)]);
        assert_eq!(pool.bytes, SPARE_MOST);
        assert_eq!(pool.take(SCRATCH_CHUNK), None);
        assert_eq!(pool.take(SCRATCH_FIRST), Some(2));
        assert_eq!(pool.bytes, SPARE_MOST - SCRATCH_FIRST);
    }

    #[test]
    fn unsupported_sizes_never_enter_the_pool_or_overflow_return_accounting() {
        let pool = Mutex::new(Spare::new());
        let alive = [const { AtomicU64::new(0) }; 8];
        let mut chunks = vec![(0, u64::MAX), (1, 1), (2, SCRATCH_FIRST)];
        for &(_, bytes) in &chunks {
            alive[1].fetch_add(1, Ordering::Relaxed);
            alive[2].fetch_add(bytes, Ordering::Relaxed);
        }
        give_chunks_to(&mut chunks, &pool, &alive);
        assert!(chunks.is_empty());
        assert_eq!(alive[1].load(Ordering::Relaxed), 1);
        assert_eq!(alive[2].load(Ordering::Relaxed), SCRATCH_FIRST);
        let mut spare = pool.lock().unwrap();
        assert_eq!(spare.bytes, SCRATCH_FIRST);
        assert_eq!(spare.take(SCRATCH_FIRST), Some(2));
        assert_eq!(spare.bytes, 0);
    }

    #[test]
    fn successive_resets_reuse_slots_and_count_only_admitted_chunks() {
        let pool = Mutex::new(Spare::new());
        let alive = [const { AtomicU64::new(0) }; 8];
        let full = SPARE_MOST / SCRATCH_CHUNK;
        let mut chunks = Vec::with_capacity(4);
        let slots = chunks.as_ptr();
        alive[1].store(full + 2, Ordering::Relaxed);
        alive[2].store(SPARE_MOST + 2 * SCRATCH_FIRST, Ordering::Relaxed);
        for n in 0..full - 1 {
            chunks.push((n, SCRATCH_CHUNK));
            give_chunks_to(&mut chunks, &pool, &alive);
            assert!(chunks.is_empty());
            assert_eq!(chunks.as_ptr(), slots);
        }
        // A small return rules out the next full chunk, but leaves space for another small one.
        chunks.extend([(full, SCRATCH_FIRST), (full + 1, SCRATCH_CHUNK), (full + 2, SCRATCH_FIRST)]);
        give_chunks_to(&mut chunks, &pool, &alive);
        assert!(chunks.is_empty());
        assert_eq!(chunks.as_ptr(), slots);
        let kept = SPARE_MOST - SCRATCH_CHUNK + 2 * SCRATCH_FIRST;
        for (i, expected) in [(1, full + 1), (2, kept), (3, full + 1), (4, kept)] {
            assert_eq!(alive[i].load(Ordering::Relaxed), expected);
        }
        let mut spare = pool.lock().unwrap();
        assert_eq!(spare.bytes, kept);
        assert_eq!(spare.take(SCRATCH_CHUNK), Some(full - 2));
        assert_eq!(spare.take(SCRATCH_FIRST), Some(full + 2));
        assert_eq!(spare.take(SCRATCH_FIRST), Some(full));
    }

    #[test]
    fn reset_reuses_small_slot_arrays_and_drops_rejections_after_unlocking() {
        use std::sync::{Arc, Weak};

        struct Probe(Weak<Mutex<Spare<Probe>>>);

        impl Drop for Probe {
            fn drop(&mut self) {
                if let Some(pool) = self.0.upgrade() {
                    assert!(pool.try_lock().is_ok());
                }
            }
        }

        let pool = Arc::new(Mutex::new(Spare::new()));
        let alive = [const { AtomicU64::new(0) }; 8];
        let full = SPARE_MOST / SCRATCH_CHUNK;
        let mut chunks: Vec<_> = (0..=full).map(|_| (Probe(Arc::downgrade(&pool)), SCRATCH_CHUNK)).collect();
        alive[1].store(full + 1, Ordering::Relaxed);
        alive[2].store(SPARE_MOST + SCRATCH_CHUNK, Ordering::Relaxed);
        let mut first = vec![chunks.pop().unwrap()];
        give_chunks_to(&mut first, &pool, &alive);
        assert!(first.is_empty());
        assert_eq!(alive[4].load(Ordering::Relaxed), SCRATCH_CHUNK);
        give_chunks_to(&mut chunks, &pool, &alive);
        assert_eq!(chunks.capacity(), 0);
        let mut small = Vec::with_capacity(4);
        small.push((Probe(Arc::downgrade(&pool)), SCRATCH_FIRST));
        alive[1].fetch_add(1, Ordering::Relaxed);
        alive[2].fetch_add(SCRATCH_FIRST, Ordering::Relaxed);
        give_chunks_to(&mut small, &pool, &alive);
        assert!(small.is_empty());
        assert_eq!(small.capacity(), 4);
        assert_eq!(Arc::weak_count(&pool), full as usize);
        for (i, expected) in [(1, full), (2, SPARE_MOST), (3, full), (4, SPARE_MOST)] {
            assert_eq!(alive[i].load(Ordering::Relaxed), expected);
        }
    }
}
