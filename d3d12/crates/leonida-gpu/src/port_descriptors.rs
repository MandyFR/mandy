//! Renderer port #2: the title's writes of descriptor records into its
//! shader-visible heap say which slots they wrote, and the per-frame look at
//! every changed heap page goes (`LEONIDA_PORT_DESCRIPTORS=1`, off by
//! default; read in [`on`]).
//!
//! Ported from Belobug/VIctory-Belobug-AMD d3cf70dc (`crates/victory-gpu/src/port_descriptors.rs`, GPL-3.0;
//! introduced there in 9997d25, with the memcpy marks of 4cb90be and the disjoint parts of 4ad8527), mapped
//! onto this layer's `descriptor::sync_heaps`: its parts must be apart from one another and are made here by
//! [`plan_parts`], which also coalesces runs of marked slots into fewer, larger reads.
//!
//! What the title does (game_scarlett_master.exe 1.0.2.1; `leonida-loader`'s
//! `descriptor_sites` has the code): its placed shader-visible view heap is
//! the memory of its frame allocator (image +0x4d9f400), which hands out the
//! draws' and dispatches' descriptor tables and much else (constants, list
//! nodes). The tables are filled one 32-byte record at a time by six stores
//! in two functions (+0x4d9efd0, +0x4eec8e0); views made by our calls
//! (`Create*View`, `CopyDescriptors*`) are mirrored where they are made
//! (`descriptor::mirror`). What the layer did before: the write watch's
//! changed 64 KiB pages of the heap, every slot on them read and compared
//! with the one last seen (~290 pages, ~600,000 slots, 15-16 ms a frame of
//! the heap-sync thread, 5-7 of it asking the watch; the fork's runs port1-3).
//!
//! What is done here: the six stores are patched (`descriptor_sites`) to set
//! a byte per slot and per 128 slots in maps of ours ([`MARKS`]), and our own
//! mirroring marks too; `descriptor::sync_heaps` takes the marked slots
//! ([`take`]) in place of the changed pages, and compares and makes only
//! those, as before.
//!
//! Correctness first, the fallback: once in a few frames the write watch is
//! asked ([`ask_due`], every [`check_every`] frames) and a few of the pages it
//! says were written ([`check_budget`] a frame) are looked at whole, as
//! before; a slot found with a new view record that no mark told of is made
//! (so it is right from then on) and counted, with the place in the title's
//! code that last faulted on its 64 KiB block when the guards saw one
//! ([`faulted`]): a writer the patches miss shows in the log, named by the
//! module it is in (`GetModuleHandleExW`; `title+0x…` for the title's own),
//! since a writer outside it used to print as a bare address. Records that
//! are not views (the allocator's other data) are made as before and counted
//! apart.
//!
//! The title's `memcpy` and `memmove` imports are wrapped too ([`import`]) and
//! mark the view records they copy into the heap (the fork's fallback found
//! ~250 view records a frame the six stores had not told of, copied that way).
//! One copy in [`CALLER_EVERY`] into the heap also names its caller outside
//! our own image, as the writers list names a writer (`title+0x…` in the
//! title's image, else `module.dll+0x…`): a writer the patches miss is often
//! `VCRUNTIME140`'s copy, and the caller is what the fallback cannot see.
//!
//! Assumption: a slot whose view record the title overwrote with other data
//! (not a view) and no mark told of keeps showing its old view on the host
//! until the fallback looks at its page; nothing reads such a slot as a
//! descriptor (the title wrote no descriptor there).

use std::sync::atomic::{AtomicPtr, AtomicU8, AtomicU64, AtomicUsize, Ordering::{AcqRel, Acquire, Relaxed, Release}};

const SWITCH: &str = "LEONIDA_PORT_DESCRIPTORS";

