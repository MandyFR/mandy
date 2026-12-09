//! The title's structures read by the fed heap's detours (`super`), turned into byte ranges of the graphics heap.
//!
//! The 1.0.2.1 layout is [`layout`]: offsets of the title's globals in the image and of fields in its structures.
//! Every read here is of a structure the title passed to the detoured function (alive for the call) or of a global
//! of the image; a link is followed only when it is not 0, and every walk has a bound.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

use super::{Event, Sinks, written};

/// The 1.0.2.1 layout.
pub(super) mod layout {
    /// The frame heaps' globals (offsets in the image), valid once the title laid the heaps out: per heap (0 to 5)
    /// the current buffer's base (8 bytes), its state (8 bytes: the bottom cursor in the low dword), its buffers
    /// (`BUFFER_SLOTS` of 8 bytes, `BUFFER_STRIDE` apart per heap), its size and its count of buffers (4 bytes).
    pub(crate) const HEAP_BASE: usize = 0x77A_E310;
    pub(crate) const HEAP_STATE: usize = 0x77A_E340;
    pub(crate) const HEAP_BUFFERS: usize = 0x77A_E1D0;
    pub(crate) const BUFFER_STRIDE: usize = 0x18;
    pub(crate) const BUFFER_SLOTS: usize = 3;
    pub(crate) const HEAP_SIZES: usize = 0x77A_E260;
    pub(crate) const HEAP_COUNTS: usize = 0x77A_E280;
    /// The heaps the CPU fills bottom up and the write-back job writes back; the one only the card writes.
    pub(crate) const WRITTEN_BACK: [usize; 3] = [1, 2, 3];
    pub(crate) const CARDS: [usize; 1] = [4];

    /// The transient pool's globals: page 0's address (8 bytes), the pool's bytes (8), the count of pages and a
    /// page's bytes (4 each).
    pub(crate) const POOL_BASE: usize = 0x75D_F1B8;
    pub(crate) const POOL_SIZE: usize = 0x75D_F1D0;
    pub(crate) const PAGE_COUNT: usize = 0x75D_F1C8;
    pub(crate) const PAGE_SIZE: usize = 0x75D_F1CC;
    /// In a submit batch its first entry; in an entry the next one, the head of its freed page chain and the head
    /// of the chain of pages first taken while it was its context's newest entry; in a page record the next on the
    /// freed chain, the next on the taken chain and the page's memory.
    pub(crate) const BATCH_ENTRIES: usize = 0x58;
    pub(crate) const ENTRY_NEXT: usize = 0x70;
    pub(crate) const ENTRY_FREED: usize = 0x68;
    pub(crate) const ENTRY_TAKEN: usize = 0x60;
    pub(crate) const PAGE_NEXT: usize = 0x38;
    pub(crate) const PAGE_NEXT_TAKEN: usize = 0x30;
    pub(crate) const PAGE_MEMORY: usize = 0x10;
    /// In a context's page state: the current page record, the top-down cursor (a pointer), the bytes left (u32).
    pub(crate) const STATE_PAGE: usize = 0x88;
    pub(crate) const STATE_CURSOR: usize = 0x90;
    pub(crate) const STATE_LEFT: usize = 0x98;
    /// The granule of the trim before a keep-enqueue.
    pub(crate) const TRIM: usize = 0x80;
    /// In a graphics context: its page state, and the byte that is 1 when the end of a phase enqueues.
    pub(crate) const CONTEXT_STATE: usize = 0x1_2780;
    pub(crate) const SUBMIT_FLAG: usize = 0xC;

    /// A material (M): P at +0, S at P+0; handles `{ptr, stamp}` of 16 bytes at M+0x30 (block i, then the
    /// texture-index table). In S the count of blocks (u8 at +0), the blocks' sizes (u16 each, pointer at +24) and
    /// the parameter table (pointer at +80; parameter p from 1 at 16 * (p - 1), its block (u16) at +8 and its kind
    /// (u8) at +12, 3 for a constant). In P the table's slots (u8 at 3325), 4 bytes each.
    pub(crate) const HANDLES: usize = 0x30;
    pub(crate) const HANDLE: usize = 16;
    pub(crate) const STAMP: usize = 8;
    pub(crate) const BLOCK_SIZES: usize = 24;
    pub(crate) const PARAMS: usize = 80;
    pub(crate) const PARAM_STRIDE: usize = 16;
    pub(crate) const PARAM_BLOCK: usize = 8;
    pub(crate) const PARAM_KIND: usize = 12;
    pub(crate) const PARAM_CONSTANT: u8 = 3;
    pub(crate) const TABLE_SLOTS: usize = 3325;
    pub(crate) const TABLE_SLOT: usize = 4;
    /// The bind descriptor: the table's root constant (u8, 0xFF none), its view flag (u8), then the count of
    /// texture indices, the indices, the count of blocks and the block indices (u8 each).
    pub(crate) const BIND_ROOT: usize = 0;
    pub(crate) const BIND_VIEW: usize = 1;
    pub(crate) const BIND_TEXTURES: usize = 2;
    pub(crate) const NO_ROOT_CONSTANT: u8 = 0xFF;

