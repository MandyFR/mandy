//! Counts of the two answers a draw state keeps between binds
//! (`LEONIDA_BIND_READY_CACHE`, `crate::memory::ready_cached`;
//! `LEONIDA_BIND_TABLES_CACHE`, `State::table_lists` in `crate::draw`):
//! binds that gave the kept answer again and binds that worked it out. Each
//! recording thread counts in its own cell and adds to the totals every
//! [`FLUSH`] binds; an INFO line gives the totals every [`EVERY_MS`] at most.
//!
//! The approach (key on every hand-out of title memory's copy numbers and on
//! an epoch of a state's bindings) is adapted from DarlingLucia
//! (Praisser/DarlingLucia, GPL-3.0).

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Which kept answer.
#[derive(Clone, Copy)]
pub(crate) enum Kept {
    /// `crate::memory::ready`.
    Ready = 0,
    /// A stage's table lists.
    Tables = 1,
}

/// Binds a thread counts before it adds them to the totals.
const FLUSH: u64 = 4096;
/// The least time between two INFO lines.
const EVERY_MS: u64 = 30_000;

/// Per kept answer: given again, worked out.
static TOTALS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Per kept answer: answers given again that differed from the one worked
/// out at the same bind (`LEONIDA_BIND_CACHE_VERIFY`), since the last line.
static MISMATCHES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// With `LEONIDA_BIND_CACHE_VERIFY`, an answer of `kept` given again that
/// is not the one worked out at the same bind: said (the first 32, then
/// each power of two) and counted; the caller uses the one worked out.
pub(crate) fn mismatch(kept: Kept, list: u64, what: std::fmt::Arguments<'_>) {
    static SAID: AtomicU64 = AtomicU64::new(0);
    MISMATCHES[kept as usize].fetch_add(1, Relaxed);
    let n = SAID.fetch_add(1, Relaxed) + 1;
    if n <= 32 || n.is_power_of_two() {
        let cache = match kept {
            Kept::Ready => "memory ready (LEONIDA_BIND_READY_CACHE)",
            Kept::Tables => "table lists (LEONIDA_BIND_TABLES_CACHE)",
        };
        tracing::warn!(
            list,
            mismatches = n,
            "bind caches (LEONIDA_BIND_CACHE_VERIFY): {cache} gave again an answer that is not the one worked out \
             ({what}); the one worked out is used"
        );
    }
}

/// When the last line was said ([`crate::host::now_ms`]).
static SAID_AT: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// This thread's counts not added yet, as [`TOTALS`]; plain data, no
    /// destructor.
    static LOCAL: Cell<[u64; 4]> = const { Cell::new([0; 4]) };
}

/// A bind of `kept`: `hit`, the kept answer was given again.
#[inline]
pub(crate) fn count(kept: Kept, hit: bool) {
    let flush = LOCAL.with(|cell| {
        let mut c = cell.get();
        c[kept as usize * 2 + usize::from(!hit)] += 1;
        if c.iter().sum::<u64>() < FLUSH {
            cell.set(c);
            return None;
        }
        cell.set([0; 4]);
        Some(c)
    });
    if let Some(c) = flush {
        for (total, n) in TOTALS.iter().zip(c) {
            total.fetch_add(n, Relaxed);
        }
        report();
    }
}

/// The INFO line, if [`EVERY_MS`] went by since the last one.
fn report() {
    let now = crate::host::now_ms();
    let last = SAID_AT.load(Relaxed);
    if now < last + EVERY_MS || SAID_AT.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let t: [u64; 4] = std::array::from_fn(|i| TOTALS[i].swap(0, Relaxed));
    let wrong: [u64; 2] = std::array::from_fn(|i| MISMATCHES[i].swap(0, Relaxed));
    let share = |hits: u64, misses: u64| {
        let all = hits + misses;
        if all == 0 { 0.0 } else { hits as f64 * 100.0 / all as f64 }
    };
    tracing::info!(
        "bind caches over {:.0} s: memory ready (LEONIDA_BIND_READY_CACHE) {} kept, {} worked out ({:.1}% kept); table \
         lists (LEONIDA_BIND_TABLES_CACHE) {} kept, {} worked out ({:.1}% kept); verify mismatches \
         (LEONIDA_BIND_CACHE_VERIFY{}) {} memory ready, {} table lists",
        (now - last) as f64 / 1000.0,
        t[0],
        t[1],
        share(t[0], t[1]),
        t[2],
        t[3],
        share(t[2], t[3]),
        if crate::perf_flags::bind_cache_verify() { ", on" } else { ", off" },
        wrong[0],
        wrong[1],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thread's counts reach the totals once it has counted [`FLUSH`].
    #[test]
    fn counts_reach_the_totals_by_flushes() {
        std::thread::spawn(|| {
            for i in 0..FLUSH {
                count(if i % 2 == 0 { Kept::Ready } else { Kept::Tables }, i % 3 == 0);
            }
            assert_eq!(LOCAL.with(Cell::get), [0; 4]);
        })
        .join()
        .unwrap();
    }
}
