//! The title's graphics heap as plain private memory, with a write-only twin
//! in the card's memory (`LEONIDA_HEAP_TWIN=1`; experimental, off by default).
//!
//! Adapted from Darner (GPL-3.0-or-later, as this layer), `crates/darner-gpu/src/heap_twin.rs` and the
//! private heap of its `darner-hle` `xmem`: the mechanism is theirs, written again here onto this layer's
//! write journal (`crate::watch`), `crate::port`'s placement and `crate::shadow::Shadow`'s in-place form.
//! Left out: their 256-byte constant buffers (`DARNER_CBV_ALIGN`, a patch of the title's code), their
//! write sites, the per-list stamps and the parallel sync.
//!
//! Off, nothing here runs: every function returns at its first look ([`asked`] false, or no range).
//!
//! On, for the build whose heap is known ([`KIND`], [`TOTAL`]), `leonida-hle`'s `xmem` makes the title's
//! graphics heap one block of private memory below 4 GiB, committed at once and watched for writes by the
//! kernel, instead of views of a section; the title's splits and page mappings in it do nothing. Its part
//! after the first [`PREFIX`] bytes (the 174 MB buffer at 0x34e10000 that `crate::port` describes, where the
//! title's ring of constants lies) gets a twin of the same size in the card's memory the CPU maps (a GPU
//! upload heap: the resizable BAR), at the same offsets. Title buffers and windows there are placed in the
//! twin: the card reads and writes the twin, the CPU keeps the title's own memory, cached, which is what
//! renderer port 1 lacked (the same heap opened in place for the card: 290 ms a frame on an RTX 4060 Ti,
//! because the CPU's 31,000 fills a frame read memory opened for the card; `d3d12/docs/findings.md`).
//! Before each host submission the 4 KiB parts the CPU wrote since are copied up ([`sync`]): one
//! write-only stream, the CPU never reads the card's memory. A thread of ours ([`ahead`]) does the same
//! each time the title submits, so that most of our submissions find theirs done.
//!
//! What the twin assumes (a run that breaks one shows a wrong picture, not a crash):
//! 1. The title does not rewrite bytes a list it submitted still reads (the console's rule). Our
//!    submissions run behind the title's: a sync copies what the title wrote since, newer than what that
//!    list was recorded against.
//! 2. A 4 KiB part the CPU wrote holds no bytes that shaders wrote and that are read later: the CPU's part
//!    is copied over them. (A title buffer copy of ours made while a submission's one asking stands is
//!    noted by `crate::watch::wrote` as its whole 64 KiB pages: those are copied up whole.)
//! 3. Nothing on the CPU needs what shaders wrote in the twin: it is never copied back.
//! 4. The physical pages the title gives for the heap stay unused, its splits and page mappings do
//!    nothing: the title must not rely on two views of the same pages in it.
//! 5. The driver offers GPU upload heaps. Without, the heap is still private memory, copied as any other.
//! 6. The twin's bytes are not counted in the card's budget.
//!
//! `LEONIDA_HEAP_TWIN_SKIP=<list>` (read once, with the twin on) keeps parts of the twinned memory out of it:
//! a title buffer or window that meets one is not placed in the twin and takes the path it took before. Items,
//! separated by `,`, `+`, `;` or spaces: a range of title addresses `<from>-<to>` in hex (`[from, to)`), or one
//! of the heap's five parts by the protection the title gives it ([`PARTS`]: `0x1004`, `0x1404`, `0x8404`,
//! `0x2404`, `0x2004`). Only the last three lie in the twin. A list that does not parse places nothing in the
//! twin (said once). Unset, nothing changes. For finding which part of the twin costs the card its time
//! (`LEONIDA_HEAP_TWIN=1` lost 34.2 to 20.6 fps on an RTX 3090): the frame-rate line says, per frame and per
//! part, what was placed and what the CPU copied up, how long the syncs asked the kernel, copied and waited for
//! one another, and how much of the copying was done ahead of the submissions. What the card reads of the twin
//! is not seen here: the line gives the bytes in use as its upper bound.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Condvar, Mutex, MutexGuard, Once, OnceLock, TryLockError};

use windows::Win32::Graphics::Direct3D12::*;

/// `LEONIDA_HEAP_TWIN=1`, read once (the heap is made once).
pub(crate) fn asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_HEAP_TWIN").is_ok_and(|v| v.trim() == "1"))
}

/// The allocation type the title asks its 32-bit graphics heap with (game_scarlett_master.exe 1.0.2.1;
/// `crate::port`).
pub(crate) const KIND: u32 = 0x4_2000;
/// Its bytes: 185 MB (0x34310000 to 0x34ea0000 in every run so far, `crate::port`).
pub(crate) const TOTAL: usize = 0xb90_0000;
/// Its first bytes, which get no twin: from 0x34310000 to the 174 MB buffer at 0x34e10000.
pub(crate) const PREFIX: usize = 0xb0_0000;

/// Whether a reservation of `size` bytes with allocation type `kind` is the known heap.
pub(crate) fn is_the_heap(kind: u32, size: usize) -> bool {
    kind == KIND && size == TOTAL
}

/// Whether `xmem` makes this reservation private memory: asked for and the known heap.
pub(crate) fn wanted(kind: u32, size: usize) -> bool {
    asked() && is_the_heap(kind, size)
}

/// The part of the private heap to twin, `[start, end)` (end 0: none), set by [`heap_private`].
static PENDING: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// The part to twin of a private heap at `[at, at + len)`: what follows [`PREFIX`].
fn twin_part(at: usize, len: usize) -> Option<(usize, usize)> {
    (len > PREFIX).then(|| (at + PREFIX, at + len))
}

/// Where the private heap starts (0: not known), for its [`PARTS`].
static BASE: AtomicU64 = AtomicU64::new(0);

/// The five parts the title makes of its heap, in the order of its `MEM_REPLACE_PLACEHOLDER` calls, as the
/// console protection it gives each and its MiB (`d3d12/docs/findings.md`, "five parts the console treats
/// apart": 10 MB 0x1004, 1 MB 0x1404, 27 MB 0x8404, 47 MB 0x2404, 100 MB 0x2004). That they lie in this order
/// from the heap's start is a hypothesis: their sizes add up to [`TOTAL`] and the 174 MB buffer of
/// `crate::port` begins where the third does ([`PREFIX`]); the skip list is said with its addresses once,
/// to be held against the `XMemVirtualAlloc` lines of the same run.
pub(crate) const PARTS: [(u32, usize); 5] = [(0x1004, 10), (0x1404, 1), (0x8404, 27), (0x2404, 47), (0x2004, 100)];
/// The index of the counters for memory outside the heap's parts.
const OUTSIDE: usize = PARTS.len();