    /// The record pool: the set's word that is negative when a record is written (i64 at +16); the bits of the
    /// return that are the index; the pool's descriptor (a global pointer), its records' base (+16) and stride
    /// (u32 at +32); a record's bytes.
    pub(crate) const REBUILD: usize = 16;
    pub(crate) const INDEX_MASK: u64 = 0x3F_FFFF;
    pub(crate) const RECORD_POOL: usize = 0x8F2_37C8;
    pub(crate) const RECORDS: usize = 16;
    pub(crate) const RECORD_STRIDE: usize = 32;
    pub(crate) const RECORD: usize = 48;

    /// A drawpacket item's draw record (its address at +0x60) and the record's bytes.
    pub(crate) const DRAW_RECORD_AT: usize = 0x60;
    pub(crate) const DRAW_RECORD: usize = 92;

    /// A view's instance lists: the view's id (i32 at `vis` +0x184); per view at the global `VIEW_LISTS`, 16 bytes
    /// apart, a u32 count at +4 and the entries at +8; an entry of 24 bytes with its entity at +8. An entity is
    /// passed over when its byte at +0x33C has bit 4; its items: a u32 count at +0x2B0, their addresses from +0x160,
    /// 23 at most. An item's key (u32 at +0xA0) names its view (bits from 25) and its sub-item (2 bits at 23); its
    /// four per-LOD lists' addresses from +0x28, each of as many 4-byte entries as the u32 at +32 of its draw
    /// record.
    pub(crate) const VIEW_AT: usize = 0x184;
    pub(crate) const VIEW_LISTS: usize = 0x856_3F08;
    pub(crate) const LIST_STRIDE: usize = 16;
    pub(crate) const LIST_COUNT: usize = 4;
    pub(crate) const LIST_ENTRIES: usize = 8;
    pub(crate) const ENTRY: usize = 24;
    pub(crate) const ENTRY_ENTITY: usize = 8;
    pub(crate) const SKIP_AT: usize = 0x33C;
    pub(crate) const SKIP_BIT: u8 = 4;
    pub(crate) const ITEM_COUNT: usize = 0x2B0;
    pub(crate) const ITEMS: usize = 0x160;
    pub(crate) const ITEMS_MOST: usize = 23;
    pub(crate) const ITEM_KEY: usize = 0xA0;
    pub(crate) const VIEW_SHIFT: u32 = 25;
    pub(crate) const SUB_SHIFT: u32 = 23;
    pub(crate) const SUB_MASK: u32 = 3;
    pub(crate) const LOD_LISTS: usize = 0x28;
    pub(crate) const LODS: usize = 4;
    pub(crate) const LIST_ENTRY: usize = 4;
    pub(crate) const RECORD_COUNT: usize = 32;
}

use layout as l;

/// A field of a title structure.
///
/// # Safety
/// `address` is readable for a `T`.
unsafe fn load<T: Copy>(address: usize) -> T {
    // SAFETY: by the contract.
    unsafe { (address as *const T).read_unaligned() }
}

/// A title global, which other threads may store meanwhile (one aligned load).
///
/// # Safety
/// `address` is a global of the image, aligned for a `T`.
unsafe fn global<T: Copy>(address: usize) -> T {
    // SAFETY: by the contract.
    unsafe { (address as *const T).read_volatile() }
}

/// What the detours met that the reading of the title's code says does not happen, since the start.
#[derive(Clone, Copy)]
pub(super) enum Seen {
    /// A walk longer than its bound (stopped there).
    WalkStopped,
    /// A page or a kept cursor outside the transient pool or its page.
    Outside,
    /// A page's mark of an earlier lifetime of the page.
    StaleMark,
    /// Bytes by which a context's cursor at the nested enqueue of a kick fell below the trimmed cursor.
    KickBelowTrim,
    /// The same for an end of phase.
    EndPhaseBelowTrim,
    /// Transient bytes allocated inside an async kick.
    AsyncKickAllocated,
    /// Binds that ended while a material setter ran, and those that waited for a setter of their material.
    BindWhileSetting,
    BindWaited,
}

static SEEN: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

fn seen(what: Seen, n: u64) {
    SEEN[what as usize].fetch_add(n, Ordering::Relaxed);
}

/// Every this many flips, the counts of [`Seen`] since the start go to the log (debug).
const FLIPS_PER_LINE: u64 = 300;
static FLIPS: AtomicU64 = AtomicU64::new(0);

fn print_seen() {
    let n = |what: Seen| SEEN[what as usize].load(Ordering::Relaxed);
    tracing::debug!(
        "{}: since the start: walks stopped at their bound {}, pages or cursors outside the transient pool {}, marks of a          page's earlier lifetime {}; bytes below the trimmed cursor at the nested enqueue: kicks {}, ends of phase {};          transient bytes allocated inside an async kick {}; material binds ended while a setter ran {}, of which waited          for a setter of their material {}",
        super::HEAP_FEED_ENV,
        n(Seen::WalkStopped),
        n(Seen::Outside),
        n(Seen::StaleMark),
        n(Seen::KickBelowTrim),
        n(Seen::EndPhaseBelowTrim),
        n(Seen::AsyncKickAllocated),
        n(Seen::BindWhileSetting),
        n(Seen::BindWaited),
    );
}

