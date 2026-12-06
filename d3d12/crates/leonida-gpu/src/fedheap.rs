//! The title's graphics heap fed by the title's own statements (`LEONIDA_EVENT_MEMORY=1` or `=check`, read once;
//! off by default; `crate::event_memory`).
//!
//! Off, nothing here runs: every entry returns at its first look.
//!
//! On, for the build whose heap is known (`crate::heap_twin::KIND`, `TOTAL`), the part of the heap after its first
//! `crate::heap_twin::PREFIX` bytes (the fed part) is kept in one buffer in the card's memory (a default heap of the
//! same size, at the same offsets). Title buffers and windows there are placed in it ([`place_for`]). The CPU keeps
//! the title's own memory; nothing is watched there ([`holds`]: `crate::watch::writes` says nothing written), nothing
//! is read back from the card and nothing is compared. Instead the loader's detours of the title's functions after
//! which a range of the heap is final (`leonida_loader::heap_events`) say so ([`written`]): the range is cut to the
//! fed part, less the ranges only the card writes ([`cards_own`]), its bytes are copied at once into upload memory
//! (arenas reused once the submission that carried them is finished), and a copy into the card buffer is queued.
//! The queued copies go first among the lists of the next host submission ([`send`]); the list that carries them
//! ends with the card buffer back to COMMON and an aliasing barrier (the title's buffers are placed over the same
//! heap).
//!
//! Nothing is taken over before the loader says that every detour is placed ([`hooked`]): with one missing, the heap
//! is kept as without the switch (a range written without a statement would never reach the card). The twin of the
//! heap (`LEONIDA_HEAP_TWIN=1`, `crate::heap_twin`) keeps the same memory another way: with it on, nothing here
//! runs (said once).
//!
//! With `=check` in diagnostics builds, a model of what was sent (a copy of the fed part as the card buffer should
//! hold it, and which 4 KiB pages were ever sent) is compared with title memory at each flip of the frame heaps
//! ([`flipped`]), one window of [`CHECK_WINDOW`] bytes a flip, and the frame line says what differs ([`report`]).
//! Bytes the title wrote whose statement has not come yet differ too: a difference that stays is what counts.
//!
//! What it assumes (a run that breaks one shows a wrong picture, not a crash):
//! 1. Every write of the title into the fed part, other than the card's, is followed by a statement before a list
//!    that reads it is submitted.
//! 2. The title does not rewrite bytes a list it submitted still reads (the console's rule): the copy taken at the
//!    statement is the one that list wants.
//! 3. The ranges only the card writes are said before the card writes them, and the CPU never needs those bytes.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

/// The events, numbered as the loader numbers them (`leonida_loader::heap_events::Event`), then [`LAYER`], ours.
pub(crate) const EVENTS: [&str; 10] = [
    "write-back",
    "flip",
    "transient release",
    "kick",
    "enqueue",
    "material constants",
    "record pool",
    "draw record",
    "view instances",
    "layer",
];
/// Our own copies into title memory ([`layer_wrote`]).
const LAYER: u8 = 9;

/// The fed part `[start, end)` of the heap (end 0: none), noted at its reservation ([`reserved`]).
static FED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// The loader placed every detour ([`hooked`]).
static HOOKED: AtomicBool = AtomicBool::new(false);
/// Copies queued and not sent (a look without the lock in [`send`]).
static QUEUED: AtomicBool = AtomicBool::new(false);

/// The size of an upload arena; a range larger than one gets an arena of its own size.
const ARENA: usize = 8 << 20;
/// The 64 KiB a placed buffer is aligned to.
const K64: u64 = 64 << 10;
/// The bytes of the model compared at each flip (`=check`).
#[cfg(feature = "diagnostics")]
const CHECK_WINDOW: usize = 16 << 20;

/// Whether the switch is on (`1` or `check`): the loader's sink asks it.
pub fn on() -> bool {
    crate::event_memory::on()
}

/// Whether the fed part is taken over: the heap is known and every detour is placed.
#[inline]
fn active() -> bool {
    FED[1].load(Relaxed) != 0 && HOOKED.load(Relaxed)
}

/// Whether `[at, at + len)` lies in `[start, end)` (an end of 0: nothing does).
#[inline]
fn inside(start: u64, end: u64, at: u64, len: u64) -> bool {
    end != 0 && at >= start && at.checked_add(len).is_some_and(|e| e <= end)
}

