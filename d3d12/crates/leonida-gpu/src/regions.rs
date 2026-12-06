//! The title's reservations of memory, with the labels the title gave them.
//!
//! On the console every reservation says who may touch the memory: `XMemVirtualAlloc`'s flags name the
//! processors that reach it (CPU, GPU or both) and its protection carries, above the host's bits, the GPU's access
//! (none, read-only, read-write), write-combining and coherence. The host has no such bits and the runtime drops
//! them when it makes the reservation; this table keeps the two classes the buffer objects of `crate::event_bufobj` lie
//! in, by address (`LEONIDA_EVENT_MEMORY`): the write-combined heap and the reservations labelled GPU coherent.
//!
//! What this table does not keep (the per-reservation counts, the alias pool's ownership, the buffers the GPU
//! owns, the committed heaps) is listed in `docs/event-memory-gaps.md`.

use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// The write-combined heap: allocation type, XMem flags and protection of its reservation: CPU write-combined, GPU
/// read-write memory that the title's buffers with cpu_kind 0/1 are allocated from (`crate::wcheap`).
const WC_HEAP: (u32, u64, u32) = (0x2000_3000, 0x283, 0x2404);

/// The write-combined heap's reservations.
static WC_HEAPS: RwLock<Vec<(usize, usize)>> = RwLock::new(Vec::new());
/// Whether [`WC_HEAPS`] holds any range.
static ANY_WC_HEAP: AtomicBool = AtomicBool::new(false);

/// Whether all of `[at, at + len)` lies in the write-combined heap's reservation; a `len` of 0 asks about the byte
/// at `at`.
pub(crate) fn in_wc_heap(at: usize, len: usize) -> bool {
    if !ANY_WC_HEAP.load(Relaxed) {
        return false;
    }
    let end = at.saturating_add(len.max(1));
    WC_HEAPS.read().unwrap_or_else(|e| e.into_inner()).iter().any(|&(base, n)| base <= at && end <= base + n)
}

/// Whether these arguments of `XMemVirtualAlloc` are the write-combined heap's ([`WC_HEAP`]).
pub(crate) fn is_wc_heap(kind: u32, flags: u64, protect: u32) -> bool {
    (kind, flags, protect) == WC_HEAP
}

/// A reservation of `[base, base + len)` with these arguments: noted if it is the write-combined heap's.
fn wc_heap(base: usize, len: usize, kind: u32, flags: u64, protect: u32) {
    if (kind, flags, protect) != WC_HEAP {
        return;
    }
    let mut heaps = WC_HEAPS.write().unwrap_or_else(|e| e.into_inner());
    if heaps.iter().any(|&(b, n)| b <= base && base + len <= b + n) {
        return;
    }
    heaps.push((base, len));
    ANY_WC_HEAP.store(true, Relaxed);
    tracing::debug!(
        base = format_args!("{base:#x}"),
        len = format_args!("{len:#x}"),
        "write-combined heap: its reservation (its buffers' objects)"
    );
}

/// The console's "GPU coherent" label in a reservation's protection. The title's coherent heaps are made with
/// flags 0x183 and protection 0x22004; buffers with cpu_kind 2 or 3 are allocated from them.
const GPU_COHERENT: u32 = 0x2_0000;

/// The reservations whose protection carries [`GPU_COHERENT`].
static COHERENT: RwLock<Vec<(usize, usize)>> = RwLock::new(Vec::new());
/// Whether [`COHERENT`] holds any range.
static ANY_COHERENT: AtomicBool = AtomicBool::new(false);

/// Whether all of `[at, at + len)` lies in one reservation labelled GPU coherent; a `len` of 0 asks about the byte
/// at `at`.
pub(crate) fn in_coherent(at: usize, len: usize) -> bool {
    if !ANY_COHERENT.load(Relaxed) {
        return false;
    }
    let end = at.saturating_add(len.max(1));
    COHERENT.read().unwrap_or_else(|e| e.into_inner()).iter().any(|&(base, n)| base <= at && end <= base + n)
}

/// A reservation of `[base, base + len)` with protection `protect`: noted if it is labelled GPU coherent.
fn coherent(base: usize, len: usize, protect: u32) {
    if protect & GPU_COHERENT == 0 {
        return;
    }
    let mut all = COHERENT.write().unwrap_or_else(|e| e.into_inner());
    if all.iter().any(|&(b, n)| b <= base && base + len <= b + n) {
        return;
    }
    all.push((base, len));
    ANY_COHERENT.store(true, Relaxed);
}

/// The title reserved `[base, base + len)` with these arguments of `XMemVirtualAlloc` (`crate::title_memory_reserved`).
/// Kept only with `LEONIDA_EVENT_MEMORY`.
pub(crate) fn reserved(base: usize, len: usize, kind: u32, flags: u64, protect: u32) {
    if len == 0 || !crate::event_memory::on() {
        return;
    }
    wc_heap(base, len, kind, flags, protect);
    coherent(base, len, protect);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_classes_are_told_by_their_labels() {
        // Addresses no other test uses.
        let (wc, co) = (0x7000_0000_0000usize, 0x7100_0000_0000usize);
        wc_heap(wc, 0x10_0000, 0x2000_3000, 0x283, 0x2404);
        wc_heap(co - 0x1000, 0x1000, 0x2000_3000, 0x283, 0x2004);
        coherent(co, 0x10_0000, 0x22004);
        coherent(co + 0x20_0000, 0x1000, 0x2004);
        assert!(in_wc_heap(wc, 0x10_0000));
        assert!(in_wc_heap(wc + 5, 0));
        assert!(!in_wc_heap(wc, 0x10_0001));
        assert!(in_coherent(co + 8, 0x100));
        assert!(!in_coherent(co + 0x20_0000, 1));
        assert!(!in_coherent(co - 4, 8));
    }
}