/// The heap part `[from, to)` of protection `protect`, for a heap at `base`.
fn part_range(base: u64, protect: u32) -> Option<(u64, u64)> {
    let mut at = base;
    for &(p, mib) in &PARTS {
        let end = at + ((mib as u64) << 20);
        if p == protect {
            return Some((at, end));
        }
        at = end;
    }
    None
}

/// Which of [`PARTS`] holds title address `at` of a heap at `base` ([`OUTSIDE`]: none, or no heap).
fn part_of(base: u64, at: u64) -> usize {
    if base == 0 || at < base {
        return OUTSIDE;
    }
    let mut end = base;
    for (i, &(_, mib)) in PARTS.iter().enumerate() {
        end += (mib as u64) << 20;
        if at < end {
            return i;
        }
    }
    OUTSIDE
}

/// `f(part, bytes)` for each piece of `[from, to)` cut where [`PARTS`] of a heap at `base` meet.
fn by_part(base: u64, from: u64, to: u64, mut f: impl FnMut(usize, u64)) {
    let mut at = from;
    while at < to {
        let part = part_of(base, at);
        let end = if part == OUTSIDE {
            // Up to the heap's start, if it lies ahead.
            if base != 0 && at < base { base.min(to) } else { to }
        } else {
            part_range(base, PARTS[part].0).map_or(to, |(_, e)| e.min(to))
        };
        f(part, end - at);
        at = end;
    }
}

/// An item of `LEONIDA_HEAP_TWIN_SKIP`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Skip {
    /// One of [`PARTS`], by its protection.
    Part(u32),
    /// Title addresses `[from, to)`.
    Range(u64, u64),
}

fn hex(s: &str) -> Option<u64> {
    let s = s.trim();
    let digits = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    if digits.is_empty() {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// The items of a skip list (empty: nothing skipped), or why it does not parse.
fn parse_skip(list: &str) -> Result<Vec<Skip>, String> {
    let mut items = Vec::new();
    for item in list.split([',', '+', ';', ' ', '\t']).map(str::trim).filter(|i| !i.is_empty()) {
        if let Some((from, to)) = item.split_once('-') {
            let (Some(from), Some(to)) = (hex(from), hex(to)) else {
                return Err(format!("{item:?}: a range is <from>-<to> in hex"));
            };
            if from >= to {
                return Err(format!("{item:?}: the range is empty"));
            }
            items.push(Skip::Range(from, to));
        } else {
            match hex(item) {
                Some(p) if PARTS.iter().any(|&(q, _)| u64::from(q) == p) => items.push(Skip::Part(p as u32)),
                _ => return Err(format!("{item:?}: neither <from>-<to> nor one of the heap's parts (0x1004 0x1404 0x8404 0x2404 0x2004)")),
            }
        }
    }
    Ok(items)
}

/// The title address ranges the items stand for, for a heap at `base` (parts need one: without, none).
fn skip_ranges(items: &[Skip], base: u64) -> Vec<(u64, u64)> {
    items
        .iter()
        .filter_map(|&item| match item {
            Skip::Range(from, to) => Some((from, to)),
            Skip::Part(p) if base != 0 => part_range(base, p),
            Skip::Part(_) => None,
        })
        .collect()
}

/// Whether `[at, end)` meets one of `ranges`.
fn meets(ranges: &[(u64, u64)], at: u64, end: u64) -> bool {
    ranges.iter().any(|&(from, to)| at < to && from < end)
}

/// What the skip list keeps out of the twin, resolved once the heap is known: `None` when the list does
/// not parse (nothing is placed in the twin then).
fn skips() -> Option<&'static [(u64, u64)]> {
    static SKIPS: OnceLock<Option<Vec<(u64, u64)>>> = OnceLock::new();
    SKIPS
        .get_or_init(|| {
            let Ok(list) = std::env::var("LEONIDA_HEAP_TWIN_SKIP") else { return Some(Vec::new()) };
            match parse_skip(&list) {
                Ok(items) => {
                    let ranges = skip_ranges(&items, BASE.load(SeqCst));
                    let said: Vec<String> = ranges.iter().map(|(a, b)| format!("{a:#x}-{b:#x}")).collect();
                    tracing::info!(list, ranges = said.join(" "), "kept out of the graphics heap's twin, placed as before (LEONIDA_HEAP_TWIN_SKIP)");
                    Some(ranges)
                }
                Err(why) => {
                    tracing::warn!(list, why, "LEONIDA_HEAP_TWIN_SKIP does not parse: nothing is placed in the graphics heap's twin");
                    None
                }
            }
        })
        .as_deref()
}

/// Whether title memory `[at, end)` (whole 64 KiB pages) goes into the twin: it lies in the part to twin,
/// `[start, stop)`, and meets nothing skipped (`None`: the skip list did not parse, nothing does).
fn goes_in(start: u64, stop: u64, skipped: Option<&[(u64, u64)]>, at: u64, end: u64) -> bool {
    inside(start, stop, at, end - at) && skipped.is_some_and(|s| !meets(s, at, end))
}

/// The title's heap is private memory at `[at, at + len)` (`xmem`): its twin is made when the first
/// buffer in it is placed (the host device may not be there yet).
pub(crate) fn heap_private(at: usize, len: usize) {
    if !asked() {
        return;
    }
    let Some((start, end)) = twin_part(at, len) else { return };
    BASE.store(at as u64, SeqCst);
    PENDING[0].store(start, SeqCst);
    PENDING[1].store(end, SeqCst);
    tracing::info!(
        at = format_args!("{at:#x}"),
        mb = len >> 20,
        twin = format_args!("{start:#x}..{end:#x}"),
        "the title's graphics heap is private memory the kernel watches; its twin is made with the first buffer placed in it (LEONIDA_HEAP_TWIN)"
    );
}

struct Twin {
    /// Title memory `[start, end)`.
    start: usize,
    end: usize,
    /// The twin mapped for the CPU (written, never read).
    mapped: usize,
    heap: ID3D12Heap,
    /// Kept: the mapping lives as long as it.
    _buffer: ID3D12Resource,
    /// Of each [`CHUNK`]: whether the card reads it (something was placed there). Only those are kept up
    /// to date; the journal keeps the others' writes until they are.
    used: Vec<AtomicBool>,
    /// Of each chunk: the asking (`crate::watch`) up to which the twin holds the CPU's writes (0: none).
    after: Mutex<Vec<u64>>,
}

// SAFETY: D3D12 objects are free-threaded; `mapped` is an address.
unsafe impl Send for Twin {}
// SAFETY: as above.
unsafe impl Sync for Twin {}

/// The unit the twin keeps up to date: 2 MiB (Darner's: asking the kernel about the whole heap at once
/// took about a millisecond).
const CHUNK: usize = 2 << 20;
/// Chunks one asking covers at most (32 MiB).
const PIECE: usize = 16;

static TWIN: OnceLock<Twin> = OnceLock::new();
/// The twin's `[start, end)` for the quick look on hot paths (end 0: none).
static RANGE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Since the last line ([`STATS`]): syncs made at submissions, syncs left out (covered), 4 KiB parts copied
/// (by both), microseconds of the submissions' syncs (their waits included), askings the kernel could not
/// answer, syncs ahead, their microseconds, buffers placed, placements refused.
const SYNCS: usize = 0;
const LEFT_OUT: usize = 1;
const PARTS_COPIED: usize = 2;
const SYNC_US: usize = 3;
const UNANSWERED: usize = 4;
const AHEAD: usize = 5;
const AHEAD_US: usize = 6;
const PLACED: usize = 7;
const REFUSED: usize = 8;
/// Then: parts copied ahead (the rest at submissions); submissions' syncs that waited for the lock (the one
/// ahead held it), and their microseconds waiting; syncs ahead that waited for a submission's, and theirs;
/// microseconds asking the kernel and copying (both kinds of sync); the longest submission's sync
/// (microseconds, not per frame); bytes placed; placements kept out (`LEONIDA_HEAP_TWIN_SKIP`), their bytes;
/// bytes our steps wrote through ([`wrote_through`]); submissions' syncs that found nothing to copy.
const PARTS_AHEAD: usize = 9;
const WAITS: usize = 10;
const WAIT_US: usize = 11;
const AHEAD_WAITS: usize = 12;
const AHEAD_WAIT_US: usize = 13;
const ASK_US: usize = 14;
const COPY_US: usize = 15;
const SYNC_MAX_US: usize = 16;
const PLACED_BYTES: usize = 17;
const SKIPPED: usize = 18;
const SKIPPED_BYTES: usize = 19;
const THROUGH_BYTES: usize = 20;
const EMPTY_SYNCS: usize = 21;
static STATS: [AtomicU64; 22] = [const { AtomicU64::new(0) }; 22];
/// Per part ([`PARTS`], then [`OUTSIDE`]), since the last line: bytes the CPU put in the twin (syncs and
/// writes through), bytes placed in it.
static PART_WRITTEN: [AtomicU64; OUTSIDE + 1] = [const { AtomicU64::new(0) }; OUTSIDE + 1];
static PART_PLACED: [AtomicU64; OUTSIDE + 1] = [const { AtomicU64::new(0) }; OUTSIDE + 1];

/// `bytes` of title memory from `at` counted to its parts in `counters`.
fn count_parts(counters: &[AtomicU64; OUTSIDE + 1], at: u64, bytes: u64) {
    by_part(BASE.load(Relaxed), at, at.saturating_add(bytes), |p, n| {
        counters[p].fetch_add(n, Relaxed);
    });
}

/// [`SYNC_LOCK`], with the waits counted in `STATS[waits]` and microseconds in `STATS[wait_us]`.
fn lock_counted(waits: usize, wait_us: usize) -> MutexGuard<'static, ()> {
    match SYNC_LOCK.try_lock() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => {
            let started = std::time::Instant::now();
            let g = SYNC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            STATS[waits].fetch_add(1, Relaxed);
            STATS[wait_us].fetch_add(started.elapsed().as_micros() as u64, Relaxed);
            g
        }
    }
}