/// Whether renderer port #2 is on. With `LEONIDA_AB` naming the switch it
/// changes while the title runs (the stores stay patched; only what
/// `sync_heaps` looks at changes).
pub fn on() -> bool {
    #[cfg(all(windows, feature = "diagnostics"))]
    if let Some(on) = crate::ab::pick(SWITCH) {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // Read once, here: the switch of renderer port #2.
    *ON.get_or_init(|| std::env::var(SWITCH).is_ok_and(|v| v.trim() == "1"))
}

/// Whether the stores are to be patched and the imports wrapped at the start:
/// the switch is set, or `LEONIDA_AB` will change it.
pub fn wanted() -> bool {
    #[cfg(all(windows, feature = "diagnostics"))]
    if crate::ab::bit(SWITCH).is_some() {
        return true;
    }
    on()
}

/// What the patched stores read (`leonida_loader::descriptor_sites`,
/// `MARKS_LEN` bytes): the heap's first byte, its length (0: none), the map
/// of slots, the map of chunks of [`CHUNK`] slots.
#[repr(C)]
pub struct Marks {
    start: AtomicU64,
    len: AtomicU64,
    slots: AtomicPtr<AtomicU8>,
    chunks: AtomicPtr<AtomicU8>,
}

const _: () = assert!(size_of::<Marks>() == 32);

pub static MARKS: Marks = Marks {
    start: AtomicU64::new(0),
    len: AtomicU64::new(0),
    slots: AtomicPtr::new(std::ptr::null_mut()),
    chunks: AtomicPtr::new(std::ptr::null_mut()),
};

/// Slots a byte of the map of chunks stands for (4 KiB of records).
const CHUNK: usize = 128;

/// Where the stores' cells are, for `descriptor_sites::apply`.
pub fn marks_address() -> usize {
    std::ptr::from_ref(&MARKS) as usize
}

/// The title's image (base, size) and how many of its stores were patched.
static IMAGE: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// Told by the launcher: `patched` of the title's record stores in the image
/// at `base` (`size` bytes) mark their slots.
pub fn hooked(base: usize, size: usize, patched: usize) {
    IMAGE[0].store(base, Relaxed);
    IMAGE[1].store(size, Relaxed);
    IMAGE[2].store(patched, Relaxed);
}

/// The heap whose slots are marked: its slots, and the places in the title's
/// code that last faulted on each of its 64 KiB blocks.
struct Adopted {
    start: u64,
    count: usize,
    slots: &'static [AtomicU8],
    chunks: &'static [AtomicU8],
    writers: &'static [AtomicUsize],
}

static ADOPTED: std::sync::RwLock<Option<Adopted>> = std::sync::RwLock::new(None);

/// The largest map ever published to `MARKS`. A store that loaded an older
/// `MARKS.len` may write through an older pointer after a heap went and a
/// smaller one was adopted, so the maps are never shrunk: every length a
/// reader can have seen stays inside the maps it can be holding.
static MAP_COUNT: AtomicUsize = AtomicUsize::new(0);

fn map_count(count: usize, high: usize) -> usize {
    count.max(high)
}

/// The index of the writer of `handle`'s 64 KiB block, if `handle` is in this
/// heap. Checked: `handle` comes from a record the fallback found, not from a
/// path that promised it was in the adopted heap.
fn writer_index(a: &Adopted, handle: u64) -> Option<usize> {
    let off = handle.checked_sub(a.start)?;
    if off >= (a.count as u64) * 32 {
        return None;
    }
    let index = usize::try_from(off >> 16).ok()?;
    a.writers.get(index).map(|_| index)
}

/// Where a title copy's bytes meet the marked heap, or `None` if the copy's
/// end wraps or the two do not overlap. The slot scan uses this as its bound.
fn copy_span(to: u64, n: u64, start: u64, len: u64) -> Option<(u64, u64)> {
    let end = to.checked_add(n)?;
    let heap_end = start.checked_add(len)?;
    let (lo, hi) = (to.max(start), end.min(heap_end));
    (lo < hi).then_some((lo, hi))
}

/// The start of slot `slot` and its first word, if both fit before `hi`.
fn slot_word(slot: u64, start: u64, hi: u64) -> Option<u64> {
    let at = start.checked_add(slot.checked_mul(32)?)?;
    (at.checked_add(4)? <= hi).then_some(at)
}

fn next_page(page: usize) -> Option<usize> {
    page.checked_add(crate::watch::PAGE)
}

/// A placed shader-visible view heap of `count` records at `start`: the
/// first such is the one whose slots are marked. Whether it is. (Adopted
/// whenever the stores are patched, so that a switch changed live finds the
/// marks already there.)
pub(crate) fn adopt(start: u64, count: u32) -> bool {
    IMAGE[2].load(Relaxed) > 0 && adopt_now(start, count)
}

fn adopt_now(start: u64, count: u32) -> bool {
    // An empty heap has no records to mark. Publishing it would set the
    // length to zero and keep a later, real heap from being adopted at all.
    if count == 0 {
        return false;
    }
    let mut adopted = ADOPTED.write().unwrap_or_else(|e| e.into_inner());
    if adopted.is_some() {
        tracing::info!(start = format_args!("{start:#x}"), count, "renderer port 2: another placed view heap, looked at by its pages as before");
        return false;
    }
    let count = count as usize;
    let maps = map_count(count, MAP_COUNT.load(Relaxed));
    let leak = |n: usize| -> &'static [AtomicU8] { Box::leak((0..n).map(|_| AtomicU8::new(0)).collect()) };
    // (Never freed: a store of the title's may be marking while the heap
    // goes; a few MB at most.)
    let slots = leak(maps);
    let chunks = leak(maps.div_ceil(CHUNK));
    let writers: &'static [AtomicUsize] = Box::leak((0..(maps * 32).div_ceil(1 << 16)).map(|_| AtomicUsize::new(0)).collect());
    MARKS.slots.store(slots.as_ptr().cast_mut(), Release);
    MARKS.chunks.store(chunks.as_ptr().cast_mut(), Release);
    MARKS.start.store(start, Release);
    // (The versions of `LEONIDA_TABLES_UNCHANGED` know nothing of what the heap held before: moved before the
    // length makes the heap's tables judged at all.)
    crate::tablewrites::everything();
    MAP_COUNT.store(maps, Release);
    // Last: a store that sees a length sees the rest. The maps stay at least
    // this big for the rest of the run, so an older length is still in bounds.
    MARKS.len.store(maps as u64 * 32, Release);
    *adopted = Some(Adopted { start, count, slots, chunks, writers });
    tracing::info!(
        start = format_args!("{start:#x}"),
        count,
        stores = IMAGE[2].load(Relaxed),
        "renderer port 2: the title's view heap's slots are told by its record stores and our calls (LEONIDA_PORT_DESCRIPTORS)"
    );
    true
}

/// The heap at `start` goes: nothing more is marked for it.
pub(crate) fn let_go(start: u64) {
    let mut adopted = ADOPTED.write().unwrap_or_else(|e| e.into_inner());
    if adopted.as_ref().is_some_and(|a| a.start == start) {
        MARKS.len.store(0, Release);
        *adopted = None;
        crate::tablewrites::everything();
        tracing::info!(start = format_args!("{start:#x}"), "renderer port 2: the marked view heap went");
    }
}

/// Whether the heap at `start` is the one whose slots are marked and the
/// port is on (the page route is taken otherwise).
pub(crate) fn adopted(start: u64) -> bool {
    on() && ADOPTED.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|a| a.start == start)
}

/// Whether no slot of `[at, at + len)` has a mark not taken yet (`LEONIDA_TABLES_UNCHANGED`): `Some(true)` if
/// none has, `Some(false)` if one may have, `None` if the range is not wholly in the marked heap or the port is off
/// (its marks are then never taken). Read without a lock, as the stores write them: the chunk of a marked slot is
/// set after it, and [`take`] moves the write counters before it clears a chunk, so a range found with no mark here
/// finds its counters moved for whatever the marks told.
pub(crate) fn quiet(at: u64, len: u64) -> Option<bool> {
    if !on() {
        return None;
    }
    let marked_len = MARKS.len.load(Acquire);
    let from = at.checked_sub(MARKS.start.load(Relaxed))?;
    if len == 0 || from.checked_add(len)? > marked_len {
        return None;
    }
    // SAFETY: the maps are leaked, as long as the length says.
    // (Read as `mark` reads them: the length last stored, the rest before it.)
    let chunks = unsafe { std::slice::from_raw_parts(MARKS.chunks.load(Relaxed), ((marked_len / 32) as usize).div_ceil(CHUNK)) };
    Some(chunks_quiet(chunks, from / 32, (from + len - 1) / 32))
}

/// Whether the chunks over slots `first..=last` are all clear.
fn chunks_quiet(chunks: &[AtomicU8], first: u64, last: u64) -> bool {
    let (a, b) = ((first / CHUNK as u64) as usize, (last / CHUNK as u64) as usize);
    chunks.get(a..=b).is_some_and(|c| c.iter().all(|c| c.load(Acquire) == 0))
}