/// The fed part, `(start, end)`.
#[inline]
fn fed() -> (u64, u64) {
    (FED[0].load(Relaxed), FED[1].load(Relaxed))
}

/// The pieces of `[from, to)` inside `[start, end)` and outside every range of `own` (sorted, not overlapping).
fn cut(from: u64, to: u64, (start, end): (u64, u64), own: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let (mut at, to) = (from.max(start), to.min(end));
    let mut pieces = Vec::new();
    if at >= to {
        return pieces;
    }
    // The first card-only range that ends after `at`.
    let first = own.partition_point(|&(_, e)| e <= at);
    for &(o_from, o_to) in &own[first..] {
        if o_from >= to {
            break;
        }
        if o_from > at {
            pieces.push((at, o_from));
        }
        at = at.max(o_to);
        if at >= to {
            return pieces;
        }
    }
    pieces.push((at, to));
    pieces
}

/// `[from, to)` added to `ranges` (sorted, not overlapping), merged with those it meets or touches.
fn add_range(ranges: &mut Vec<(u64, u64)>, from: u64, to: u64) {
    if from >= to {
        return;
    }
    let first = ranges.partition_point(|&(_, e)| e < from);
    let last = ranges.partition_point(|&(s, _)| s <= to);
    let (mut lo, mut hi) = (from, to);
    if first < last {
        lo = lo.min(ranges[first].0);
        hi = hi.max(ranges[last - 1].1);
    }
    ranges.splice(first..last, [(lo, hi)]);
}

/// Since the last line: per event ([`EVENTS`]), statements and their bytes in the fed part.
static EVENT_COUNT: [AtomicU64; EVENTS.len()] = [const { AtomicU64::new(0) }; EVENTS.len()];
static EVENT_BYTES: [AtomicU64; EVENTS.len()] = [const { AtomicU64::new(0) }; EVENTS.len()];
/// Then: bytes stated outside the fed part, bytes left to the card ([`cards_own`]), reads that failed (both ways),
/// their bytes, copies sent, lists sent, their bytes, buffers placed, their bytes, placements refused, ranges
/// stated before the host was there (copied at the first submission), flips.
const OUTSIDE: usize = 0;
const CARDS: usize = 1;
const FAILED: usize = 2;
const FAILED_BYTES: usize = 3;
const COPIES: usize = 4;
const LISTS: usize = 5;
const SENT_BYTES: usize = 6;
const PLACED: usize = 7;
const PLACED_BYTES: usize = 8;
const REFUSED: usize = 9;
const LATE: usize = 10;
const FLIPS: usize = 11;
static STATS: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];
/// Since the start: arenas made, their bytes.
static ARENAS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// An upload buffer the statements' bytes are copied into.
struct Arena {
    buffer: ID3D12Resource,
    /// The buffer mapped for the CPU (written, never read).
    mapped: usize,
    len: usize,
    /// Bytes filled since it was last emptied.
    used: usize,
    /// Copies from it are queued and not sent.
    pending: bool,
    /// The last submission that carried copies from it (0: none).
    sent_in: u64,
}

/// A copy queued: `len` bytes from `from` in arena `arena` to `to` in the card buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Queued {
    arena: usize,
    from: u64,
    to: u64,
    len: u64,
}

/// A list that carries the copies, with its allocator.
struct Recorder {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    /// The submission it was last sent in (0: never).
    sent_in: u64,
}

/// What the one lock holds.
struct Feed {
    /// Ranges only the card writes, sorted and merged.
    cards_own: Vec<(u64, u64)>,
    arenas: Vec<Arena>,
    /// The arena being filled.
    filling: Option<usize>,
    queued: Vec<Queued>,
    /// Ranges stated before the host was there.
    late: Vec<(u64, u64)>,
    recorders: Vec<Recorder>,
    #[cfg(feature = "diagnostics")]
    model: Option<Model>,
}

// SAFETY: D3D12 objects are free-threaded; `mapped` is an address.
unsafe impl Send for Feed {}

static FEED: Mutex<Feed> = Mutex::new(Feed {
    cards_own: Vec::new(),
    arenas: Vec::new(),
    filling: None,
    queued: Vec::new(),
    late: Vec::new(),
    recorders: Vec::new(),
    #[cfg(feature = "diagnostics")]
    model: None,
});