/// A walk's bound where the title gives none: far above what a batch holds.
const WALK_GUARD: usize = 1 << 16;

/// The transient pool and, per page, the cursor its holder had at its last kick (0: none since its release).
struct Pool {
    base: usize,
    page: usize,
    marks: Box<[AtomicUsize]>,
}

impl Pool {
    /// The mark of the page at `memory`, if it is a page of the pool.
    fn mark(&self, memory: usize) -> Option<&AtomicUsize> {
        let offset = memory.wrapping_sub(self.base);
        if !offset.is_multiple_of(self.page) {
            return None;
        }
        self.marks.get(offset / self.page)
    }
}

static POOL: OnceLock<Pool> = OnceLock::new();

/// The transient pool, once the title has made it.
fn pool(image: usize) -> Option<&'static Pool> {
    if let Some(p) = POOL.get() {
        return Some(p);
    }
    // SAFETY: the image's globals, written once by the pool's init before any page is handed out.
    let (base, page, count) = unsafe {
        (
            global::<usize>(image + l::POOL_BASE),
            global::<u32>(image + l::PAGE_SIZE) as usize,
            global::<u32>(image + l::PAGE_COUNT) as usize,
        )
    };
    if base == 0 || page == 0 || count == 0 {
        return None;
    }
    let _ = POOL.set(Pool { base, page, marks: (0..count).map(|_| AtomicUsize::new(0)).collect() });
    POOL.get()
}

/// Per heap of [`layout::WRITTEN_BACK`]: the base its write-back job wrote back from and the end of that range
/// ((0, 0): none since the flip). The job writes on its thread, the flip reads on the update thread.
static JOB: Mutex<[(usize, usize); 3]> = Mutex::new([(0, 0); 3]);

/// `xmem_cache_writeback_range(address, len)`: final; a range from a heap's current base is its write-back job's.
pub(super) fn written_back(s: &Sinks, image: usize, address: usize, len: usize) {
    written(s, address, len, Event::WriteBack);
    for (i, &heap) in l::WRITTEN_BACK.iter().enumerate() {
        // SAFETY: the image's global, 8 bytes per heap.
        let base: usize = unsafe { global(image + l::HEAP_BASE + 8 * heap) };
        if base != 0 && base == address {
            JOB.lock().unwrap_or_else(PoisonError::into_inner)[i] = (base, address + len);
        }
    }
}

/// The frame heaps' buffers of `heap`, as `[start, end)`.
///
/// # Safety
/// `image` is the image's base, its heaps laid out.
unsafe fn buffers(image: usize, heap: usize) -> Vec<(u64, u64)> {
    // SAFETY: by the contract, a u32 per heap each and the heap's buffer slots.
    unsafe {
        let count = (global::<u32>(image + l::HEAP_COUNTS + 4 * heap) as usize).min(l::BUFFER_SLOTS);
        let size = global::<u32>(image + l::HEAP_SIZES + 4 * heap) as u64;
        (0..count)
            .map(|slot| global::<u64>(image + l::HEAP_BUFFERS + l::BUFFER_STRIDE * heap + 8 * slot))
            .filter(|&b| b != 0 && size != 0)
            .map(|b| (b, b + size))
            .collect()
    }
}

/// `frameheap_flip()`, before it: what heaps 1 to 3 allocated after their job (from its end, or the base without
/// one, to the bottom cursor) is final; frame heap 4's buffers are the card's own; the layer is told the flip.
///
/// # Safety
/// `image` is the image's base; the flip runs with the render thread idle.
pub(super) unsafe fn flipping(s: &Sinks, image: usize) {
    let mut job = std::mem::take(&mut *JOB.lock().unwrap_or_else(PoisonError::into_inner));
    for (i, &heap) in l::WRITTEN_BACK.iter().enumerate() {
        // SAFETY: by the contract, 8 bytes per heap each; the state's low dword is the bottom cursor.
        let (base, state) =
            unsafe { (global::<usize>(image + l::HEAP_BASE + 8 * heap), global::<u64>(image + l::HEAP_STATE + 8 * heap)) };
        let (of, end) = std::mem::take(&mut job[i]);
        let start = if of == base && base != 0 { end } else { base };
        let end = base + (state as u32) as usize;
        if base != 0 && end > start {
            written(s, start, end - start, Event::Flip);
        }
    }
    // SAFETY: by the contract.
    let cards: Vec<(u64, u64)> = l::CARDS.iter().flat_map(|&heap| unsafe { buffers(image, heap) }).collect();
    (s.cards_own)(&cards);
    // SAFETY: by the contract.
    let (pool, bytes) = unsafe { (global::<u64>(image + l::POOL_BASE), global::<u64>(image + l::POOL_SIZE)) };
    (s.flipped)(pool, if pool == 0 { 0 } else { pool + bytes });
    if (FLIPS.fetch_add(1, Ordering::Relaxed) + 1).is_multiple_of(FLIPS_PER_LINE) {
        print_seen();
    }
}

