//! Host copies in the card's memory, placed in small heaps whose freed
//! ranges are placed again (`LEONIDA_COPY_SLAB_REUSE`, off by default).
//!
//! Without it, `crate::ownedslab` places these copies in heaps of 16 MiB,
//! and a range of a copy of memory the GPU owns is never placed twice: a few
//! copies that live on keep whole heaps with the holes between them. Here
//! the heaps are 4 MiB on a tight card and 8 MiB on others, apart for the
//! copies of memory the GPU owns and for those uploaded (buffer objects'),
//! whose lives differ; a copy goes to the fullest heap that fits it, so that
//! the others empty; and a heap with no copy left goes back, but for one,
//! which goes too once idle or the card over its budget ([`sweep`]).
//!
//! **Why a range given back is never read or written by its last user.** The
//! range belongs to the buffer, not to the copy: a private-data object of
//! the buffer ([`SlotTag`]) holds it, so every holder (the copy, descriptor
//! slots, lists, queued uploads) keeps it. When the host destroys the
//! buffer, the range goes to `crate::host::retire` and comes back to its
//! heap only once every submission started by then has finished; host
//! submissions run behind the copy queue's work sent before them
//! (`Host::behind_copies`), so the copies into the buffer have finished too.
//!
//! **Why the next copy never shows the last one's bytes.** A range placed
//! before is cleared by the card before anything else touches it: the clear
//! is queued ([`PENDING_ZEROS`]) before the buffer is handed out, sent on
//! the copy queue ahead of any upload taken for it
//! (`Host::flush_slab_zeros`), in an `ExecuteCommandLists` call of its own,
//! and the host queues wait for the copy queue before the lists that may
//! name the buffer. The cleared buffer is held until that submission has
//! finished. A range never placed is zeroed by the heap's making.
//!
//! Larger copies and failed placements are committed on their own. Growth
//! stays within twice the live bytes plus [`SLACK`] ([`may_grow`]).
//! Source: `docs/credits.md`.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::{Acquire, AcqRel, Relaxed, Release}};
use std::sync::{Mutex, OnceLock};

use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, ID3D12Heap, ID3D12Resource,
};

/// Maximum size eligible for placement.
const LARGEST: u64 = 1 << 20;
/// A buffer's placement alignment.
const ALIGN: u64 = 1 << 16;
/// What the heaps kept may hold past twice the copies alive.
const SLACK: u64 = 64 << 20;

/// The bytes of copies placed and alive, and of the heaps that hold them
/// (with the one placed in now).
#[derive(Default)]
struct Counts {
    live: AtomicU64,
    kept: AtomicU64,
    // Includes unpublished heaps during CreateHeap. Never use this as a
    // DXGI sample baseline: the driver may not have allocated them yet.
    reserved: AtomicU64,
}

static COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
    reserved: AtomicU64::new(0),
};

/// A heap's share of `Counts::kept`, given back when the last copy in it
/// and the heap's turn as the one placed in are over.
struct Book {
    counts: &'static Counts,
    capacity: u64,
    published: bool,
}

impl Drop for Book {
    fn drop(&mut self) {
        if self.published {
            self.counts.kept.fetch_sub(self.capacity, Relaxed);
        }
        self.counts.reserved.fetch_sub(self.capacity, Relaxed);
    }
}