fn lock() -> MutexGuard<'static, Feed> {
    FEED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The card buffer over the fed part.
struct Card {
    heap: ID3D12Heap,
    buffer: ID3D12Resource,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Card {}
// SAFETY: as above.
unsafe impl Sync for Card {}

static CARD: OnceLock<Result<Card, String>> = OnceLock::new();

/// The card buffer, made once with `device`.
fn card(device: &ID3D12Device) -> Result<&'static Card, &'static str> {
    CARD.get_or_init(|| make_card(device)).as_ref().map_err(String::as_str)
}

fn make_card(device: &ID3D12Device) -> Result<Card, String> {
    let (start, end) = fed();
    if end <= start {
        return Err("no heap".into());
    }
    let len = end - start;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: len,
        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    unsafe { device.CreateHeap(&desc, &mut heap) }.map_err(|e| format!("no default heap of {} MB: {e}", len >> 20))?;
    let heap = heap.ok_or("no heap")?;
    let buffer = placed(device, &heap, 0, len).map_err(|e| format!("no buffer: {e}"))?;
    crate::host::name(&buffer, || format!("fed graphics heap {start:#x}+{len:#x}"));
    tracing::info!(
        start = format_args!("{start:#x}"),
        mb = len >> 20,
        "the title's graphics heap: one buffer in the card's memory fed by the title's statements (LEONIDA_EVENT_MEMORY)"
    );
    Ok(Card { heap, buffer })
}

/// A buffer over `size` bytes of `heap` from `offset`, which shaders may read and write.
fn placed(device: &ID3D12Device, heap: &ID3D12Heap, offset: u64, size: u64) -> windows::core::Result<ID3D12Resource> {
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
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation in a live heap.
    unsafe { device.CreatePlacedResource(heap, offset, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)? };
    made.ok_or_else(windows::core::Error::empty)
}

/// An upload buffer of `len` bytes, mapped.
fn make_arena(device: &ID3D12Device, len: usize) -> Result<Arena, String> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: len as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation.
    unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut made)
    }
    .map_err(|e| format!("no upload buffer of {} MB: {e}", len >> 20))?;
    let buffer = made.ok_or("no upload buffer")?;
    let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
    let none = D3D12_RANGE { Begin: 0, End: 0 };
    // SAFETY: a live buffer in an upload heap.
    unsafe { buffer.Map(0, Some(&none), Some(&mut data)) }.map_err(|e| format!("not mapped: {e}"))?;
    crate::host::name(&buffer, || format!("fed graphics heap's upload arena of {len:#x}"));
    ARENAS[0].fetch_add(1, Relaxed);
    ARENAS[1].fetch_add(len as u64, Relaxed);
    Ok(Arena { buffer, mapped: data as usize, len, used: 0, pending: false, sent_in: 0 })
}

/// Whether an arena may be emptied and filled again: nothing of it queued, and the card is done with what it sent.
fn reusable(arena: &Arena, finished: u64) -> bool {
    !arena.pending && arena.sent_in <= finished
}

impl Feed {
    /// An arena with `len` bytes free, and where they start: the one being filled, else one the card is done with,
    /// else a new one.
    fn room(&mut self, device: &ID3D12Device, len: usize) -> Result<(usize, usize), String> {
        if let Some(i) = self.filling {
            let a = &self.arenas[i];
            if a.len - a.used >= len {
                return Ok((i, a.used));
            }
        }
        let finished = crate::host::finished_submission();
        let filling = self.filling;
        let found = self
            .arenas
            .iter()
            .enumerate()
            .filter(|&(i, a)| Some(i) != filling && a.len >= len && reusable(a, finished))
            .min_by_key(|(_, a)| a.len)
            .map(|(i, _)| i);
        let i = match found {
            Some(i) => {
                self.arenas[i].used = 0;
                i
            }
            None => {
                self.arenas.push(make_arena(device, len.max(ARENA).next_multiple_of(K64 as usize))?);
                self.arenas.len() - 1
            }
        };
        self.filling = Some(i);
        Ok((i, 0))
    }