/// Each page on one chain of a batch's entries (head at `head_at` of an entry, link at `next_at` of a page
/// record): `each(pool, memory, page bytes)`.
///
/// # Safety
/// `batch` is a submit batch the title passed to an enqueue or a discard, alive for the call.
unsafe fn walk_pages(image: usize, batch: usize, head_at: usize, next_at: usize, mut each: impl FnMut(Option<&Pool>, usize, usize)) {
    let pool = pool(image);
    // SAFETY: the image's global.
    let page = pool.map_or_else(|| unsafe { global::<u32>(image + l::PAGE_SIZE) } as usize, |p| p.page);
    if batch == 0 || page == 0 {
        return;
    }
    let most = pool.map_or(WALK_GUARD, |p| p.marks.len());
    let (mut entries, mut pages) = (0, 0);
    // SAFETY: by the contract: the batch's entries and their chains, each ending at 0.
    unsafe {
        let mut entry: usize = load(batch + l::BATCH_ENTRIES);
        while entry != 0 {
            entries += 1;
            if entries > WALK_GUARD {
                seen(Seen::WalkStopped, 1);
                return;
            }
            let mut record: usize = load(entry + head_at);
            while record != 0 {
                pages += 1;
                if pages > most {
                    seen(Seen::WalkStopped, 1);
                    return;
                }
                each(pool, load(record + l::PAGE_MEMORY), page);
                record = load(record + next_at);
            }
            entry = load(entry + l::ENTRY_NEXT);
        }
    }
}

/// One released page at `memory` of `page` bytes: whole, or below its mark if it was kicked (the bytes above went
/// at the kicks); its mark forgotten.
fn release_page(s: &Sinks, pool: Option<&Pool>, memory: usize, page: usize) {
    if memory == 0 {
        seen(Seen::Outside, 1);
        return;
    }
    let end = memory + page;
    let mark = match pool.and_then(|p| p.mark(memory)) {
        Some(mark) => mark.swap(0, Ordering::AcqRel),
        None => {
            seen(Seen::Outside, 1);
            0
        }
    };
    let top = match mark {
        0 => end,
        m if (memory..=end).contains(&m) => m,
        _ => {
            seen(Seen::StaleMark, 1);
            end
        }
    };
    written(s, memory, top - memory, Event::TransientRelease);
}

/// The pages on the freed chains of a batch are final.
///
/// # Safety
/// As [`walk_pages`].
pub(super) unsafe fn release_freed(s: &Sinks, image: usize, batch: usize) {
    // SAFETY: by the contract.
    unsafe { walk_pages(image, batch, l::ENTRY_FREED, l::PAGE_NEXT, |pool, memory, page| release_page(s, pool, memory, page)) };
}

/// A batch never run: its freed pages go back unread, their marks forgotten.
///
/// # Safety
/// As [`walk_pages`].
pub(super) unsafe fn discarding(image: usize, batch: usize) {
    // SAFETY: by the contract.
    unsafe {
        walk_pages(image, batch, l::ENTRY_FREED, l::PAGE_NEXT, |pool, memory, _| {
            if let Some(mark) = pool.and_then(|p| p.mark(memory)) {
                mark.store(0, Ordering::Release);
            }
        })
    };
}

/// A context's page state as it stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PageState {
    record: usize,
    memory: usize,
    cursor: usize,
    left: usize,
}

/// # Safety
/// `state` is a context's page state.
unsafe fn page_state(state: usize) -> PageState {
    // SAFETY: by the contract; the record's memory read only when there is a record.
    unsafe {
        let record: usize = load(state + l::STATE_PAGE);
        PageState {
            record,
            memory: if record == 0 { 0 } else { load(record + l::PAGE_MEMORY) },
            cursor: load(state + l::STATE_CURSOR),
            left: load::<u32>(state + l::STATE_LEFT) as usize,
        }
    }
}

/// Where a cursor stands after the trim before a keep-enqueue.
fn trimmed(state: PageState) -> usize {
    state.cursor - (state.cursor % l::TRIM).min(state.left)
}

/// The top of a kept page's bytes not yet told: its previous mark if it is on the page above `cursor`, the page's
/// end otherwise (no mark, or a stale one).
fn kept_top(previous: usize, cursor: usize, end: usize) -> usize {
    match previous {
        0 => end,
        m if (cursor..=end).contains(&m) => m,
        _ => {
            seen(Seen::StaleMark, 1);
            end
        }
    }
}

/// The kept page of the page state `state` as it stands: from its cursor to its mark (or its end) is final, and
/// the mark moves to the cursor. The state read, if the context has a page in the pool.
///
/// # Safety
/// As [`page_state`].
unsafe fn kept(s: &Sinks, image: usize, state: usize) -> Option<PageState> {
    // SAFETY: by the contract.
    let now = unsafe { page_state(state) };
    if now.record == 0 {
        return None;
    }
    let pool = pool(image)?;
    let end = now.memory + pool.page;
    if now.memory == 0 || !(now.memory..=end).contains(&now.cursor) {
        seen(Seen::Outside, 1);
        return None;
    }
    let previous = match pool.mark(now.memory) {
        Some(mark) => mark.swap(now.cursor, Ordering::AcqRel),
        None => {
            seen(Seen::Outside, 1);
            0
        }
    };
    let top = kept_top(previous, now.cursor, end);
    if top > now.cursor {
        written(s, now.cursor, top - now.cursor, Event::TransientKick);
    }
    Some(now)
}

