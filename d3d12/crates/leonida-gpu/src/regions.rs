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

use std::collections::BTreeMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// Who made a range of [`OWNED`] the GPU's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Owner {
    /// A buffer of the write-combined heap taken from its creation to its release (`crate::wcheap`).
    Taken,
}

/// The ranges the GPU owns, by start: (end, who made it the GPU's). They do not overlap, so the range an address lies
/// in is the last one starting at or below it: a lookup by address, however many buffers are taken. Taken buffers come
/// and go with the title's creation and release ([`take`], [`untake`]).
static OWNED: RwLock<BTreeMap<usize, (usize, Owner)>> = RwLock::new(BTreeMap::new());
/// Whether [`OWNED`] holds any range (asked first by [`owned`] and [`touches_owned`], which draws and copies call).
static ANY_OWNED: AtomicBool = AtomicBool::new(false);
/// Whether [`OWNED`] holds a taken buffer (asked first by [`touches_taken`], which every read of title memory calls):
/// never set without the heap's hooks.
static ANY_TAKEN: AtomicBool = AtomicBool::new(false);
/// Taken buffers now, and their bytes.
static TAKEN_NOW: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// The frame each taken buffer was taken in, by start. Locked after [`OWNED`], never before it.
static TAKEN_FRAME: std::sync::Mutex<BTreeMap<usize, u64>> = std::sync::Mutex::new(BTreeMap::new());

fn owned_map() -> std::sync::RwLockReadGuard<'static, BTreeMap<usize, (usize, Owner)>> {
    OWNED.read().unwrap_or_else(|e| e.into_inner())
}

/// The base of the reservation holding `address` (the taken buffer there),
/// or 0 when it lies in none. The diagnostics fault handler uses
/// [`base_of_at_fault`]; the blocking form is kept for its test only.
#[cfg(all(feature = "diagnostics", test))]
pub(crate) fn base_of(address: usize) -> usize {
    if !ANY_OWNED.load(Relaxed) {
        return 0;
    }
    base_in(&owned_map(), address)
}

#[cfg(feature = "diagnostics")]
fn base_in(map: &BTreeMap<usize, (usize, Owner)>, address: usize) -> usize {
    map.range(..=address)
        .next_back()
        .filter(|(_, (end, _))| address < *end)
        .map_or(0, |(&start, _)| start)
}

/// The base lookup for the write-fault handler: if another thread holds the
/// reservations, this says 0 rather than waiting in the handler.
#[cfg(feature = "diagnostics")]
pub(crate) fn base_of_at_fault(address: usize) -> usize {
    if !ANY_OWNED.load(Relaxed) {
        return 0;
    }
    let Ok(map) = OWNED.try_read() else { return 0 };
    base_in(&map, address)
}

/// The ranges of `map` sharing a byte with `[at, end)`, highest first.
fn meeting(
    map: &BTreeMap<usize, (usize, Owner)>,
    at: usize,
    end: usize,
) -> impl Iterator<Item = (usize, usize, Owner)> + '_ {
    map.range(..end).rev().take_while(move |(_, v)| v.0 > at).map(|(&s, &(e, o))| (s, e, o))
}

/// Whether all of `[at, at + len)` is memory the GPU owns; a `len` of 0 asks about the byte at `at`.
pub(crate) fn owned(at: usize, len: usize) -> bool {
    if !ANY_OWNED.load(Relaxed) {
        return false;
    }
    let end = at.saturating_add(len.max(1));
    owned_map().range(..=at).next_back().is_some_and(|(_, v)| end <= v.0)
}

/// Whether any of `[at, at + len)` is memory the GPU owns.
#[allow(dead_code)] // asked by the readers of title memory the readback objects need (`crate::copyback`), a later step
pub(crate) fn touches_owned(at: usize, len: usize) -> bool {
    if !ANY_OWNED.load(Relaxed) {
        return false;
    }
    let end = at.saturating_add(len.max(1));
    meeting(&owned_map(), at, end).next().is_some()
}