/// Marks the slot at `handle` (a record our own calls wrote), if it is in the
/// marked heap.
#[inline]
pub(crate) fn mark(handle: u64) {
    let len = MARKS.len.load(Acquire);
    if len == 0 {
        return;
    }
    let at = handle.wrapping_sub(MARKS.start.load(Relaxed));
    if at >= len {
        return;
    }
    mark_slot((at / 32) as usize);
    MARKED_BY_US.fetch_add(1, Relaxed);
}

/// Marks slot `slot` of the marked heap (in it: checked by the caller).
#[inline]
fn mark_slot(slot: usize) {
    // SAFETY: the maps are leaked, as long as the length says.
    unsafe {
        (*MARKS.slots.load(Relaxed).add(slot)).store(1, Release);
        (*MARKS.chunks.load(Relaxed).add(slot / CHUNK)).store(1, Release);
    }
}

/// Whether slot `index`'s mark is set (told, not yet taken).
fn marked(a: &Adopted, index: u32) -> bool {
    a.slots.get(index as usize).is_some_and(|s| s.load(Acquire) != 0)
}

/// The marked slots of the heap at `start`, each mark cleared, as runs of
/// slots `(first, count)` in order; `None` if it is not the marked heap.
pub(crate) fn take(start: u64) -> Option<Vec<(u32, u32)>> {
    let began = std::time::Instant::now();
    let adopted = ADOPTED.read().unwrap_or_else(|e| e.into_inner());
    let a = adopted.as_ref().filter(|a| a.start == start)?;
    let mut runs: Vec<(u32, u32)> = Vec::new();
    let mut n = 0u64;
    for (c, chunk) in a.chunks.iter().enumerate() {
        if chunk.load(Relaxed) == 0 {
            continue;
        }
        // `LEONIDA_TABLES_UNCHANGED`: the counters over the chunk move before it is cleared ([`quiet`]).
        crate::tablewrites::title_marked(a.start, (c * CHUNK) as u32, CHUNK.min(a.count.saturating_sub(c * CHUNK)) as u32);
        // Cleared before its slots are read: a mark set meanwhile sets it again.
        chunk.swap(0, AcqRel);
        let first = c * CHUNK;
        // The maps can be larger than this heap ([`MAP_COUNT`]): a chunk past
        // it has no slots of it.
        for (i, slot) in a.slots[first.min(a.count)..(first + CHUNK).min(a.count)].iter().enumerate() {
            if slot.load(Relaxed) == 0 || slot.swap(0, AcqRel) == 0 {
                continue;
            }
            let index = (first + i) as u32;
            n += 1;
            match runs.last_mut() {
                Some((at, len)) if *at + *len == index => *len += 1,
                _ => runs.push((index, 1)),
            }
        }
    }
    // What the stores and the title's copies told reaches the write counters, for the tables over it (only if
    // they are on: nothing is done otherwise). Slots our own calls marked were counted where they were written.
    if crate::tablewrites::listening() {
        for &(first, count) in &runs {
            crate::tablewrites::title_slots(start, first, count);
        }
    }
    TAKEN[0].fetch_add(n, Relaxed);
    TAKEN[1].fetch_add(1, Relaxed);
    TAKEN[2].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
    Some(runs)
}

/// Gaps of at most this many slots between marked runs are read with them: a
/// read of a few kilobytes costs about what one of a record does, and the
/// compare with the records last seen leaves the slots between as they are.
pub(crate) const COALESCE_SLOTS: u64 = 64;

/// The runs of the records `[first, last)` (slots of `step` bytes from
/// `start`) that a page boundary does not cross: each begins at a record and
/// holds as many as the page its first record starts in leaves room for, at
/// least one, so a record across a page's end is alone in its run. The
/// fallback's pages (`plan_parts`) and a written range's whole records
/// (`descriptor`'s `sync_record_parts`) are split this one way.
pub(crate) fn each_page_run(start: u64, step: u64, first: u64, last: u64, page_size: usize, mut run: impl FnMut(u64, u64)) {
    let mut index = first;
    while index < last {
        let at = start + index * step;
        let within = page_size as u64 - at % page_size as u64;
        let n = (within / step).max(1).min(last - index);
        run(index, index + n);
        index += n;
    }
}

/// The parts of the heap `sync_heaps` looks at, `(from, to, fallback)` in
/// bytes, in order and apart from one another (parts that read the same slots
/// at once would race on the records last seen).
///
/// The slot runs `runs` (`(first, count)`, in order) are read with gaps of up
/// to [`COALESCE_SLOTS`] closed: the compare with the records last seen leaves
/// the slots between as they are. The fallback's `pages` (each `page_size`
/// bytes from its address) are read as the records they hold, whole: a heap
/// whose start is not a multiple of `step` has a record across a page's start,
/// and such a record, like one across a page's end, is a part of its own, so a
/// page that cannot be read does not take its neighbour's records with it. A
/// record two pages both hold is one part. `pages` are aligned on `page_size`
/// (the watch's pages are). Slots past `mirrored_count` and bytes outside
/// `[start, end)` are left out.
pub(crate) fn plan_parts(start: u64, end: u64, step: u64, mirrored_count: u32, runs: &[(u32, u32)], pages: &[usize], page_size: usize) -> Vec<(usize, usize, bool)> {
    let mirrored = u64::from(mirrored_count);
    // (first slot, past the last slot, a fallback page)
    let mut parts: Vec<(u64, u64, bool)> = Vec::with_capacity(runs.len() + 3 * pages.len());
    for &(first, n) in runs {
        let (first, last) = (u64::from(first), (u64::from(first) + u64::from(n)).min(mirrored));
        if first < last {
            parts.push((first, last, false));
        }
    }
    for &page in pages {
        let (from, to) = ((page as u64).max(start), (page as u64).saturating_add(page_size as u64).min(end));
        if from >= to {
            continue;
        }
        // The records whose bytes the page holds: from the one across its
        // start (a heap not a multiple of `step` from the page has one) to the
        // one across its end. One across either end is a part of its own.
        let first = (from - start) / step;
        let last = ((to - start).div_ceil(step)).min(mirrored);
        each_page_run(start, step, first, last, page_size, |index, run_end| {
            parts.push((index, run_end, true));
        });
    }
    parts.sort_unstable_by_key(|&(first, last, _)| (first, last));
    let mut merged: Vec<(u64, u64, bool)> = Vec::with_capacity(parts.len());
    for (first, last, check) in parts {
        match merged.last_mut() {
            // The same slots read once, and the runs' small gaps read along;
            // a page's part takes only what it overlaps, so a read does not
            // cross a page's boundary again by mere adjacency.
            Some((_, to, was)) if first < *to || (!*was && !check && first <= *to + COALESCE_SLOTS) => {
                *to = (*to).max(last);
                *was |= check;
            }
            _ => merged.push((first, last, check)),
        }
    }
    merged
        .into_iter()
        .map(|(first, last, check)| (start as usize + (first * step) as usize, start as usize + (last * step) as usize, check))
        .collect()
}