    /// Title memory `[from, to)` (in the fed part, not the card's) copied into an arena now, its copy into the card
    /// buffer queued.
    fn take(&mut self, device: &ID3D12Device, from: u64, to: u64) {
        let len = (to - from) as usize;
        let (i, at) = match self.room(device, len) {
            Ok(room) => room,
            Err(why) => {
                failed(len);
                said_once_warn(&why);
                return;
            }
        };
        let arena = &mut self.arenas[i];
        let dst = (arena.mapped + at) as *mut u8;
        if !read(dst, from as *const u8, len) {
            failed(len);
            return;
        }
        arena.used = at + len;
        arena.pending = true;
        let start = FED[0].load(Relaxed);
        let q = Queued { arena: i, from: at as u64, to: from - start, len: len as u64 };
        match self.queued.last_mut() {
            Some(last) if last.arena == q.arena && last.from + last.len == q.from && last.to + last.len == q.to => last.len += q.len,
            _ => self.queued.push(q),
        }
        QUEUED.store(true, Relaxed);
        #[cfg(feature = "diagnostics")]
        if let Some(model) = self.model.as_mut() {
            // SAFETY: the arena's bytes just written, inside its mapping.
            let bytes = unsafe { std::slice::from_raw_parts(dst, len) };
            model.sent(q.to as usize, bytes);
        }
    }
}

/// `len` bytes of title memory at `src` into `dst` (an arena's mapping): through `crate::safecopy`, and with the
/// host's checked read when that fails.
fn read(dst: *mut u8, src: *const u8, len: usize) -> bool {
    // SAFETY: `dst` is `len` bytes of an arena's mapping no reference covers; `src` is title memory, whose
    // unreadable pages make the copy fail instead of faulting.
    if crate::safecopy::on() && unsafe { crate::safecopy::copy(dst, src, len) } {
        return true;
    }
    // SAFETY: as above; the slice is only written.
    let out = unsafe { std::slice::from_raw_parts_mut(dst, len) };
    crate::host::read_into(src, out)
}

fn failed(len: usize) {
    STATS[FAILED].fetch_add(1, Relaxed);
    STATS[FAILED_BYTES].fetch_add(len as u64, Relaxed);
}

fn said_once_warn(why: &str) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::warn!(why, "a statement's bytes could not be kept: the card misses them (LEONIDA_EVENT_MEMORY)");
    }
}

/// The title reserved `size` bytes at `at` with allocation type `kind` in its 32-bit space (`xmem`): if it is the
/// known graphics heap and the switch is on, its part after the prefix is the fed part.
pub(crate) fn reserved(kind: u32, at: usize, size: usize) {
    if !on() || !crate::heap_twin::is_the_heap(kind, size) || size <= crate::heap_twin::PREFIX {
        return;
    }
    if crate::heap_twin::asked() {
        tracing::warn!("LEONIDA_EVENT_MEMORY: not taken, LEONIDA_HEAP_TWIN keeps the same heap; the two exclude each other");
        return;
    }
    let (start, end) = ((at + crate::heap_twin::PREFIX) as u64, (at + size) as u64);
    FED[0].store(start, SeqCst);
    FED[1].store(end, SeqCst);
    #[cfg(feature = "diagnostics")]
    if crate::event_memory::check() {
        lock().model = Some(Model::new((end - start) as usize));
    }
    tracing::info!(
        at = format_args!("{at:#x}"),
        fed = format_args!("{start:#x}..{end:#x}"),
        hooked = HOOKED.load(Relaxed),
        "the title's graphics heap: its part to be fed by the title's statements is noted (LEONIDA_EVENT_MEMORY)"
    );
}

/// The loader placed `placed` of the `wanted` detours: the fed part is taken over only with all of them.
pub fn hooked(placed: usize, wanted: usize) {
    let all = wanted > 0 && placed == wanted;
    HOOKED.store(all, SeqCst);
    if all {
        tracing::info!(placed, "every statement of the graphics heap is heard: its fed part is taken over (LEONIDA_EVENT_MEMORY)");
    } else {
        tracing::warn!(placed, wanted, "not every statement of the graphics heap is heard: the heap is kept as without the switch (LEONIDA_EVENT_MEMORY)");
    }
}