/// Whether one more heap may be made for a copy of `size` bytes, with
/// `live` bytes of copies alive and `kept` bytes of heaps kept.
fn may_grow(live: u64, kept: u64, size: u64, capacity: u64) -> bool {
    kept.saturating_add(capacity)
        <= live
            .saturating_add(size)
            .saturating_mul(2)
            .saturating_add(SLACK)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PoolKind {
    Owned,
    Uploaded,
}

struct ReuseHeap<H> {
    id: u64,
    heap: H,
    size: u64,
    zeroed_hwm: u64,
    free: BTreeMap<u64, u64>,
    live_bytes: u64,
    free_bytes: u64,
    empty_since: Option<u64>,
    _book: Book,
}

impl<H> ReuseHeap<H> {
    fn candidate(&self, bytes: u64, can_zero: bool) -> Option<u64> {
        if self.size - self.zeroed_hwm >= bytes {
            return Some(self.zeroed_hwm);
        }
        if !can_zero {
            return None;
        }
        self.free.iter().find_map(|(&at, &len)| (len >= bytes).then_some(at))
    }

    fn take(&mut self, offset: u64, bytes: u64) -> bool {
        let needs_zero = offset < self.zeroed_hwm;
        if needs_zero {
            let len = self.free.remove(&offset).unwrap();
            if len > bytes {
                self.free.insert(offset + bytes, len - bytes);
            }
        } else {
            self.zeroed_hwm += bytes;
        }
        self.empty_since = None;
        self.live_bytes += bytes;
        self.free_bytes -= bytes;
        needs_zero
    }

    fn give(&mut self, mut offset: u64, bytes: u64) {
        let mut len = bytes;
        if let Some((&at, &prev)) = self.free.range(..offset).next_back()
            && at + prev == offset
        {
            self.free.remove(&at);
            offset = at;
            len += prev;
        }
        if let Some(next) = self.free.remove(&(offset + len)) {
            len += next;
        }
        self.free.insert(offset, len);
        self.live_bytes -= bytes;
        self.free_bytes += bytes;
        if self.live_bytes == 0 {
            self.empty_since = Some(crate::host::moment());
        }
    }
}

struct ReuseSlabs<H> {
    pools: Mutex<[Vec<ReuseHeap<H>>; 2]>,
    counts: &'static Counts,
    over_budget: fn() -> bool,
}

static REUSE_SLABS: ReuseSlabs<ID3D12Heap> = ReuseSlabs::new(&COUNTS, tight_over_budget);

fn over_budget() -> bool {
    crate::cardmem::figures().is_some_and(|f| f.over_budget())
}

fn tight_over_budget() -> bool {
    crate::cardmem::tight_budget() && over_budget()
}

fn reuse_capacity(tight: bool) -> u64 {
    if tight { 4 << 20 } else { 8 << 20 }
}
impl<H> ReuseSlabs<H> {
    const fn new(counts: &'static Counts, over_budget: fn() -> bool) -> Self {
        Self { pools: Mutex::new([Vec::new(), Vec::new()]), counts, over_budget }
    }

    fn sweep(&self, idle: impl Fn(u64) -> bool) {
        let mut gone = Vec::new();
        let Ok(mut pools) = self.pools.try_lock() else { return };
        for pool in pools.iter_mut() {
            gone.extend(pool.extract_if(.., |h| h.empty_since.is_some_and(&idle)));
        }
        drop(pools);
        drop(gone);
    }
}

impl<H: Clone> ReuseSlabs<H> {
    fn allocate(
        &'static self, pool: PoolKind, size: u64, capacity: u64, can_zero: bool,
        allow: impl FnOnce(u64) -> bool, make: impl FnOnce(u64) -> Option<H>,
    ) -> Option<Slot<H>> {
        if size == 0 || size > LARGEST {
            return None;
        }
        let bytes = size.next_multiple_of(ALIGN);
        let counts = self.counts;
        let place = |heaps: &mut Vec<ReuseHeap<H>>| {
            // Minimum free space among fitting heaps, without sorting or
            // making a temporary vector on every allocation.
            let (h, offset) = heaps.iter_mut()
                .filter(|h| h.free_bytes >= bytes)
                .filter_map(|h| h.candidate(bytes, can_zero).map(|at| (h, at)))
                .min_by_key(|(h, _)| h.free_bytes)?;
            let needs_zero = h.take(offset, bytes);
            counts.live.fetch_add(bytes, Relaxed);
            Some(Slot { slabs: self, pool, heap: h.heap.clone(), heap_id: h.id, offset, bytes, needs_zero })
        };
        let mut pools = self.pools.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = place(&mut pools[pool as usize]) {
            return Some(hit);
        }
        if !may_grow(counts.live.load(Relaxed), counts.reserved.load(Relaxed), bytes, capacity)
            || !allow(capacity)
        {
            return None;
        }
        counts.reserved.fetch_add(capacity, Relaxed);
        let mut book = Book { counts, capacity, published: false };
        drop(pools);
        let heap = make(capacity)?;
        let mut pools = self.pools.lock().unwrap_or_else(|e| e.into_inner());
        let heaps = &mut pools[pool as usize];
        if let Some(hit) = place(heaps) {
            drop(pools);
            drop(heap);
            return Some(hit);
        }
        counts.kept.fetch_add(capacity, Relaxed);
        book.published = true;
        heaps.push(ReuseHeap {
            id: crate::host::fresh_id(), heap, size: capacity, zeroed_hwm: 0,
            free: BTreeMap::new(), live_bytes: 0, free_bytes: capacity,
            empty_since: None, _book: book,
        });
        place(heaps)
    }
}

/// Moved into the COM tag on success. Failed resource creation returns
/// the reservation synchronously. The heap reference outlives the return.
struct Slot<H: 'static> {
    slabs: &'static ReuseSlabs<H>,
    pool: PoolKind,
    heap: H,
    heap_id: u64,
    offset: u64,
    bytes: u64,
    needs_zero: bool,
}

