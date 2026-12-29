//! The title's statements that a range of its graphics heap is written,
//! heard for the heap as a card buffer (`leonida_gpu::heapfeed`):
//! each detour turns its function's
//! arguments into byte ranges of title memory and tells the feed. The table
//! for the build is `leonida_game::hooks::HeapEvents`. What the feed does
//! with a range is its own.

mod floor;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering, fence};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

use leonida_game::hooks::{FrameHeapGlobals, Function, HeapEvents, ViewItems};
use leonida_hle::heapfeed::{self, Event};

/// The build's table and the image's base, set before the first detour is
/// placed.
static TABLE: OnceLock<(HeapEvents, usize)> = OnceLock::new();

/// The functions as they were, one per hook, by the indices below.
static ORIGINALS: [AtomicUsize; 23] = [const { AtomicUsize::new(0) }; 23];
const WRITEBACK: usize = 0;
const FLIP: usize = 1;
const ENQUEUE_LISTS: usize = 2;
const ENQUEUE_BATCH: usize = 3;
const KICK: usize = 4;
const KICK_ASYNC: usize = 5;
const END_PHASE_SUBMIT: usize = 6;
const MATERIAL_CREATE: usize = 7;
const MATERIAL_SET_PARAM: usize = 8;
const MATERIAL_SET_TEXTURE: usize = 9;
const MATERIAL_REBUILD_TEXTURES: usize = 10;
const MATERIAL_BIND: usize = 11;
const RECORD_REBUILD: usize = 12;
const DRAWPACKET_BUILD: usize = 13;
const DISCARD_BATCH: usize = 14;
const VIEW_FINISH: usize = 15;
const MATERIAL_COPY_PARAM: usize = 16;
#[cfg(feature = "diagnostics")]
const HIT_RECORD: usize = 17;
const PAGE_FULL: usize = 18;
const PAGE_FULL_ALIGNED: usize = 19;
const ASYNC_PAGE_FULL: usize = 20;
const CLOSE: usize = 21;
const ASYNC_CLOSE: usize = 22;

/// The [`floor::Mode`] of `LEONIDA_FED_FLOOR`, set once all five of its
/// detours are in; off until then, and nothing of it runs.
static MODE: AtomicU8 = AtomicU8::new(0);
static COUNTS: floor::Counts = floor::Counts::new();

fn floor_mode() -> floor::Mode {
    match MODE.load(Ordering::Acquire) {
        1 => floor::Mode::Count,
        2 => floor::Mode::Check,
        3 => floor::Mode::Trim,
        _ => floor::Mode::Off,
    }
}

fn counting() -> bool {
    floor_mode() != floor::Mode::Off
}

/// Title memory for `check`, read so that a fault is an answer.
fn read_title(at: usize, out: &mut [u8]) -> bool {
    // SAFETY: a page of the title's transient pool into a buffer of ours.
    unsafe { leonida_hle::memcheck::read_bytes(at, out) }
}

/// For `check`: what a kick sends of a page is kept too.
fn kick_sends(pool: Option<&Pool>, memory: usize, from: usize, len: usize) {
    if floor_mode() == floor::Mode::Check
        && let Some(pool) = pool
    {
        pool.floors.check(&COUNTS, memory, from.wrapping_sub(memory), len, 0, &read_title);
    }
}

/// # Safety
/// Slot `row` of [`ORIGINALS`] holds the function as it was, of type `F`
/// (stored by the detour before the hook could be reached).
unsafe fn original<F: Copy>(row: usize) -> F {
    let at = ORIGINALS[row].load(Ordering::Acquire);
    // SAFETY: by the contract, a function pointer of type `F`.
    unsafe { std::mem::transmute_copy(&at) }
}

/// A field of a title structure.
///
/// # Safety
/// `address` is readable for a `T`.
unsafe fn load<T: Copy>(address: usize) -> T {
    // SAFETY: by the contract.
    unsafe { (address as *const T).read_unaligned() }
}

/// A title global, which other threads may store meanwhile (a single
/// aligned load).
///
/// # Safety
/// `address` is a global of the title's image, aligned for a `T`.
unsafe fn global<T: Copy>(address: usize) -> T {
    // SAFETY: by the contract.
    unsafe { (address as *const T).read_volatile() }
}

/// What the detours saw that the reading of the title's code says does not
/// happen, since the start, by the indices below: a walk of a page chain longer than the
/// pool has pages (stopped there); a page or a kept cursor outside the
/// transient pool or its page (not marked); a page's mark below its
/// cursor, so of an earlier lifetime of the page (ignored); the bytes by
/// which a context's cursor at the nested enqueue of a kick and of an end
/// of phase stood below its cursor at the outer entry less the trim; the
/// transient bytes allocated inside an async kick. And how often a
/// material's bind ended while a setter of material instances ran on
/// another thread, and of those how often the setter was of the bound
/// material, so that the bind waited for it ([`setters_done`]).
static SEEN: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
const WALK_STOPPED: usize = 0;
const OUTSIDE: usize = 1;
const STALE_MARK: usize = 2;
const KICK_BELOW_TRIM: usize = 3;
const END_PHASE_BELOW_TRIM: usize = 4;
const ASYNC_KICK_ALLOCATED: usize = 5;
const BIND_WHILE_SETTING: usize = 6;
const BIND_WAITED: usize = 7;

fn seen(what: usize, n: u64) {
    SEEN[what].fetch_add(n, Ordering::Relaxed);
}

/// The flips between two lines of [`SEEN`].
const FLIPS_PER_LINE: u64 = 300;
static FLIPS: AtomicU64 = AtomicU64::new(0);

/// A walk's bound where the title gives none (the entries of a batch, and
/// the pages before the pool is known): a guard against a wrong offset on a
/// title thread, far above what a batch holds.
const WALK_GUARD: usize = 1 << 16;

/// The transient pool as `transient_pool_init` made it, and per page the
/// cursor its holder had at its last kick (0: none since its last release).
struct Pool {
    base: usize,
    page: usize,
    marks: Box<[AtomicUsize]>,
    /// Only written while [`counting`].
    floors: floor::Floors,
}

impl Pool {
    /// The mark of the page at `memory`, if it is a page of the pool.
    fn mark(&self, memory: usize) -> Option<&AtomicUsize> {
        let offset = memory.wrapping_sub(self.base);
        if offset % self.page != 0 {
            return None;
        }
        self.marks.get(offset / self.page)
    }
}

/// The detours' own state: how far each frame heap's write-back job went
/// (per heap of `FrameHeapGlobals::written_back`, the base it wrote back
/// from and the end of its range; (0, 0) none since the last flip), and the
/// transient pages' marks. The job writes on its thread and the flip reads
/// on the update thread; a page's mark is set by its context's thread at a
/// kick and taken by the enqueuing or discarding thread at its release,
/// which follows the page's retirement. The enqueues and the discard are
/// the only releases of a page to the free list.
struct Marks {
    heaps: Mutex<[(usize, usize); 3]>,
    pool: OnceLock<Pool>,
}

static MARKS: Marks = Marks { heaps: Mutex::new([(0, 0); 3]), pool: OnceLock::new() };

impl Marks {
    /// The write-back job wrote heap `i` back from its base to `end`.
    fn job_wrote(&self, i: usize, base: usize, end: usize) {
        self.heaps.lock().unwrap_or_else(PoisonError::into_inner)[i] = (base, end);
    }

    /// Where the job's range of heap `i` ended, if it was of the buffer at
    /// `base`; forgotten either way (the flip moves the heap on).
    fn job_end(&self, i: usize, base: usize) -> Option<usize> {
        let (of, end) = std::mem::take(&mut self.heaps.lock().unwrap_or_else(PoisonError::into_inner)[i]);
        (of == base && base != 0).then_some(end)
    }

    /// The transient pool, once the title has made it.
    fn pool(&self, t: &HeapEvents, image: usize) -> Option<&Pool> {
        if let Some(pool) = self.pool.get() {
            return Some(pool);
        }
        let tp = &t.transient;
        // SAFETY: the title's globals, aligned, in its mapped image; written
        // once by `transient_pool_init` before any page is handed out.
        let (base, page, count) = unsafe {
            (
                global::<usize>(image + tp.pool_base),
                global::<u32>(image + tp.page_size) as usize,
                global::<u32>(image + tp.page_count) as usize,
            )
        };
        if base == 0 || page == 0 || count == 0 {
            return None;
        }
        let marks = (0..count).map(|_| AtomicUsize::new(0)).collect();
        let floors = floor::Floors::new(base, page, count);
        let _ = self.pool.set(Pool {
            base,
            page,
            marks,
            floors,
        });
        self.pool.get()
    }
}

/// `LEONIDA_SKIP_TITLE_CLWB` (on; `0` turns it off): the title's loop over the
/// cache lines of a range it hands to the card is not run while the heap is
/// fed ([`written_back`]).
fn skips_the_loop() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_SKIP_TITLE_CLWB"))
}

/// What `xmem_cache_writeback_range(address, len)` returns: the address of the
/// range's last byte, made by its first instruction, with no carry noticed.
const fn last_byte(address: usize, len: usize) -> u64 {
    address.wrapping_add(len).wrapping_sub(1) as u64
}

/// In place of `xmem_cache_writeback_range(address, len)`: the range is
/// final; a range from the current base of a heap the job writes back is
/// the job's (no other writer starts there), and its end is that heap's
/// mark. Then the function, unless [`skips_the_loop`]: it does nothing but
/// write each cache line of the range back to memory, which hands the
/// processor's lines to the console's card. Here the range is ordinary memory
/// whose bytes the feed was just told of: no later read finds anything else,
/// nothing waits for the loop, and it passes over three frame heaps and the
/// pool's region at every frame.
extern "system" fn written_back(address: usize, len: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize) -> u64 = unsafe { original(WRITEBACK) };
    if !heapfeed::on() {
        return original(address, len);
    }
    if let Some((t, image)) = TABLE.get() {
        if len > 0 {
            heapfeed::written(address, len, Event::WriteBack);
        }
        let f = &t.frame_heaps;
        for (i, &heap) in f.written_back.iter().enumerate() {
            // SAFETY: the title's global, eight bytes per heap.
            let base: usize = unsafe { global(image + f.base + size_of::<u64>() * heap) };
            if base != 0 && base == address {
                MARKS.job_wrote(i, base, address + len);
            }
        }
        // (Asked again: a range the feed cannot take turns it off for good.)
        if skips_the_loop() && heapfeed::on() {
            return last_byte(address, len);
        }
    }
    original(address, len)
}