/// The title stated `[address, address + len)` written (`event`: [`EVENTS`]): its bytes in the fed part, less the
/// card's, are copied now and their copy queued for the next submission.
pub fn written(address: usize, len: usize, event: u8) {
    if len == 0 || !active() {
        return;
    }
    let event = usize::from(event).min(EVENTS.len() - 1);
    EVENT_COUNT[event].fetch_add(1, Relaxed);
    let (from, to) = (address as u64, (address as u64).saturating_add(len as u64));
    let mut feed = lock();
    let pieces = cut(from, to, fed(), &feed.cards_own);
    let kept: u64 = pieces.iter().map(|&(a, b)| b - a).sum();
    let in_fed = cut(from, to, fed(), &[]).iter().map(|&(a, b)| b - a).sum::<u64>();
    STATS[OUTSIDE].fetch_add(len as u64 - in_fed, Relaxed);
    STATS[CARDS].fetch_add(in_fed - kept, Relaxed);
    EVENT_BYTES[event].fetch_add(kept, Relaxed);
    let Some(host) = crate::host::host() else {
        STATS[LATE].fetch_add(pieces.len() as u64, Relaxed);
        feed.late.extend(pieces);
        return;
    };
    for (a, b) in pieces {
        feed.take(&host.device, a, b);
    }
}

/// Our own step wrote `[at, at + len)` of title memory (a title copy the layer makes on the CPU): fed as a statement.
pub(crate) fn layer_wrote(at: usize, len: usize) {
    if active() && inside(FED[0].load(Relaxed), FED[1].load(Relaxed), at as u64, len as u64) {
        written(at, len, LAYER);
    }
}

/// The card alone writes `[address, address + len)` from now on: never a copy's destination.
pub fn cards_own(address: usize, len: usize) {
    if !on() || len == 0 {
        return;
    }
    let mut feed = lock();
    add_range(&mut feed.cards_own, address as u64, (address as u64).saturating_add(len as u64));
    let n = feed.cards_own.len();
    drop(feed);
    if n <= 8 || n.is_power_of_two() {
        tracing::info!(at = format_args!("{address:#x}"), len, ranges = n, "the card's own range of the graphics heap (LEONIDA_EVENT_MEMORY)");
    }
}