impl<H> Drop for Slot<H> {
    fn drop(&mut self) {
        let mut pools = self.slabs.pools.lock().unwrap_or_else(|e| e.into_inner());
        let heaps = &mut pools[self.pool as usize];
        let Some(index) = heaps.iter().position(|h| h.id == self.heap_id) else { return };
        heaps[index].give(self.offset, self.bytes);
        self.slabs.counts.live.fetch_sub(self.bytes, Relaxed);
        if heaps[index].live_bytes != 0 {
            return;
        }
        let other = heaps.iter().position(|h| h.id != self.heap_id && h.live_bytes == 0);
        let gone = other.is_some().then(|| heaps.swap_remove(index));
        drop(pools);
        drop(gone);
        if !(self.slabs.over_budget)() {
            return;
        }
        // Reclaim the last empty spare when tight and over budget, querying
        // cardmem outside the pool lock to preserve lock ordering.
        let mut pools = self.slabs.pools.lock().unwrap_or_else(|e| e.into_inner());
        let heaps = &mut pools[self.pool as usize];
        let spare = heaps.iter().position(|h| h.live_bytes == 0).map(|i| heaps.swap_remove(i));
        drop(pools);
        drop(spare);
    }
}

const SLOT_TAG_GUID: GUID = GUID::from_u128(0x5a91_6b22_1939_4f86_a8da_561b_e265_cd84);

#[repr(C)]
struct SlotTag<H: 'static> {
    methods: &'static IUnknown_Vtbl,
    refs: AtomicU32,
    slot: Slot<H>,
}

impl<H: Send + Sync> SlotTag<H> {
    const METHODS: IUnknown_Vtbl = IUnknown_Vtbl {
        QueryInterface: Self::query, AddRef: Self::add_ref, Release: Self::release,
    };

    fn unknown(slot: Slot<H>) -> IUnknown {
        let tag = Box::new(Self { methods: &Self::METHODS, refs: AtomicU32::new(1), slot });
        // SAFETY: repr(C) with the IUnknown vtable first, one owned reference.
        unsafe { IUnknown::from_raw(Box::into_raw(tag).cast()) }
    }

    unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        use windows::Win32::Foundation::{E_NOINTERFACE, E_POINTER, S_OK};
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: the caller supplies a live tag and interface pointers.
        unsafe {
            if !iid.is_null() && *iid == IUnknown::IID {
                Self::add_ref(this);
                *out = this;
                return S_OK;
            }
            *out = std::ptr::null_mut();
        }
        E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        // SAFETY: a live tag of this vtable's type.
        unsafe { &*this.cast::<Self>() }.refs.fetch_add(1, Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        // SAFETY: this call consumes one owned tag reference.
        let left = unsafe { &*this.cast::<Self>() }.refs.fetch_sub(1, AcqRel) - 1;
        if left == 0 {
            // SAFETY: last reference to the Box allocated by unknown.
            let tag = unsafe { Box::from_raw(this.cast::<Self>()) };
            // Slot owns both the range and the heap. A new copy-queue clear
            // must wait for every submission that could still use these bytes.
            crate::host::retire(tag.slot);
        }
        left
    }
}

static ZERO_SOURCE: OnceLock<Option<ID3D12Resource>> = OnceLock::new();
static PENDING_ZEROS: Mutex<Vec<(ID3D12Resource, u64)>> = Mutex::new(Vec::new());
static ZEROS_WAITING: AtomicBool = AtomicBool::new(false);

pub(crate) fn zero_source() -> Option<&'static ID3D12Resource> {
    ZERO_SOURCE.get_or_init(|| crate::host::host()?.uav_buffer(crate::hostmem::Pool::Copies, LARGEST)).as_ref()
}

fn queue_zero<T>(pending: &Mutex<Vec<(T, u64)>>, waiting: &AtomicBool, needs_zero: bool, dst: &T, size: u64)
where T: Clone {
    if needs_zero {
        let mut queue = pending.lock().unwrap_or_else(|e| e.into_inner());
        queue.push((dst.clone(), size));
        waiting.store(true, Release);
    }
}

pub(crate) fn zeros_waiting() -> bool {
    ZEROS_WAITING.load(Acquire)
}

pub(crate) fn take_pending_zeros() -> Vec<(ID3D12Resource, u64)> {
    let mut queue = PENDING_ZEROS.lock().unwrap_or_else(|e| e.into_inner());
    ZEROS_WAITING.store(false, Release);
    std::mem::take(&mut *queue)
}

/// Clears sent since the start, and their bytes.
static CLEARED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Counts `ranges` of `bytes` in all cleared by the card.
pub(crate) fn cleared(ranges: u64, bytes: u64) {
    CLEARED[0].fetch_add(ranges, Relaxed);
    CLEARED[1].fetch_add(bytes, Relaxed);
}

/// The ranges cleared since the start and their bytes.
pub(crate) fn clears() -> [u64; 2] {
    [CLEARED[0].load(Relaxed), CLEARED[1].load(Relaxed)]
}

/// The bytes of copies alive and of the heaps that hold them.
pub(crate) fn stats() -> (u64, u64) {
    (COUNTS.live.load(Relaxed), COUNTS.kept.load(Relaxed))
}

/// Called by the once-per-second host sweep. Resources, descriptors and lists
/// still retain their heap through their slot tag.
pub(crate) fn sweep() {
    if !enabled() {
        return;
    }
    let Some(f) = crate::cardmem::figures().filter(|f| f.budget != 0) else { return };
    let (ms, frames) = if f.used > f.target() {
        (2_000, 60)
    } else if crate::cardmem::tight_budget() {
        (10_000, 300)
    } else {
        return;
    };
    let idle = |stamp| crate::host::long_ago(stamp, ms, frames);
    REUSE_SLABS.sweep(|stamp| f.over_budget() || idle(stamp));
}

/// `LEONIDA_COPY_SLAB_REUSE` (`crate::perf_flags::copy_slab_reuse`).
pub(crate) fn enabled() -> bool {
    crate::perf_flags::copy_slab_reuse()
}