/// In place of `frameheap_flip()`: before the function, the bottom-up
/// ranges of heaps 1 to 3 that the job did not write back (from its mark,
/// or from the base without one, to the bottom cursor), the buffers of
/// heaps 4 and 5 as the card's own, the transient pool, and the flip.
extern "system" fn flipping() -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn() -> u64 = unsafe { original(FLIP) };
    // The tick's frame is built: its number goes to the render thread.
    leonida_hle::reflex::frame_built();
    leonida_wide::frame();
    if !heapfeed::on() {
        return original();
    }
    if let Some((t, image)) = TABLE.get() {
        // SAFETY: the table's globals of this image; the flip runs on the
        // update thread with the render thread idle, so each heap's base and
        // cursors are those of the ending frame.
        leonida_gpu::betweenruns::at_flip(|| unsafe { flip_ranges(t, *image) });
        let flips = FLIPS.fetch_add(1, Ordering::Relaxed) + 1;
        if flips % FLIPS_PER_LINE == 0 {
            print_seen();
        }
        if counting() {
            static START: OnceLock<std::time::Instant> = OnceLock::new();
            let now = START
                .get_or_init(std::time::Instant::now)
                .elapsed()
                .as_millis() as u64;
            if let Some(line) = COUNTS.frame(floor_mode(), now) {
                tracing::info!("{line}");
            }
        }
    }
    original()
}

/// What the title's write-back job writes back at each frame: heaps 1 to 3 from their base to
/// their bottom cursor, and the whole gpupool region.
///
/// # Safety
/// `f` says where the frame heaps' globals are in the image at `image`, which are laid out.
unsafe fn job_ranges(f: &FrameHeapGlobals, image: usize) -> [(usize, usize); 4] {
    // SAFETY: by the contract, eight bytes per heap each; the state's low dword is the bottom cursor.
    let heap = |heap: usize| unsafe {
        let at = image + size_of::<u64>() * heap;
        (global::<usize>(at + f.base), global::<u64>(at + f.state) as u32 as usize)
    };
    let [a, b, c] = f.written_back.map(heap);
    // SAFETY: by the contract.
    let pool = unsafe { (global::<usize>(image + f.gpupool), global::<u64>(image + f.gpupool_size) as usize) };
    [a, b, c, pool]
}

/// A present came before the write-back job of its frame ([`heapfeed::set_late_write_back`]): the
/// job's ranges are told of as it would. Their bytes are final: the title starts its render thread,
/// which presents, once the frame is built, and moves the heaps on ([`flipping`]) with that thread
/// idle. The job tells of them again when it comes.
fn write_back_for_the_job() {
    let Some((t, image)) = TABLE.get() else {
        return;
    };
    // SAFETY: the table's globals of this image, laid out before its first frame.
    for (address, len) in unsafe { job_ranges(&t.frame_heaps, *image) } {
        if address != 0 {
            heapfeed::written(address, len, Event::WriteBack);
        }
    }
}

/// The names of the frame heaps' buffers, by heap and buffer slot, for the
/// check's report.
const FRAME_HEAP_BUFFERS: [[&str; 3]; 6] = [
    ["frame heap 0, buffer 0", "frame heap 0, buffer 1", "frame heap 0, buffer 2"],
    ["frame heap 1, buffer 0", "frame heap 1, buffer 1", "frame heap 1, buffer 2"],
    ["frame heap 2, buffer 0", "frame heap 2, buffer 1", "frame heap 2, buffer 2"],
    ["frame heap 3, buffer 0", "frame heap 3, buffer 1", "frame heap 3, buffer 2"],
    ["frame heap 4, buffer 0", "frame heap 4, buffer 1", "frame heap 4, buffer 2"],
    ["frame heap 5, buffer 0", "frame heap 5, buffer 1", "frame heap 5, buffer 2"],
];

/// # Safety
/// `t` is the table of the image at `image`, whose frame heaps and pool are
/// laid out. The answer: the bytes of the frame heaps told of here.
unsafe fn flip_ranges(t: &HeapEvents, image: usize) -> u64 {
    let f = &t.frame_heaps;
    let mut told = Vec::with_capacity(f.written_back.len());
    for (i, &heap) in f.written_back.iter().enumerate() {
        // SAFETY: by the contract, eight bytes per heap each; the state's
        // low dword is the bottom cursor.
        let (base, state) = unsafe {
            (
                global::<usize>(image + f.base + size_of::<u64>() * heap),
                global::<u64>(image + f.state + size_of::<u64>() * heap),
            )
        };
        let start = MARKS.job_end(i, base).unwrap_or(base);
        let end = base + (state as u32) as usize;
        if base != 0 && end > start {
            told.push((start, end - start));
        }
    }
    heapfeed::written_at_flip(&told);
    let mut cards = Vec::with_capacity(f.cards.len() * f.buffer_slots);
    for &heap in &f.cards {
        // SAFETY: by the contract, a u32 per heap each and the heap's
        // buffer slots.
        unsafe {
            let count = (global::<u32>(image + f.counts + size_of::<u32>() * heap) as usize).min(f.buffer_slots);
            let size = global::<u32>(image + f.sizes + size_of::<u32>() * heap) as usize;
            for slot in 0..count {
                let buffer: usize = global(image + f.buffers + f.buffer_stride * heap + size_of::<u64>() * slot);
                if buffer != 0 && size != 0 {
                    cards.push((buffer, buffer + size));
                }
            }
        }
    }
    heapfeed::cards_own(&cards);
    // The heap's parts by name, for the check's report: every buffer of
    // frame heaps 1 to 5 and the gpupool region.
    let mut parts = Vec::with_capacity(FRAME_HEAP_BUFFERS.len() * f.buffer_slots + 1);
    for (heap, names) in FRAME_HEAP_BUFFERS.iter().enumerate().skip(1) {
        // SAFETY: by the contract, as above.
        unsafe {
            let count = (global::<u32>(image + f.counts + size_of::<u32>() * heap) as usize).min(f.buffer_slots);
            let size = global::<u32>(image + f.sizes + size_of::<u32>() * heap) as usize;
            for (slot, &name) in names.iter().enumerate().take(count) {
                let buffer: usize = global(image + f.buffers + f.buffer_stride * heap + size_of::<u64>() * slot);
                if buffer != 0 && size != 0 {
                    parts.push(heapfeed::Region { name, from: buffer, to: buffer + size });
                }
            }
        }
    }
    // SAFETY: by the contract: the gpupool region's address and size.
    let (pool, bytes) = unsafe { (global::<usize>(image + f.gpupool), global::<u64>(image + f.gpupool_size) as usize) };
    if pool != 0 && bytes != 0 {
        parts.push(heapfeed::Region { name: "the gpupool region", from: pool, to: pool + bytes });
    }
    heapfeed::regions(&parts);
    let tp = &t.transient;
    // SAFETY: by the contract.
    let (pool, bytes) = unsafe { (global::<usize>(image + tp.pool_base), global::<u64>(image + tp.pool_size) as usize) };
    heapfeed::transient_pool((pool, pool + bytes));
    heapfeed::flipped();
    told.iter().map(|r| r.1 as u64).sum()
}

/// The line of what the detours saw ([`SEEN`]).
fn print_seen() {
    let n = |i: usize| SEEN[i].load(Ordering::Relaxed);
    tracing::debug!(
        "heap events: since the start: page walks stopped at the pool's length {}, pages or cursors outside the \
         pool {}, marks of a page's earlier lifetime {}; bytes below the trimmed cursor at the nested enqueue: \
         kicks {}, ends of phase {}; transient bytes allocated inside an async kick {}; material binds ended while a \
         material setter ran {}, waiting for a setter of the bound material {}",
        n(WALK_STOPPED),
        n(OUTSIDE),
        n(STALE_MARK),
        n(KICK_BELOW_TRIM),
        n(END_PHASE_BELOW_TRIM),
        n(ASYNC_KICK_ALLOCATED),
        n(BIND_WHILE_SETTING),
        n(BIND_WAITED),
    );
}

/// Each page on the freed chains of a batch's entries, the pages the title
/// releases with the batch: `each(pool, memory, page size)`.
///
/// # Safety
/// `batch` is a submit batch the title passed to an enqueue or a discard,
/// alive for the call, laid out as the table says; `t` is the table of the
/// image at `image`.
unsafe fn walk_freed(t: &HeapEvents, image: usize, batch: usize, each: impl FnMut(Option<&Pool>, usize, usize)) {
    let tp = &t.transient;
    // SAFETY: by the contract.
    unsafe { walk_pages(t, image, batch, tp.entry_freed_at, tp.page_next_at, each) };
}

/// Each page on one chain of a batch's entries: the chain whose head is at
/// `head_at` of an entry and whose link is at `next_at` of a page record.
///
/// # Safety
/// As [`walk_freed`]; the two offsets are those of one of an entry's page
/// chains.
unsafe fn walk_pages(
    t: &HeapEvents,
    image: usize,
    batch: usize,
    head_at: usize,
    next_at: usize,
    mut each: impl FnMut(Option<&Pool>, usize, usize),
) {
    let tp = &t.transient;
    let pool = MARKS.pool(t, image);
    // SAFETY: by the contract, the title's global.
    let page = pool.map_or_else(|| unsafe { global::<u32>(image + tp.page_size) } as usize, |p| p.page);
    if batch == 0 || page == 0 {
        return;
    }
    // A page is on one chain at a time.
    let most = pool.map_or(WALK_GUARD, |p| p.marks.len());
    let (mut entries, mut pages) = (0, 0);
    // SAFETY: by the contract: the batch's entries and their freed page
    // chains, each ending at 0, every link read only when not 0.
    unsafe {
        let mut entry: usize = load(batch + tp.batch_entries_at);
        while entry != 0 {
            entries += 1;
            if entries > WALK_GUARD {
                seen(WALK_STOPPED, 1);
                return;
            }
            let mut record: usize = load(entry + head_at);
            while record != 0 {
                pages += 1;
                if pages > most {
                    seen(WALK_STOPPED, 1);
                    return;
                }
                each(pool, load(record + tp.page_memory_at), page);
                record = load(record + next_at);
            }
            entry = load(entry + tp.entry_next_at);
        }
    }
}

/// The pages on the freed chains of a batch's entries are final: each goes
/// up whole, or below its mark if it was kicked (the bytes above went up
/// at the kicks), and its mark is forgotten.
///
/// # Safety
/// As [`walk_freed`].
unsafe fn release_freed(t: &HeapEvents, image: usize, batch: usize) {
    // (One by one: a batch enqueue's freed pages are not batched.)
    let mut enqueue = Enqueue::begin(Sends::new(false, heapfeed::written, heapfeed::written_all));
    // SAFETY: by the contract.
    unsafe {
        walk_freed(t, image, batch, |pool, memory, page| {
            if let Some((from, len)) = released(pool, memory, page) {
                enqueue.send(from, len, Event::TransientRelease);
            }
        })
    };
    enqueue.finish(heapfeed::enqueue_took);
}

/// What a keep-enqueue's context holds at its nested enqueue: its kept
/// page's memory (0: none), and the page it kept at its keep-enqueue
/// before with the cursor it had there, if it has left that page since.
#[derive(Clone, Copy, Default)]
struct Held {
    kept: usize,
    left: Option<(usize, usize)>,
}