/// The regions the loader found in the heap, by name, as `(name, from, to)`: said once each.
pub fn regions(named: &[(&'static str, usize, usize)]) {
    if !on() {
        return;
    }
    for &(name, from, to) in named {
        tracing::info!(name, from = format_args!("{from:#x}"), to = format_args!("{to:#x}"), "a region of the graphics heap (LEONIDA_EVENT_MEMORY)");
    }
}

/// The pool of transient pages is `[from, to)`: said once; its pages are stated at release.
pub fn transient_pool(from: usize, to: usize) {
    if !on() {
        return;
    }
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::info!(from = format_args!("{from:#x}"), to = format_args!("{to:#x}"), "the graphics heap's transient pages (LEONIDA_EVENT_MEMORY)");
    }
}

/// The title flipped its frame heaps: counted, and with `=check` a window of the model compared.
pub fn flipped() {
    if !active() {
        return;
    }
    STATS[FLIPS].fetch_add(1, Relaxed);
    #[cfg(feature = "diagnostics")]
    {
        let mut feed = lock();
        let own = feed.cards_own.clone();
        if let Some(model) = feed.model.as_mut() {
            model.compare(FED[0].load(Relaxed), &own);
        }
    }
}

/// Whether `[start, start + len)` lies in the fed part taken over: its pages are not watched.
#[inline]
pub(crate) fn holds(start: u64, len: u64) -> bool {
    active() && inside(FED[0].load(Relaxed), FED[1].load(Relaxed), start, len)
}

/// The 64 KiB pages around title memory `[start, start + len)`, as `[at, end)`.
fn around(start: u64, len: u64) -> (u64, u64) {
    (start & !(K64 - 1), (start + len.max(1)).next_multiple_of(K64))
}

/// Title memory `[start, start + len)` placed in the card buffer, if it lies in the fed part taken over; `None`
/// leaves the caller to do what it did before (`crate::port::place_for`).
pub(crate) fn place_for(start: u64, len: u64, window: bool) -> Option<crate::inplace::Placed> {
    if !active() {
        return None;
    }
    let (at, end) = around(start, len);
    let (fed_start, fed_end) = fed();
    if !inside(fed_start, fed_end, at, end - at) {
        return None;
    }
    let host = crate::host::host()?;
    let made = card(&host.device).map_err(str::to_string).and_then(|c| {
        let buffer = placed(&host.device, &c.heap, at - fed_start, end - at).map_err(|e| e.to_string())?;
        // SAFETY: a live buffer.
        let gpu = unsafe { buffer.GetGPUVirtualAddress() } + (start - at);
        Ok(crate::inplace::Placed { buffer, heap: c.heap.clone(), gpu, bias: start - at })
    });
    match made {
        Ok(placed) => {
            crate::inplace::counted(window, len);
            STATS[PLACED_BYTES].fetch_add(len, Relaxed);
            let n = STATS[PLACED].fetch_add(1, Relaxed) + 1;
            if n <= 16 || n.is_power_of_two() {
                tracing::info!(start = format_args!("{start:#x}"), len, window, "title memory placed in the fed graphics heap (LEONIDA_EVENT_MEMORY)");
            }
            Some(placed)
        }
        Err(why) => {
            let n = STATS[REFUSED].fetch_add(1, Relaxed) + 1;
            if n <= 8 || n.is_power_of_two() {
                tracing::warn!(start = format_args!("{start:#x}"), len, window, why, "not placed in the fed graphics heap: a copy as before (LEONIDA_EVENT_MEMORY)");
            }
            None
        }
    }
}

/// The copies queued so far, recorded in a list for submission `submission`, which goes first among its lists;
/// `None` when nothing is queued (always, off).
pub(crate) fn send(device: &ID3D12Device, submission: u64) -> Option<ID3D12CommandList> {
    if !active() {
        return None;
    }
    let mut feed = lock();
    if !feed.late.is_empty() {
        for (a, b) in std::mem::take(&mut feed.late) {
            feed.take(device, a, b);
        }
    }
    if !QUEUED.load(Relaxed) || feed.queued.is_empty() {
        return None;
    }
    let card = match card(device) {
        Ok(card) => card,
        Err(why) => {
            // Nowhere to copy to: nothing is placed there either.
            said_once_warn(why);
            feed.queued.clear();
            feed.arenas.iter_mut().for_each(|a| a.pending = false);
            QUEUED.store(false, Relaxed);
            return None;
        }
    };
    match record(&mut feed, device, card, submission) {
        Ok(list) => Some(list),
        Err(why) => {
            said_once_warn(&format!("no list for the copies: {why}"));
            None
        }
    }
}

/// The queued copies recorded, the arenas and the list marked as sent in `submission`.
fn record(feed: &mut Feed, device: &ID3D12Device, card: &Card, submission: u64) -> windows::core::Result<ID3D12CommandList> {
    let finished = crate::host::finished_submission();
    let at = match feed.recorders.iter().position(|r| r.sent_in <= finished) {
        Some(at) => {
            let r = &feed.recorders[at];
            // SAFETY: the card is done with what the allocator held.
            unsafe {
                r.allocator.Reset()?;
                r.list.Reset(&r.allocator, None)?;
            }
            at
        }
        None => {
            // SAFETY: plain creation; the list is open.
            let allocator: ID3D12CommandAllocator = unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)? };
            let list: ID3D12GraphicsCommandList = unsafe { device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)? };
            crate::host::name(&list, || "fed graphics heap's copies".to_string());
            feed.recorders.push(Recorder { allocator, list, sent_in: 0 });
            feed.recorders.len() - 1
        }
    };
    let list = feed.recorders[at].list.clone();
    let mut bytes = 0;
    for q in &feed.queued {
        // SAFETY: both buffers live; the card buffer is promoted to COPY_DEST by its first copy (a buffer).
        unsafe { list.CopyBufferRegion(&card.buffer, q.to, &feed.arenas[q.arena].buffer, q.from, q.len) };
        bytes += q.len;
    }
    let barriers = [
        crate::host::transition(&card.buffer, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON),
        D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Aliasing: std::mem::ManuallyDrop::new(D3D12_RESOURCE_ALIASING_BARRIER {
                    pResourceBefore: std::mem::ManuallyDrop::new(None),
                    pResourceAfter: std::mem::ManuallyDrop::new(None),
                }),
            },
        },
    ];
    // SAFETY: the barriers borrow the card buffer, which outlives the call.
    unsafe {
        list.ResourceBarrier(&barriers);
        list.Close()?;
    }
    STATS[COPIES].fetch_add(feed.queued.len() as u64, Relaxed);
    STATS[LISTS].fetch_add(1, Relaxed);
    STATS[SENT_BYTES].fetch_add(bytes, Relaxed);
    feed.queued.clear();
    for arena in feed.arenas.iter_mut().filter(|a| a.pending) {
        arena.pending = false;
        arena.sent_in = submission;
    }
    feed.recorders[at].sent_in = submission;
    QUEUED.store(false, Relaxed);
    list.cast()
}