/// A keep-enqueue running on this thread: its context's page state, that state at the outer function's entry, and
/// what to count if the cursor fell beyond the trim.
#[derive(Clone, Copy)]
pub(super) struct Keeping {
    state: usize,
    entry: PageState,
    below_trim: Seen,
}

thread_local! {
    /// The keep-enqueue this thread is in, until the nested enqueue takes it or the outer function returns.
    /// (Plain data: no destructor is registered for it.)
    static KEEPING: Cell<Option<Keeping>> = const { Cell::new(None) };
}

/// The note of a keep-enqueue, put back as it was when the outer function returns.
pub(super) struct KeepNote(Option<Keeping>);

impl Drop for KeepNote {
    fn drop(&mut self) {
        KEEPING.set(self.0);
    }
}

/// The note for a keep-enqueue of the page state `state`, at the outer function's entry.
///
/// # Safety
/// As [`page_state`].
pub(super) unsafe fn keep_note(state: usize, below_trim: Seen) -> KeepNote {
    // SAFETY: by the contract.
    let entry = unsafe { page_state(state) };
    KeepNote(KEEPING.replace(Some(Keeping { state, entry, below_trim })))
}

/// `gctx_end_phase_submit(ctx)`: a note when its flag says it enqueues.
///
/// # Safety
/// `ctx` is the graphics context the title passed.
pub(super) unsafe fn end_phase_note(ctx: usize) -> Option<KeepNote> {
    // SAFETY: by the contract: its flag byte and its page state.
    unsafe { (load::<u8>(ctx + l::SUBMIT_FLAG) == 1).then(|| keep_note(ctx + l::CONTEXT_STATE, Seen::EndPhaseBelowTrim)) }
}

/// The keep-enqueue this thread is in, taken.
pub(super) fn keeping_take() -> Option<Keeping> {
    KEEPING.take()
}

/// Per context page state: the page it kept at its last keep-enqueue of the graphics queue and its cursor there.
static LAST_KEPT: Mutex<BTreeMap<usize, (usize, usize)>> = Mutex::new(BTreeMap::new());

/// `frame_gpuqueue_enqueue_lists(batch, ..)`: a keep-enqueue this thread is in tells its kept page; the batch's
/// freed pages are final; so are the pages its context took since its enqueue before and left (neither freed nor
/// kept: their constants are still bound), and the page kept before if the context has left it.
///
/// # Safety
/// `batch` is the batch the title passed; `keeping`'s page state is alive while the outer function runs.
pub(super) unsafe fn enqueueing_lists(s: &Sinks, image: usize, batch: usize, keeping: Option<Keeping>) {
    let (mut kept_now, mut left) = (0, None);
    if let Some(k) = keeping {
        // SAFETY: by the contract.
        let now = unsafe { kept(s, image, k.state) };
        let mut last = LAST_KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        match now {
            None => {
                last.remove(&k.state);
            }
            Some(now) => {
                let before = last.insert(k.state, (now.memory, now.cursor));
                drop(last);
                if now.record == k.entry.record {
                    let expected = trimmed(k.entry);
                    if now.cursor < expected {
                        seen(k.below_trim, (expected - now.cursor) as u64);
                    }
                }
                kept_now = now.memory;
                left = before.filter(|b| b.0 != now.memory);
            }
        }
    }
    let mut freed = Vec::new();
    // SAFETY: by the contract.
    unsafe {
        walk_pages(image, batch, l::ENTRY_FREED, l::PAGE_NEXT, |pool, memory, page| {
            freed.push(memory);
            release_page(s, pool, memory, page);
        });
        walk_pages(image, batch, l::ENTRY_TAKEN, l::PAGE_NEXT_TAKEN, |_, memory, page| {
            if memory != 0 && memory != kept_now && !freed.contains(&memory) {
                written(s, memory, page, Event::TransientRetired);
            }
        });
    }
    if let Some((memory, cursor)) = left
        && cursor > memory
        && let Some(mark) = pool(image).and_then(|p| p.mark(memory))
        && mark.load(Ordering::Acquire) == cursor
    {
        written(s, memory, cursor - memory, Event::TransientRetired);
    }
}