/// Per context (its page state's address): the page it kept at its last
/// keep-enqueue of the graphics queue and its cursor there, which is that
/// page's mark until the page is released.
static LAST_KEPT: Mutex<BTreeMap<usize, (usize, usize)>> = Mutex::new(BTreeMap::new());

/// The pages a batch of the graphics queue names, at its enqueue. Its freed
/// pages are final ([`release_freed`]). So are the pages its context
/// retired and still holds: a context changes page when the current one is
/// full and drops only its own reference to the old one
/// (`transient_alloc_new_page`), while every constants block bound from it
/// keeps one until its slot is bound again or the context closes
/// (`gctx_release_slot_page_refs`, which no kick calls). Such a page is on
/// no freed chain and is not the kept page, and the lists a kick enqueues
/// read it: with the map on screen the post-processing chain's constants
/// lie at the top of a task's first page, the map's draws fill the pages
/// after it, and the kick that follows posts the chain's lists, whose
/// constants the card then read as the page's earlier lifetime had left
/// them (one run: in 174 of 299 map frames, the title's bytes right at
/// the bind and at the submission). The title names those pages at the
/// enqueue: every page first taken since the context's enqueue before is
/// on a chain of the batch's entries (`transient_page_take`), and the one
/// other page written since then is the page kept there, which the layer
/// knows by its mark. Each that is neither freed nor kept goes up, whole,
/// or below its mark: nothing but the CPU writes a page of the pool, and
/// below a retired page's last cursor lie bytes no list of this lifetime
/// reads. Its release later sends it again.
///
/// # Safety
/// As [`walk_freed`].
unsafe fn enqueue_pages(t: &HeapEvents, image: usize, batch: usize, held: Held) {
    let tp = &t.transient;
    let mut freed = Vec::new();
    let mut enqueue = Enqueue::begin(Sends::new(heapfeed::helpers_on(), heapfeed::written, heapfeed::written_all));
    // SAFETY: by the contract.
    unsafe {
        walk_freed(t, image, batch, |pool, memory, page| {
            freed.push(memory);
            if let Some((from, len)) = released(pool, memory, page) {
                enqueue.send(from, len, Event::TransientRelease);
            }
        });
        walk_pages(t, image, batch, tp.entry_taken_at, tp.page_next_taken_at, |pool, memory, page| {
            if memory != 0 && memory != held.kept && !freed.contains(&memory) {
                let mark = pool.and_then(|p| p.mark(memory)).map_or(0, |m| m.load(Ordering::Acquire));
                let floors = pool.map(|p| &p.floors);
                if let Some((from, len)) =
                    COUNTS.goes(floor_mode(), floors, memory, page, mark, false, &read_title)
                {
                    enqueue.send(from, len, Event::TransientRetired);
                }
            }
        });
    }
    // The page kept at the keep-enqueue before, left since and not released
    // with this batch (its mark is still that cursor).
    if let Some((memory, cursor)) = held.left
        && cursor > memory
        && let Some(mark) = MARKS.pool(t, image).and_then(|p| p.mark(memory))
        && mark.load(Ordering::Acquire) == cursor
    {
        let floors = MARKS.pool(t, image).map(|p| &p.floors);
        if let Some((from, len)) =
            COUNTS.goes(floor_mode(), floors, memory, cursor - memory, cursor, false, &read_title)
        {
            enqueue.send(from, len, Event::TransientRetired);
        }
    }
    enqueue.finish(heapfeed::enqueue_took);
}

/// What one enqueue announces, timed on the thread that enqueues from its
/// first announcement to its last write: the feed's line says the time
/// once per enqueue that announced a range (`heapfeed::enqueue_took`), and
/// nothing for one that announced none, which reads no clock.
struct Enqueue {
    began: Option<std::time::Instant>,
    bytes: u64,
    sends: Sends,
}

impl Enqueue {
    fn begin(sends: Sends) -> Enqueue {
        Enqueue { began: None, bytes: 0, sends }
    }

    /// Announces `[address, address + len)`.
    fn send(&mut self, address: usize, len: usize, event: Event) {
        // The clock is read at the first announcement: an enqueue that
        // announces nothing reads none.
        if self.began.is_none() {
            self.began = Some(std::time::Instant::now());
        }
        self.bytes += len as u64;
        self.sends.send(address, len, event);
    }

    /// The enqueue's announcements are made (a batch goes now, inside the
    /// time): their time and bytes go to `took`, if there was one.
    fn finish(self, took: fn(u64, u64)) {
        self.sends.finish();
        if let Some(began) = self.began
            && self.bytes > 0
        {
            took(began.elapsed().as_nanos() as u64, self.bytes);
        }
    }
}

/// An enqueue's announcements, each sent as it comes, or (`batch`) kept
/// and handed over together at the end, in the order they came
/// (`heapfeed::written_all`, which may share their writes with helper
/// threads). Adapted from a GPL-3.0-or-later port (see docs/credits.md).
struct Sends {
    batched: Option<Vec<(usize, usize, Event)>>,
    write: fn(usize, usize, Event),
    write_all: fn(&[(usize, usize, Event)]),
}

impl Sends {
    fn new(batch: bool, write: fn(usize, usize, Event), write_all: fn(&[(usize, usize, Event)])) -> Self {
        Sends { batched: batch.then(Vec::new), write, write_all }
    }

    fn send(&mut self, address: usize, len: usize, event: Event) {
        match &mut self.batched {
            Some(all) => all.push((address, len, event)),
            None => (self.write)(address, len, event),
        }
    }

    fn finish(self) {
        if let Some(all) = self.batched
            && !all.is_empty()
        {
            (self.write_all)(&all);
        }
    }
}

/// One released page at `memory`, `page` bytes: its mark is forgotten, and
/// the answer is what of it goes up, where and how many bytes (the whole
/// page, or below its mark if it was kicked; with `LEONIDA_FED_FLOOR=1`
/// from its floor up); `None`: nothing.
fn released(pool: Option<&Pool>, memory: usize, page: usize) -> Option<(usize, usize)> {
    released_in(floor_mode(), &COUNTS, pool, memory, page)
}

fn released_in(
    mode: floor::Mode,
    counts: &floor::Counts,
    pool: Option<&Pool>,
    memory: usize,
    page: usize,
) -> Option<(usize, usize)> {
    if memory == 0 {
        seen(OUTSIDE, 1);
        return None;
    }
    let end = memory + page;
    let mark = match pool.and_then(|p| p.mark(memory)) {
        Some(mark) => mark.swap(0, Ordering::AcqRel),
        None => {
            seen(OUTSIDE, 1);
            0
        }
    };
    let top = match mark {
        0 => end,
        m if (memory..=end).contains(&m) => m,
        _ => {
            seen(STALE_MARK, 1);
            end
        }
    };
    let floors = pool.map(|p| &p.floors);
    counts.goes(mode, floors, memory, top.saturating_sub(memory), mark, true, &read_title)
}

/// A context's page state as it stands.
#[derive(Clone, Copy)]
struct PageState {
    /// The page record (0: no page), the page's memory and the cursor.
    record: usize,
    memory: usize,
    cursor: usize,
    /// The bytes left below the cursor.
    left: usize,
}

/// # Safety
/// `cmdbuf` is a context's page state, laid out as `t` says.
unsafe fn page_state(t: &HeapEvents, cmdbuf: usize) -> PageState {
    let tp = &t.transient;
    // SAFETY: by the contract; the record's memory read only when there is
    // a record.
    unsafe {
        let record: usize = load(cmdbuf + tp.page_at);
        PageState {
            record,
            memory: if record == 0 { 0 } else { load(record + tp.page_memory_at) },
            cursor: load(cmdbuf + tp.cursor_at),
            left: load::<u32>(cmdbuf + tp.left_at) as usize,
        }
    }
}

/// Where a cursor stands after the trim before a keep-enqueue.
fn trimmed(t: &HeapEvents, state: PageState) -> usize {
    state.cursor - (state.cursor % t.transient.trim).min(state.left)
}

/// The kept page of `cmdbuf` as it stands: from its cursor up to its mark,
/// or to its end without one, is final, and the mark moves to the cursor.
/// The state read, if the context has a page in the pool.
///
/// # Safety
/// As [`page_state`]; `t` is the table of the image at `image`.
unsafe fn kept(t: &HeapEvents, image: usize, cmdbuf: usize) -> Option<PageState> {
    // SAFETY: by the contract.
    let state = unsafe { page_state(t, cmdbuf) };
    if state.record == 0 {
        return None;
    }
    let pool = MARKS.pool(t, image)?;
    let end = state.memory + pool.page;
    if state.memory == 0 || !(state.memory..=end).contains(&state.cursor) {
        seen(OUTSIDE, 1);
        return None;
    }
    // A page outside the pool has no mark: its kicks and its release each
    // tell it whole.
    let previous = match pool.mark(state.memory) {
        Some(mark) => mark.swap(state.cursor, Ordering::AcqRel),
        None => {
            seen(OUTSIDE, 1);
            0
        }
    };
    let top = match previous {
        0 => end,
        m if (state.cursor..=end).contains(&m) => m,
        _ => {
            seen(STALE_MARK, 1);
            end
        }
    };
    if top > state.cursor {
        kick_sends(Some(pool), state.memory, state.cursor, top - state.cursor);
        heapfeed::written(state.cursor, top - state.cursor, Event::TransientKick);
    }
    Some(state)
}

/// A keep-enqueue of the graphics queue running on this thread: its
/// context's page state, that state at the outer function's entry, and the
/// count of [`SEEN`] for the cursor's fall beyond the trim.
#[derive(Clone, Copy)]
struct Keeping {
    cmdbuf: usize,
    entry: PageState,
    below_trim: usize,
}

thread_local! {
    /// The keep-enqueue this thread is in, until the nested enqueue takes
    /// it or the outer function returns.
    static KEEPING: Cell<Option<Keeping>> = const { Cell::new(None) };
}

/// The note of a keep-enqueue, cleared when the outer function returns.
struct KeepNote(Option<Keeping>);

impl KeepNote {
    fn new(keeping: Keeping) -> Self {
        KeepNote(KEEPING.replace(Some(keeping)))
    }
}

impl Drop for KeepNote {
    fn drop(&mut self) {
        KEEPING.set(self.0);
    }
}

/// The note for a keep-enqueue of `cmdbuf` at the outer function's entry.
///
/// # Safety
/// As [`page_state`].
unsafe fn keep_note(t: &HeapEvents, cmdbuf: usize, below_trim: usize) -> KeepNote {
    // SAFETY: by the contract.
    KeepNote::new(Keeping { cmdbuf, entry: unsafe { page_state(t, cmdbuf) }, below_trim })
}