/// Whether slot `index` is in one of `taken` (runs of slots, in order, apart).
pub(crate) fn was_taken(taken: &[(u32, u32)], index: u32) -> bool {
    let at = taken.partition_point(|&(first, _)| first <= index);
    at > 0 && {
        let (first, n) = taken[at - 1];
        index - first < n
    }
}

/// A write fault of the title's at `at` (from its instruction at `rip`),
/// if in the marked heap: who wrote its block last, for [`missed`].
pub(crate) fn faulted(at: usize, rip: usize) {
    if MARKS.len.load(Relaxed) == 0 {
        return;
    }
    let Ok(adopted) = ADOPTED.try_read() else { return };
    if let Some(a) = adopted.as_ref() {
        let off = (at as u64).wrapping_sub(a.start);
        if let Some(w) = a.writers.get((off >> 16) as usize) {
            w.store(rip, Relaxed);
        }
    }
}

/// Frames between askings of the write watch for the fallback
/// (`LEONIDA_PORT_DESCRIPTORS_EVERY=<frames>`, 8 if not given).
fn check_every() -> u64 {
    static N: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("LEONIDA_PORT_DESCRIPTORS_EVERY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(8u64).max(1))
}

/// Pages the fallback looks at a frame (`LEONIDA_PORT_DESCRIPTORS_CHECK=<pages>`,
/// 16 if not given; 0: none, and the write watch is not asked at all).
fn check_budget() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("LEONIDA_PORT_DESCRIPTORS_CHECK").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(16usize))
}

/// The fallback's pages: those the watch said were written, not looked at yet;
/// the frame it last asked in, and the frame it last looked in.
struct Fallback {
    pages: std::collections::BTreeSet<usize>,
    asked: u64,
    looked: u64,
    /// The page it goes on from (round the heap).
    next: usize,
}

static FALLBACK: std::sync::Mutex<Fallback> = std::sync::Mutex::new(Fallback { pages: std::collections::BTreeSet::new(), asked: 0, looked: 0, next: 0 });

/// Whether to ask the write watch of the marked heap this frame.
pub(crate) fn ask_due(frame: u64) -> bool {
    let mut f = FALLBACK.lock().unwrap_or_else(|e| e.into_inner());
    if check_budget() == 0 || f.asked != 0 && frame < f.asked + check_every() {
        return false;
    }
    f.asked = frame.max(1);
    true
}

/// What the watch said was written (byte ranges), for later.
pub(crate) fn asked(ranges: &[(usize, usize)]) {
    let mut f = FALLBACK.lock().unwrap_or_else(|e| e.into_inner());
    for &(from, to) in ranges {
        let mut page = from & !(crate::watch::PAGE - 1);
        while page < to {
            f.pages.insert(page);
            let Some(after) = next_page(page) else { break };
            page = after;
        }
    }
}

/// The pages to look at whole this frame (once a frame; none after).
pub(crate) fn to_check(frame: u64) -> Vec<usize> {
    let mut f = FALLBACK.lock().unwrap_or_else(|e| e.into_inner());
    if f.looked == frame {
        return Vec::new();
    }
    f.looked = frame;
    let mut out = Vec::new();
    while out.len() < check_budget() {
        let from = f.next;
        let Some(&page) = f.pages.range(from..).next().or_else(|| f.pages.iter().next()) else {
            break;
        };
        f.pages.remove(&page);
        f.next = page + crate::watch::PAGE;
        out.push(page);
    }
    CHECKED[0].fetch_add(out.len() as u64, Relaxed);
    out
}

/// How a writer is named in the log, by the fault rip last seen on its 64 KiB
/// block: `title+0x…` inside the title's image, else `module.dll+0x…` for the
/// module that holds it, else the raw address. A writer outside the title used
/// to print as a bare address, which left most of the reported misses unnamed.
fn writer_name(rip: usize) -> String {
    let (base, size) = (IMAGE[0].load(Relaxed), IMAGE[1].load(Relaxed));
    if base.checked_add(size).is_some_and(|end| rip >= base && rip < end) {
        return format!("title+{:#x}", rip - base);
    }
    if rip == 0 {
        return "not known (no fault on its block)".into();
    }
    if let Some(name) = WRITER_MODULES.lock().unwrap_or_else(|e| e.into_inner()).get(&rip) {
        return name.clone();
    }
    let name = match crate::titlewrite::place(rip) {
        Some((file, offset)) => format!("{file}+{offset:#x}"),
        // A failure (a module mid-load, say) is not cached: it may resolve later.
        None => return format!("{rip:#x} (module not found)"),
    };
    let mut known = WRITER_MODULES.lock().unwrap_or_else(|e| e.into_inner());
    if known.len() >= 4096 {
        known.clear();
    }
    known.insert(rip, name.clone());
    name
}

/// The names of writers outside the title, by fault rip: one module lookup per
/// distinct address, not one per missed record.
static WRITER_MODULES: std::sync::Mutex<std::collections::BTreeMap<usize, String>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// The fallback found slot `index` (at `handle`) with a new record: a view
/// record that no mark told of is counted and said.
pub(crate) fn missed(index: u32, handle: u64, view: bool, tabled: bool) {
    if !view {
        CHECKED[2].fetch_add(1, Relaxed);
        return;
    }
    if tabled {
        // A draw read it through a table lately: the draw makes it anyway.
        CHECKED[4].fetch_add(1, Relaxed);
    }
    let adopted = ADOPTED.read().unwrap_or_else(|e| e.into_inner());
    let Some(a) = adopted.as_ref() else { return };
    if marked(a, index) {
        // Told, not taken yet.
        CHECKED[3].fetch_add(1, Relaxed);
        return;
    }
    CHECKED[1].fetch_add(1, Relaxed);
    let warn = next_warning();
    MISSED_ALL.fetch_add(1, Relaxed);
    let rip = writer_index(a, handle).map_or(0, |i| a.writers[i].load(Relaxed));
    let writer = writer_name(rip);
    {
        let mut by = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
        *by.entry(writer.clone()).or_default() += 1;
    }
    if warn {
        tracing::warn!(
            slot = index,
            handle = format_args!("{handle:#x}"),
            %writer,
            "renderer port 2: a view record in the title's heap that no store told of (found by the fallback; made now)"
        );
    }
}