fn reuse_buffer(size: u64, pool: PoolKind) -> Option<ID3D12Resource> {
    let host = crate::host::host()?;
    let tight = crate::cardmem::tight_budget();
    let slot = REUSE_SLABS.allocate(
        pool, size, reuse_capacity(tight), !matches!(ZERO_SOURCE.get(), Some(None)),
        |_| true,
        make,
    )?;
    let needs_zero = slot.needs_zero;
    if needs_zero {
        zero_source()?;
    }
    let buffer = match pool {
        PoolKind::Owned => host.owned_title_buffer(size, Some((&slot.heap, slot.offset)))?,
        PoolKind::Uploaded => host.uav_buffer_from(&slot.heap, slot.offset, size)?,
    };
    let unknown = SlotTag::unknown(slot);
    // SAFETY: the resource retains the tag through its final COM release.
    if let Err(error) = unsafe { buffer.SetPrivateDataInterface(&SLOT_TAG_GUID, &unknown) } {
        // Quarantine the range and its heap even if the driver kept a reference.
        std::mem::forget(unknown);
        tracing::warn!(%error, "copy slab tag refused, retiring slot permanently");
        return None;
    }
    // Clear only the resource width. Padding to the next slot is inaccessible.
    queue_zero(&PENDING_ZEROS, &ZEROS_WAITING, needs_zero, &buffer, size);
    crate::host::note_buffer("unordered access", &buffer, size);
    crate::ownedslab::placed_elsewhere(pool == PoolKind::Owned, needs_zero);
    Some(buffer)
}

/// The buffer of a copy of `size` bytes of memory the GPU owns, zeroed;
/// `None` with the switch off, past [`LARGEST`] or on a refusal.
pub(crate) fn owned_buffer(size: u64) -> Option<ID3D12Resource> {
    if !enabled() || size == 0 || size > LARGEST {
        return None;
    }
    reuse_buffer(size, PoolKind::Owned)
}

/// The buffer of a copy of a buffer object's `size` bytes, zeroed; `None` as
/// [`owned_buffer`], and without `LEONIDA_SHADOW_SLABS`.
pub(crate) fn uploaded_buffer(size: u64) -> Option<ID3D12Resource> {
    if !enabled() || size == 0 || size > LARGEST || !crate::perf_flags::shadow_slabs() {
        return None;
    }
    reuse_buffer(size, PoolKind::Uploaded)
}