/// At the nested enqueue of a keep-enqueue on this thread (after the list
/// close and the trim, before anything is posted): the kept page from the
/// cursor as it stands now, and how far the cursor fell beyond the trim
/// since the outer entry, on the same page. What the context holds, for
/// [`enqueue_pages`].
///
/// # Safety
/// As [`kept`]; the note's page state is the title's, alive while the
/// outer function runs.
unsafe fn kept_at_enqueue(t: &HeapEvents, image: usize, keeping: Keeping) -> Held {
    // SAFETY: by the contract.
    let now = unsafe { kept(t, image, keeping.cmdbuf) };
    let mut last = LAST_KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(now) = now else {
        last.remove(&keeping.cmdbuf);
        return Held::default();
    };
    let before = last.insert(keeping.cmdbuf, (now.memory, now.cursor));
    drop(last);
    if now.record == keeping.entry.record {
        let expected = trimmed(t, keeping.entry);
        if now.cursor < expected {
            seen(keeping.below_trim, (expected - now.cursor) as u64);
        }
    }
    Held { kept: now.memory, left: before.filter(|b| b.0 != now.memory) }
}

/// In place of `frame_gpuqueue_enqueue_lists(batch, ...)`: a keep-enqueue
/// this thread is in reports its context's kept page; the batch's freed
/// pages are final, and the pages its context retired and still holds
/// ([`enqueue_pages`]); then the function.
extern "system" fn enqueueing_lists(batch: usize, b: usize, c: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize) -> u64 = unsafe { original(ENQUEUE_LISTS) };
    if !heapfeed::on() {
        return original(batch, b, c);
    }
    if let Some((t, image)) = TABLE.get() {
        // SAFETY: the context of the keep-enqueue this call is nested in,
        // on this thread.
        let held = KEEPING.take().map_or_else(Held::default, |keeping| unsafe { kept_at_enqueue(t, *image, keeping) });
        // SAFETY: the batch the title passed, alive for this call.
        unsafe { enqueue_pages(t, *image, batch, held) };
    }
    original(batch, b, c)
}

/// In place of `frame_gpuqueue_enqueue_batch(queue, batch, ...)`: the
/// batch's freed pages are final; then the function.
extern "system" fn enqueueing_batch(queue: usize, batch: usize, c: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize) -> u64 = unsafe { original(ENQUEUE_BATCH) };
    if !heapfeed::on() {
        return original(queue, batch, c);
    }
    if let Some((t, image)) = TABLE.get() {
        // SAFETY: the batch the title passed, alive for this call.
        unsafe { release_freed(t, *image, batch) };
    }
    original(queue, batch, c)
}

/// In place of `frame_gpuqueue_discard_batch_items_q(queue, batch)`: the
/// pages on the batch's freed chains go back to the free list unexecuted;
/// nothing goes up (no list reads them), and their marks are forgotten so
/// that none outlives the release. Then the function.
extern "system" fn discarding(queue: usize, batch: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize) -> u64 = unsafe { original(DISCARD_BATCH) };
    if !heapfeed::on() {
        return original(queue, batch);
    }
    if let Some((t, image)) = TABLE.get() {
        // SAFETY: the batch the title passed, alive for this call.
        unsafe {
            walk_freed(t, *image, batch, |pool, memory, _| {
                if let Some(mark) = pool.and_then(|p| p.mark(memory)) {
                    mark.store(0, Ordering::Release);
                }
                if counting()
                    && let Some(pool) = pool
                {
                    pool.floors.discard(memory);
                }
            })
        };
    }
    original(queue, batch)
}

/// In place of `gctx_kick_q(cmdbuf, &token, ctx)`: the kick is noted on
/// this thread for the nested `frame_gpuqueue_enqueue_lists`, which
/// reports the kept page after the close and the trim; then the function.
extern "system" fn kicking(cmdbuf: usize, token: usize, ctx: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize) -> u64 = unsafe { original(KICK) };
    if !heapfeed::on() {
        return original(cmdbuf, token, ctx);
    }
    // SAFETY: the context's page state the title passed, alive for this
    // call.
    let _note = TABLE.get().map(|(t, _)| unsafe { keep_note(t, cmdbuf, KICK_BELOW_TRIM) });
    original(cmdbuf, token, ctx)
}

/// In place of `gctx_end_phase_submit(ctx)`: when the context's flag says
/// it enqueues, as [`kicking`] for its page state; then the function.
extern "system" fn phase_submitting(ctx: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize) -> u64 = unsafe { original(END_PHASE_SUBMIT) };
    if !heapfeed::on() {
        return original(ctx);
    }
    let _note = TABLE.get().and_then(|(t, _)| {
        let tp = &t.transient;
        // SAFETY: the context the title passed, alive for this call: its
        // flag byte and its page state.
        unsafe {
            (load::<u8>(ctx + tp.submit_flag_at) == tp.submit_flag)
                .then(|| keep_note(t, ctx + tp.context_cmdbuf_at, END_PHASE_BELOW_TRIM))
        }
    });
    original(ctx)
}

/// In place of `cctx_kick_async_q(cmdbuf, &token, cctx)`: the kept page
/// from its cursor at entry is final (the batch may be enqueued on another
/// thread before the function returns); then the function, and if the
/// cursor fell beyond the trim meanwhile on the same page, those bytes too,
/// counted, with the mark lowered to the cursor.
extern "system" fn kicking_async(cmdbuf: usize, token: usize, cctx: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize) -> u64 = unsafe { original(KICK_ASYNC) };
    if !heapfeed::on() {
        return original(cmdbuf, token, cctx);
    }
    let Some((t, image)) = TABLE.get() else {
        return original(cmdbuf, token, cctx);
    };
    // SAFETY: the context's page state the title passed, alive for this
    // call and after it (its context's).
    let entry = unsafe { kept(t, *image, cmdbuf) };
    let result = original(cmdbuf, token, cctx);
    if let Some(entry) = entry {
        // SAFETY: as above.
        let now = unsafe { page_state(t, cmdbuf) };
        let expected = trimmed(t, entry);
        if now.record == entry.record && now.cursor < expected {
            kick_sends(MARKS.pool(t, *image), entry.memory, now.cursor, entry.cursor - now.cursor);
            heapfeed::written(now.cursor, entry.cursor - now.cursor, Event::TransientKick);
            if let Some(mark) = MARKS.pool(t, *image).and_then(|p| p.mark(entry.memory)) {
                mark.store(now.cursor, Ordering::Release);
            }
            seen(ASYNC_KICK_ALLOCATED, (expected - now.cursor) as u64);
        }
    }
    result
}

/// The context's page as [`floor`] wants it.
fn floor_page(state: PageState) -> floor::Page {
    floor::Page {
        record: state.record,
        memory: state.memory,
        cursor: state.cursor,
    }
}

/// One of the three "page full" functions of a context: it tries the
/// allocation again and, failing, takes a new page and drops the old one.
/// The four argument registers are passed on as they came.
extern "system" fn page_full<const ROW: usize>(cmdbuf: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { original(ROW) };
    if !counting() || !heapfeed::on() {
        return original(cmdbuf, b, c, d);
    }
    let Some((t, image)) = TABLE.get() else {
        return original(cmdbuf, b, c, d);
    };
    // SAFETY: the context's page state the title passed, alive for the call.
    let before = unsafe { page_state(t, cmdbuf) };
    let pool = MARKS.pool(t, *image);
    // Before the function, which may give the page back.
    let token = pool.map_or(0, |p| p.floors.entering(floor_page(before)));
    let result = original(cmdbuf, b, c, d);
    // SAFETY: as above.
    let after = unsafe { page_state(t, cmdbuf) };
    if let Some(pool) = pool {
        pool.floors.page_full(token, floor_page(before), floor_page(after));
    }
    result
}

/// The floor a close leaves, read before the function clears the cursor.
fn closing(cmdbuf: usize, keeps: bool) {
    if !counting() || !heapfeed::on() {
        return;
    }
    let Some((t, image)) = TABLE.get() else {
        return;
    };
    // SAFETY: the context's page state the title passed, alive for the call.
    let before = unsafe { page_state(t, cmdbuf) };
    if let Some(pool) = MARKS.pool(t, *image) {
        close_floor(floor_mode(), pool, before, keeps);
    }
}

/// The floor of a close of `before`, with the margin `mode` asks for.
fn close_floor(mode: floor::Mode, pool: &Pool, before: PageState, keeps: bool) {
    pool.floors.close(floor_page(before), keeps, mode.close_margin());
}

/// The graphics context's close: it drops its page when the byte in its
/// second argument is 0.
extern "system" fn closed(cmdbuf: usize, keep: usize, c: usize, d: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 =
        unsafe { original(CLOSE) };
    closing(cmdbuf, keep & 0xff != 0);
    original(cmdbuf, keep, c, d)
}

/// The async compute context's close: it always drops its page.
extern "system" fn async_closed(cmdbuf: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 =
        unsafe { original(ASYNC_CLOSE) };
    closing(cmdbuf, false);
    original(cmdbuf, b, c, d)
}

/// `LEONIDA_FED_FLOOR` (`count`, `check`, `1`): the five detours where a context lets its page
/// go, all or none. Called once the heap events' own are in.
fn count_floors(events: &HeapEvents, base: usize) {
    let asked = floor::Mode::of(leonida_core::switch::word(
        "LEONIDA_FED_FLOOR",
        &["count", "check", "1", "0", "off"],
    ));
    if asked == floor::Mode::Off {
        return;
    }
    let l = &events.page_leaving;
    let hooks = [
        (
            "page full",
            l.page_full,
            page_full::<PAGE_FULL> as *const () as usize,
            PAGE_FULL,
        ),
        (
            "aligned page full",
            l.page_full_aligned,
            page_full::<PAGE_FULL_ALIGNED> as *const () as usize,
            PAGE_FULL_ALIGNED,
        ),
        (
            "async page full",
            l.async_page_full,
            page_full::<ASYNC_PAGE_FULL> as *const () as usize,
            ASYNC_PAGE_FULL,
        ),
        ("close", l.close, closed as *const () as usize, CLOSE),
        (
            "async close",
            l.async_close,
            async_closed as *const () as usize,
            ASYNC_CLOSE,
        ),
    ];
    // Every one is checked before any is placed.
    // SAFETY: the table is for this exact image (its hash), mapped at
    // `base`.
    let stands = std::array::from_fn(|i| unsafe { hooks[i].1.stands(base) });
    if asked.armed(&stands) == floor::Mode::Off {
        for ((name, place, ..), stands) in hooks.iter().zip(stands) {
            if !stands {
                tracing::warn!(
                    "LEONIDA_FED_FLOOR: off: {name} at title+{:#x}: its entry is other code",
                    place.rva
                );
            }
        }
        return;
    }
    let ready = hooks;
    for (name, f, hook, row) in ready {
        // SAFETY: as above, and no title code runs yet.
        if let Err(e) = unsafe {
            leonida_loader::detour(
                base + f.rva,
                &f.entry,
                f.rip_relative,
                hook,
                &ORIGINALS[row],
            )
        } {
            tracing::warn!(
                "LEONIDA_FED_FLOOR: off: {name} at title+{:#x} not placed: {e}",
                f.rva
            );
            return;
        }
    }
    let (mode, says) = match asked {
        floor::Mode::Check => (2, "check: all is sent, and what lies below the floor compared with what was sent before"),
        floor::Mode::Trim => (3, "1: the released and retired transient pages go up from their floor"),
        _ => (1, "count: the never written bytes are counted, what is sent does not change"),
    };
    MODE.store(mode, Ordering::Release);
    tracing::info!("LEONIDA_FED_FLOOR={says}; one line a minute");
}