/// `cctx_kick_async_q(cmdbuf, ..)`: the kept page from its cursor at entry is final (the batch may be enqueued on
/// another thread before the function returns); then `run`, and if the cursor fell beyond the trim meanwhile on the
/// same page, those bytes too, with the mark lowered to the cursor.
///
/// # Safety
/// `state` is the context's page state the title passed, alive for the call and after it.
pub(super) unsafe fn kicking_async(s: &Sinks, image: usize, state: usize, run: impl FnOnce() -> u64) -> u64 {
    // SAFETY: by the contract.
    let entry = unsafe { kept(s, image, state) };
    let result = run();
    if let Some(entry) = entry {
        // SAFETY: as above.
        let now = unsafe { page_state(state) };
        let expected = trimmed(entry);
        if now.record == entry.record && now.cursor < expected {
            written(s, now.cursor, entry.cursor - now.cursor, Event::TransientKick);
            if let Some(mark) = pool(image).and_then(|p| p.mark(entry.memory)) {
                mark.store(now.cursor, Ordering::Release);
            }
            seen(Seen::AsyncKickAllocated, (expected - now.cursor) as u64);
        }
    }
    result
}

/// A material's instances as its structures hold them now: S, the handles (0: none), the blocks and the table's
/// slots.
struct Instances {
    shader: usize,
    handles: usize,
    blocks: usize,
    slots: usize,
}

/// # Safety
/// `material` is 0 or a material the title passed, alive for the call.
unsafe fn instances(material: usize) -> Option<Instances> {
    if material == 0 {
        return None;
    }
    // SAFETY: by the contract: P at +0, S at P+0, each read only when not 0.
    unsafe {
        let p: usize = load(material);
        if p == 0 {
            return None;
        }
        let shader: usize = load(p);
        if shader == 0 {
            return None;
        }
        let handles: usize = load(material + l::HANDLES);
        (handles != 0).then(|| Instances {
            shader,
            handles,
            blocks: usize::from(load::<u8>(shader)),
            slots: usize::from(load::<u8>(p + l::TABLE_SLOTS)),
        })
    }
}

fn handle(of: &Instances, i: usize) -> usize {
    of.handles + l::HANDLE * i
}

/// Block `k`'s instance is final.
///
/// # Safety
/// `of` was read by [`instances`].
unsafe fn block_written(s: &Sinks, of: &Instances, k: usize) {
    if k >= of.blocks {
        return;
    }
    // SAFETY: by the contract: handle k of n, and the shader's sizes, read only when not 0.
    unsafe {
        let sizes: usize = load(of.shader + l::BLOCK_SIZES);
        if sizes == 0 {
            return;
        }
        let size = usize::from(load::<u16>(sizes + 2 * k));
        written(s, load(handle(of, k)), size, Event::Material);
    }
}

/// The texture-index table's instance is final (it is H[n] when the table has slots).
///
/// # Safety
/// `of` was read by [`instances`].
unsafe fn table_written(s: &Sinks, of: &Instances) {
    if of.slots != 0 {
        // SAFETY: by the contract.
        written(s, unsafe { load(handle(of, of.blocks)) }, l::TABLE_SLOT * of.slots, Event::Material);
    }
}

/// The instances of `material` as its writer left them: its blocks, its table.
///
/// # Safety
/// `material` is the material the title passed to the writer, alive at its return.
pub(super) unsafe fn material_written(s: &Sinks, material: usize, blocks: bool, table: bool) {
    // SAFETY: by the contract.
    unsafe {
        let Some(of) = instances(material) else { return };
        if blocks {
            (0..of.blocks).for_each(|k| block_written(s, &of, k));
        }
        if table {
            table_written(s, &of);
        }
    }
}

/// The block of parameter `param` (from 1; 0 writes nothing) after a setter (`constant_only`: only when the
/// parameter is a constant, for the copy of a parameter).
///
/// # Safety
/// As [`material_written`].
pub(super) unsafe fn param_written(s: &Sinks, material: usize, param: usize, constant_only: bool) {
    if param == 0 {
        return;
    }
    // SAFETY: by the contract: the shader's parameter table, read only when not 0.
    unsafe {
        let Some(of) = instances(material) else { return };
        let params: usize = load(of.shader + l::PARAMS);
        if params == 0 {
            return;
        }
        let record = params + l::PARAM_STRIDE * (param - 1);
        if constant_only && load::<u8>(record + l::PARAM_KIND) != l::PARAM_CONSTANT {
            return;
        }
        block_written(s, &of, usize::from(load::<u16>(record + l::PARAM_BLOCK)));
    }
}

/// The setters of materials in flight (one entry per setter), which may run while another thread binds that
/// material: a bind that ends while a setter of its material runs waits until the setter's ranges are told, so the
/// bytes the bind took and the list reads are not of an instance half written.
static SETTERS: (Mutex<Vec<usize>>, Condvar) = (Mutex::new(Vec::new()), Condvar::new());
/// How many entries [`SETTERS`] holds: read by every bind without the lock.
static SETTING: AtomicUsize = AtomicUsize::new(0);

/// A setter of `material` in flight on this thread, from before its function to after its ranges are told.
pub(super) struct Setting(usize);

impl Setting {
    pub(super) fn new(material: usize) -> Setting {
        SETTERS.0.lock().unwrap_or_else(PoisonError::into_inner).push(material);
        SETTING.fetch_add(1, Ordering::SeqCst);
        Setting(material)
    }
}