/// Whether any of `[at, at + len)` lies in a taken buffer (`crate::wcheap`): a read of title memory there reads bytes
/// the GPU no longer keeps in it. One relaxed load while no buffer is taken.
#[inline]
pub(crate) fn touches_taken(at: usize, len: usize) -> bool {
    if !ANY_TAKEN.load(Relaxed) {
        return false;
    }
    let end = at.saturating_add(len.max(1));
    meeting(&owned_map(), at, end).any(|r| r.2 == Owner::Taken)
}

/// Whether all of `[at, at + len)` lies in one taken buffer.
pub(crate) fn in_taken(at: usize, len: usize) -> bool {
    if !ANY_TAKEN.load(Relaxed) {
        return false;
    }
    let end = at.saturating_add(len.max(1));
    owned_map().range(..=at).next_back().is_some_and(|(_, v)| end <= v.0 && v.1 == Owner::Taken)
}

/// The starts of the taken buffers sharing a byte with `[at, at + len)`.
pub(crate) fn taken_meeting(at: usize, len: usize) -> Vec<usize> {
    if !ANY_TAKEN.load(Relaxed) {
        return Vec::new();
    }
    let end = at.saturating_add(len.max(1));
    meeting(&owned_map(), at, end).filter(|r| r.2 == Owner::Taken).map(|r| r.0).collect()
}

/// The buffer at `[start, start + len)` of the write-combined heap is the GPU's from now on (`crate::wcheap`). False,
/// and nothing changes, if any of it is the GPU's already.
pub(crate) fn take(start: usize, len: usize) -> bool {
    let Some(end) = start.checked_add(len).filter(|_| len > 0) else { return false };
    let mut owned = OWNED.write().unwrap_or_else(|e| e.into_inner());
    if meeting(&owned, start, end).next().is_some() {
        return false;
    }
    owned.insert(start, (end, Owner::Taken));
    TAKEN_FRAME.lock().unwrap_or_else(|e| e.into_inner()).insert(start, crate::frame::current());
    ANY_OWNED.store(true, Relaxed);
    ANY_TAKEN.store(true, Relaxed);
    TAKEN_NOW[0].fetch_add(1, Relaxed);
    TAKEN_NOW[1].fetch_add(len as u64, Relaxed);
    true
}

/// The taken buffer at `start` is no longer the GPU's (its release, or a creation that failed). False if none was
/// taken there.
pub(crate) fn untake(start: usize) -> bool {
    let mut owned = OWNED.write().unwrap_or_else(|e| e.into_inner());
    let Some(&(end, Owner::Taken)) = owned.get(&start) else { return false };
    owned.remove(&start);
    TAKEN_FRAME.lock().unwrap_or_else(|e| e.into_inner()).remove(&start);
    TAKEN_NOW[0].fetch_sub(1, Relaxed);
    TAKEN_NOW[1].fetch_sub((end - start) as u64, Relaxed);
    ANY_OWNED.store(!owned.is_empty(), Relaxed);
    true
}

/// Taken buffers now and their bytes.
pub(crate) fn taken_now() -> [u64; 2] {
    std::array::from_fn(|i| TAKEN_NOW[i].load(Relaxed))
}

/// A title copy that met memory the GPU owns and could not be done as the title asked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Refused {
    /// A side the GPU owns with no host copy that holds the whole range: the copy is not done.
    Copy = 0,
    /// A side partly over a taken buffer: done in title memory, whose bytes there are not the GPU's.
    CopyPart = 1,
}

/// What each [`Refused`] kind says, once.
const REFUSED_SAID: [&str; 2] = [
    "a title copy with a side the GPU owns found no host copy holding it, and is not done",
    "a title copy lies partly over a taken buffer and is done in title memory, whose bytes there are not the GPU's",
];

/// How many of each [`Refused`] kind.
static REFUSED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A title copy of `[at, at + len)` (its destination) was refused as `kind`: counted, the first of each kind said.
pub(crate) fn refused(kind: Refused, at: usize, len: usize) {
    if REFUSED[kind as usize].fetch_add(1, Relaxed) == 0 {
        tracing::warn!(
            at = format_args!("{at:#x}"),
            len,
            "memory the GPU owns: {} (said once per kind, counted)",
            REFUSED_SAID[kind as usize]
        );
    }
}