/// A material's instances as its structures hold them now.
struct Instances {
    /// S, the handles H (0: none), the blocks n and the table's slots t.
    shader: usize,
    handles: usize,
    blocks: usize,
    slots: usize,
}

/// # Safety
/// `material` is 0 or a material the title passed, alive for the call, laid
/// out as `t` says.
unsafe fn instances(t: &HeapEvents, material: usize) -> Option<Instances> {
    let m = &t.materials;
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
        Some(Instances {
            shader,
            handles: load(material + m.handles_at),
            blocks: usize::from(load::<u8>(shader + m.block_count_at)),
            slots: usize::from(load::<u8>(p + m.table_slots_at)),
        })
    }
}

/// Handle `i` of the instances (its pointer at +0).
fn handle(t: &HeapEvents, of: &Instances, i: usize) -> usize {
    of.handles + t.materials.handle * i
}

/// # Safety
/// `of` was read by [`instances`] with handles; handle `i` exists.
unsafe fn stamp(t: &HeapEvents, of: &Instances, i: usize) -> u64 {
    // SAFETY: by the contract.
    unsafe { load(handle(t, of, i) + t.materials.stamp_at) }
}

/// Block `k`'s instance is final.
///
/// # Safety
/// `of` was read by [`instances`] with handles.
unsafe fn block_written(t: &HeapEvents, of: &Instances, k: usize) {
    if k >= of.blocks {
        return;
    }
    // SAFETY: by the contract: handle k of n, and the shader's sizes (u16
    // each), read only when not 0.
    unsafe {
        let sizes: usize = load(of.shader + t.materials.block_sizes_at);
        if sizes == 0 {
            return;
        }
        let size = usize::from(load::<u16>(sizes + size_of::<u16>() * k));
        let ptr: usize = load(handle(t, of, k));
        if ptr != 0 && size != 0 {
            heapfeed::written(ptr, size, Event::Material);
        }
    }
}

/// The texture-index table's instance is final.
///
/// # Safety
/// `of` was read by [`instances`] with handles.
unsafe fn table_written(t: &HeapEvents, of: &Instances) {
    if of.slots == 0 {
        return;
    }
    // SAFETY: by the contract: with slots, the handles are n + 1 and the
    // table's is H[n].
    let ptr: usize = unsafe { load(handle(t, of, of.blocks)) };
    if ptr != 0 {
        heapfeed::written(ptr, t.materials.table_slot * of.slots, Event::Material);
    }
}

/// The setters of a material's instances in flight, which can be inside
/// their function while another thread binds that material
/// (`gbuf_material_set_cb_param_q`, `gbuf_material_set_texture_index_q`,
/// `gbuf_material_rebuild_texture_indices_q`), by the material each was
/// passed, one entry per setter. A setter that replaces a stamped instance
/// stores the new handle before it fills the new instance
/// (set_texture_index: handle @0x144F66A7D, copy of the old table
/// @0x144F66A8E, the slot @0x144F66A2D; rebuild: handle @0x14249A909, the
/// table @0x14249A929; set_cb_param: handle @0x144F969E6, the block
/// @0x144F96A0A), and one that finds the instance unstamped writes it in
/// place; neither holds anything against a bind. A bind in between binds
/// and stamps the handle as it then stands, and the bytes the bind's detour
/// took are of an instance still being written. The card reads them when
/// the list that bound them executes, which can come before the setter's
/// own announcement at its return; on the console the card reads memory at
/// that moment, long after the setter is done. So a bind whose material has
/// a setter in flight ends only when that setter's announcement is queued
/// ([`setters_done`]): what was queued for the bind is then complete, the
/// setter's copy taken after the bind's and applied after it. The setters
/// take only the pool's free-list lock (`xmem_matcb_pool_free_deferred`,
/// held by it and the deferred-free tick for a few stores, never across a
/// wait) and the current thread's allocator, and their detours the feed's
/// lock (never held across a wait); none of them waits for a recording
/// thread, and none calls a bind, so a waiting bind cannot hold up what it
/// waits for. The other two writers of the pool are not among them: every
/// caller found of the instances' creation
/// (`gbuf_material_cb_instances_create_q`) and of the copy of a parameter
/// (`gbuf_material_copy_param_q`, which takes texture slot references
/// before it runs the texture-index setter, itself counted) passes a
/// material placed, cloned or made in the same call.
struct Setters {
    materials: Mutex<Vec<usize>>,
    done: Condvar,
}

static SETTERS: Setters = Setters { materials: Mutex::new(Vec::new()), done: Condvar::new() };

/// How many entries [`SETTERS`] holds: read by every bind with no lock, so
/// that binds take the lock only while some setter is in flight.
static SETTING: AtomicUsize = AtomicUsize::new(0);

/// A setter of the material's instances in flight on this thread, from
/// before its function to after its announcement.
struct Setting(usize);

impl Setting {
    /// Entered before the title's function: the count's increment is a
    /// locked instruction, so it is visible before any store or load of
    /// the function (the handle's store, the stamp's test).
    fn new(material: usize) -> Self {
        let mut materials = SETTERS.materials.lock().unwrap_or_else(PoisonError::into_inner);
        materials.push(material);
        SETTING.fetch_add(1, Ordering::SeqCst);
        Setting(material)
    }
}

impl Drop for Setting {
    /// Left after the setter's announcement is queued.
    fn drop(&mut self) {
        let mut materials = SETTERS.materials.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = materials.iter().position(|&m| m == self.0) {
            materials.swap_remove(i);
        }
        SETTING.fetch_sub(1, Ordering::SeqCst);
        drop(materials);
        SETTERS.done.notify_all();
    }
}

/// At the end of a bind of `material`, with a setter in flight somewhere:
/// waits until no setter of `material` is (its announcement is queued).
fn setters_done(material: usize) {
    seen(BIND_WHILE_SETTING, 1);
    let mut materials = SETTERS.materials.lock().unwrap_or_else(PoisonError::into_inner);
    if !materials.contains(&material) {
        return;
    }
    seen(BIND_WAITED, 1);
    while materials.contains(&material) {
        materials = SETTERS.done.wait(materials).unwrap_or_else(PoisonError::into_inner);
    }
}

/// The instances of the material at `material`, as its writer left them.
fn material_written(material: usize, blocks: bool, table: bool) {
    let Some((t, _)) = TABLE.get() else {
        return;
    };
    // SAFETY: the material the title passed to the writer, alive at its
    // return; the handles read only when not 0.
    unsafe {
        let Some(of) = instances(t, material).filter(|of| of.handles != 0) else {
            return;
        };
        if blocks {
            for k in 0..of.blocks {
                block_written(t, &of, k);
            }
        }
        if table {
            table_written(t, &of);
        }
    }
}

/// In place of `gbuf_material_cb_instances_create_q(material)`: the
/// function, then every block and the table.
extern "system" fn material_created(material: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize) -> u64 = unsafe { original(MATERIAL_CREATE) };
    if !heapfeed::on() {
        return original(material);
    }
    let result = original(material);
    material_written(material, true, true);
    result
}

/// In place of `gbuf_material_set_cb_param_q(material, param, source,
/// size)`: the function, then the parameter's block (its handle read after
/// the function, which may have replaced it); parameter 0 writes nothing.
/// A setter in flight ([`Setting`]) from before the function to after the
/// block.
extern "system" fn material_param_set(material: usize, param: usize, source: usize, size: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { original(MATERIAL_SET_PARAM) };
    if !heapfeed::on() {
        return original(material, param, source, size);
    }
    let _setting = Setting::new(material);
    let result = original(material, param, source, size);
    // A byte, in the low byte of its register.
    let param = param & 0xff;
    if param != 0
        && let Some((t, _)) = TABLE.get()
    {
        let m = &t.materials;
        // SAFETY: the material the title passed, alive at the return: its
        // shader's parameter table (read only when not 0) and the block it
        // names.
        unsafe {
            if let Some(of) = instances(t, material).filter(|of| of.handles != 0) {
                let params: usize = load(of.shader + m.params_at);
                if params != 0 {
                    let k = load::<u16>(params + m.param_stride * (param - 1) + m.param_block_at);
                    block_written(t, &of, usize::from(k));
                }
            }
        }
    }
    result
}

/// In place of `gbuf_material_copy_param_q(material, param, source, source
/// param)`: the function, then, for a constant parameter, its block, which
/// the function wrote whole in place whatever the instance's stamp.
extern "system" fn material_param_copied(material: usize, param: usize, source: usize, source_param: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { original(MATERIAL_COPY_PARAM) };
    if !heapfeed::on() {
        return original(material, param, source, source_param);
    }
    let result = original(material, param, source, source_param);
    // A byte, in the low byte of its register.
    let param = param & 0xff;
    if param != 0
        && let Some((t, _)) = TABLE.get()
    {
        let m = &t.materials;
        // SAFETY: the material the title passed, alive at the return: its
        // shader's parameter table (read only when not 0), the parameter's
        // kind and the block it names.
        unsafe {
            if let Some(of) = instances(t, material).filter(|of| of.handles != 0) {
                let params: usize = load(of.shader + m.params_at);
                if params != 0 {
                    let record = params + m.param_stride * (param - 1);
                    if load::<u8>(record + m.param_kind_at) == m.param_constant {
                        block_written(t, &of, usize::from(load::<u16>(record + m.param_block_at)));
                    }
                }
            }
        }
    }
    result
}

/// In place of `gbuf_material_set_texture_index_q(material, slot)`: the
/// function, then the table; its value passed back. A setter in flight
/// ([`Setting`]) from before the function to after the table.
extern "system" fn material_texture_set(material: usize, slot: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize) -> u64 = unsafe { original(MATERIAL_SET_TEXTURE) };
    if !heapfeed::on() {
        return original(material, slot);
    }
    let setting = Setting::new(material);
    let result = original(material, slot);
    material_written(material, false, true);
    drop(setting);
    result
}

/// In place of `gbuf_material_rebuild_texture_indices_q(material)`: the
/// function, then the table. A setter in flight ([`Setting`]) from before
/// the function to after the table.
extern "system" fn material_textures_rebuilt(material: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize) -> u64 = unsafe { original(MATERIAL_REBUILD_TEXTURES) };
    if !heapfeed::on() {
        return original(material);
    }
    let setting = Setting::new(material);
    let result = original(material);
    material_written(material, false, true);
    drop(setting);
    result
}