/// Whether the twin is made.
#[inline]
pub(crate) fn active() -> bool {
    RANGE[1].load(Relaxed) != 0
}

/// Whether `[at, at + len)` lies in `[start, end)` (an end of 0: nothing does).
#[inline]
fn inside(start: u64, end: u64, at: u64, len: u64) -> bool {
    end != 0 && at >= start && at.checked_add(len).is_some_and(|e| e <= end)
}

/// The twin holding `[at, at + len)`.
#[inline]
fn of(at: u64, len: u64) -> Option<&'static Twin> {
    if !inside(RANGE[0].load(Relaxed), RANGE[1].load(Relaxed), at, len) {
        return None;
    }
    TWIN.get()
}

/// Whether `[at, at + len)` lies in the part to twin, made or not.
#[inline]
fn pending_holds(at: u64, len: u64) -> bool {
    inside(PENDING[0].load(Relaxed) as u64, PENDING[1].load(Relaxed) as u64, at, len)
}

/// The 64 KiB pages around title memory `[start, start + len)`, as `[at, end)`.
fn around(start: u64, len: u64) -> (u64, u64) {
    const K64: u64 = 64 << 10;
    (start & !(K64 - 1), (start + len.max(1)).next_multiple_of(K64))
}

/// Title memory `[start, start + len)` placed in the twin, if it lies in the part to twin (the twin made
/// first if it is not); `None` leaves the caller to do what it did before (`crate::port::place_for`).
pub(crate) fn place_for(start: u64, len: u64, window: bool) -> Option<crate::inplace::Placed> {
    let (at, end) = around(start, len);
    if !pending_holds(at, end - at) {
        return None;
    }
    let skipped = skips();
    if !goes_in(PENDING[0].load(Relaxed) as u64, PENDING[1].load(Relaxed) as u64, skipped, at, end) {
        let n = STATS[SKIPPED].fetch_add(1, Relaxed) + 1;
        STATS[SKIPPED_BYTES].fetch_add(len, Relaxed);
        if n <= 8 || n.is_power_of_two() {
            tracing::info!(start = format_args!("{start:#x}"), len, window, "kept out of the graphics heap's twin, placed as before (LEONIDA_HEAP_TWIN_SKIP)");
        }
        return None;
    }
    let host = crate::host::host()?;
    ensure(host);
    let placed = place(&host.device, at, end, start);
    match placed {
        Ok(placed) => {
            crate::inplace::counted(window, len);
            STATS[PLACED_BYTES].fetch_add(len, Relaxed);
            count_parts(&PART_PLACED, start, len);
            let n = STATS[PLACED].fetch_add(1, Relaxed) + 1;
            if n <= 16 || n.is_power_of_two() {
                tracing::info!(start = format_args!("{start:#x}"), len, window, "title memory placed in the graphics heap's twin (LEONIDA_HEAP_TWIN)");
            }
            Some(placed)
        }
        Err(why) => {
            let n = STATS[REFUSED].fetch_add(1, Relaxed) + 1;
            if n <= 8 || n.is_power_of_two() {
                tracing::warn!(start = format_args!("{start:#x}"), len, window, why, "not placed in the graphics heap's twin: a copy as before (LEONIDA_HEAP_TWIN)");
            }
            None
        }
    }
}

/// Makes the twin of the pending part, once.
fn ensure(host: &crate::host::Host) {
    static TRIED: Once = Once::new();
    TRIED.call_once(|| {
        let (start, end) = (PENDING[0].load(SeqCst), PENDING[1].load(SeqCst));
        if let Err(why) = make(host, start, end) {
            tracing::warn!(why, "no twin of the title's graphics heap: its copies are made as for other memory (LEONIDA_HEAP_TWIN)");
        }
    });
}

