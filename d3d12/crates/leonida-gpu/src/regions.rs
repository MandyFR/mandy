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
/// or 0 when it lies in none. Only the diagnostics writers report names it.
#[cfg(feature = "diagnostics")]
pub(crate) fn base_of(address: usize) -> usize {
    if !ANY_OWNED.load(Relaxed) {
        return 0;
    }
    owned_map()
        .range(..=address)
        .next_back()
        .filter(|(_, (end, _))| address < *end)
        .map_or(0, |(&start, _)| start)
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
    WC_HEAPS.read().unwrap_or_else(|e| e.into_inner()).iter().any(|&(base, n)| base <= at && end <= base + n)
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
    noted(base, len, flags, protect);
    wc_heap(base, len, kind, flags, protect);
    coherent(base, len, protect);
}

/// The title's reservations, as (base, bytes, XMem flags, protection) ([`noted`]). The model keeps every reservation
/// with its counts in one table; ours keeps the labels the graphics heap and its transient pool are found by, and no
/// counts.
static REGIONS: RwLock<Vec<(usize, usize, u64, u32)>> = RwLock::new(Vec::new());

/// A reservation of `[base, base + len)` with these XMem flags and protection, for [`with_flags`] (the same one told
/// again is kept once, with its labels as told last); and one more told ([`told`]).
fn noted(base: usize, len: usize, flags: u64, protect: u32) {
    RESERVED.fetch_add(1, Relaxed);
    let mut regions = REGIONS.write().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = regions.iter_mut().find(|r| r.0 == base && r.1 == len) {
        (r.2, r.3) = (flags, protect);
        return;
    }
    regions.push((base, len, flags, protect));
}

/// The console's "GPU execute-read" label in a reservation's protection:
/// on the graphics heap only the transient pool carries it. The GPU never
/// writes such memory.
#[cfg(feature = "diagnostics")]
const GPU_EXECUTE_READ: u32 = 0x8000;

/// Whether all of `[at, at + len)` lies in one reservation labelled GPU
/// execute-read that is the smallest holding each of its bytes (no
/// reservation with labels of its own inside it meets the range).
#[cfg(feature = "diagnostics")]
pub(crate) fn in_execute_read(at: usize, len: usize) -> bool {
    let end = at.saturating_add(len.max(1));
    let regions = REGIONS.read().unwrap_or_else(|e| e.into_inner());
    let Some(holder) = smallest(&regions, at) else {
        return false;
    };
    holder.3 & GPU_EXECUTE_READ != 0
        && end <= holder.0 + holder.1
        && !regions.iter().any(|r| r.0 > at && r.0 < end && r.1 < holder.1)
}

/// The smallest reservation that holds `at`.
#[cfg(feature = "diagnostics")]
fn smallest(regions: &[(usize, usize, u64, u32)], at: usize) -> Option<&(usize, usize, u64, u32)> {
    regions.iter().filter(|r| r.0 <= at && at - r.0 < r.1).min_by_key(|r| r.1)
}

/// Reservations told since the start ([`reserved`]): what a list taken
/// from [`with_flags`] is as old as.
static RESERVED: AtomicU64 = AtomicU64::new(0);

/// The count of reservations told so far.
pub(crate) fn told() -> u64 {
    RESERVED.load(Relaxed)
}

/// The reservations made with these XMem flags, as (base, bytes).
fn with_flags(flags: u64) -> Vec<(usize, usize)> {
    let regions = REGIONS.read().unwrap_or_else(|e| e.into_inner());
    regions.iter().filter(|r| r.2 == flags).map(|r| (r.0, r.1)).collect()
}

/// The flags of the title's reservations that make up its graphics heap.
const GRAPHICS_HEAP: u64 = 0x27;

/// The title's graphics heap as runs of addresses `[start, end)`, in
/// order, reservations that touch joined: its transient pool and its frame
/// heaps, with the pools and record regions beside them.
/// The title hands memory there out anew
/// every frame; the reservations themselves stand for the run.
pub(crate) fn graphics_heap() -> Vec<(u64, u64)> {
    let mut regions = with_flags(GRAPHICS_HEAP);
    regions.sort_unstable();
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for (base, len) in regions {
        let (start, end) = (base as u64, (base + len) as u64);
        match runs.last_mut() {
            Some(run) if start <= run.1 => run.1 = run.1.max(end),
            _ => runs.push((start, end)),
        }
    }
    runs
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

    /// The graphics heap is the title's reservations of its flags, touching ones joined, in order; each reservation
    /// told moves the count a list of them is as old as.
    #[test]
    fn the_graphics_heap_is_its_reservations_joined() {
        // Addresses no other test uses.
        let at = 0x7300_0000_0000usize;
        let before = told();
        noted(at + 0x3000, 0x1000, GRAPHICS_HEAP, 0x404);
        noted(at, 0x1000, GRAPHICS_HEAP, 0x8404);
        noted(at + 0x1000, 0x1000, GRAPHICS_HEAP, 0x404);
        noted(at + 0x8000, 0x1000, 0x183, 0x22004);
        // The same reservation again: one entry.
        noted(at, 0x1000, GRAPHICS_HEAP, 0x8404);
        assert_eq!(told(), before + 5);
        let runs: Vec<(u64, u64)> = graphics_heap()
            .into_iter()
            .filter(|&(start, _)| start >= at as u64 && start < at as u64 + 0x1_0000)
            .collect();
        let at = at as u64;
        assert_eq!(runs, vec![(at, at + 0x2000), (at + 0x3000, at + 0x4000)]);
        // The transient pool: the reservation labelled GPU execute-read (diagnostics builds).
        #[cfg(feature = "diagnostics")]
        {
            let at = at as usize;
            assert!(in_execute_read(at + 0x10, 0x100));
            assert!(!in_execute_read(at + 0x1000, 0x100));
            assert!(!in_execute_read(at + 0xff0, 0x20), "past the labelled reservation");
        }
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