/// In place of `gbuf_material_bind_instances_q(material, ctx, descriptor)`:
/// each handle the descriptor names whose stamp is 0 (bound for the first
/// time since it was written; a later writer of a stamped handle replaces
/// it) is final; then the function, which reads the handles again, binds
/// and stamps them all; then, while a setter of the material is in flight,
/// the wait for its announcement ([`setters_done`]). The function's stamps
/// and the load of [`SETTING`] are kept in order by a full fence: a setter
/// that the load does not see had not entered when the stamps were stored,
/// so its stamp test finds them and it writes a new instance this bind did
/// not name; one that published a handle this bind read had entered before
/// (the title's stores and loads keep their order on x86-64, and the entry
/// is a locked instruction). Once per draw: a load per named handle when
/// there is nothing to copy, the fence, and a load of the count.
extern "system" fn material_binding(material: usize, ctx: usize, descriptor: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize) -> u64 = unsafe { original(MATERIAL_BIND) };
    if !heapfeed::on() || descriptor == 0 {
        return original(material, ctx, descriptor);
    }
    if let Some((t, _)) = TABLE.get() {
        let m = &t.materials;
        // SAFETY: the material and the descriptor the title passed, alive
        // for this call: the descriptor's bytes as the table lays them out,
        // the handles it names (which the function stamps).
        unsafe {
            if let Some(of) = instances(t, material).filter(|of| of.handles != 0) {
                let root: u8 = load(descriptor + m.bind_root_at);
                let view: u8 = load(descriptor + m.bind_view_at);
                if (root != m.no_root_constant || view != 0) && of.slots != 0 {
                    #[cfg(feature = "diagnostics")]
                    table_looked(leonida_hle::tableslots::BIND, material, &of);
                    if stamp(t, &of, of.blocks) == 0 {
                        table_written(t, &of);
                    }
                }
                let textures = usize::from(load::<u8>(descriptor + m.bind_textures_at));
                let blocks_at = descriptor + m.bind_textures_at + 1 + textures;
                let named = usize::from(load::<u8>(blocks_at));
                for j in 0..named {
                    let k = usize::from(load::<u8>(blocks_at + 1 + j));
                    if k < of.blocks && stamp(t, &of, k) == 0 {
                        block_written(t, &of, k);
                    }
                }
            }
        }
    }
    let result = original(material, ctx, descriptor);
    fence(Ordering::SeqCst);
    if SETTING.load(Ordering::Relaxed) != 0 {
        setters_done(material);
    }
    result
}

/// Diagnostics: the title names the texture-index table of `material` for
/// the card at `place`; its slots as they stand are counted by what each
/// names (`leonida_gpu` `tableslots`).
///
/// # Safety
/// `of` was read by [`instances`] of `material` with handles.
#[cfg(feature = "diagnostics")]
unsafe fn table_looked(place: usize, material: usize, of: &Instances) {
    let Some((t, image)) = TABLE.get() else {
        return;
    };
    if of.slots == 0 {
        return;
    }
    // SAFETY: by the contract: with slots the table's handle is H[n], and
    // its instance holds that many slots; the title's global.
    unsafe {
        let ptr: usize = load(handle(t, of, of.blocks));
        if ptr == 0 {
            return;
        }
        let base: u64 = global(image + t.materials.view_index_base);
        let mut slots = [0u32; 256];
        for (i, slot) in slots[..of.slots].iter_mut().enumerate() {
            *slot = load(ptr + t.materials.table_slot * i);
        }
        leonida_hle::tableslots::table(place, material, ptr, base, &slots[..of.slots]);
    }
}

/// Diagnostics, in place of the hit records' builder `sub_144EE0570`: the
/// function, then the material's table when the record names it.
#[cfg(feature = "diagnostics")]
extern "system" fn hit_record_built(geometry: usize, record: usize, a3: usize, a4: usize, a5: usize, a6: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, usize, usize, usize, usize) -> u64 = unsafe { original(HIT_RECORD) };
    let result = original(geometry, record, a3, a4, a5, a6);
    if let Some((t, _)) = TABLE.get()
        && geometry != 0
        && record != 0
    {
        // SAFETY: the geometry and the record the title passed, alive for
        // this call; the material at the geometry's +0, as the function
        // read it.
        unsafe {
            if load::<u32>(record + t.hit_table_at) != 0 {
                let material: usize = load(geometry);
                if let Some(of) = instances(t, material).filter(|of| of.handles != 0) {
                    table_looked(leonida_hle::tableslots::HIT, material, &of);
                }
            }
        }
    }
    result
}

/// In place of `gpupool_record48_rebuild_q(set)`: whether it writes a
/// record is read at entry; then the function, and the record it wrote, by
/// the index it returns (passed back).
extern "system" fn record_rebuilt(set: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize) -> u64 = unsafe { original(RECORD_REBUILD) };
    if !heapfeed::on() {
        return original(set);
    }
    let Some((t, image)) = TABLE.get() else {
        return original(set);
    };
    let r = &t.record_pool;
    // SAFETY: the set the title passed, alive for this call.
    let writes = set != 0 && unsafe { load::<i64>(set + r.rebuild_at) } < 0;
    let result = original(set);
    if writes {
        // SAFETY: the title's global, the pool's descriptor (read only when
        // not 0): its records' base and stride.
        unsafe {
            let pool: usize = global(image + r.pool);
            if pool != 0 {
                let records: usize = load(pool + r.records_at);
                let stride = load::<u32>(pool + r.stride_at) as usize;
                let index = (result & r.index_mask) as usize;
                if records != 0 {
                    heapfeed::written(records + index * stride, r.record, Event::RecordPool);
                }
            }
        }
    }
    result
}

/// In place of `drawpacket_build(item, model, a, b, e)` (the fifth on the
/// stack, passed on there): the function, then the item's 92-byte draw
/// record, which it writes on every path after its write-backs.
extern "system" fn drawpacket_built(item: usize, model: usize, a: u64, b: u64, e: u64) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize, usize, u64, u64, u64) -> u64 = unsafe { original(DRAWPACKET_BUILD) };
    if !heapfeed::on() {
        return original(item, model, a, b, e);
    }
    let result = original(item, model, a, b, e);
    if item != 0
        && let Some((t, _)) = TABLE.get()
    {
        // SAFETY: the item the title passed; its caller uses it after the
        // call, so it is alive at the return.
        let record: usize = unsafe { load(item + t.draw_record_at) };
        if record != 0 {
            heapfeed::written(record, t.draw_record, Event::WriteBack);
        }
    }
    result
}

/// The drawpacket item of `entity` for `view` with sub-item 0, as the
/// title's `pass_entity_view_item_find(entity, view, 0)` finds it; 0 if it
/// has none.
///
/// # Safety
/// `entity` is an entity the title's list for the view names, alive while
/// the view's finish job runs, laid out as `t` says.
unsafe fn view_item(t: &HeapEvents, entity: usize, view: u32) -> usize {
    let v = &t.view_items;
    // SAFETY: by the contract: the entity's count of items and their
    // addresses, each item's key read only when the address is not 0.
    unsafe {
        let count = (load::<u32>(entity + v.item_count_at) as usize).min(v.items_most);
        for i in 0..count {
            let item: usize = load(entity + v.items_at + size_of::<u64>() * i);
            if item == 0 {
                continue;
            }
            let key: u32 = load(item + v.item_key_at);
            if key >> v.view_shift == view && (key >> v.sub_shift) & v.sub_mask == 0 {
                return item;
            }
        }
    }
    0
}

/// The key of `object` in the frame's instance map as the finish job forms
/// it, with the pool index `pool` (the object's own, or another for the
/// test below); `None` when the pool has no descriptor (the job would fault
/// there, it does not turn).
///
/// # Safety
/// `object` is 0 or an object the view's list names, laid out as `v` says,
/// in an image at `image`.
unsafe fn instance_key(v: &ViewItems, image: usize, object: usize, pool: usize) -> Option<u32> {
    if object == 0 {
        return Some(0x1FFFF);
    }
    // SAFETY: by the contract: the pools' table is the title's, each
    // descriptor's fields read only when it is not 0.
    unsafe {
        let descriptor: usize = global(image + v.pools + size_of::<u64>() * (pool & 0x1F));
        if descriptor == 0 {
            return None;
        }
        let base: usize = load(descriptor);
        let stride = load::<u32>(descriptor + v.pool_stride_at) as usize;
        let generations: usize = load(descriptor + v.pool_generations_at);
        if stride == 0 || generations == 0 || object < base {
            return None;
        }
        let index = ((object - base) / stride) as u32 & 0x1FFFF;
        let generation: u32 = load(generations + size_of::<u32>() * index as usize);
        Some(index | (pool as u32 & 0x1F) << 17 | (generation << 5) & 0xFFC0_0000)
    }
}

/// Whether the frame's instance map holds `key`, probed as its inserter
/// probes it (a group with an empty control byte ends the search).
///
/// # Safety
/// The map's globals are the title's, as `v` says, in an image at `image`.
unsafe fn map_holds(v: &ViewItems, image: usize, key: u32) -> bool {
    // SAFETY: by the contract: the map's count and groups, each group read
    // only inside the count.
    unsafe {
        let groups_n = global::<u32>(image + v.map);
        let groups: usize = global(image + v.map + size_of::<u64>());
        if groups_n == 0 || groups == 0 || !groups_n.is_power_of_two() {
            return false;
        }
        let mut h = key ^ key >> 16;
        h = h.wrapping_mul(0x85EB_CA6B);
        h ^= h >> 13;
        h = h.wrapping_mul(0xC2B2_AE35);
        h ^= h >> 16;
        let tag = (h & 0x7F) as u8;
        let mut group = (h >> 7) & (groups_n - 1);
        for _ in 0..groups_n {
            let at = groups + v.map_group * group as usize;
            let mut empty = false;
            for i in 0..16 {
                let control: u8 = load(at + i);
                if control == tag && load::<u32>(at + 16 + 8 * i) == key {
                    return true;
                }
                empty |= control == 0x80;
            }
            if empty {
                return false;
            }
            group = (group + 1) & (groups_n - 1);
        }
        false
    }
}

/// How often the finish job was spared an object its map does not hold.
static UNHELD: AtomicU64 = AtomicU64::new(0);