/// The frame line: what the statements fed, per frame.
pub(crate) fn line(frames: f64) {
    if FED[1].load(Relaxed) == 0 {
        return;
    }
    let frames = frames.max(1e-9);
    let mb = |bytes: f64| bytes / f64::from(1 << 20);
    let counts = EVENT_COUNT.each_ref().map(|c| c.swap(0, Relaxed) as f64 / frames);
    let bytes = EVENT_BYTES.each_ref().map(|c| c.swap(0, Relaxed) as f64 / frames);
    let by_event: Vec<String> = EVENTS
        .iter()
        .zip(counts.iter().zip(&bytes))
        .filter(|(_, (n, _))| **n > 0.0)
        .map(|(name, (n, b))| format!("{name} {n:.1} ({:.2} MB)", mb(*b)))
        .collect();
    let s = STATS.each_ref().map(|s| s.swap(0, Relaxed) as f64 / frames);
    tracing::info!(
        "the fed graphics heap (LEONIDA_EVENT_MEMORY), per frame: statements by event: {}; outside the fed part {:.2} MB, the card's own \
         {:.2} MB; {:.1} reads failed ({:.2} MB); {:.1} copies in {:.2} lists, {:.2} MB; {:.1} buffers placed ({:.2} MB), {:.1} refused; \
         {:.1} ranges stated before the host; {:.2} flips; since the start {} upload arenas, {:.0} MB; taken over: {}",
        if by_event.is_empty() { "none".to_string() } else { by_event.join(", ") },
        mb(s[OUTSIDE]),
        mb(s[CARDS]),
        s[FAILED],
        mb(s[FAILED_BYTES]),
        s[COPIES],
        s[LISTS],
        mb(s[SENT_BYTES]),
        s[PLACED],
        mb(s[PLACED_BYTES]),
        s[REFUSED],
        s[LATE],
        s[FLIPS],
        ARENAS[0].load(Relaxed),
        mb(ARENAS[1].load(Relaxed) as f64),
        if HOOKED.load(Relaxed) { "yes" } else { "no, not every detour is placed" },
    );
}

/// What the card buffer should hold, for `=check`: the bytes sent, and which 4 KiB pages were ever sent.
#[cfg(feature = "diagnostics")]
struct Model {
    bytes: Vec<u8>,
    sent: Vec<bool>,
    /// Where the next flip's window starts.
    next: usize,
    /// Since the last report: bytes compared, bytes that differ, and the first differing ranges (title addresses).
    compared: u64,
    differ: u64,
    first: Vec<(u64, u64)>,
}

#[cfg(feature = "diagnostics")]
impl Model {
    const PAGE: usize = 4096;

    fn new(len: usize) -> Model {
        Model { bytes: vec![0; len], sent: vec![false; len.div_ceil(Self::PAGE)], next: 0, compared: 0, differ: 0, first: Vec::new() }
    }

    fn sent(&mut self, at: usize, bytes: &[u8]) {
        let Some(end) = at.checked_add(bytes.len()).filter(|&e| e <= self.bytes.len()) else { return };
        self.bytes[at..end].copy_from_slice(bytes);
        for page in at / Self::PAGE..end.div_ceil(Self::PAGE) {
            self.sent[page] = true;
        }
    }

    /// A window of the sent pages compared with title memory from `start`, less the card's own ranges.
    fn compare(&mut self, start: u64, own: &[(u64, u64)]) {
        let len = self.bytes.len();
        if len == 0 {
            return;
        }
        let from = self.next;
        let to = (from + CHECK_WINDOW).min(len);
        self.next = if to >= len { 0 } else { to };
        let mut title = vec![0u8; Self::PAGE];
        for page in from / Self::PAGE..to.div_ceil(Self::PAGE) {
            if !self.sent[page] {
                continue;
            }
            let at = page * Self::PAGE;
            let end = (at + Self::PAGE).min(len);
            for (a, b) in cut(start + at as u64, start + end as u64, (start, start + len as u64), own) {
                let (o, n) = ((a - start) as usize, (b - a) as usize);
                if !crate::host::read_into(a as *const u8, &mut title[..n]) {
                    continue;
                }
                self.compared += n as u64;
                let differ = title[..n].iter().zip(&self.bytes[o..o + n]).filter(|(x, y)| x != y).count();
                if differ > 0 {
                    self.differ += differ as u64;
                    if self.first.len() < 4 {
                        self.first.push((a, b));
                    }
                }
            }
        }
    }
}