/// The functions the title's `memcpy` and `memmove` imports were bound to
/// before ([`import`]).
static REAL: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// Since the last line: the title's copies into the marked heap, records they
/// marked, and of those copies, the ones that held a view record's tag at no
/// slot start in their first 256 bytes (a lower bound: a copy that also has a
/// tag at a slot start, or one past the first 256 bytes, is not counted).
static COPIES: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// What the title's import of `name` (bound to `address`, which may be
/// `titlewrite`'s) is bound to: with the switch asked for, its `memcpy` and
/// `memmove` mark the view records they copy into the heap.
pub fn import(name: &str, address: usize) -> usize {
    let (which, ours) = match name {
        "memcpy" => (0, copy as *const () as usize),
        "memmove" => (1, shift as *const () as usize),
        _ => return address,
    };
    if !wanted() {
        return address;
    }
    REAL[which].store(address, Relaxed);
    ours
}

type Copy = unsafe extern "system-unwind" fn(*mut u8, *const u8, usize) -> *mut u8;

unsafe extern "system-unwind" fn copy(to: *mut u8, from: *const u8, n: usize) -> *mut u8 {
    // SAFETY: the title's copy, by the function it asked for.
    unsafe { copied(to, from, n, REAL[0].load(Relaxed)) }
}

unsafe extern "system-unwind" fn shift(to: *mut u8, from: *const u8, n: usize) -> *mut u8 {
    // SAFETY: as above.
    unsafe { copied(to, from, n, REAL[1].load(Relaxed)) }
}

/// Whether `bytes` holds a view record's tag at any 4-byte offset: a record
/// copied to a place that is not a slot's start still shows here.
fn contains_view_tag(bytes: &[u8]) -> bool {
    bytes.chunks_exact(4).any(|w| u32::from_ne_bytes([w[0], w[1], w[2], w[3]]) == crate::descriptor::VIEW_TAG)
}

/// The file name of our own image, so a caller sample can skip our frames.
fn our_module() -> &'static str {
    static OURS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    OURS.get_or_init(|| crate::titlewrite::place(copied as *const () as usize).map_or_else(String::new, |(file, _)| file))
}

/// Since the start: the callers of the copies into the heap, sampled.
static COPY_CALLERS: std::sync::Mutex<std::collections::BTreeMap<String, u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// A sampled copy into the heap, counted per caller (one in `CALLER_EVERY`).
static SAMPLES: AtomicU64 = AtomicU64::new(0);

/// Every this many copies into the heap, walk the stack and name the caller
/// that is not in our own image: the title's code, or a module beside it.
const CALLER_EVERY: u64 = 64;

/// Names the first caller frame outside our own image (a sample), as the
/// writers list names a writer: `title+0x…` in the title's image, else
/// `module.dll+0x…`.
fn sample_caller() {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    let mut frames = [std::ptr::null_mut(); 6];
    // SAFETY: room for the frames; the walk is this thread's own.
    let n = unsafe { RtlCaptureStackBackTrace(0, frames.len() as u32, frames.as_mut_ptr(), std::ptr::null_mut()) } as usize;
    let ours = our_module();
    let chosen = frames[..n].iter().find_map(|&frame| {
        let address = frame as usize;
        // Our own frames are not the writer; what is left is the title's code
        // or a module beside it.
        if crate::titlewrite::place(address).is_none_or(|(file, _)| file == ours) {
            return None;
        }
        let name = writer_name(address);
        // Neither a block no fault named nor a module that would not resolve
        // names the caller.
        (name != "not known (no fault on its block)" && !name.ends_with(" (module not found)")).then_some(name)
    });
    let Some(name) = chosen else { return };
    let mut by = COPY_CALLERS.lock().unwrap_or_else(|e| e.into_inner());
    if by.len() >= 4096 {
        by.clear();
    }
    *by.entry(name).or_default() += 1;
}

/// # Safety
/// `real` copies as `memcpy` does; the rest are the title's.
#[inline]
unsafe fn copied(to: *mut u8, from: *const u8, n: usize, real: usize) -> *mut u8 {
    // SAFETY: the function noted by `import` before the title ran.
    let real: Copy = unsafe { std::mem::transmute(real) };
    // SAFETY: by the caller.
    let out = unsafe { real(to, from, n) };
    let len = MARKS.len.load(Acquire);
    let start = MARKS.start.load(Relaxed);
    if let Some((lo, hi)) = in_marked(to as u64, n, start, len) {
        // `LEONIDA_TABLES_UNCHANGED`: every byte of the copy moves the counters over it, whatever its size, a record
        // partly covered (its words at 8, a second half, a single byte) as well; the marks below are for views whose
        // first word it holds.
        crate::tablewrites::title_bytes(lo, hi - lo);
        if n >= 4 {
            COPIES[0].fetch_add(1, Relaxed);
            if SAMPLES.fetch_add(1, Relaxed).is_multiple_of(CALLER_EVERY) {
                sample_caller();
            }
            // Each slot whose first word now lies in the copy and is a view's.
            let mut slot = (lo - start).div_ceil(32);
            let mut marked = 0;
            let listening = crate::tablewrites::listening();
            while let Some(at) = slot_word(slot, start, hi) {
                // SAFETY: just written by the copy, inside the heap.
                if unsafe { (at as *const u32).read_unaligned() } == crate::descriptor::VIEW_TAG {
                    mark_slot(slot as usize);
                    // The title's own write: the counters over the slot move now, not when the marks are taken.
                    if listening {
                        crate::tablewrites::title_moved(start, slot as u32);
                    }
                    marked += 1;
                }
                slot += 1;
            }
            if marked == 0 && hi - lo >= 4 {
                // The records may land off the heap's 32-byte grid; look for a
                // tag at any 4-byte offset in the start of the copy, so the log
                // can say whether a copy carried views at all. Counted per copy,
                // and only when no slot start held one: a floor, not an exact set.
                let at = lo as *const u8;
                let len = ((hi - lo) as usize).min(256);
                // SAFETY: just written by the copy, inside the heap.
                let bytes = unsafe { std::slice::from_raw_parts(at, len) };
                if contains_view_tag(bytes) {
                    COPIES[2].fetch_add(1, Relaxed);
                }
            }
            COPIES[1].fetch_add(marked, Relaxed);
        }
    }
    out
}