fn make(host: &crate::host::Host, start: usize, end: usize) -> Result<(), String> {
    if end <= start {
        return Err("no heap".into());
    }
    if !host.mapped_card_memory() {
        return Err("the driver has no GPU upload heaps (no resizable BAR)".into());
    }
    // (Asked once now: the journal holds the writes since the heap was made, which the first sync
    // copies with every chunk's asking at 0.)
    if crate::watch::writes(start, end, false).is_none() {
        return Err("the kernel does not watch its writes".into());
    }
    let len = end - start;
    // (A heap's memory starts zeroed, as the title's fresh memory is.)
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: len as u64,
        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    unsafe { host.device.CreateHeap(&desc, &mut heap) }.map_err(|e| format!("no GPU upload heap of {} MB: {e}", len >> 20))?;
    let heap = heap.ok_or("no heap")?;
    let buffer = place_plain(&host.device, &heap, 0, len as u64).map_err(|e| format!("no buffer: {e}"))?;
    let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
    let none = D3D12_RANGE { Begin: 0, End: 0 };
    // SAFETY: a live buffer in a CPU-visible heap.
    unsafe { buffer.Map(0, Some(&none), Some(&mut data)) }.map_err(|e| format!("not mapped: {e}"))?;
    crate::host::name(&buffer, || format!("twin of the title's graphics heap {start:#x}+{len:#x}"));
    let chunks = len.div_ceil(CHUNK);
    let twin = Twin {
        start,
        end,
        mapped: data as usize,
        heap,
        _buffer: buffer,
        used: (0..chunks).map(|_| AtomicBool::new(false)).collect(),
        after: Mutex::new(vec![0; chunks]),
    };
    if TWIN.set(twin).is_err() {
        return Err("a twin is made already".into());
    }
    RANGE[0].store(start as u64, SeqCst);
    RANGE[1].store(end as u64, SeqCst);
    ahead();
    tracing::info!(
        start = format_args!("{start:#x}"),
        mb = len >> 20,
        "the title's graphics heap: a twin in the card's memory, written by the CPU before submissions (LEONIDA_HEAP_TWIN)"
    );
    Ok(())
}

/// A buffer over `size` bytes of `heap` from `offset`, which shaders may read and write.
fn place_plain(device: &ID3D12Device, heap: &ID3D12Heap, offset: u64, size: u64) -> windows::core::Result<ID3D12Resource> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut placed: Option<ID3D12Resource> = None;
    // SAFETY: plain creation in a live heap.
    unsafe { device.CreatePlacedResource(heap, offset, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut placed)? };
    placed.ok_or_else(windows::core::Error::empty)
}

/// A buffer over title memory `[at, end)` (64 KiB aligned) in the twin, for the title memory from `start`.
fn place(device: &ID3D12Device, at: u64, end: u64, start: u64) -> Result<crate::inplace::Placed, String> {
    let t = of(at, end - at).ok_or("no twin")?;
    // (The card reads it from now on: its chunks are kept up to date.)
    note_used(t, at as usize, (end - at) as usize);
    let buffer = place_plain(device, &t.heap, at - t.start as u64, end - at).map_err(|e| e.to_string())?;
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() } + (start - at);
    Ok(crate::inplace::Placed { buffer, heap: t.heap.clone(), gpu, bias: start - at, card_side: true })
}

/// The chunks of a twin from `start` with `chunks` of them that hold `[at, at + len)` (a `len` of 0
/// counts as one byte), as `first..=last`.
fn chunk_span(start: usize, chunks: usize, at: usize, len: usize) -> (usize, usize) {
    let len = len.max(1);
    let first = (at - start) / CHUNK;
    let last = ((at + len - 1 - start) / CHUNK).min(chunks - 1);
    (first, last)
}

fn note_used(t: &Twin, at: usize, len: usize) {
    let (first, last) = chunk_span(t.start, t.used.len(), at, len);
    for used in &t.used[first..=last] {
        // A chunk the card reads from now on was never synced: the next sync is not left out, even if one
        // since the title's latest submission is complete (it left this chunk out).
        if !used.swap(true, SeqCst) {
            OURS.store(true, SeqCst);
        }
    }
}

/// The title's submissions, counted ([`title_submits`]), and the count read when the last complete
/// sync began: what the title wrote before a submission counted up to it is in the twin.
static SEQ: AtomicU64 = AtomicU64::new(0);
static SYNCED: AtomicU64 = AtomicU64::new(0);
/// Steps of ours wrote title memory, where is not known, since the last sync.
static OURS: AtomicBool = AtomicBool::new(false);

/// The title submits (its `ExecuteCommandLists`): counted, and the thread ahead woken.
pub(crate) fn title_submits() {
    if !active() {
        return;
    }
    SEQ.fetch_add(1, SeqCst);
    WAKE.1.notify_one();
}

/// A step of ours wrote title memory somewhere: the next sync is not left out.
pub(crate) fn ours() {
    if active() {
        OURS.store(true, SeqCst);
    }
}

/// Whether a host submission's sync can be left out: none of our steps wrote since, the title submitted
/// at least once, and a sync begun after the title's latest submission (`seq`, which is at least the one
/// of every list in it) was complete. (Darner stamps each list with its own submission; the latest is a
/// count no lower, so this leaves out fewer, never more.)
fn covered(ours: bool, seq: u64, synced: u64) -> bool {
    !ours && seq != 0 && synced >= seq
}

/// One sync at a time.
static SYNC_LOCK: Mutex<()> = Mutex::new(());
/// Wakes [`ahead`] when the title submits.
static WAKE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// Before a host submission: the 4 KiB parts of twinned memory the CPU wrote since the last sync are
/// copied up, unless a sync covered them already.
pub(crate) fn sync() {
    if !active() {
        return;
    }
    let ours = OURS.swap(false, SeqCst);
    if covered(ours, SEQ.load(SeqCst), SYNCED.load(SeqCst)) {
        STATS[LEFT_OUT].fetch_add(1, Relaxed);
        return;
    }
    let started = std::time::Instant::now();
    // The one ahead ([`ahead`]) may be covering it.
    let _one = lock_counted(WAITS, WAIT_US);
    if covered(ours, SEQ.load(SeqCst), SYNCED.load(SeqCst)) {
        STATS[LEFT_OUT].fetch_add(1, Relaxed);
    } else {
        // (Not all answered: what is pending keeps the next sync from being left out.)
        let (all, copied) = sync_all();
        if !all {
            OURS.store(true, SeqCst);
        }
        if copied == 0 {
            STATS[EMPTY_SYNCS].fetch_add(1, Relaxed);
        }
        STATS[SYNCS].fetch_add(1, Relaxed);
    }
    let us = started.elapsed().as_micros() as u64;
    STATS[SYNC_US].fetch_add(us, Relaxed);
    STATS[SYNC_MAX_US].fetch_max(us, Relaxed);
}