impl Drop for Setting {
    fn drop(&mut self) {
        let mut materials = SETTERS.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = materials.iter().position(|&m| m == self.0) {
            materials.swap_remove(i);
        }
        SETTING.fetch_sub(1, Ordering::SeqCst);
        drop(materials);
        SETTERS.1.notify_all();
    }
}

/// Before a bind: each handle the descriptor names whose stamp is 0 (bound for the first time since written) is
/// final.
///
/// # Safety
/// The material and the descriptor the title passed, alive for the call.
pub(super) unsafe fn binding(s: &Sinks, material: usize, descriptor: usize) {
    if descriptor == 0 {
        return;
    }
    // SAFETY: by the contract: the descriptor's bytes, the handles it names.
    unsafe {
        let Some(of) = instances(material) else { return };
        let root: u8 = load(descriptor + l::BIND_ROOT);
        let view: u8 = load(descriptor + l::BIND_VIEW);
        if (root != l::NO_ROOT_CONSTANT || view != 0) && of.slots != 0 && load::<u64>(handle(&of, of.blocks) + l::STAMP) == 0 {
            table_written(s, &of);
        }
        let textures = usize::from(load::<u8>(descriptor + l::BIND_TEXTURES));
        let blocks_at = descriptor + l::BIND_TEXTURES + 1 + textures;
        let named = usize::from(load::<u8>(blocks_at));
        for j in 0..named {
            let k = usize::from(load::<u8>(blocks_at + 1 + j));
            if k < of.blocks && load::<u64>(handle(&of, k) + l::STAMP) == 0 {
                block_written(s, &of, k);
            }
        }
    }
}

/// After a bind: while a setter of the material is in flight, the wait for its ranges.
pub(super) fn bound(material: usize) {
    std::sync::atomic::fence(Ordering::SeqCst);
    if SETTING.load(Ordering::Relaxed) == 0 {
        return;
    }
    seen(Seen::BindWhileSetting, 1);
    let mut materials = SETTERS.0.lock().unwrap_or_else(PoisonError::into_inner);
    if !materials.contains(&material) {
        return;
    }
    seen(Seen::BindWaited, 1);
    while materials.contains(&material) {
        materials = SETTERS.1.wait(materials).unwrap_or_else(PoisonError::into_inner);
    }
}

/// Whether `gpupool_record48_rebuild_q(set)` will write a record.
///
/// # Safety
/// `set` is 0 or the set the title passed.
pub(super) unsafe fn record_writes(set: usize) -> bool {
    // SAFETY: by the contract.
    set != 0 && unsafe { load::<i64>(set + l::REBUILD) } < 0
}

/// The record the rebuild wrote, by the index it returned.
///
/// # Safety
/// `image` is the image's base.
pub(super) unsafe fn record_written(s: &Sinks, image: usize, result: u64) {
    // SAFETY: the image's global, the pool's descriptor read only when not 0.
    unsafe {
        let pool: usize = global(image + l::RECORD_POOL);
        if pool == 0 {
            return;
        }
        let records: usize = load(pool + l::RECORDS);
        let stride = load::<u32>(pool + l::RECORD_STRIDE) as usize;
        if records != 0 {
            written(s, records + (result & l::INDEX_MASK) as usize * stride, l::RECORD, Event::RecordPool);
        }
    }
}

/// The item's draw record after `drawpacket_build`.
///
/// # Safety
/// `item` is 0 or the item the title passed, alive at the return.
pub(super) unsafe fn draw_record_written(s: &Sinks, item: usize) {
    if item != 0 {
        // SAFETY: by the contract.
        written(s, unsafe { load(item + l::DRAW_RECORD_AT) }, l::DRAW_RECORD, Event::DrawRecord);
    }
}

/// The drawpacket item of `entity` for `view` with sub-item 0; 0 if it has none.
///
/// # Safety
/// `entity` is an entity the view's list names, alive while the view's finish job runs.
unsafe fn view_item(entity: usize, view: u32) -> usize {
    // SAFETY: by the contract.
    unsafe {
        let count = (load::<u32>(entity + l::ITEM_COUNT) as usize).min(l::ITEMS_MOST);
        for i in 0..count {
            let item: usize = load(entity + l::ITEMS + 8 * i);
            if item == 0 {
                continue;
            }
            let key: u32 = load(item + l::ITEM_KEY);
            if key >> l::VIEW_SHIFT == view && (key >> l::SUB_SHIFT) & l::SUB_MASK == 0 {
                return item;
            }
        }
    }
    0
}

