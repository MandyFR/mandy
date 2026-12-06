//! The title's write-back announcements of its graphics heap, counted (`LEONIDA_HEAP_EVENTS=1`, off by default).
//!
//! The loader hears `xmem_cache_writeback_range(address, len)` (`leonida_loader::heapevents`) and tells [`announced`]
//! each range before the title's function runs. This step only counts them per frame, with the frame line: calls,
//! bytes, empty calls and the largest range (the bytes a fed heap would copy up instead of asking the write watch).
//! Nothing is refreshed, fed or skipped because of it.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// `LEONIDA_HEAP_EVENTS=1` (read by the loader, which places the hook).
pub const HEAP_EVENTS_ENV: &str = "LEONIDA_HEAP_EVENTS";

/// Per frame: calls, bytes, the largest range, empty calls (a length of 0).
static CALLS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static LARGEST: AtomicU64 = AtomicU64::new(0);
static EMPTY: AtomicU64 = AtomicU64::new(0);

/// The title announced `[address, address + len)` written back. Called on the title's threads: atomics only.
pub fn announced(address: u64, len: u64) {
    let _ = address;
    CALLS.fetch_add(1, Relaxed);
    if len == 0 {
        EMPTY.fetch_add(1, Relaxed);
        return;
    }
    BYTES.fetch_add(len, Relaxed);
    LARGEST.fetch_max(len, Relaxed);
}

/// The counts as one line's numbers: calls, MB and empty calls per frame, the largest range in KiB.
fn per_frame(calls: u64, bytes: u64, empty: u64, largest: u64, frames: f64) -> (f64, f64, f64, f64) {
    let f = frames.max(1.0);
    (calls as f64 / f, bytes as f64 / 1e6 / f, empty as f64 / f, largest as f64 / 1024.0)
}

/// With the frame line: what was announced per frame.
pub(crate) fn line(frames: f64) {
    let calls = CALLS.swap(0, Relaxed);
    if calls == 0 {
        return;
    }
    let (calls, mb, empty, largest) =
        per_frame(calls, BYTES.swap(0, Relaxed), EMPTY.swap(0, Relaxed), LARGEST.swap(0, Relaxed), frames);
    tracing::info!(
        "heap write-backs ({HEAP_EVENTS_ENV}), per frame: {calls:.0} announcements, {mb:.3} MB announced, {empty:.1} empty; the largest {largest:.0} KiB (counted only)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_counts_are_per_frame() {
        let (calls, mb, empty, largest) = per_frame(120, 6_000_000, 4, 2048, 2.0);
        assert_eq!(calls, 60.0);
        assert_eq!(mb, 3.0);
        assert_eq!(empty, 2.0);
        assert_eq!(largest, 2.0);
        // No frame counted yet: as one.
        assert_eq!(per_frame(3, 0, 0, 0, 0.0).0, 3.0);
    }
}