/// Calls the finish job `original` for `vis`, but first asks the frame's
/// instance map for every object of the view's list as the job will: the
/// job's own probe has no end, so one object the map does not hold keeps it
/// turning and the frame never begins (the stall reporter's "no frame
/// begun", then the title's watchdog). Such entries are left out of the
/// list the job reads (a list of our own, the title's put back at the
/// return), so their objects are not drawn in this view this frame, and
/// each case is told with what the map and the object say. Costs a hash
/// probe per entry; the list is untouched when every object is held.
///
/// # Safety
/// `vis` is the view the title passed to its finish job, at the job's entry.
unsafe fn without_unheld(vis: usize, original: extern "system" fn(usize) -> u64) -> u64 {
    let Some(&(ref t, image)) = TABLE.get() else {
        return original(vis);
    };
    let v = &t.view_items;
    if vis == 0 || v.map == 0 {
        return original(vis);
    }
    // SAFETY: the view the title passed and its list, which only its job
    // reads while it runs; each entry, object and entity as the job reads
    // them; the list's globals written back before the return.
    unsafe {
        let view = load::<i32>(vis + v.view_at);
        if view < 0 {
            return original(vis);
        }
        let list = image + v.lists + v.list_stride * view as usize;
        let count = global::<u32>(list + v.count_at) as usize;
        let entries: usize = global(list + v.entries_at);
        if entries == 0 || count == 0 || count > WALK_GUARD {
            return original(vis);
        }
        let unheld = |i: usize| -> Option<(usize, u32, usize)> {
            let entry = entries + v.entry * i;
            let entity: usize = load(entry + v.entry_entity_at);
            if entity != 0 && load::<u8>(entity + v.skip_at) & v.skip_bit != 0 {
                return None;
            }
            let object: usize = load(entry + v.entry_object_at);
            let pool = if object == 0 { 0 } else { load::<u8>(object + v.pool_at) as usize };
            let key = instance_key(v, image, object, pool)?;
            (!map_holds(v, image, key)).then_some((object, key, pool))
        };
        let Some(first) = (0..count).find(|&i| unheld(i).is_some()) else {
            return original(vis);
        };
        // Eight-byte words, as aligned as the title's entries.
        let words = v.entry / size_of::<u64>();
        let mut kept: Vec<u64> = Vec::with_capacity(count * words);
        let mut left = 0;
        for i in 0..count {
            let entry = entries + v.entry * i;
            if i >= first
                && let Some((object, key, pool)) = unheld(i)
            {
                left += 1;
                let n = UNHELD.fetch_add(1, Ordering::Relaxed);
                if n < 32 || n.is_power_of_two() {
                    let entity: usize = load(entry + v.entry_entity_at);
                    // The test of the bulk inserter, which takes the pool's
                    // index from a 4-bit field: does the map hold the object
                    // under the index's low four bits?
                    let low = instance_key(v, image, object, pool & 0xF).is_some_and(|k| map_holds(v, image, k));
                    tracing::warn!(
                        "view finish: the frame's instance map does not hold the object of entry {i} of view \
                         {view}'s {count} (object {object:#x}, pool {pool}, key {key:#010x}, entity \
                         {entity:#x}, has an item: {}); held under pool {}: {low}; map {} groups, {} entries; \
                         left out so the finish job does not turn for ever (case {})",
                        view_item(t, entity, view as u32) != 0,
                        pool & 0xF,
                        global::<u32>(image + v.map),
                        global::<u32>(image + v.map + 4),
                        n + 1,
                    );
                }
                continue;
            }
            kept.extend_from_slice(std::slice::from_raw_parts(entry as *const u64, words));
        }
        let entries_at = (list + v.entries_at) as *mut usize;
        let count_at = (list + v.count_at) as *mut u32;
        entries_at.write_volatile(kept.as_ptr() as usize);
        count_at.write_volatile((count - left) as u32);
        let result = original(vis);
        entries_at.write_volatile(entries);
        count_at.write_volatile(count as u32);
        result
    }
}

/// In place of `frameheap_view_finish_fill_items(vis)`: the function, then
/// the per-LOD instance lists of the items it filled, final now: the items
/// of the view's CPU-path entities, each list whole (as many entries as the
/// item's draw record says; the function fills a part).
extern "system" fn view_finished(vis: usize) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize) -> u64 = unsafe { original(VIEW_FINISH) };
    // SAFETY: the view the title passed, at the entry of its finish job.
    let result = unsafe { without_unheld(vis, original) };
    if !heapfeed::on() {
        return result;
    }
    let Some((t, image)) = TABLE.get() else {
        return result;
    };
    if vis == 0 {
        return result;
    }
    let v = &t.view_items;
    // SAFETY: the view the title passed, alive at the return (its finish
    // job goes on with it); the view's list of CPU-path instances, which the
    // function has just walked and no other thread changes while the view's
    // job runs; each entity and item as the function read them.
    unsafe {
        let view = load::<i32>(vis + v.view_at);
        if view < 0 {
            return result;
        }
        let list = image + v.lists + v.list_stride * view as usize;
        let count = global::<u32>(list + v.count_at) as usize;
        let entries: usize = global(list + v.entries_at);
        if entries == 0 {
            return result;
        }
        // Consecutive entries of one entity are the rule: its item is told
        // once.
        let (mut last, mut told) = (0, 0);
        for i in 0..count.min(WALK_GUARD) {
            let entity: usize = load(entries + v.entry * i + v.entry_entity_at);
            if entity == 0 || entity == last || load::<u8>(entity + v.skip_at) & v.skip_bit != 0 {
                continue;
            }
            last = entity;
            let item = view_item(t, entity, view as u32);
            if item == 0 || item == told {
                continue;
            }
            told = item;
            let record: usize = load(item + t.draw_record_at);
            if record == 0 {
                continue;
            }
            let bytes = load::<u32>(record + v.record_count_at) as usize * v.list_entry;
            for lod in 0..v.lods {
                let lod_list: usize = load(item + v.lod_lists_at + size_of::<u64>() * lod);
                if lod_list != 0 && bytes != 0 {
                    heapfeed::written(lod_list, bytes, Event::InstanceLists);
                }
            }
        }
        if count > WALK_GUARD {
            seen(WALK_STOPPED, 1);
        }
    }
    result
}