/// The bytes `[lo, hi)` of a copy of `n` bytes to `to` that lie in the marked heap (`len` bytes at `start`; 0: none),
/// if any do: of any size, one byte included.
fn in_marked(to: u64, n: usize, start: u64, len: u64) -> Option<(u64, u64)> {
    if len == 0 || n == 0 {
        return None;
    }
    // Checked ends ([`copy_span`]): a copy or heap whose end wraps is not one to scan.
    copy_span(to, n as u64, start, len)
}

/// Our own calls' marks since the last line.
static MARKED_BY_US: AtomicU64 = AtomicU64::new(0);
/// Since the last line: slots taken, takings, nanoseconds taking.
static TAKEN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// Since the last line, of the fallback: pages looked at whole, view records
/// no mark told of, other records changed (not views), view records told and
/// not taken yet, and of the view records, those of draws' tables.
pub(crate) static CHECKED: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// Since the start: view records the fallback found that no mark told of.
static MISSED_ALL: AtomicU64 = AtomicU64::new(0);
/// Warnings said so far. `CHECKED[1]` is swapped to zero by the frame line, so
/// keying the rate limit on it says the first twenty again every period. This
/// one is never reset: the early records and the powers of two are enough to
/// tell whether the fallback is finding unmarked views, without writing a
/// line for each of the tens of thousands a long run finds.
static WARNED: AtomicU64 = AtomicU64::new(0);

fn warn_worthy(n: u64) -> bool {
    n < 20 || n.is_power_of_two()
}

/// Counts a missed record; whether it is one to say.
fn next_warning() -> bool {
    warn_worthy(WARNED.fetch_add(1, Relaxed))
}