fn make(capacity: u64) -> Option<ID3D12Heap> {
    let host = crate::host::host()?;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: capacity,
        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    let _noted = crate::stall::in_driver();
    // SAFETY: plain creation.
    let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
    let Some(heap) = made.as_ref().ok().and(heap) else {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(error = ?made.err(), "host copies: no heap to place them in: each is made on its own (said once)")
        });
        return None;
    };
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    // The priority the heaps of buffer objects' copies have (`crate::ownedslab`).
    crate::residency::set_heap(&host.device, &heap, crate::residency::Priority::Elevated);
    crate::host::name(&heap, || "GPU buffer copies".to_owned());
    tracing::debug!(
        live_mb = COUNTS.live.load(Relaxed) >> 20,
        kept_mb = (COUNTS.kept.load(Relaxed) + capacity) >> 20,
        "host copies: a heap made for buffer copies"
    );
    Some(heap)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn counts() -> &'static Counts {
        Box::leak(Box::default())
    }

    fn reusable<H>(over: fn() -> bool) -> &'static ReuseSlabs<H> {
        Box::leak(Box::new(ReuseSlabs::new(counts(), over)))
    }

    fn slot(slabs: &'static ReuseSlabs<u64>, pool: PoolKind, bytes: u64) -> Slot<u64> {
        slabs.allocate(pool, bytes, 4 * ALIGN, true, |_| true, |_| Some(crate::host::fresh_id())).unwrap()
    }

    #[test]
    fn reused_slot_queues_zero_and_virgin_slot_does_not() {
        let slabs = reusable(|| false);
        let pending = Mutex::new(Vec::new());
        let waiting = AtomicBool::new(false);
        let first = slot(slabs, PoolKind::Owned, 2 * ALIGN);
        let id = first.heap_id;
        drop(first);
        let tail = slot(slabs, PoolKind::Owned, 2 * ALIGN);
        assert_eq!((tail.heap_id, tail.offset), (id, 2 * ALIGN));
        queue_zero(&pending, &waiting, tail.needs_zero, &tail.offset, tail.bytes);
        assert!(!waiting.load(Acquire));
        // A failed zero-source allocation disables reuse, including holes
        // large enough for the request.
        assert!(slabs.allocate(PoolKind::Owned, ALIGN, 4 * ALIGN, false, |_| false, |_| unreachable!()).is_none());
        let reused = slot(slabs, PoolKind::Owned, ALIGN);
        assert_eq!((reused.heap_id, reused.offset), (id, 0));
        queue_zero(&pending, &waiting, reused.needs_zero, &reused.offset, reused.bytes);
        assert!(waiting.load(Acquire));
        assert_eq!(*pending.lock().unwrap(), [(0, ALIGN)]);
        let split = slot(slabs, PoolKind::Owned, ALIGN);
        assert_eq!((split.heap_id, split.offset, split.needs_zero), (id, ALIGN, true));
    }

    #[test]
    fn slot_only_returns_after_last_ref_drop_and_coalesces_off_lock() {
        let _state_lock = crate::host::test_state_lock();
        let slabs = reusable(|| false);
        let a = slot(slabs, PoolKind::Owned, ALIGN);
        let b = slot(slabs, PoolKind::Owned, ALIGN);
        let id = b.heap_id;
        let c = slot(slabs, PoolKind::Owned, 2 * ALIGN);
        let resource = SlotTag::unknown(b);
        let descriptor = resource.cast::<IUnknown>().unwrap();
        let list = descriptor.clone();
        drop((a, c, resource, descriptor));
        assert_eq!(slabs.counts.live.load(Relaxed), ALIGN);
        assert!(slabs.allocate(PoolKind::Owned, 3 * ALIGN, 4 * ALIGN, true, |_| false, |_| unreachable!()).is_none());
        drop(list);
        assert_eq!(slabs.counts.live.load(Relaxed), 0);
        let all = slot(slabs, PoolKind::Owned, 4 * ALIGN);
        assert_eq!((all.heap_id, all.offset, all.needs_zero), (id, 0, true));
        slabs.sweep(|_| true);
        assert_eq!(slabs.counts.kept.load(Relaxed), 4 * ALIGN);
        drop(all);
        slabs.sweep(|_| false);
        assert_eq!(slabs.counts.kept.load(Relaxed), 4 * ALIGN);
        slabs.sweep(|_| true);
        assert_eq!(slabs.counts.reserved.load(Relaxed), 0);
    }

    struct Probe(&'static ReuseSlabs<Arc<Probe>>, Arc<AtomicU64>);

    impl Drop for Probe {
        fn drop(&mut self) {
            assert!(self.0.pools.try_lock().is_ok(), "final heap release under lock");
            self.1.fetch_add(1, Relaxed);
        }
    }

    #[test]
    fn fullest_heap_first_drains_sparse_heaps_and_releases_empty_off_lock() {
        let slabs = reusable(|| false);
        let releases = Arc::new(AtomicU64::new(0));
        let take = |n| slabs.allocate(PoolKind::Uploaded, n * ALIGN, 4 * ALIGN, true, |_| true,
            |_| Some(Arc::new(Probe(slabs, releases.clone())))).unwrap();
        let sparse = take(1);
        let gone = take(3);
        let full = take(3);
        drop(gone);
        let fill = take(1);
        assert_eq!(fill.heap_id, full.heap_id);
        assert_ne!(fill.heap_id, sparse.heap_id);
        drop(sparse);
        assert_eq!(releases.load(Relaxed), 0);
        drop((full, fill));
        assert_eq!(releases.load(Relaxed), 1);
        assert_eq!(slabs.counts.kept.load(Relaxed), 4 * ALIGN);
        slabs.sweep(|_| true);
        assert_eq!(releases.load(Relaxed), 2);
        assert_eq!(slabs.counts.reserved.load(Relaxed), 0);
    }

    #[test]
    fn reuse_growth_rolls_back_failure_and_losing_creator_off_lock() {
        let slabs = reusable(|| false);
        let c = slabs.counts;
        let releases = Arc::new(AtomicU64::new(0));
        let make = || Some(Arc::new(Probe(slabs, releases.clone())));
        let cap = 4 * ALIGN;
        assert!(slabs.allocate(PoolKind::Owned, ALIGN, cap, true, |_| true, |_| None).is_none());
        assert_eq!(c.reserved.load(Relaxed), 0);
        let mut peer = None;
        let hit = slabs.allocate(PoolKind::Owned, ALIGN, cap, true, |_| true, |_| {
            assert!(slabs.pools.try_lock().is_ok());
            assert_eq!(c.reserved.load(Relaxed), cap);
            peer = slabs.allocate(PoolKind::Owned, ALIGN, cap, true, |_| true, |_| make());
            assert_eq!((c.reserved.load(Relaxed), c.kept.load(Relaxed)), (2 * cap, cap));
            make()
        }).unwrap();
        assert_eq!((c.reserved.load(Relaxed), c.kept.load(Relaxed)), (cap, cap));
        assert_eq!(releases.load(Relaxed), 1);
        let peer = peer.unwrap();
        assert_eq!(hit.heap_id, peer.heap_id);
        assert_ne!(hit.offset, peer.offset);
        drop((hit, peer));
        slabs.sweep(|_| true);
        assert_eq!(releases.load(Relaxed), 2);
    }

    #[test]
    fn owned_and_uploaded_never_share_a_heap() {
        let slabs = reusable(|| false);
        let owned = slot(slabs, PoolKind::Owned, ALIGN);
        let uploaded = slot(slabs, PoolKind::Uploaded, ALIGN);
        assert_ne!(owned.heap, uploaded.heap);
        assert_ne!(owned.heap_id, uploaded.heap_id);
        drop((owned, uploaded));
        assert_eq!(slabs.counts.kept.load(Relaxed), 8 * ALIGN);
    }
    #[test]
    #[ignore = "requires a D3D12 hardware device, run alone"]
    fn reuse_slot_zero_fill_clears_prior_bytes_on_d3d12() {
        use crate::hostmem::Pool;
        let host = crate::host::host().expect("D3D12 device");
        let (upload, data) = host.upload_buffer(Pool::Copies, LARGEST).unwrap();
        let readback = host.read_back_buffer(Pool::Copies, LARGEST).unwrap();
        // SAFETY: the mapped upload is CPU-owned until the first copy.
        unsafe { data.write_bytes(0xa5, LARGEST as usize) };
        let check = |expected: u8| {
            let mut data = std::ptr::null_mut();
            // SAFETY: the test copy helper waits for the entire transfer.
            unsafe {
                readback.Map(0, None, Some(&mut data)).unwrap();
                let matches = std::slice::from_raw_parts(data.cast::<u8>(), LARGEST as usize)
                    .iter().all(|&v| v == expected);
                readback.Unmap(0, None);
                assert!(matches, "expected every byte to be {expected:#x}");
            }
        };
        let take = || reuse_buffer(LARGEST, PoolKind::Uploaded).unwrap();
        let first = take();
        let _pins: Vec<_> = (1..reuse_capacity(crate::cardmem::tight_budget()) / LARGEST).map(|_| take()).collect();
        assert!(!zeros_waiting());
        // SAFETY: the heap remains live via the other placements.
        let address = unsafe { first.GetGPUVirtualAddress() };
        host.slab_test_copy(&upload, &first, LARGEST);
        host.slab_test_copy(&first, &readback, LARGEST);
        check(0xa5);
        drop(first);
        let second = take();
        // SAFETY: a live placed buffer.
        assert_eq!(unsafe { second.GetGPUVirtualAddress() }, address);
        assert!(zeros_waiting());
        host.slab_test_copy(&second, &readback, LARGEST);
        assert!(!zeros_waiting());
        check(0);
    }
}