/// The twin brought up to date (the lock held): false if the kernel could not answer for some of it, and
/// the 4 KiB parts copied.
fn sync_all() -> (bool, u64) {
    // (Read before the kernel is asked: what the title wrote before this count is in its answer.)
    let seq = SEQ.load(SeqCst);
    let Some(t) = TWIN.get() else { return (true, 0) };
    let (all, copied) = sync_twin(t);
    if all {
        SYNCED.fetch_max(seq, SeqCst);
    }
    (all, copied)
}

/// A thread of ours syncing the twin each time the title submits, ahead of our submissions.
fn ahead() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("leonida-heap-twin".into()).spawn(|| {
            loop {
                {
                    let mut g = WAKE.0.lock().unwrap_or_else(|e| e.into_inner());
                    while SEQ.load(SeqCst) <= SYNCED.load(SeqCst) {
                        g = WAKE.1.wait_timeout(g, std::time::Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
                    }
                }
                let started = std::time::Instant::now();
                let (all, copied) = {
                    let _one = lock_counted(AHEAD_WAITS, AHEAD_WAIT_US);
                    sync_all()
                };
                STATS[PARTS_AHEAD].fetch_add(copied, Relaxed);
                STATS[AHEAD].fetch_add(1, Relaxed);
                STATS[AHEAD_US].fetch_add(started.elapsed().as_micros() as u64, Relaxed);
                // (The kernel did not answer: not again at once, the submissions' own syncs ask meanwhile.)
                if !all {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
        });
    });
}

/// The runs of used chunks among `n` (`used(c)`), each of one asking (`epoch(c)`: a run never mixes two,
/// so an old write of the CPU is not copied again over what shaders wrote since) and of `most` chunks at
/// most, as `(first, end)`.
fn pieces(n: usize, used: impl Fn(usize) -> bool, epoch: impl Fn(usize) -> u64, most: usize) -> Vec<(usize, usize)> {
    let mut pieces = Vec::new();
    let mut c = 0;
    while c < n {
        if !used(c) {
            c += 1;
            continue;
        }
        let first = c;
        while c < n && c - first < most && used(c) && epoch(c) == epoch(first) {
            c += 1;
        }
        pieces.push((first, c));
    }
    pieces
}

/// [`sync`] of the twin, piece by piece: false if the kernel could not answer for some of it, and the 4 KiB
/// parts copied.
fn sync_twin(t: &Twin) -> (bool, u64) {
    let mut after = t.after.lock().unwrap_or_else(|e| e.into_inner());
    let runs = pieces(t.used.len(), |c| t.used[c].load(SeqCst), |c| after[c], PIECE);
    let mut all = true;
    let mut copied = 0;
    for (first, end) in runs {
        let since = after[first];
        let (from, to) = (t.start + first * CHUNK, (t.start + end * CHUNK).min(t.end));
        // SAFETY: `[from, to)` lies in the twin, which is mapped for as long as the process.
        match unsafe { sync_range(from, to, t.mapped + (from - t.start), since) } {
            Some((now, parts)) => {
                after[first..end].iter_mut().for_each(|a| *a = now);
                copied += parts;
            }
            None => {
                STATS[UNANSWERED].fetch_add(1, Relaxed);
                all = false;
            }
        }
    }
    (all, copied)
}

/// Copies up what the CPU wrote in title memory `[from, to)` after the asking `since`, to `twin` (the
/// twin's byte for `from`); the asking it stands under now and the 4 KiB parts copied (`None`: the kernel
/// could not answer).
///
/// # Safety
/// `[from, to)` is committed memory the kernel watches, and `twin` has room for `to - from` bytes.
unsafe fn sync_range(from: usize, to: usize, twin: usize, since: u64) -> Option<(u64, u64)> {
    let asked = std::time::Instant::now();
    let answer = crate::watch::writes(from, to, false);
    // Only the pages found written after `since`, and of each the 4 KiB parts written since.
    let answer = answer.map(|(now, pages)| {
        let pages: Vec<(usize, u64)> = pages.into_iter().filter(|&(_, asking)| asking > since).map(|(p, _)| (p, since)).collect();
        let parts = crate::watch::parts_written(&pages);
        (now, pages, parts)
    });
    STATS[ASK_US].fetch_add(asked.elapsed().as_micros() as u64, Relaxed);
    let (now, pages, parts) = answer?;
    let pages: Vec<usize> = pages.iter().map(|&(p, _)| p).collect();
    let copying = std::time::Instant::now();
    let mut copied = 0u64;
    for (a, b) in copy_runs(&pages, &parts, from, to) {
        // SAFETY: `[a, b)` lies in `[from, to)`; the caller's promise.
        unsafe { std::ptr::copy_nonoverlapping(a as *const u8, (twin + (a - from)) as *mut u8, b - a) };
        copied += (b - a).div_ceil(4096) as u64;
        count_parts(&PART_WRITTEN, a as u64, (b - a) as u64);
    }
    STATS[COPY_US].fetch_add(copying.elapsed().as_micros() as u64, Relaxed);
    STATS[PARTS_COPIED].fetch_add(copied, Relaxed);
    Some((now, copied))
}

/// The byte ranges to copy for written `pages` (`crate::watch::PAGE` page numbers, each with its written
/// 4 KiB parts in `parts`, a bit each), joined where they follow one another and cut to `[from, to)`.
fn copy_runs(pages: &[usize], parts: &[u16], from: usize, to: usize) -> Vec<(usize, usize)> {
    let page = crate::watch::PAGE;
    let part = page / 16;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (&p, &mask) in pages.iter().zip(parts) {
        for k in (0..16).filter(|k| mask >> k & 1 != 0) {
            let at = p * page + k * part;
            match runs.last_mut() {
                Some((_, e)) if *e == at => *e = at + part,
                _ => runs.push((at, at + part)),
            }
        }
    }
    runs.into_iter().map(|(a, b)| (a.max(from), b.min(to))).filter(|(a, b)| b > a).collect()
}