/// After `frameheap_view_finish_fill_items(vis)`: the per-LOD instance lists of the items of the view's CPU-path
/// entities, each whole.
///
/// # Safety
/// `vis` is 0 or the view the title passed, alive at the return; `image` the image's base.
pub(super) unsafe fn view_finished(s: &Sinks, image: usize, vis: usize) {
    if vis == 0 {
        return;
    }
    // SAFETY: by the contract: the view's list, walked by the function and changed by no other thread while the
    // view's job runs; each entity and item as the function read them.
    unsafe {
        let view = load::<i32>(vis + l::VIEW_AT);
        if view < 0 {
            return;
        }
        let list = image + l::VIEW_LISTS + l::LIST_STRIDE * view as usize;
        let count = global::<u32>(list + l::LIST_COUNT) as usize;
        let entries: usize = global(list + l::LIST_ENTRIES);
        if entries == 0 {
            return;
        }
        if count > WALK_GUARD {
            seen(Seen::WalkStopped, 1);
        }
        let (mut last, mut told) = (0, 0);
        for i in 0..count.min(WALK_GUARD) {
            let entity: usize = load(entries + l::ENTRY * i + l::ENTRY_ENTITY);
            if entity == 0 || entity == last || load::<u8>(entity + l::SKIP_AT) & l::SKIP_BIT != 0 {
                continue;
            }
            last = entity;
            let item = view_item(entity, view as u32);
            if item == 0 || item == told {
                continue;
            }
            told = item;
            let record: usize = load(item + l::DRAW_RECORD_AT);
            if record == 0 {
                continue;
            }
            let bytes = load::<u32>(record + l::RECORD_COUNT) as usize * l::LIST_ENTRY;
            for lod in 0..l::LODS {
                written(s, load(item + l::LOD_LISTS + 8 * lod), bytes, Event::InstanceLists);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trimmed_cursor_falls_by_its_granule_rest_at_most_the_bytes_left() {
        let at = |cursor, left| PageState { record: 1, memory: 0, cursor, left };
        assert_eq!(trimmed(at(0x1234, 0x1000)), 0x1200);
        assert_eq!(trimmed(at(0x1234, 0x10)), 0x1224);
        assert_eq!(trimmed(at(0x1200, 0x1000)), 0x1200);
    }

    #[test]
    fn a_kept_page_is_told_from_its_cursor_up_to_its_mark_or_its_end() {
        assert_eq!(kept_top(0, 0x100, 0x1000), 0x1000);
        assert_eq!(kept_top(0x800, 0x100, 0x1000), 0x800);
        // A mark below the cursor is of an earlier lifetime: up to the end.
        assert_eq!(kept_top(0x80, 0x100, 0x1000), 0x1000);
    }

    #[test]
    fn a_page_mark_is_found_only_for_a_page_of_the_pool() {
        let pool = Pool { base: 0x10_0000, page: 0x1_0000, marks: (0..4).map(|_| AtomicUsize::new(0)).collect() };
        assert!(pool.mark(0x10_0000).is_some());
        assert!(pool.mark(0x13_0000).is_some());
        assert!(pool.mark(0x14_0000).is_none());
        assert!(pool.mark(0x10_0040).is_none());
        assert!(pool.mark(0x0F_0000).is_none());
    }

    static TOLD: Mutex<Vec<(u64, u64, usize)>> = Mutex::new(Vec::new());

    fn sinks() -> Sinks {
        Sinks {
            heard: |_| {},
            hooked: || {},
            feeding: || true,
            written: |a, l, e| TOLD.lock().unwrap().push((a, l, e)),
            cards_own: |_| {},
            flipped: |_, _| {},
        }
    }

    #[test]
    fn a_batch_walk_follows_its_entries_and_chains() {
        // A batch with two entries; the first frees two pages, the second one.
        let mut mem = vec![0u64; 0x400];
        let base = mem.as_mut_ptr() as usize;
        let put = |m: &mut Vec<u64>, at: usize, v: usize| m[(at - base) / 8] = v as u64;
        let (batch, e1, e2, r1, r2, r3) = (base, base + 0x100, base + 0x200, base + 0x300, base + 0x380, base + 0x3c0);
        put(&mut mem, batch + l::BATCH_ENTRIES, e1);
        put(&mut mem, e1 + l::ENTRY_NEXT, e2);
        put(&mut mem, e1 + l::ENTRY_FREED, r1);
        put(&mut mem, r1 + l::PAGE_NEXT, r2);
        put(&mut mem, r1 + l::PAGE_MEMORY, 0x5000);
        put(&mut mem, r2 + l::PAGE_MEMORY, 0x6000);
        put(&mut mem, e2 + l::ENTRY_FREED, r3);
        put(&mut mem, r3 + l::PAGE_MEMORY, 0x7000);
        let mut seen_pages = Vec::new();
        // An image of zeros of our own but for the page size (the pool is not made: its base is 0).
        let mut image = vec![0u8; l::PAGE_SIZE + 8];
        image[l::PAGE_SIZE..l::PAGE_SIZE + 4].copy_from_slice(&0x1000u32.to_le_bytes());
        let image_at = image.as_ptr() as usize;
        // SAFETY: the structures built above, alive for the call.
        unsafe { walk_pages(image_at, batch, l::ENTRY_FREED, l::PAGE_NEXT, |_, m, p| seen_pages.push((m, p))) };
        assert_eq!(seen_pages, [(0x5000, 0x1000), (0x6000, 0x1000), (0x7000, 0x1000)]);
        let s = sinks();
        TOLD.lock().unwrap().clear();
        release_page(&s, None, 0x5000, 0x1000);
        assert_eq!(*TOLD.lock().unwrap(), [(0x5000, 0x1000, Event::TransientRelease as usize)]);
    }
}