/// Whether the fallback has found a view record that no mark told of since the start: a writer of the heap the
/// patched stores miss (`LEONIDA_TABLES_UNCHANGED` then judges no table: `crate::tables_unchanged::version`).
pub(crate) fn missed_any() -> bool {
    MISSED_ALL.load(Relaxed) != 0
}
/// Since the start: the missed records by the place that last faulted on their block.
static WRITERS: std::sync::Mutex<std::collections::BTreeMap<String, u64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
/// Since the start: slots taken, of them marked by our calls; pages checked.
static ALL: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// With the frame line: what port #2 did per frame over `frames`.
pub(crate) fn line(frames: f64) {
    if !wanted() {
        return;
    }
    let [taken, takings, ns] = [0, 1, 2].map(|i| TAKEN[i].swap(0, Relaxed));
    let ours = MARKED_BY_US.swap(0, Relaxed);
    let [pages, missed, other, pending, tabled] = [0, 1, 2, 3, 4].map(|i| CHECKED[i].swap(0, Relaxed));
    let copies = [0, 1, 2].map(|i| COPIES[i].swap(0, Relaxed));
    ALL[0].fetch_add(taken, Relaxed);
    ALL[1].fetch_add(ours, Relaxed);
    ALL[2].fetch_add(pages, Relaxed);
    if IMAGE[2].load(Relaxed) == 0 {
        tracing::info!("renderer port 2 (LEONIDA_PORT_DESCRIPTORS=1): not working, no store of the title's was patched");
        return;
    }
    if !on() {
        return;
    }
    let writers = {
        let by = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
        let mut v: Vec<(&String, &u64)> = by.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        v.iter().take(6).map(|(w, n)| format!("{w} {n}")).collect::<Vec<_>>().join(", ")
    };
    let callers = {
        let by = COPY_CALLERS.lock().unwrap_or_else(|e| e.into_inner());
        let mut v: Vec<(&String, &u64)> = by.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        v.iter().take(4).map(|(w, n)| format!("{w} {n}")).collect::<Vec<_>>().join(", ")
    };
    tracing::info!(
        "renderer port 2 (LEONIDA_PORT_DESCRIPTORS=1) per frame: {:.0} slots told (of them {:.0} marked by our calls, the rest by the title's {} patched stores) in {:.1} takings, {:.3} ms taking; \
         of the title's memcpy/memmove calls into the heap {:.0}, {:.0} records they marked, {:.0} of those copies carried a view's tag off the slot grid; fallback: {:.1} pages looked at whole, {:.2} view records no store told of ({:.2} of them of draws' tables), {:.0} other records changed, {:.1} told and not taken yet; \
         since the start: {} slots told ({} by our calls), {} pages looked at, {} view records missed; their writers: {}; of every {} copies into the heap, one sampled, its callers: {}",
        taken as f64 / frames,
        ours as f64 / frames,
        IMAGE[2].load(Relaxed),
        takings as f64 / frames,
        ns as f64 / 1e6 / frames,
        copies[0] as f64 / frames,
        copies[1] as f64 / frames,
        copies[2] as f64 / frames,
        pages as f64 / frames,
        missed as f64 / frames,
        tabled as f64 / frames,
        other as f64 / frames,
        pending as f64 / frames,
        ALL[0].load(Relaxed),
        ALL[1].load(Relaxed),
        ALL[2].load(Relaxed),
        MISSED_ALL.load(Relaxed),
        if writers.is_empty() { "none".into() } else { writers },
        CALLER_EVERY,
        if callers.is_empty() { "none yet".into() } else { callers }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy of one to three bytes into a record of the marked heap is told as a copy into it (its version moves
    /// for `LEONIDA_TABLES_UNCHANGED`), as a longer one is; one beside the heap is not.
    #[test]
    fn a_copy_of_a_few_bytes_into_the_heap_is_told() {
        let (start, len) = (0x1000_0000u64, 64 * 32);
        for n in 1..=3 {
            let to = start + 5 * 32 + 9;
            assert_eq!(in_marked(to, n, start, len), Some((to, to + n as u64)));
        }
        assert_eq!(in_marked(start - 2, 3, start, len), Some((start, start + 1)));
        assert_eq!(in_marked(start + len - 1, 3, start, len), Some((start + len - 1, start + len)));
        assert_eq!(in_marked(start - 3, 3, start, len), None);
        assert_eq!(in_marked(start + len, 1, start, len), None);
        assert_eq!(in_marked(start, 0, start, len), None);
        assert_eq!(in_marked(start, 1, start, 0), None);
    }

    /// A range is quiet while no chunk over its slots is marked, a chunk across its end included.
    #[test]
    fn a_range_with_a_mark_over_it_is_not_quiet() {
        let chunks: Vec<AtomicU8> = (0..4).map(|_| AtomicU8::new(0)).collect();
        assert!(chunks_quiet(&chunks, 0, 4 * CHUNK as u64 - 1));
        chunks[2].store(1, Release);
        assert!(!chunks_quiet(&chunks, 2 * CHUNK as u64 + 5, 2 * CHUNK as u64 + 20));
        assert!(!chunks_quiet(&chunks, CHUNK as u64 + 100, 2 * CHUNK as u64));
        assert!(chunks_quiet(&chunks, CHUNK as u64, 2 * CHUNK as u64 - 1));
        assert!(chunks_quiet(&chunks, 3 * CHUNK as u64, 3 * CHUNK as u64 + 9));
        // Past the maps: not quiet.
        assert!(!chunks_quiet(&chunks, 4 * CHUNK as u64, 4 * CHUNK as u64));
    }

    /// The warning budget is for the whole run, not for each frame line: a
    /// long run still says something at the start and as the count grows, but
    /// does not write a line for every missed record.
    #[test]
    fn the_warning_stays_bounded_over_a_long_run() {
        let said = (0..100_000u64).filter(|&n| warn_worthy(n)).count();
        assert!(said <= 40, "said {said} warnings in 100,000 misses");
        assert!(warn_worthy(0));
        assert!(!warn_worthy(21));
        assert!(warn_worthy(1 << 20));
    }

    /// The frame line swaps `CHECKED[1]` to zero every period: that does not
    /// say the first twenty again.
    #[test]
    fn a_new_period_does_not_start_the_warnings_again() {
        let mut said = 0;
        for _ in 0..100 {
            CHECKED[1].store(0, Relaxed);
            said += (0..100).filter(|_| next_warning()).count();
        }
        assert!(said <= 40, "said {said} warnings in 10,000 misses over 100 periods");
    }

    #[test]
    fn an_empty_heap_is_never_adopted() {
        // On main this published MARKS.len = 0 and then refused every later
        // heap, because ADOPTED was already Some.
        assert!(!adopt_now(0x1234_0000, 0));
    }

    #[test]
    fn the_maps_never_shrink_below_a_length_a_store_may_have_seen() {
        assert_eq!(map_count(10, 100), 100);
        assert_eq!(map_count(200, 100), 200);
    }

    #[test]
    fn a_writer_outside_the_heap_is_not_indexed() {
        let writers: &'static [AtomicUsize] = Box::leak(vec![AtomicUsize::new(0)].into_boxed_slice());
        let a = Adopted { start: 0x1_0000, count: 1, slots: &[], chunks: &[], writers };
        assert_eq!(writer_index(&a, 0x0_ffff), None);
        assert_eq!(writer_index(&a, u64::MAX), None);
        assert_eq!(writer_index(&a, 0x1_0000), Some(0));
    }

    #[test]
    fn a_copy_that_wraps_does_not_get_scanned() {
        assert_eq!(copy_span(u64::MAX - 2, 8, 0x1000, 0x100), None);
        assert_eq!(copy_span(0x1000, 8, u64::MAX - 4, 16), None);
        assert_eq!(copy_span(0x2000, 8, 0x1000, 0x100), None);
        assert_eq!(copy_span(0x1000, 8, 0x1000, 0x100), Some((0x1000, 0x1008)));
    }

    #[test]
    fn a_slot_past_the_copy_or_past_u64_is_not_read() {
        assert_eq!(slot_word(0, 0x1000, 0x1004), Some(0x1000));
        assert_eq!(slot_word(0, 0x1000, 0x1003), None);
        assert_eq!(slot_word(u64::MAX / 32 + 1, 0x1000, u64::MAX), None);
        assert_eq!(next_page(usize::MAX), None);
    }

    #[test]
    fn marks_layout_is_what_the_stores_read() {
        assert_eq!(size_of::<Marks>(), 32);
        assert_eq!(std::mem::offset_of!(Marks, start), 0);
        assert_eq!(std::mem::offset_of!(Marks, len), 8);
        assert_eq!(std::mem::offset_of!(Marks, slots), 16);
        assert_eq!(std::mem::offset_of!(Marks, chunks), 24);
    }

    /// Slots marked as the stores mark them, by our calls and by a title
    /// `memcpy`, come out once each, as runs; outside the heap nothing is
    /// marked. (One test: the maps are statics.)
    #[test]
    fn marked_slots_are_taken_once_as_runs() {
        let start = 0x1000_0000u64;
        assert!(adopt_now(start, 1000));
        assert!(!adopt_now(start + 0x10_0000, 10), "the first heap only");
        let store = |slot: usize| {
            let a = ADOPTED.read().unwrap();
            let a = a.as_ref().unwrap();
            a.slots[slot].store(1, Release);
            a.chunks[slot / CHUNK].store(1, Release);
        };
        store(5);
        mark(start + 6 * 32 + 7);
        mark(start + 300 * 32);
        store(999);
        mark(start - 32);
        mark(start + 1000 * 32);
        assert!(marked(ADOPTED.read().unwrap().as_ref().unwrap(), 5));
        // `adopted` and `take` need the switch only for the page route's choice.
        assert_eq!(take(start).unwrap(), [(5, 2), (300, 1), (999, 1)]);
        assert_eq!(take(start).unwrap(), []);
        assert!(take(start + 32).is_none());
        // A title's copy of three records, one of them not a view, into slots 40-42 of the heap.
        let mut heap = vec![0u8; 1000 * 32];
        let base = heap.as_mut_ptr() as u64;
        // (The heap is a vector's memory here: the maps stand for it.)
        MARKS.start.store(base, Release);
        let mut records = [0u8; 96];
        for k in [0usize, 2] {
            records[k * 32..k * 32 + 4].copy_from_slice(&crate::descriptor::VIEW_TAG.to_le_bytes());
        }
        // SAFETY: `memcpy`'s own, into the vector.
        unsafe {
            REAL[0].store(libc_memcpy as *const () as usize, Relaxed);
            copy(heap.as_mut_ptr().add(40 * 32), records.as_ptr(), records.len());
            // A copy that begins inside a record leaves it to the copy that wrote its first word.
            copy(heap.as_mut_ptr().add(100 * 32 + 8), records.as_ptr(), 24);
        }
        // The first copy marked slots 40 and 42; the second put the tag 8 bytes
        // into slot 100, so no slot start held it: counted apart, as a floor.
        assert_eq!(COPIES[1].load(Relaxed), 2);
        assert_eq!(COPIES[2].load(Relaxed), 1);
        assert_eq!(take(base).unwrap_or_default(), []);
        MARKS.start.store(start, Release);
        assert_eq!(&heap[40 * 32..40 * 32 + 4], &crate::descriptor::VIEW_TAG.to_le_bytes());
        // The copy marked slots 40 and 42, not 41 (no view) nor 100.
        let set: Vec<usize> = {
            let guard = ADOPTED.read().unwrap();
            let a = guard.as_ref().unwrap();
            (0..1000).filter(|&i| a.slots[i].load(Relaxed) != 0).collect()
        };
        assert_eq!(set, [40, 42]);
        // (Taken as the heap at `base` would have been.)
        for i in [40, 42] {
            ADOPTED.read().unwrap().as_ref().unwrap().slots[i].store(0, Relaxed);
        }
        ADOPTED.read().unwrap().as_ref().unwrap().chunks[0].store(0, Relaxed);
        let_go(start);
        mark(start + 5 * 32);
        assert!(take(start).is_none());
        assert_eq!(MARKS.len.load(Relaxed), 0);
        // A smaller heap keeps the larger maps: a mark past it is not a slot of it.
        assert!(adopt_now(start, 4));
        mark(start + 200 * 32);
        mark(start + 2 * 32);
        assert_eq!(take(start).unwrap(), [(2, 1)]);
        let_go(start);
    }

    unsafe extern "system-unwind" fn libc_memcpy(to: *mut u8, from: *const u8, n: usize) -> *mut u8 {
        // SAFETY: the test's own ranges.
        unsafe { std::ptr::copy(from, to, n) };
        to
    }

    #[test]
    fn parts_are_apart_and_the_gaps_closed() {
        let (start, end, step) = (0x10_0000u64, 0x10_0000 + 1000 * 32, 32u64);
        let at = |slot: u64| (start + slot * step) as usize;
        // Runs 5-6, 20, 300-301: the first two are 13 slots apart, joined; the third is far.
        let runs = [(5, 2), (20, 1), (300, 2)];
        let parts = plan_parts(start, end, step, 1000, &runs, &[], 0x10000);
        assert_eq!(parts, [(at(5), at(21), false), (at(300), at(302), false)]);
        // A run past the mirrored count is cut, a run wholly past is gone.
        let parts = plan_parts(start, end, step, 302, &[(300, 5), (400, 1)], &[], 0x10000);
        assert_eq!(parts, [(at(300), at(302), false)]);
        // A fallback page (here 4 KiB = 128 slots, from slot 256) holds the run inside it, trims nothing, and is one part.
        let page = at(256);
        let parts = plan_parts(start, end, step, 1000, &[(260, 2), (380, 10)], &[page], 4096);
        assert_eq!(parts, [(at(256), at(390), true)]);
        // Disjoint, ascending, in any case.
        let parts = plan_parts(start, end, step, 1000, &[(0, 3), (200, 100), (900, 50)], &[at(128), at(256)], 4096);
        assert!(parts.windows(2).all(|w| w[0].1 <= w[1].0), "{parts:?}");
        assert!(parts.iter().all(|&(from, to, _)| from >= at(0) && to <= end as usize && from < to));
        // A page before the heap's start or past its end is cut to it.
        let parts = plan_parts(start, end, step, 1000, &[], &[start as usize - 4096, end as usize - 64], 4096);
        assert_eq!(parts, [(at(998), at(1000), true)]);
        assert!(plan_parts(start, end, step, 0, &runs, &[at(0)], 4096).is_empty());
    }

    /// A heap that starts 16 bytes into a page (its records are not aligned on
    /// the page), and only the page whose first bytes are the second half of
    /// the record across the boundary looked at: that record is read whole, as
    /// a part of its own, before the page's records. The old first slot, the
    /// page's first record to begin in it (`div_ceil`), left that record out.
    #[test]
    fn a_record_across_a_page_is_its_own_part() {
        let page = 0x20_0000u64;
        let size = 0x1_0000usize;
        let (step, count) = (32u64, 4096u32);
        let start = page - 16;
        let end = start + u64::from(count) * step;
        let parts = plan_parts(start, end, step, count, &[], &[page as usize], size);
        assert_eq!(
            parts,
            [
                ((page - 16) as usize, (page + 16) as usize, true),
                ((page + 16) as usize, (page + size as u64 - 16) as usize, true),
                ((page + size as u64 - 16) as usize, (page + size as u64 + 16) as usize, true),
            ]
        );
        // Each part starts on a record and is a whole number of them, and apart.
        assert!(parts.iter().all(|&(from, to, _)| (from as u64 - start).is_multiple_of(step) && ((to - from) as u64).is_multiple_of(step) && from < to));
        assert!(parts.windows(2).all(|w| w[0].1 <= w[1].0));
        // Both pages watched: the record across their boundary is one part.
        let parts = plan_parts(start, end, step, count, &[], &[page as usize, (page + size as u64) as usize], size);
        assert_eq!(
            parts,
            [
                ((page - 16) as usize, (page + 16) as usize, true),
                ((page + 16) as usize, (page + size as u64 - 16) as usize, true),
                ((page + size as u64 - 16) as usize, (page + size as u64 + 16) as usize, true),
                ((page + size as u64 + 16) as usize, (page + 2 * size as u64 - 16) as usize, true),
            ]
        );
    }

    #[test]
    fn a_taken_slot_is_found_in_its_run() {
        let taken = [(5, 2), (300, 1), (999, 1)];
        for (index, yes) in [(4, false), (5, true), (6, true), (7, false), (300, true), (301, false), (998, false), (999, true), (1000, false)] {
            assert_eq!(was_taken(&taken, index), yes, "{index}");
        }
        assert!(!was_taken(&[], 0));
    }

    #[test]
    fn a_view_record_is_found_off_the_slot_grid() {
        let mut bytes = [0u8; 12];
        bytes[4..8].copy_from_slice(&crate::descriptor::VIEW_TAG.to_ne_bytes());
        assert!(contains_view_tag(&bytes), "a tag one word in is still a tag");
        bytes.copy_within(4..8, 0);
        assert!(contains_view_tag(&bytes));
        assert!(!contains_view_tag(&[0u8; 12]));
        assert!(!contains_view_tag(&[0u8; 2]));
    }

    #[test]
    fn an_outside_writer_is_named_by_its_module() {
        // This test binary is a module too: a writer outside the title's image
        // must be named by the file it is in, not printed as a bare address.
        let exe = std::env::current_exe().unwrap();
        let exe = exe.file_name().unwrap().to_string_lossy().into_owned();
        let here = an_outside_writer_is_named_by_its_module as fn() as usize;
        let name = writer_name(here);
        assert!(name.starts_with(&exe), "{name} is not named by {exe}");
        assert!(name.contains('+'), "no offset in {name}");
        assert_eq!(writer_name(0), "not known (no fault on its block)");
    }
}