/// A step of ours copied `len` bytes into title memory at `at`: the same bytes go into the twin now, if
/// it has them.
pub(crate) fn wrote_through(at: usize, len: usize) {
    let Some(t) = of(at as u64, len as u64) else { return };
    // SAFETY: the title's memory just written and the twin at the same offset, both inside the twin's range.
    unsafe { std::ptr::copy_nonoverlapping(at as *const u8, (t.mapped + (at - t.start)) as *mut u8, len) };
    STATS[THROUGH_BYTES].fetch_add(len as u64, Relaxed);
    count_parts(&PART_WRITTEN, at as u64, len as u64);
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if !active() {
        return;
    }
    let frames = frames.max(1e-9);
    let longest = STATS[SYNC_MAX_US].swap(0, Relaxed) as f64 / 1000.0;
    let s = STATS.each_ref().map(|s| s.swap(0, Relaxed) as f64 / frames);
    let mb = |bytes: f64| bytes / f64::from(1 << 20);
    let per_part = |counters: &[AtomicU64; OUTSIDE + 1]| {
        let taken = counters.each_ref().map(|c| c.swap(0, Relaxed) as f64 / frames);
        let mut said: Vec<String> = PARTS.iter().zip(&taken).filter(|(_, n)| **n > 0.0).map(|((p, _), n)| format!("{p:#x} {:.2}", mb(*n))).collect();
        if taken[OUTSIDE] > 0.0 {
            said.push(format!("outside {:.2}", mb(taken[OUTSIDE])));
        }
        if said.is_empty() { "none".to_string() } else { said.join(", ") }
    };
    let (written, placed) = (per_part(&PART_WRITTEN), per_part(&PART_PLACED));
    let in_use = TWIN.get().map_or(0, |t| t.used.iter().filter(|u| u.load(Relaxed)).count() * CHUNK);
    let ahead_share = if s[PARTS_COPIED] > 0.0 { 100.0 * s[PARTS_AHEAD] / s[PARTS_COPIED] } else { 0.0 };
    tracing::info!(
        "the twin of the title's graphics heap (LEONIDA_HEAP_TWIN=1), per frame: {:.1} syncs ({:.1} left out, covered), {:.0} parts of 4 KiB \
         copied ({:.1} MB), {:.2} ms; {:.1} askings the kernel could not answer; ahead: {:.1} syncs, {:.2} ms; {:.1} buffers placed, {:.1} refused; \
         copied ahead {:.0} % ({:.1} MB ahead, {:.1} MB at submissions, {:.1} submission syncs found nothing); waits for the other sync: \
         {:.1} at submissions ({:.2} ms), {:.1} ahead ({:.2} ms); kernel askings {:.2} ms, copies {:.2} ms (both kinds), longest submission sync \
         {:.2} ms; CPU writes into the twin by part, MB: {written} (of them through our steps {:.2}); placed {:.2} MB by part, MB: {placed}; \
         kept out (LEONIDA_HEAP_TWIN_SKIP): {:.1} placements, {:.2} MB; card reads of the twin are not counted here, at most the {:.0} MB in use",
        s[SYNCS],
        s[LEFT_OUT],
        s[PARTS_COPIED],
        mb(s[PARTS_COPIED] * 4096.0),
        s[SYNC_US] / 1000.0,
        s[UNANSWERED],
        s[AHEAD],
        s[AHEAD_US] / 1000.0,
        s[PLACED],
        s[REFUSED],
        ahead_share,
        mb(s[PARTS_AHEAD] * 4096.0),
        mb((s[PARTS_COPIED] - s[PARTS_AHEAD]).max(0.0) * 4096.0),
        s[EMPTY_SYNCS],
        s[WAITS],
        s[WAIT_US] / 1000.0,
        s[AHEAD_WAITS],
        s[AHEAD_WAIT_US] / 1000.0,
        s[ASK_US] / 1000.0,
        s[COPY_US] / 1000.0,
        longest,
        mb(s[THROUGH_BYTES]),
        mb(s[PLACED_BYTES]),
        s[SKIPPED],
        mb(s[SKIPPED_BYTES]),
        mb(in_use as f64),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_known_heap_is_wanted() {
        assert!(is_the_heap(0x4_2000, 0xb90_0000));
        assert!(!is_the_heap(0x4_2000, 0xb90_0000 + 0x1_0000));
        assert!(!is_the_heap(0x2040_6000, 0xb90_0000));
        // The 174 MB buffer of `crate::port` starts where the twin does.
        assert_eq!(0x3431_0000 + PREFIX, 0x34e1_0000);
        assert_eq!(twin_part(0x3431_0000, TOTAL), Some((0x34e1_0000, 0x3431_0000 + TOTAL)));
        assert_eq!(twin_part(0x3431_0000, PREFIX), None);
    }

    #[test]
    fn off_unless_asked() {
        // Tests do not set the switch: nothing is wanted, made or placed, and every hot path's look says so.
        if asked() {
            return;
        }
        assert!(!wanted(KIND, TOTAL));
        heap_private(0x3431_0000, TOTAL);
        assert_eq!(PENDING[1].load(SeqCst), 0);
        assert!(!active());
        assert!(of(0x34e1_0000, 0x100).is_none());
        assert!(place_for(0x34e1_0000, 0x100, false).is_none());
        title_submits();
        ours();
        sync();
        assert_eq!(SEQ.load(SeqCst), 0);
        assert!(!OURS.load(SeqCst));
    }

    #[test]
    fn the_heap_parts_add_up() {
        let base = 0x3431_0000;
        let mib: usize = PARTS.iter().map(|&(_, m)| m).sum();
        assert_eq!(mib << 20, TOTAL);
        // The twin begins where the third part does: the first two are not in it.
        assert_eq!(part_range(base, 0x8404), Some((base + PREFIX as u64, base + PREFIX as u64 + (27 << 20))));
        assert_eq!(part_range(base, 0x1404), Some((base + (10 << 20), base + (11 << 20))));
        assert_eq!(part_range(base, 0x2004).map(|(_, e)| e), Some(base + TOTAL as u64));
        assert_eq!(part_range(base, 0x4000), None);
        assert_eq!(part_of(base, base), 0);
        assert_eq!(part_of(base, base + PREFIX as u64), 2);
        assert_eq!(part_of(base, base + TOTAL as u64 - 1), 4);
        assert_eq!(part_of(base, base + TOTAL as u64), OUTSIDE);
        assert_eq!(part_of(base, base - 1), OUTSIDE);
        assert_eq!(part_of(0, base), OUTSIDE);
    }

    #[test]
    fn bytes_are_cut_where_parts_meet() {
        let base = 0x3431_0000u64;
        let edge = base + PREFIX as u64 + (27 << 20);
        let mut got = Vec::new();
        by_part(base, edge - 0x1000, edge + 0x3000, |p, n| got.push((p, n)));
        assert_eq!(got, vec![(2, 0x1000), (3, 0x3000)]);
        got.clear();
        by_part(base, base - 0x2000, base + 0x1000, |p, n| got.push((p, n)));
        assert_eq!(got, vec![(OUTSIDE, 0x2000), (0, 0x1000)]);
        got.clear();
        by_part(0, 0x1000, 0x5000, |p, n| got.push((p, n)));
        assert_eq!(got, vec![(OUTSIDE, 0x4000)]);
        got.clear();
        by_part(base, 0x1000, 0x1000, |p, n| got.push((p, n)));
        assert!(got.is_empty());
    }

    #[test]
    fn skip_lists_parse() {
        assert_eq!(parse_skip(""), Ok(vec![]));
        assert_eq!(parse_skip("  "), Ok(vec![]));
        assert_eq!(parse_skip("0x2404,0x2004"), Ok(vec![Skip::Part(0x2404), Skip::Part(0x2004)]));
        assert_eq!(parse_skip("2404 + 0X2004"), Ok(vec![Skip::Part(0x2404), Skip::Part(0x2004)]));
        assert_eq!(parse_skip("0x34e10000-0x36910000"), Ok(vec![Skip::Range(0x34e1_0000, 0x3691_0000)]));
        assert_eq!(
            parse_skip("34e10000-36910000; 0x2004"),
            Ok(vec![Skip::Range(0x34e1_0000, 0x3691_0000), Skip::Part(0x2004)])
        );
        assert!(parse_skip("0x2405").is_err(), "not a part");
        assert!(parse_skip("wc").is_err());
        assert!(parse_skip("0x2000-0x1000").is_err(), "empty range");
        assert!(parse_skip("0x1000-0x1000").is_err());
        assert!(parse_skip("0x1000-").is_err());
        assert!(parse_skip("-0x1000").is_err());
        assert!(parse_skip("0x1000-0xzz").is_err());
        assert!(parse_skip("0x2004,nonsense").is_err(), "one bad item spoils the list");
    }

    #[test]
    fn skip_items_become_ranges() {
        let base = 0x3431_0000u64;
        let items = [Skip::Part(0x2404), Skip::Range(0x1000, 0x2000)];
        let s = base + PREFIX as u64 + (27 << 20);
        assert_eq!(skip_ranges(&items, base), vec![(s, s + (47 << 20)), (0x1000, 0x2000)]);
        // No heap known: parts stand for nothing, ranges still do.
        assert_eq!(skip_ranges(&items, 0), vec![(0x1000, 0x2000)]);
        assert!(skip_ranges(&[], base).is_empty());
    }

    #[test]
    fn what_goes_in_the_twin() {
        let base = 0x3431_0000u64;
        let (start, stop) = (base + PREFIX as u64, base + TOTAL as u64);
        let k64 = 0x1_0000u64;
        // No list: all of the part to twin, nothing outside it.
        let none: &[(u64, u64)] = &[];
        assert!(goes_in(start, stop, Some(none), start, start + k64));
        assert!(goes_in(start, stop, Some(none), stop - k64, stop));
        assert!(!goes_in(start, stop, Some(none), start - k64, start));
        assert!(!goes_in(start, stop, Some(none), stop - k64, stop + k64));
        assert!(!goes_in(0, 0, Some(none), start, start + k64), "no twin pending");
        // The plan's R2: only (a) in the twin, 0x2404 and 0x2004 kept out.
        let r2 = skip_ranges(&parse_skip("0x2404,0x2004").unwrap(), base);
        let edge = start + (27 << 20);
        assert!(goes_in(start, stop, Some(&r2), start, start + k64));
        assert!(goes_in(start, stop, Some(&r2), edge - k64, edge));
        assert!(!goes_in(start, stop, Some(&r2), edge, edge + k64));
        assert!(!goes_in(start, stop, Some(&r2), stop - k64, stop));
        // A buffer across the edge meets a kept-out part: out whole.
        assert!(!goes_in(start, stop, Some(&r2), edge - k64, edge + k64));
        // A range kept out by addresses.
        let by_hand = [(start + k64, start + 2 * k64)];
        assert!(goes_in(start, stop, Some(&by_hand), start, start + k64));
        assert!(!goes_in(start, stop, Some(&by_hand), start, start + 2 * k64));
        assert!(goes_in(start, stop, Some(&by_hand), start + 2 * k64, start + 3 * k64));
        // A list that does not parse: nothing goes in.
        assert!(!goes_in(start, stop, None, start, start + k64));
    }

    #[test]
    fn ranges_meet() {
        assert!(meets(&[(0x1000, 0x2000)], 0x1fff, 0x3000));
        assert!(!meets(&[(0x1000, 0x2000)], 0x2000, 0x3000));
        assert!(!meets(&[(0x1000, 0x2000)], 0x0, 0x1000));
        assert!(meets(&[(0x5000, 0x6000), (0x1000, 0x2000)], 0x0, 0x1001));
        assert!(!meets(&[], 0, u64::MAX));
    }

    #[test]
    fn ranges_inside() {
        assert!(inside(0x1000, 0x3000, 0x1000, 0x2000));
        assert!(inside(0x1000, 0x3000, 0x2fff, 1));
        assert!(!inside(0x1000, 0x3000, 0x2fff, 2));
        assert!(!inside(0x1000, 0x3000, 0xfff, 1));
        assert!(!inside(0, 0, 0, 0));
        assert!(!inside(0x1000, u64::MAX, u64::MAX - 1, 4));
    }

    #[test]
    fn placements_cover_whole_64k_pages() {
        assert_eq!(around(0x34e1_0040, 0x100), (0x34e1_0000, 0x34e2_0000));
        assert_eq!(around(0x34e1_0000, 0x1_0000), (0x34e1_0000, 0x34e2_0000));
        assert_eq!(around(0x34e1_ffff, 2), (0x34e1_0000, 0x34e3_0000));
        assert_eq!(around(0x34e1_0000, 0), (0x34e1_0000, 0x34e2_0000));
    }

    #[test]
    fn chunks_of_a_range() {
        let start = 0x1000_0000;
        assert_eq!(chunk_span(start, 8, start, 0), (0, 0));
        assert_eq!(chunk_span(start, 8, start, CHUNK), (0, 0));
        assert_eq!(chunk_span(start, 8, start, CHUNK + 1), (0, 1));
        assert_eq!(chunk_span(start, 8, start + CHUNK - 1, 2), (0, 1));
        assert_eq!(chunk_span(start, 2, start + CHUNK, 4 * CHUNK), (1, 1));
    }

    #[test]
    fn pieces_are_used_runs_of_one_epoch() {
        let used = [false, true, true, true, false, true, false, false, true, true];
        let at = |c: usize| used[c];
        assert_eq!(pieces(used.len(), at, |_| 0, usize::MAX), vec![(1, 4), (5, 6), (8, 10)]);
        assert_eq!(pieces(used.len(), at, |_| 0, 2), vec![(1, 3), (3, 4), (5, 6), (8, 10)]);
        assert!(pieces(4, |_| false, |_| 0, 16).is_empty());
        // Two epochs in one run of used chunks: cut where they differ.
        let epochs = [0, 7, 7, 9, 0, 0, 0, 0, 3, 3];
        assert_eq!(pieces(used.len(), at, |c| epochs[c], usize::MAX), vec![(1, 3), (3, 4), (5, 6), (8, 10)]);
    }

    #[test]
    fn written_parts_become_joined_copies() {
        let page = crate::watch::PAGE;
        let part = page / 16;
        let runs = copy_runs(&[2, 3], &[0b1000_0000_0000_0011, 1], 0, usize::MAX);
        assert_eq!(runs, vec![(2 * page, 2 * page + 2 * part), (2 * page + 15 * part, 3 * page + part)]);
        let runs = copy_runs(&[2], &[u16::MAX], 2 * page + part / 2, 2 * page + part);
        assert_eq!(runs, vec![(2 * page + part / 2, 2 * page + part)]);
        assert!(copy_runs(&[2], &[1], 3 * page, 4 * page).is_empty());
        assert!(copy_runs(&[2], &[0], 0, usize::MAX).is_empty());
    }

    #[test]
    fn a_sync_is_left_out_only_when_covered() {
        assert!(covered(false, 5, 5));
        assert!(covered(false, 5, 7));
        assert!(!covered(false, 5, 4));
        assert!(!covered(true, 5, 9));
        assert!(!covered(false, 0, 9));
    }

    /// Write-watched private memory from [`watched`], its first byte at `.0`; let go when dropped.
    struct Watched(usize);

    impl Drop for Watched {
        fn drop(&mut self) {
            use windows_sys::Win32::System::Memory as mem;
            // SAFETY: the allocation `watched` made, which nothing uses once its owner is dropped.
            unsafe { mem::VirtualFree(self.0 as *mut _, 0, mem::MEM_RELEASE) };
        }
    }

    /// Write-watched private memory of `len` bytes, as `xmem` makes the heap, at `at` if that is free (0:
    /// anywhere); `None` if there is none.
    fn watched(at: usize, len: usize) -> Option<Watched> {
        use windows_sys::Win32::System::Memory as mem;
        const MEM_WRITE_WATCH: u32 = 0x20_0000;
        // SAFETY: a plain allocation.
        let made = unsafe {
            mem::VirtualAlloc(at as *const _, len, mem::MEM_RESERVE | mem::MEM_COMMIT | MEM_WRITE_WATCH, mem::PAGE_READWRITE)
        } as usize;
        (made != 0).then_some(Watched(made))
    }

    /// Write-watched private memory, as `xmem` makes the heap: see [`only_the_parts_written_since`].
    #[test]
    fn a_sync_copies_only_the_parts_written_since() {
        let memory = watched(0, 4 * crate::watch::PAGE).expect("memory");
        only_the_parts_written_since(memory.0);
    }

    /// The same where memory freed since was written and noted in the journal, as the placed descriptor
    /// heaps' tests leave it (16 bytes in part 0 of their first page, 16 across their first two pages):
    /// the syncs copy only what was written in the memory there now.
    #[test]
    fn a_sync_copies_only_the_parts_written_since_where_freed_memory_was_noted() {
        let page = crate::watch::PAGE;
        let len = 4 * page;
        // (Another thread may take the address between the release and the allocation: then again.)
        let memory = (0..100)
            .find_map(|_| {
                let old = watched(0, len).expect("memory");
                let at = old.0;
                // SAFETY: inside the memory just made.
                unsafe {
                    std::ptr::write_bytes((at + 80) as *mut u8, 0x5a, 16);
                    std::ptr::write_bytes((at + page - 8) as *mut u8, 0x5a, 16);
                }
                // Noted in the journal, as the descriptor heaps' tracking notes them.
                assert!(crate::watch::writes(at, at + len, false).is_some_and(|(_, pages)| !pages.is_empty()));
                drop(old);
                // (Asked for at an address on the allocation grain, the kernel gives that address or none; the
                // filter only makes sure.)
                watched(at, len).filter(|again| again.0 == at)
            })
            .expect("fresh memory where memory was freed");
        only_the_parts_written_since(memory.0);
    }

    /// Only what the CPU wrote in the four pages from `at` after an asking reaches the twin at the next
    /// sync, by 4 KiB parts, and a second sync with nothing written copies nothing. Last, a sync from 0
    /// brings what was written into an empty twin.
    fn only_the_parts_written_since(at: usize) {
        let page = crate::watch::PAGE;
        let len = 4 * page;
        assert_eq!(at % page, 0);
        let mut twin = vec![0u8; len];
        let tw = twin.as_mut_ptr() as usize;
        // The asking the syncs count from, with nothing copied. Not a sync from 0: that copies every part the
        // journal holds written at these addresses, and the journal is the process's, so it may hold notes of
        // memory freed here before (other tests leave them). Copying reads those parts, and Windows counts the
        // first touch of a page, a read too, as a write: the next sync would copy them again.
        let (first, _) = crate::watch::writes(at, at + len, false).expect("the kernel watches it");
        // Two writes: one byte in page 1, part 3; a whole part in page 2, part 0.
        // SAFETY: inside the caller's memory.
        unsafe {
            *((at + page + 3 * 4096 + 17) as *mut u8) = 0xa5;
            std::ptr::write_bytes((at + 2 * page) as *mut u8, 0x3c, 4096);
        }
        // SAFETY: as above.
        let (second, copied) = unsafe { sync_range(at, at + len, tw, first) }.expect("answered");
        assert_eq!(copied, 2, "one part of page 1, one of page 2");
        assert!(second > first);
        assert_eq!(twin[page + 3 * 4096 + 17], 0xa5);
        assert!(twin[2 * page..2 * page + 4096].iter().all(|&b| b == 0x3c));
        // A part not written stays as the twin had it (zero), even where the CPU's memory is not: written
        // here behind the watch's back would be another story, so the twin is changed instead.
        twin[3 * page] = 0x77;
        // SAFETY: as above.
        let (third, copied) = unsafe { sync_range(at, at + len, tw, second) }.expect("answered");
        assert_eq!(copied, 0);
        assert!(third >= second);
        assert_eq!(twin[3 * page], 0x77, "nothing written since: nothing copied");
        // A sync from 0, as a chunk's first: what was written here reaches a twin that has none of it, and the
        // asking moves on. (It may copy more: notes of memory freed here before; so no exact count.)
        let mut empty = vec![0u8; len];
        // SAFETY: as above; `empty` has `len` bytes.
        let (fourth, copied) = unsafe { sync_range(at, at + len, empty.as_mut_ptr() as usize, 0) }.expect("answered");
        assert!(fourth > third);
        assert!(copied >= 2);
        assert_eq!(empty[page + 3 * 4096 + 17], 0xa5);
        assert!(empty[2 * page..2 * page + 4096].iter().all(|&b| b == 0x3c));
    }
}