/// How many title copies were refused as `kind` so far.
pub(crate) fn refused_count(kind: Refused) -> u64 {
    REFUSED[kind as usize].load(Relaxed)
}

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
    wc_heap_in(&WC_HEAPS.read().unwrap_or_else(|e| e.into_inner()), at, end)
}

fn wc_heap_in(heaps: &[(usize, usize)], at: usize, end: usize) -> bool {
    heaps.iter().any(|&(base, n)| base <= at && end <= base + n)
}

/// [`in_wc_heap`] for the write-fault handler: if another thread holds the
/// reservations, this says false rather than waiting in the handler.
#[cfg(feature = "diagnostics")]
pub(crate) fn in_wc_heap_at_fault(at: usize, len: usize) -> bool {
    if !ANY_WC_HEAP.load(Relaxed) {
        return false;
    }
    let end = at.saturating_add(len.max(1));
    let Ok(heaps) = WC_HEAPS.try_read() else { return false };
    wc_heap_in(&heaps, at, end)
}

/// Whether any of `[at, at + len)` lies in the write-combined heap.
pub(crate) fn meets_wc_heap(at: usize, len: usize) -> bool {
    if !ANY_WC_HEAP.load(Relaxed) {
        return false;
    }
    let end = at.saturating_add(len.max(1));
    WC_HEAPS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|&(base, n)| base < end && at < base + n)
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

/// A write-combined heap reservation of `[base, base + len)`, for the tests of the modules that ask for it.
#[cfg(test)]
pub(crate) fn test_wc_heap(base: usize, len: usize) {
    wc_heap(base, len, WC_HEAP.0, WC_HEAP.1, WC_HEAP.2);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_buffer_is_the_gpus_until_it_is_untaken() {
        // Addresses no other test uses.
        let at = 0x7200_0000_0000usize;
        assert!(take(at, 0x1000));
        assert!(!take(at + 0x800, 0x1000), "overlapping a taken buffer");
        assert!(take(at + 0x1000, 0x1000));
        assert!(owned(at, 0x1000) && in_taken(at + 8, 0x10));
        assert!(!in_taken(at, 0x1001), "spans two");
        assert!(touches_taken(at + 0xfff, 2) && touches_owned(at + 0xfff, 2));
        assert_eq!(taken_meeting(at + 0xfff, 2), vec![at + 0x1000, at]);
        assert!(untake(at) && !untake(at));
        assert!(!owned(at, 1) && owned(at + 0x1000, 1));
        assert!(untake(at + 0x1000));
    }

    #[test]
    #[cfg(feature = "diagnostics")]
    fn base_of_at_fault_does_not_wait_for_a_held_table() {
        // Addresses no other test uses. `take` sets ANY_OWNED, which the
        // fault form checks before its try_read; without it the test would
        // pass without reaching the lock.
        let at = 0x7400_0000_0000usize;
        assert!(take(at, 0x1000));
        let held = OWNED.write().unwrap_or_else(|e| e.into_inner());
        assert_eq!(base_of_at_fault(at), 0);
        drop(held);
        assert!(untake(at));
    }

    #[test]
    #[cfg(feature = "diagnostics")]
    fn in_wc_heap_at_fault_does_not_wait_for_a_held_table() {
        // Addresses no other test uses; `test_wc_heap` sets ANY_WC_HEAP.
        let at = 0x7500_0000_0000usize;
        test_wc_heap(at, 0x1000);
        let held = WC_HEAPS.write().unwrap_or_else(|e| e.into_inner());
        assert!(!in_wc_heap_at_fault(at, 1));
        drop(held);
        assert!(in_wc_heap(at, 1));
    }

    #[test]
    #[cfg(feature = "diagnostics")]
    fn base_of_names_the_taken_buffer_holding_an_address() {
        // Addresses no other test uses.
        let at = 0x7300_0000_0000usize;
        assert!(take(at, 0x2000));
        assert_eq!(base_of(at), at);
        assert_eq!(base_of(at + 0x1fff), at);
        assert_eq!(base_of(at + 0x2000), 0);
        assert!(untake(at));
    }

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