/// The check's line (`=check`, diagnostics builds): what differed between title memory and what was sent.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(_frames: f64) {
    if !crate::event_memory::check() || FED[1].load(Relaxed) == 0 {
        return;
    }
    let mut feed = lock();
    let Some(model) = feed.model.as_mut() else { return };
    let (compared, differ, first) = (model.compared, model.differ, std::mem::take(&mut model.first));
    model.compared = 0;
    model.differ = 0;
    drop(feed);
    let first: Vec<String> = first.iter().map(|(a, b)| format!("{a:#x}..{b:#x}")).collect();
    tracing::info!(
        compared_mb = compared as f64 / f64::from(1 << 20),
        differ,
        first = first.join(" "),
        "the fed graphics heap's check (LEONIDA_EVENT_MEMORY=check): title memory against what was sent, at the flips"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_is_cut_to_the_fed_part() {
        let fed = (0x1000, 0x9000);
        assert_eq!(cut(0x0, 0x2000, fed, &[]), [(0x1000, 0x2000)]);
        assert_eq!(cut(0x8000, 0xA000, fed, &[]), [(0x8000, 0x9000)]);
        assert!(cut(0x9000, 0xA000, fed, &[]).is_empty());
        assert!(cut(0x0, 0x1000, fed, &[]).is_empty());
    }

    #[test]
    fn the_cards_own_ranges_are_left_out() {
        let fed = (0x1000, 0x9000);
        let own = [(0x2000, 0x3000), (0x4000, 0x5000)];
        assert_eq!(cut(0x1000, 0x9000, fed, &own), [(0x1000, 0x2000), (0x3000, 0x4000), (0x5000, 0x9000)]);
        assert_eq!(cut(0x2800, 0x4800, fed, &own), [(0x3000, 0x4000)]);
        assert!(cut(0x2000, 0x3000, fed, &own).is_empty());
        assert_eq!(cut(0x4fff, 0x5001, fed, &own), [(0x5000, 0x5001)]);
    }

    #[test]
    fn ranges_added_are_merged() {
        let mut r = Vec::new();
        add_range(&mut r, 0x10, 0x20);
        add_range(&mut r, 0x40, 0x50);
        add_range(&mut r, 0x20, 0x30);
        assert_eq!(r, [(0x10, 0x30), (0x40, 0x50)]);
        add_range(&mut r, 0x28, 0x44);
        assert_eq!(r, [(0x10, 0x50)]);
        add_range(&mut r, 0x5, 0x5);
        assert_eq!(r, [(0x10, 0x50)]);
        add_range(&mut r, 0x0, 0x8);
        assert_eq!(r, [(0x0, 0x8), (0x10, 0x50)]);
    }

    #[test]
    fn an_arena_is_reused_only_once_the_card_is_done() {
        let ok = |pending: bool, sent_in: u64, finished: u64| !pending && sent_in <= finished;
        // The same rule as `reusable`, which needs a live buffer.
        assert!(ok(false, 0, 0));
        assert!(!ok(true, 0, 5));
        assert!(!ok(false, 6, 5));
        assert!(ok(false, 5, 5));
    }

    #[test]
    fn placed_buffers_cover_whole_64_kib_pages() {
        assert_eq!(around(0x1_0010, 0x20), (0x1_0000, 0x2_0000));
        assert_eq!(around(0x1_0000, 0x1_0000), (0x1_0000, 0x2_0000));
        assert_eq!(around(0x1_0000, 0), (0x1_0000, 0x2_0000));
    }

    #[test]
    fn nothing_is_held_or_fed_before_every_detour_is_placed() {
        // The fed part is unknown in the tests' process, and no detour is placed.
        assert!(!holds(0x3431_0000, 0x1000));
        written(0x3431_0000, 0x1000, 0);
        assert_eq!(EVENT_COUNT[0].load(Relaxed), 0);
    }
}