/// Detours the title's statements that a range of its graphics heap is
/// written, in the image at `base`, if it is a build we have them for, and
/// tells the feed when all are in (`leonida_gpu::heapfeed::hooked`):
/// without all of them the heap is not fed (its buffers have host copies
/// of their own). Call before the title runs.
pub fn heap_events(blake3_hex: &str, base: usize) {
    let Some(events) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.heap_events) else {
        tracing::warn!("hook: none for this build (heap events); the graphics heap is not fed");
        return;
    };
    let _ = TABLE.set((events, base));
    let e = &events;
    // The enqueues and the discard first, which take what the kicks note
    // and mark; the flip before the write-back, whose marks it takes. Until
    // the feed is told the hooks are in, each placed hook only calls the
    // function.
    let detours: [(&str, &Function, usize, usize); 17] = [
        ("frame_gpuqueue_enqueue_lists", &e.enqueue_lists, enqueueing_lists as *const () as usize, ENQUEUE_LISTS),
        ("frame_gpuqueue_enqueue_batch", &e.enqueue_batch, enqueueing_batch as *const () as usize, ENQUEUE_BATCH),
        (
            "frame_gpuqueue_discard_batch_items_q",
            &e.discard_batch,
            discarding as *const () as usize,
            DISCARD_BATCH,
        ),
        ("gctx_kick_q", &e.kick, kicking as *const () as usize, KICK),
        ("gctx_end_phase_submit", &e.end_phase_submit, phase_submitting as *const () as usize, END_PHASE_SUBMIT),
        ("cctx_kick_async_q", &e.kick_async, kicking_async as *const () as usize, KICK_ASYNC),
        ("frameheap_flip", &e.flip, flipping as *const () as usize, FLIP),
        ("xmem_cache_writeback_range", &e.writeback, written_back as *const () as usize, WRITEBACK),
        ("gbuf_material_cb_instances_create_q", &e.material_create, material_created as *const () as usize, MATERIAL_CREATE),
        ("gbuf_material_set_cb_param_q", &e.material_set_param, material_param_set as *const () as usize, MATERIAL_SET_PARAM),
        (
            "gbuf_material_copy_param_q",
            &e.material_copy_param,
            material_param_copied as *const () as usize,
            MATERIAL_COPY_PARAM,
        ),
        (
            "gbuf_material_set_texture_index_q",
            &e.material_set_texture,
            material_texture_set as *const () as usize,
            MATERIAL_SET_TEXTURE,
        ),
        (
            "gbuf_material_rebuild_texture_indices_q",
            &e.material_rebuild_textures,
            material_textures_rebuilt as *const () as usize,
            MATERIAL_REBUILD_TEXTURES,
        ),
        ("gbuf_material_bind_instances_q", &e.material_bind, material_binding as *const () as usize, MATERIAL_BIND),
        ("gpupool_record48_rebuild_q", &e.record_rebuild, record_rebuilt as *const () as usize, RECORD_REBUILD),
        ("drawpacket_build", &e.drawpacket_build, drawpacket_built as *const () as usize, DRAWPACKET_BUILD),
        ("frameheap_view_finish_fill_items", &e.view_finish, view_finished as *const () as usize, VIEW_FINISH),
    ];
    for (name, f, hook, row) in detours {
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`, and no title code runs yet.
        match unsafe { leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, hook, &ORIGINALS[row]) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (heap events)", f.rva),
            Err(e) => {
                tracing::warn!(
                    "hook: {name} at title+{:#x} not placed: {e}; the hooks after it are not placed and the \
                     graphics heap is not fed (heap events)",
                    f.rva
                );
                return;
            }
        }
    }
    // Diagnostics: the hit records' builder, for the slots their material
    // tables name (`leonida_gpu` `tableslots`). Nothing rests on it.
    #[cfg(feature = "diagnostics")]
    {
        let f = &e.hit_record;
        // SAFETY: as above.
        match unsafe {
            leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, hit_record_built as *const () as usize, &ORIGINALS[HIT_RECORD])
        } {
            Ok(()) => tracing::debug!("hook: the hit records' builder at title+{:#x} (material tables' slots)", f.rva),
            Err(e) => tracing::debug!("hook: the hit records' builder at title+{:#x} not placed: {e}", f.rva),
        }
    }
    count_floors(e, base);
    heapfeed::set_late_write_back(write_back_for_the_job);
    heapfeed::hooked();
    tracing::debug!("hook: heap events: all 17 hooks in; the title's statements that a range of the graphics heap is written are heard");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static WRITTEN: RefCell<Vec<(usize, usize, Event)>> = const { RefCell::new(Vec::new()) };
        static TOOK: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
    }

    const BASE: usize = 0x10_0000;
    const SIZE: usize = 0x2_0000;

    fn one_page_pool() -> Pool {
        Pool {
            base: BASE,
            page: SIZE,
            marks: (0..1).map(|_| AtomicUsize::new(0)).collect(),
            floors: floor::Floors::new(BASE, SIZE, 1),
        }
    }

    /// The close's detour puts the floor the mode's margin under the cursor.
    #[test]
    fn a_closes_floor_takes_the_modes_margin() {
        let pool = one_page_pool();
        let counts = floor::Counts::new();
        let release = || released_in(floor::Mode::Trim, &counts, Some(&pool), BASE, SIZE);
        assert_eq!(release(), Some((BASE, SIZE)), "the first send");
        let before = PageState { record: 1, memory: BASE, cursor: BASE + 0x8010, left: 0x8010 };
        close_floor(floor::Mode::Trim, &pool, before, false);
        assert_eq!(release(), Some((BASE + 0x7000, SIZE - 0x7000)));
    }

    #[test]
    fn a_release_takes_the_floor_with_it() {
        let pool = one_page_pool();
        let counts = floor::Counts::new();
        let release = || released_in(floor::Mode::Trim, &counts, Some(&pool), BASE, SIZE);
        assert_eq!(release(), Some((BASE, SIZE)), "the first send");
        let before = PageState { record: 1, memory: BASE, cursor: BASE + 0x8000, left: 0x8000 };
        close_floor(floor::Mode::Count, &pool, before, false);
        assert_eq!(release(), Some((BASE + 0x8000, SIZE - 0x8000)));
        assert_eq!(release(), Some((BASE, SIZE)), "no floor left behind");
    }

    /// A release without the switch, then with `1`: the same effects on the
    /// mark, and nothing at all where nothing is left to send.
    #[test]
    fn a_release_cut_to_its_floor_takes_the_mark_as_before() {
        let pool = one_page_pool();
        let counts = floor::Counts::new();
        let release = |mode| released_in(mode, &counts, Some(&pool), BASE, SIZE);
        let left = || {
            let page = floor::Page { record: 1, memory: BASE, cursor: BASE + 0x4000 };
            pool.floors.close(page, false, 0);
            pool.marks[0].store(BASE + 0x4000, Ordering::Relaxed);
        };
        left();
        assert_eq!(release(floor::Mode::Off), Some((BASE, 0x4000)));
        assert_eq!(pool.marks[0].load(Ordering::Relaxed), 0);
        left();
        assert_eq!(release(floor::Mode::Trim), Some((BASE, 0x4000)), "the first send");
        left();
        assert_eq!(release(floor::Mode::Trim), None);
        assert_eq!(pool.marks[0].load(Ordering::Relaxed), 0);
    }

    #[test]
    fn the_loop_left_out_returns_what_it_returned() {
        assert_eq!(last_byte(0x2_4000_0000, 0x1000), 0x2_4000_0FFF);
        assert_eq!(last_byte(0x2_4000_003F, 2), 0x2_4000_0040);
        // No bytes: the one before the address.
        assert_eq!(last_byte(0x2_4000_0040, 0), 0x2_4000_003F);
        assert_eq!([last_byte(0, 0), last_byte(usize::MAX, 2)], [u64::MAX, 0]);
    }

    /// The ranges told of for a late write-back job are its three heaps' up to their bottom cursors,
    /// whatever the top ones are, and the pool's.
    #[test]
    fn a_late_jobs_ranges_are_its_heaps_to_their_bottom_cursors_and_the_pool() {
        const WORDS: usize = 14;
        let f = FrameHeapGlobals {
            base: 0,
            state: 48,
            buffers: 0,
            buffer_stride: 0,
            buffer_slots: 0,
            sizes: 0,
            counts: 0,
            written_back: [1, 2, 3],
            cards: [4],
            gpupool: 96,
            gpupool_size: 104,
        };
        let mut image = [0u64; WORDS];
        for heap in 0..6u64 {
            image[heap as usize] = 0x10_0000 * (heap + 1);
            image[6 + heap as usize] = 0x7000 << 32 | 0x100 * heap;
        }
        (image[12], image[13]) = (0x900_0000, 0x40_0000);
        // SAFETY: the words the table above names, all of them there.
        let ranges = unsafe { job_ranges(&f, image.as_ptr() as usize) };
        assert_eq!(ranges, [(0x20_0000, 0x100), (0x30_0000, 0x200), (0x40_0000, 0x300), (0x900_0000, 0x40_0000)]);
    }

    fn write(address: usize, len: usize, event: Event) {
        WRITTEN.with(|w| w.borrow_mut().push((address, len, event)));
    }

    fn took(ns: u64, bytes: u64) {
        TOOK.with(|t| t.borrow_mut().push((ns, bytes)));
    }

    thread_local! {
        static LOG: RefCell<Vec<(&'static str, Vec<(usize, usize, Event)>)>> = const { RefCell::new(Vec::new()) };
    }

    fn one(address: usize, len: usize, event: Event) {
        LOG.with(|l| l.borrow_mut().push(("one", vec![(address, len, event)])));
    }

    fn all(ranges: &[(usize, usize, Event)]) {
        LOG.with(|l| l.borrow_mut().push(("all", ranges.to_vec())));
    }

    fn taken() -> Vec<(&'static str, Vec<(usize, usize, Event)>)> {
        LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
    }

    const SENT: [(usize, usize, Event); 4] = [
        (0x1000, 0x400, Event::TransientRelease),
        (0x3000, 0x1000, Event::TransientRetired),
        (0x1000, 0x400, Event::TransientRetired),
        (0x8000, 0x80, Event::TransientRetired),
    ];

    #[test]
    fn unbatched_sends_go_one_by_one_as_they_come() {
        taken();
        let mut sends = Sends::new(false, one, all);
        for (i, &(a, n, e)) in SENT.iter().enumerate() {
            sends.send(a, n, e);
            assert_eq!(taken(), vec![("one", vec![SENT[i]])]);
        }
        sends.finish();
        assert!(taken().is_empty());
    }

    #[test]
    fn batched_sends_go_together_at_finish_in_the_order_they_came() {
        taken();
        let mut sends = Sends::new(true, one, all);
        for &(a, n, e) in &SENT {
            sends.send(a, n, e);
        }
        assert!(taken().is_empty());
        sends.finish();
        assert_eq!(taken(), vec![("all", SENT.to_vec())]);
        Sends::new(true, one, all).finish();
        assert!(taken().is_empty());
    }

    /// A batched enqueue's time holds the batch's writes: the batch goes
    /// before the time is told, with all its bytes.
    #[test]
    fn a_batched_enqueues_time_is_told_after_its_batch_went() {
        taken();
        let mut enqueue = Enqueue::begin(Sends::new(true, one, all));
        for &(a, n, e) in &SENT {
            enqueue.send(a, n, e);
        }
        assert!(taken().is_empty() && TOOK.with(|t| t.borrow().is_empty()));
        enqueue.finish(took);
        assert_eq!(taken(), vec![("all", SENT.to_vec())]);
        let told = TOOK.with(|t| std::mem::take(&mut *t.borrow_mut()));
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].1, 0x400 + 0x1000 + 0x400 + 0x80);
    }

    /// The enqueue of lists batches only once the helpers are in force
    /// (before the heap is made that way it sends one by one, as without
    /// the switch); the batch enqueue never does.
    #[test]
    fn the_enqueue_sends_one_by_one_until_the_helpers_are_in_force() {
        let source = include_str!("heap_events.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        let body = |name: &str| {
            let from = code.find(name).unwrap_or_else(|| panic!("{name}"));
            &code[from..from + code[from..].find("\n}\n").expect("its end")]
        };
        assert_eq!(body("unsafe fn enqueue_pages(").matches("Sends::new(heapfeed::helpers_on(), heapfeed::written, heapfeed::written_all)").count(), 1);
        assert_eq!(body("unsafe fn release_freed(").matches("Sends::new(false, heapfeed::written, heapfeed::written_all)").count(), 1);
        assert_eq!(code.matches("heapfeed::helpers_on()").count(), 1);
    }

    /// An enqueue's time begins at its first announcement: one that
    /// announces nothing reads no clock, and the walk before the first
    /// announcement is not in "the enqueue's announcements".
    #[test]
    fn an_enqueues_time_begins_at_its_first_announcement() {
        TOOK.with(|t| t.borrow_mut().clear());
        let mut enqueue = Enqueue::begin(Sends::new(false, write, all));
        assert!(enqueue.began.is_none(), "no clock is read before an announcement");
        std::thread::sleep(std::time::Duration::from_millis(200));
        enqueue.send(0x1000, 0x400, Event::TransientRelease);
        let began = enqueue.began.expect("read at the first announcement");
        enqueue.send(0x3000, 0x400, Event::TransientRelease);
        assert_eq!(enqueue.began, Some(began), "and once");
        enqueue.finish(took);
        let told = TOOK.with(|t| std::mem::take(&mut *t.borrow_mut()));
        WRITTEN.with(|w| w.borrow_mut().clear());
        assert_eq!(told.len(), 1);
        assert!(told[0].0 < 150_000_000, "the time before the first announcement was counted: {} ns", told[0].0);
    }

    /// An enqueue that announced ranges tells its time once, with the
    /// bytes of all of them, after each went to the feed as it came; one
    /// that announced nothing tells nothing.
    #[test]
    fn the_enqueues_time_is_counted_once_per_enqueue_that_announced() {
        let mut enqueue = Enqueue::begin(Sends::new(false, write, all));
        enqueue.send(0x1000, 0x400, Event::TransientRelease);
        assert_eq!(WRITTEN.with(|w| w.borrow().clone()), [(0x1000, 0x400, Event::TransientRelease)], "sent as it comes");
        enqueue.send(0x3000, 0x1000, Event::TransientRetired);
        assert!(TOOK.with(|t| t.borrow().is_empty()), "nothing told before the enqueue's end");
        std::thread::sleep(std::time::Duration::from_millis(1));
        enqueue.finish(took);
        let told = TOOK.with(|t| std::mem::take(&mut *t.borrow_mut()));
        assert_eq!(told.len(), 1, "one add for the enqueue: {told:?}");
        assert!(told[0].0 >= 1_000_000, "its time, from its beginning: {} ns", told[0].0);
        assert_eq!(told[0].1, 0x1400, "the bytes of both ranges");
        assert_eq!(WRITTEN.with(|w| w.borrow().len()), 2);

        Enqueue::begin(Sends::new(false, write, all)).finish(took);
        assert!(TOOK.with(|t| t.borrow().is_empty()), "an enqueue that announced nothing tells nothing");
    }

    /// Both hooks of an enqueue time their announcements, and tell the
    /// feed's own count.
    #[test]
    fn both_enqueue_hooks_time_their_announcements() {
        let source = include_str!("heap_events.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        for name in ["unsafe fn enqueue_pages(", "unsafe fn release_freed("] {
            let from = code.find(name).unwrap_or_else(|| panic!("{name}"));
            let body = &code[from..from + code[from..].find("\n}\n").expect("its end")];
            assert_eq!(body.matches("Enqueue::begin(Sends::new(").count(), 1, "{body}");
            assert_eq!(body.matches(".finish(heapfeed::enqueue_took);").count(), 1, "{body}");
            assert!(!body.contains("heapfeed::written("), "every announcement of an enqueue goes through its count: {body}");
        }
    }
}
