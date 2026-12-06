//! The fed graphics heap (`LEONIDA_HEAP_FEED=1`, off by default): the title's graphics heap as one buffer in the
//! card's memory, fed from the title's own announcements of the ranges it wrote instead of the write watch.
//!
//! The loader hears the title's announcements (`leonida_loader::heapfeed`, and `xmem_cache_writeback_range` in
//! `leonida_loader::heapevents`), turns them into byte ranges and tells [`written`] each one; [`hooked`] is told
//! once every detour is in.
//!
//! The fed part of the heap (the same part as `crate::heap_twin`'s: the 174 MB buffer after its first bytes, where
//! the title's ring of constants lies) gets one buffer in the card's own memory ([`Feed`]), made once and filled
//! whole once through the copy queue. From then on:
//! - each announced range is only noted on the announcing thread ([`written`]): its start and length go into a
//!   bounded ring ([`notes::Notes`]), without a lock or an allocation;
//! - a thread of ours ([`drainer`], every millisecond) and the submitting thread before each host submission take
//!   the notes ([`drain`]), join the ranges that touch, take their bytes from title memory into upload memory (a
//!   ring, or memory of its own when the ring is full) and queue their copies into the card buffer;
//! - before each host submission ([`send`], on the submitting thread) the notes left are taken, the copies queued so
//!   far go to the copy queue, and the submission's queue waits for them on the card;
//! - a note the full ring refuses is not lost: the next [`drain`] takes the whole fed part instead (counted and
//!   said);
//! - the ranges only the card writes (frame heap 4's buffers, [`cards_own`]) are never a copy's destination;
//! - nothing is read back and nothing is compared: what shaders write lives in the card buffer alone.
//!
//! What the feed assumes (a run that breaks one shows a wrong picture, not a crash): every CPU write of the fed part
//! is announced (the check mode counts the ones that are not); the title does not rewrite bytes a list it submitted
//! still reads (the console's rule, as `crate::heap_twin`'s first hypothesis); nothing on the CPU needs what shaders
//! wrote there.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Mutex, OnceLock, PoisonError};

mod notes;
use notes::{Notes, for_each_left, join_in_place};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// `LEONIDA_HEAP_FEED=1` (read by the loader, which places the hooks, and by the layer).
pub const HEAP_FEED_ENV: &str = "LEONIDA_HEAP_FEED";

/// The hooks the loader numbers (`leonida_loader::heapfeed::Hook`), short, for the line.
const HOOKS: [&str; 17] = [
    "flip",
    "enqueue lists",
    "enqueue batch",
    "discard",
    "kick",
    "async kick",
    "end of phase",
    "material create",
    "material param",
    "material copy",
    "material texture",
    "material rebuild",
    "material bind",
    "record rebuild",
    "draw record",
    "view finish",
    "write-back",
];

/// Calls per hook since the last line.
static CALLS: [AtomicU64; HOOKS.len()] = [const { AtomicU64::new(0) }; HOOKS.len()];

/// Every detour of the loader is in.
static HOOKED: AtomicBool = AtomicBool::new(false);

/// A call of hook `hook` (title threads: an atomic only).
pub fn heard(hook: usize) {
    if let Some(calls) = CALLS.get(hook) {
        calls.fetch_add(1, Relaxed);
    }
}

/// Every detour of the loader is in: the title's announcements will all come.
pub fn hooked() {
    if !HOOKED.swap(true, Relaxed) {
        tracing::info!("{HEAP_FEED_ENV}: every hook of the graphics heap's announcements is in");
    }
}

/// Whether every hook is in.
pub(crate) fn all_hooked() -> bool {
    HOOKED.load(Relaxed)
}

/// `LEONIDA_HEAP_FEED=1`, read once.
pub(crate) fn asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var(HEAP_FEED_ENV).is_ok_and(|v| v.trim() == "1"))
}

/// Why a range is final, by the loader's numbers (`leonida_loader::heapfeed::Event`), then ours ([`Ours`], and
/// [`REMAP`]), for the line.
const EVENTS: [&str; 15] = [
    "write-backs",
    "flips",
    "transient releases",
    "transient kicks",
    "retired transient pages",
    "materials",
    "record pool",
    "draw records",
    "instance lists",
    "copies of ours",
    "remaps",
    "fills of ours",
    "placed copies of ours",
    "landings",
    "textures back",
];
/// Pages the title mapped anew in the fed part ([`remapped`]).
const REMAP: usize = 10;

/// A write of the layer's own into title memory ([`ours`]): each is fed as the title's, for its own event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ours {
    /// A copy of the title's that a submission's step ran on the CPU (`Step::Copy`).
    Copy,
    /// A fill of the title's that a step ran on the CPU (`Step::Fill`).
    Fill,
    /// A copy at its place that title memory took at the submission (`Placed::prepare`).
    Placed,
    /// What shaders wrote, put into title memory (`crate::land`: the copy-back and the relay).
    Land,
    /// A texture shaders wrote, tiled back into title memory (`crate::texback`).
    TexBack,
}

impl Ours {
    fn event(self) -> usize {
        match self {
            Ours::Copy => 9,
            Ours::Fill => 11,
            Ours::Placed => 12,
            Ours::Land => 13,
            Ours::TexBack => 14,
        }
    }
}

/// Steps of ours that wrote title memory where nothing says (`Step::Run`), since the last line: what they wrote in
/// the fed part is not fed.
static UNKNOWN: AtomicU64 = AtomicU64::new(0);

/// The fed part of the heap, `[start, end)` (end 0: none known), set when the title reserves its heap
/// ([`title_heap_reserved`]).
static PART: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The title reserved `size` bytes at `at` with allocation type `kind` (`xmem`): if it is the known graphics heap
/// and the switch is on, its part after `crate::heap_twin::PREFIX` is the fed part.
pub fn title_heap_reserved(kind: u32, at: usize, size: usize) {
    if !asked() || !crate::heap_twin::is_the_heap(kind, size) || at == 0 {
        return;
    }
    let (start, end) = (at + crate::heap_twin::PREFIX, at + size);
    PART[0].store(start as u64, SeqCst);
    PART[1].store(end as u64, SeqCst);
    tracing::info!(mb = (end - start) >> 20, "{HEAP_FEED_ENV}: the title's graphics heap is reserved; its part to feed is known");
}

/// Whether `[at, at + len)` lies in `[start, end)` (an end of 0: nothing does).
#[inline]
fn inside(start: u64, end: u64, at: u64, len: u64) -> bool {
    end != 0 && at >= start && at.checked_add(len).is_some_and(|e| e <= end)
}

/// `[at, at + len)` cut to `[start, end)`, as `[from, to)` (`None`: nothing of it inside).
#[inline]
fn clip(start: u64, end: u64, at: u64, len: u64) -> Option<(u64, u64)> {
    let (from, to) = (at.max(start), at.saturating_add(len).min(end));
    (to > from).then_some((from, to))
}

/// `[from, to)` less the sorted, disjoint ranges `holes`, as the pieces left.
#[cfg(feature = "diagnostics")]
fn less(from: u64, to: u64, holes: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut pieces = Vec::new();
    for_each_left(from, to, holes, |a, b| pieces.push((a, b)));
    pieces
}

/// The ranges `[start, end)` sorted and joined.
fn sorted_joined(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    join_in_place(&mut ranges);
    ranges
}

/// The notes the ring holds before a thread of ours takes them: some 7,900 a frame were measured (a 4070), so
/// this is a few frames' worth.
const NOTES: usize = 1 << 16;

/// The ring of notes, made with the card buffer (before [`FED`] says the heap is fed).
static NOTED: OnceLock<Notes> = OnceLock::new();

/// A note the ring refused: the next [`drain`] takes the whole fed part.
static REFUSED: AtomicBool = AtomicBool::new(false);

/// Upload memory the copies are taken into: a ring of [`RING`] bytes the CPU maps, reused once the copy queue is
/// past the copies that read it.
const RING: u64 = 64 << 20;

/// Where a queued copy's bytes are: in the ring at an offset, or in upload memory of their own at an offset (the
/// ring was full, or the first fill).
enum Source {
    Ring(u64),
    Own(ID3D12Resource, u64),
}

/// A copy queued: `len` bytes from `source` to offset `at` of the card buffer.
struct Queued {
    source: Source,
    at: u64,
    len: u64,
}

/// What the feed holds behind its lock.
struct Inner {
    /// Ring bytes handed out (`head`) and given back (`tail`), counted from the start; and per send the copy fence's
    /// value and `head` then (the ring is free up to it once the fence is reached).
    head: u64,
    tail: u64,
    sent: std::collections::VecDeque<(u64, u64)>,
    /// Copies waiting for the next send.
    queued: Vec<Queued>,
    /// Upload memory of their own, kept until the copy fence reaches the value beside it.
    own: Vec<(u64, ID3D12Resource)>,
    /// Allocators, each free once the copy fence reaches the value beside it.
    allocators: Vec<(u64, ID3D12CommandAllocator)>,
    list: Option<ID3D12GraphicsCommandList>,
    /// The copy fence's last value signalled.
    value: u64,
    /// Bytes queued since the last submit to the copy queue.
    queued_bytes: u64,
    /// [`drain`]'s scratch: the ranges taken, and the card's own ranges (kept for their memory).
    ranges: Vec<(u64, u64)>,
    cards: Vec<(u64, u64)>,
}

/// The card buffer and what feeds it.
struct Feed {
    /// Title memory `[start, end)`: the fed part.
    start: u64,
    end: u64,
    device: ID3D12Device,
    heap: ID3D12Heap,
    /// Over the whole heap: the copies' destination.
    card: ID3D12Resource,
    ring: ID3D12Resource,
    /// The ring mapped for the CPU (written, never read).
    mapped: usize,
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    inner: Mutex<Inner>,
}

// SAFETY: D3D12 objects are free-threaded; `mapped` is an address.
unsafe impl Send for Feed {}
// SAFETY: as above.
unsafe impl Sync for Feed {}

static FEED: OnceLock<Feed> = OnceLock::new();
/// The fed part's `[start, end)` once the card buffer is made, for the quick look on hot paths (end 0: none).
static FED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Since the last line, per event: ranges and bytes noted; then ranges or bytes not fed for lying in the card's own
/// ranges (joined ranges cut, bytes), outside the fed part (ranges), and copies into memory of their own (the ring
/// was full); sends, copies sent; nanoseconds in [`written`] (the title's threads: the hooks' cost), microseconds
/// in [`send`] and in [`drain`]; drains, notes taken, joined ranges queued, bytes queued, whole syncs for a note
/// refused, notes refused.
static FED_RANGES: [AtomicU64; EVENTS.len()] = [const { AtomicU64::new(0) }; EVENTS.len()];
static FED_BYTES: [AtomicU64; EVENTS.len()] = [const { AtomicU64::new(0) }; EVENTS.len()];
static STATS: [AtomicU64; 22] = [const { AtomicU64::new(0) }; 22];
const CARD_PIECES: usize = 0;
const CARD_BYTES: usize = 1;
const OUTSIDE: usize = 2;
const OWN: usize = 3;
const SENDS: usize = 4;
const COPIES: usize = 5;
const HOOK_NS: usize = 6;
const SEND_US: usize = 7;
const DRAIN_US: usize = 8;
const DRAINS: usize = 9;
const TAKEN: usize = 10;
const JOINED: usize = 11;
const QUEUED_BYTES: usize = 12;
const WHOLE: usize = 13;
const NOT_NOTED: usize = 14;
/// 4 KiB pages left out for not being readable when they were taken (unmapped since the note; their readable
/// neighbours go), and waits for the copy queue to free the upload ring.
const UNREADABLE: usize = 15;
const RING_WAITS: usize = 16;
/// Microseconds of [`drain`]'s that are the check's alone (`LEONIDA_HEAP_FEED_CHECK`: the model and the pages'
/// last notes), counted in [`DRAIN_US`] too.
const DIAG_US: usize = 17;
/// Copies queued before [`notes::coalesce`] joined them (the copies recorded are [`COPIES`]).
const QUEUED_COPIES: usize = 18;
/// Joined ranges folded into whole pages ([`pages`]); submissions that went while the copies they wait for were
/// not done (the card waits); microseconds of the host queue's `Wait` call (the CPU's side only).
const WIDENED: usize = 19;
const CARD_WAITS: usize = 20;
const WAIT_US: usize = 21;

/// Whether the card buffer is made: the heap is fed.
#[inline]
pub fn feeding() -> bool {
    FED[1].load(Relaxed) != 0
}

/// A buffer of `size` bytes in a heap of `kind` (committed), in `state`.
fn committed(device: &ID3D12Device, kind: D3D12_HEAP_TYPE, size: u64, state: D3D12_RESOURCE_STATES) -> windows::core::Result<ID3D12Resource> {
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation.
    unsafe {
        device.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() },
            D3D12_HEAP_FLAG_NONE,
            &buffer_desc(size, D3D12_RESOURCE_FLAG_NONE),
            state,
            None,
            &mut made,
        )?
    };
    made.ok_or_else(windows::core::Error::empty)
}

fn buffer_desc(size: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    }
}

/// A buffer over `size` bytes of `heap` from `offset`, which shaders may read and write.
fn placed(device: &ID3D12Device, heap: &ID3D12Heap, offset: u64, size: u64) -> windows::core::Result<ID3D12Resource> {
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation in a live heap.
    unsafe {
        device.CreatePlacedResource(
            heap,
            offset,
            &buffer_desc(size, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut made,
        )?
    };
    made.ok_or_else(windows::core::Error::empty)
}

/// The committed, readable runs of title memory in `[from, to)`.
fn committed_runs(from: usize, to: usize) -> Vec<(usize, usize)> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery};
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut at = from;
    while at < to {
        let mut m = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: a query of our own process's address space into `m`.
        if unsafe { VirtualQuery(at as *const _, &mut m, size_of_val(&m)) } == 0 {
            break;
        }
        let end = (m.BaseAddress as usize + m.RegionSize).min(to);
        if end <= at {
            break;
        }
        let readable = m.State == MEM_COMMIT && m.Protect & (PAGE_NOACCESS | PAGE_GUARD) == 0 && m.Protect != 0;
        if readable {
            match runs.last_mut() {
                Some((_, e)) if *e == at => *e = end,
                _ => runs.push((at, end)),
            }
        }
        at = end;
    }
    runs
}

/// Makes the card buffer over the fed part and fills it whole, once; false if it could not be (said once).
fn ensure() -> bool {
    static TRIED: std::sync::Once = std::sync::Once::new();
    TRIED.call_once(|| {
        let (start, end) = (PART[0].load(SeqCst), PART[1].load(SeqCst));
        match crate::host::host().ok_or_else(|| "no host device yet".to_string()).and_then(|h| make(&h.device, start, end)) {
            Ok(()) => {}
            Err(why) => tracing::warn!(why, "{HEAP_FEED_ENV}: the graphics heap is not fed; its buffers are copied as before"),
        }
    });
    feeding()
}

fn make(device: &ID3D12Device, start: u64, end: u64) -> Result<(), String> {
    if end <= start {
        return Err("the title's graphics heap was not seen reserved".into());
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
    unsafe { device.CreateHeap(&desc, &mut heap) }.map_err(|e| format!("no heap of {} MB in the card's memory: {e}", len >> 20))?;
    let heap = heap.ok_or("no heap")?;
    let card = placed(device, &heap, 0, len).map_err(|e| format!("no buffer over it: {e}"))?;
    crate::host::name(&card, || format!("the fed graphics heap {start:#x}+{len:#x}"));
    let ring = committed(device, D3D12_HEAP_TYPE_UPLOAD, RING, D3D12_RESOURCE_STATE_GENERIC_READ).map_err(|e| format!("no upload ring: {e}"))?;
    let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
    let none = D3D12_RANGE { Begin: 0, End: 0 };
    // SAFETY: a live buffer in an upload heap.
    unsafe { ring.Map(0, Some(&none), Some(&mut data)) }.map_err(|e| format!("the ring not mapped: {e}"))?;
    // SAFETY: plain creation.
    let (queue, fence) = unsafe {
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_COPY, ..Default::default() })
            .map_err(|e| format!("no copy queue: {e}"))?;
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(|e| format!("no fence: {e}"))?;
        (queue, fence)
    };
    let feed = Feed {
        start,
        end,
        device: device.clone(),
        heap,
        card,
        ring,
        mapped: data as usize,
        queue,
        fence,
        inner: Mutex::new(Inner {
            head: 0,
            tail: 0,
            sent: Default::default(),
            queued: Vec::new(),
            own: Vec::new(),
            allocators: Vec::new(),
            list: None,
            value: 0,
            queued_bytes: 0,
            ranges: Vec::with_capacity(NOTES),
            cards: Vec::new(),
        }),
    };
    if NOTED.set(Notes::new(NOTES)).is_err() {
        return Err("the notes made already".into());
    }
    if FEED.set(feed).is_err() {
        return Err("made already".into());
    }
    let Some(f) = FEED.get() else { return Err("not kept".into()) };
    // From now on the announcements are queued: what the title writes while the fill reads is fed after it.
    FED[0].store(start, SeqCst);
    FED[1].store(end, SeqCst);
    let started = std::time::Instant::now();
    let filled = fill(f).map_err(|e| format!("the first fill failed: {e}"));
    if let Err(why) = filled {
        // (The buffer is made but never placed: [`place_for`] looks at `FILLED`.)
        FED[1].store(0, SeqCst);
        return Err(why);
    }
    FILLED.store(true, SeqCst);
    if let Err(e) = std::thread::Builder::new().name("leonida heap feed".into()).spawn(drainer) {
        tracing::warn!("{HEAP_FEED_ENV}: no thread to take the notes ({e}); the submitting thread takes them all");
    }
    tracing::info!(
        mb = len >> 20,
        ms = started.elapsed().as_millis() as u64,
        "{HEAP_FEED_ENV}: the title's graphics heap is one buffer in the card's memory, filled whole; fed from now on from the title's announcements"
    );
    Ok(())
}

/// The card buffer was filled whole once.
static FILLED: AtomicBool = AtomicBool::new(false);

/// The card's own ranges `[start, end)`, sorted and joined ([`cards_own`]).
static CARDS: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

/// The ranges only the card writes from now on (frame heap 4's buffers, told at each flip): never fed.
pub fn cards_own(ranges: &[(u64, u64)]) {
    let joined = sorted_joined(ranges.to_vec());
    let mut cards = CARDS.lock().unwrap_or_else(PoisonError::into_inner);
    if *cards != joined {
        *cards = joined;
    }
}

/// The frame heaps flipped; the transient pool is `[pool, pool_end)` (0, 0: not made yet).
pub fn flipped(pool: u64, pool_end: u64) {
    TRANSIENT[0].store(pool, Relaxed);
    TRANSIENT[1].store(pool_end, Relaxed);
    FLIPS.fetch_add(1, Relaxed);
    #[cfg(feature = "diagnostics")]
    if check::asked()
        && let Some(f) = FEED.get()
        && FILLED.load(Relaxed)
    {
        // The notes so far first: the model holds what was fed up to now (diagnostics: on the flipping thread).
        drain(f, &mut f.inner.lock().unwrap_or_else(PoisonError::into_inner));
        check::at_flip(f.start, f.end, (pool, pool_end));
    }
}

/// The transient pool's `[start, end)`, and the flips since the last line.
static TRANSIENT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static FLIPS: AtomicU64 = AtomicU64::new(0);

/// The whole fed part, as it stands, into the card buffer: its committed runs through upload memory of their own,
/// waited for. The fill's copies go before any announcement queued meanwhile.
fn fill(f: &Feed) -> windows::core::Result<()> {
    let runs = committed_runs(f.start as usize, f.end as usize);
    let total: usize = runs.iter().map(|(a, b)| b - a).sum();
    if total == 0 {
        return Ok(());
    }
    let upload = committed(&f.device, D3D12_HEAP_TYPE_UPLOAD, total as u64, D3D12_RESOURCE_STATE_GENERIC_READ)?;
    let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: a live upload buffer, written whole then unmapped.
    unsafe { upload.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut data))? };
    let mut fill = Vec::with_capacity(runs.len());
    let mut offset = 0usize;
    // (Upload memory of its own for the whole part, once, when the heap is first placed: the ring is not made for
    // that much, and nothing waits on it yet.)
    for &(a, b) in &runs {
        // SAFETY: the upload buffer holds `total` bytes, mapped for the CPU.
        let bytes = unsafe { std::slice::from_raw_parts_mut((data as *mut u8).add(offset), b - a) };
        // Read so that a page unmapped since it was asked fails the read (it then reads as zeros, as any copy's).
        let skipped = take_readable(bytes, a as u64, |_, _| {});
        if skipped != 0 {
            STATS[UNREADABLE].fetch_add(skipped, Relaxed);
        }
        #[cfg(feature = "diagnostics")]
        check::model_wrote(f.start, f.end, a as u64, bytes);
        fill.push(Queued { source: Source::Own(upload.clone(), offset as u64), at: a as u64 - f.start, len: (b - a) as u64 });
        offset += b - a;
    }
    // SAFETY: mapped above.
    unsafe { upload.Unmap(0, None) };
    let mut inner = f.inner.lock().unwrap_or_else(PoisonError::into_inner);
    let announced = std::mem::replace(&mut inner.queued, fill);
    let announced_bytes = std::mem::take(&mut inner.queued_bytes);
    let value = submit(f, &mut inner);
    inner.queued = announced;
    inner.queued_bytes = announced_bytes;
    drop(inner);
    wait(f, value?)
}

/// Waits on the CPU until the copy fence reaches `value`.
fn wait(f: &Feed, value: u64) -> windows::core::Result<()> {
    // SAFETY: the fence is ours; a null event makes the call wait on this thread.
    unsafe {
        if f.fence.GetCompletedValue() < value {
            f.fence.SetEventOnCompletion(value, windows::Win32::Foundation::HANDLE::default())?;
        }
    }
    Ok(())
}

/// What the copy queue is past gives back its ring bytes, upload memory and allocators.
fn reclaim(f: &Feed, inner: &mut Inner) {
    // SAFETY: the fence is ours.
    let done = unsafe { f.fence.GetCompletedValue() };
    while let Some(&(value, head)) = inner.sent.front() {
        if value > done {
            break;
        }
        inner.tail = head;
        inner.sent.pop_front();
    }
    inner.own.retain(|(value, _)| *value > done);
}

/// `len` bytes of the ring, as an offset in it; `None` when it has no room (or `len` is larger than it).
fn ring_take(head: &mut u64, tail: u64, len: u64) -> Option<u64> {
    if len > RING {
        return None;
    }
    let mut at = *head;
    // A copy does not wrap: the bytes left at the ring's end are passed over.
    if at % RING + len > RING {
        at += RING - at % RING;
    }
    if at + len - tail > RING {
        return None;
    }
    *head = at + len;
    Some(at % RING)
}

/// The queued copies sent to the copy queue (the lock held), with a signal of the copy fence after them; its value.
fn submit(f: &Feed, inner: &mut Inner) -> windows::core::Result<u64> {
    reclaim(f, inner);
    // SAFETY: the fence is ours.
    let done = unsafe { f.fence.GetCompletedValue() };
    let allocator = match inner.allocators.iter().position(|(value, _)| *value <= done) {
        Some(i) => inner.allocators.swap_remove(i).1,
        // SAFETY: plain creation.
        None => unsafe { f.device.CreateCommandAllocator::<ID3D12CommandAllocator>(D3D12_COMMAND_LIST_TYPE_COPY)? },
    };
    // SAFETY: the allocator is free (its last list ran), and the list closed or new.
    let list: ID3D12GraphicsCommandList = unsafe {
        allocator.Reset()?;
        match inner.list.take() {
            Some(list) => {
                list.Reset(&allocator, None)?;
                list
            }
            None => f.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)?,
        }
    };
    let value = inner.value + 1;
    let queued = std::mem::take(&mut inner.queued);
    // Joined where they follow each other on both sides, in the order of their destinations ([`notes::coalesce`]).
    let pieces: Vec<notes::Piece> = queued
        .iter()
        .map(|q| match &q.source {
            Source::Ring(offset) => notes::Piece { source: 0, from: *offset, to: q.at, len: q.len },
            Source::Own(buffer, offset) => {
                notes::Piece { source: windows::core::Interface::as_raw(buffer) as usize, from: *offset, to: q.at, len: q.len }
            }
        })
        .collect();
    for q in &queued {
        if let Source::Own(buffer, _) = &q.source {
            inner.own.push((value, buffer.clone()));
        }
    }
    let joined = notes::coalesce(&pieces);
    let copies = joined.len() as u64;
    STATS[QUEUED_COPIES].fetch_add(queued.len() as u64, Relaxed);
    for (p, first) in joined {
        let source = match &queued[first].source {
            Source::Ring(_) => &f.ring,
            Source::Own(buffer, _) => buffer,
        };
        // SAFETY: both buffers live; the range lies in each (cut to the fed part, taken in the source; joined only
        // where both sides follow).
        unsafe { list.CopyBufferRegion(&f.card, p.to, source, p.from, p.len) };
    }
    // SAFETY: a list recorded above; the queue and fence are ours.
    unsafe {
        list.Close()?;
        f.queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast::<ID3D12CommandList>(&list)?)]);
        f.queue.Signal(&f.fence, value)?;
    }
    inner.value = value;
    inner.queued_bytes = 0;
    let head = inner.head;
    inner.sent.push_back((value, head));
    inner.allocators.push((value, allocator));
    inner.list = Some(list);
    STATS[SENDS].fetch_add(1, Relaxed);
    STATS[COPIES].fetch_add(copies, Relaxed);
    Ok(value)
}

/// Title memory `[address, address + len)` of the graphics heap is final, for the reason `event` (the loader's
/// [`EVENTS`] number): noted only, its part in the fed heap ([`NOTED`]); a thread of ours takes it ([`drain`]).
/// Title threads: atomics only, no lock, no allocation. A note the ring refuses makes the next drain take the whole
/// fed part.
pub fn written(address: u64, len: u64, event: usize) {
    let (start, end) = (FED[0].load(Relaxed), FED[1].load(Relaxed));
    if end == 0 || len == 0 {
        return;
    }
    let started = std::time::Instant::now();
    let Some((from, to)) = clip(start, end, address, len) else {
        STATS[OUTSIDE].fetch_add(1, Relaxed);
        return;
    };
    let Some(notes) = NOTED.get() else { return };
    let event = event.min(EVENTS.len() - 1) as u8;
    if !notes.push(from, to - from, event) {
        REFUSED.store(true, SeqCst);
        STATS[NOT_NOTED].fetch_add(1, Relaxed);
    }
    STATS[HOOK_NS].fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
}

/// The notes taken (the lock held): each range's bytes from title memory into upload memory and its copy queued,
/// the ranges that touch joined first and the card's own cut away. After a note the ring refused, the whole fed
/// part instead (its committed runs).
fn drain(f: &Feed, inner: &mut Inner) {
    let Some(notes) = NOTED.get() else { return };
    let started = std::time::Instant::now();
    // Before the notes are taken: a note refused after this is seen by the next drain.
    let whole = REFUSED.swap(false, SeqCst);
    let mut ranges = std::mem::take(&mut inner.ranges);
    ranges.clear();
    #[cfg(feature = "diagnostics")]
    let checking = check::asked();
    let taken = notes.drain(|n| {
        #[cfg(feature = "diagnostics")]
        if checking {
            let started = std::time::Instant::now();
            check::noted(f.start, f.end, n.at, n.len, n.event);
            STATS[DIAG_US].fetch_add(started.elapsed().as_micros() as u64, Relaxed);
        }
        FED_RANGES[n.event as usize].fetch_add(1, Relaxed);
        FED_BYTES[n.event as usize].fetch_add(n.len, Relaxed);
        ranges.push((n.at, n.at + n.len));
    });
    if whole {
        ranges.clear();
        ranges.extend(committed_runs(f.start as usize, f.end as usize).into_iter().map(|(a, b)| (a as u64, b as u64)));
        let n = STATS[WHOLE].fetch_add(1, Relaxed) + 1;
        static SAID: AtomicU64 = AtomicU64::new(0);
        let said = SAID.fetch_add(1, Relaxed) + 1;
        if said <= 4 || said.is_power_of_two() {
            tracing::warn!(
                capacity = notes.capacity(),
                "{HEAP_FEED_ENV}: the ring of notes was full, a range was not noted: the whole fed part is taken instead ({n} since the last line, {said} in all)"
            );
        }
    }
    if taken == 0 && !whole {
        inner.ranges = ranges;
        return;
    }
    join_in_place(&mut ranges);
    if pages() {
        let before = ranges.len();
        notes::widen_to_pages(&mut ranges, PAGE, PAGE_SHARE, f.start, f.end);
        STATS[WIDENED].fetch_add(before.saturating_sub(ranges.len()) as u64, Relaxed);
    }
    let mut cards = std::mem::take(&mut inner.cards);
    cards.clone_from(&CARDS.lock().unwrap_or_else(PoisonError::into_inner));
    let mut pieces = 0u64;
    for &(from, to) in &ranges {
        let mut fed = 0;
        for_each_left(from, to, &cards, |a, b| {
            queue_copy(f, inner, a, b - a);
            fed += b - a;
            pieces += 1;
        });
        if fed < to - from {
            STATS[CARD_PIECES].fetch_add(1, Relaxed);
            STATS[CARD_BYTES].fetch_add(to - from - fed, Relaxed);
        }
    }
    inner.ranges = ranges;
    inner.cards = cards;
    STATS[DRAINS].fetch_add(1, Relaxed);
    STATS[TAKEN].fetch_add(taken as u64, Relaxed);
    STATS[JOINED].fetch_add(pieces, Relaxed);
    STATS[DRAIN_US].fetch_add(started.elapsed().as_micros() as u64, Relaxed);
}

/// `LEONIDA_HEAP_FEED_PAGES=1` (off by default): a 64 KiB page of the fed part that holds more than one noted
/// range, or whose ranges cover a quarter of it, is copied whole, in one copy. Fewer copies, more bytes; and the
/// page's bytes no note carried go up too, which undoes on the card what shaders wrote there since (the fed heap
/// reads nothing back): a wrong picture where shaders write beside the title's ranges in such a page. Cut by the
/// card's own ranges as any copy.
fn pages() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_HEAP_FEED_PAGES").is_ok_and(|v| v.trim() == "1"))
}
const PAGE: u64 = 64 << 10;
const PAGE_SHARE: u64 = 25;

/// The thread that takes the notes while the title runs, so that the submitting thread finds few left: every
/// millisecond (or the timer's step). The copies go to the copy queue at each host submission ([`send`]): one list,
/// one execution and one signal per send. This thread sends only as a safety net, when three quarters of the upload
/// ring wait between two submissions (its bytes come back only once the copy queue is past them).
fn drainer() {
    let Some(f) = FEED.get() else { return };
    loop {
        std::thread::sleep(std::time::Duration::from_millis(1));
        let Some(notes) = NOTED.get() else { return };
        if notes.waiting() == 0 && !REFUSED.load(Relaxed) {
            continue;
        }
        let mut inner = f.inner.lock().unwrap_or_else(PoisonError::into_inner);
        drain(f, &mut inner);
        reclaim(f, &mut inner);
        if inner.head - inner.tail >= RING / 4 * 3
            && let Err(e) = submit(f, &mut inner)
        {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::error!("{HEAP_FEED_ENV}: the copies could not be sent ({e}); the card misses those bytes (said once)"));
            inner.queued.clear();
            inner.queued_bytes = 0;
        }
    }
}

/// A write of the layer's own into title memory `[at, at + len)`: fed as the title's ([`Ours`] says which).
#[inline]
pub(crate) fn ours(at: usize, len: usize, what: Ours) {
    if feeding() {
        written(at as u64, len as u64, what.event());
    }
}

/// A step of ours wrote title memory, where is not known (`Step::Run`): counted for the line.
#[inline]
pub(crate) fn ours_unknown() {
    if feeding() {
        UNKNOWN.fetch_add(1, Relaxed);
    }
}

/// The console's protections the title asked for parts of its graphics heap, `(start, end, protection)`, the
/// latest last (`xmem`; for the check's lines). At most [`PARTS_KEPT`].
static PROTECTIONS: Mutex<Vec<(u64, u64, u32)>> = Mutex::new(Vec::new());
const PARTS_KEPT: usize = 256;

/// The title asked `[at, at + len)` to be `protect` (the console's protection; `xmem`): kept if it lies in the
/// graphics heap whose part is fed.
pub fn title_protected(at: usize, len: usize, protect: u32) {
    if !asked() || len == 0 {
        return;
    }
    let (start, end) = (PART[0].load(SeqCst), PART[1].load(SeqCst));
    let heap = start.saturating_sub(crate::heap_twin::PREFIX as u64);
    if !inside(heap, end, at as u64, len as u64) {
        return;
    }
    let mut kept = PROTECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    if kept.len() < PARTS_KEPT {
        kept.push((at as u64, (at + len) as u64, protect));
    }
}

/// The protection the title asked for the part of the heap that holds `address` (the latest that does).
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
fn protection_of(address: u64) -> Option<u32> {
    let kept = PROTECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    kept.iter().rev().find(|&&(a, b, _)| a <= address && address < b).map(|&(_, _, p)| p)
}

/// The title mapped other pages at `[at, at + len)` (`crate::watch::title_memory_remapped`): what they hold is fed,
/// their committed runs only.
pub(crate) fn remapped(at: usize, len: usize) {
    if !feeding() || len == 0 {
        return;
    }
    let (start, end) = (FED[0].load(Relaxed), FED[1].load(Relaxed));
    let Some((from, to)) = clip(start, end, at as u64, len as u64) else { return };
    for (a, b) in committed_runs(from as usize, to as usize) {
        written(a as u64, (b - a) as u64, REMAP);
    }
}

/// Title memory `[at, at + len)`, inside the fed part, taken into upload memory and its copy queued (the lock
/// held): joined to the copy queued last when both its bytes and its destination follow that one's.
fn queue_copy(f: &Feed, inner: &mut Inner, at: u64, len: u64) {
    let mut done = 0;
    while done < len {
        let n = (len - done).min(CHUNK);
        queue_chunk(f, inner, at + done, n);
        done += n;
    }
}

/// The most bytes one copy takes from the upload ring: a large range (the whole fed part after a note refused) goes
/// in such pieces, through the ring, and not through upload memory of its own.
const CHUNK: u64 = RING / 4;

/// Title memory `[at, at + len)` into `dst`, read so that a page the title unmapped meanwhile (the notes are taken
/// up to a few milliseconds after the hook) fails the read instead of faulting (`crate::host::read_into`: the safe
/// copy, or the kernel's read). False: some page was not readable; the range is left out (counted).
fn take_title(dst: &mut [u8], at: u64) -> bool {
    crate::host::read_into(at as *const u8, dst)
}

/// Title memory `[at, at + dst.len())` into `dst`, but the pages that cannot be read: the readable runs, as
/// offsets `[from, to)` in `dst`, to `each`; returns the 4 KiB pages left out. Whole first; when that fails (a page
/// unmapped since the note), by the committed runs, and a run that still fails page by page: one missing page does
/// not leave its readable neighbours stale on the card.
fn take_readable(dst: &mut [u8], at: u64, mut each: impl FnMut(u64, u64)) -> u64 {
    let len = dst.len() as u64;
    if len == 0 {
        return 0;
    }
    if take_title(dst, at) {
        each(0, len);
        return 0;
    }
    let pages = |from: u64, to: u64| (to.div_ceil(4096) - from / 4096).max(1);
    let all = pages(at, at + len);
    let mut read = 0u64;
    let mut run: Option<(u64, u64)> = None;
    let done = |run: &mut Option<(u64, u64)>, each: &mut dyn FnMut(u64, u64)| {
        if let Some((a, b)) = run.take() {
            each(a, b);
        }
    };
    for (a, b) in committed_runs(at as usize, (at + len) as usize) {
        let (a, b) = (a as u64, b as u64);
        // Page by page (a run checked only now may change meanwhile): each piece that reads is kept.
        let mut p = a;
        while p < b {
            let q = ((p / 4096 + 1) * 4096).min(b);
            let (from, to) = (p - at, q - at);
            if take_title(&mut dst[from as usize..to as usize], p) {
                read += 1;
                match &mut run {
                    Some((_, e)) if *e == from => *e = to,
                    _ => {
                        done(&mut run, &mut each);
                        run = Some((from, to));
                    }
                }
            } else {
                done(&mut run, &mut each);
            }
            p = q;
        }
        done(&mut run, &mut each);
    }
    all.saturating_sub(read)
}

/// [`queue_copy`] of at most [`CHUNK`] bytes.
fn queue_chunk(f: &Feed, inner: &mut Inner, at: u64, len: u64) {
    let to = at - f.start;
    // The fence is asked only when the ring has no room left (one call of the card's per range was some
    // thousands a frame).
    let mut offset = ring_take(&mut inner.head, inner.tail, len);
    if offset.is_none() {
        reclaim(f, inner);
        offset = ring_take(&mut inner.head, inner.tail, len);
    }
    if offset.is_none() {
        // The ring is full of copies not done: what is queued goes now, and the copy queue is waited for (a thread
        // of ours, never the title's), after which the whole ring is free again.
        STATS[RING_WAITS].fetch_add(1, Relaxed);
        if !inner.queued.is_empty()
            && let Err(e) = submit(f, inner)
        {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::error!("{HEAP_FEED_ENV}: the copies could not be sent ({e}); the card misses those bytes (said once)"));
            inner.queued.clear();
            inner.queued_bytes = 0;
        }
        if wait(f, inner.value).is_ok() {
            reclaim(f, inner);
            offset = ring_take(&mut inner.head, inner.tail, len);
        }
    }
    if let Some(offset) = offset {
        // SAFETY: the ring's bytes `[offset, offset + len)`, mapped for the CPU, which no copy in flight reads.
        let ring = unsafe { std::slice::from_raw_parts_mut((f.mapped as *mut u8).add(offset as usize), len as usize) };
        let mut runs: Vec<(u64, u64)> = Vec::new();
        // The check's model takes the bytes first, and the ring from it: the ring is upload memory the CPU writes
        // combined and reads uncached, so the model is never filled from it.
        #[cfg(feature = "diagnostics")]
        let modelled = check::asked() && {
            let started = std::time::Instant::now();
            let skipped = check::model_take(f.start, f.end, at, len, |a, b, bytes| {
                ring[a as usize..b as usize].copy_from_slice(bytes);
                runs.push((a, b));
            });
            if skipped != 0 {
                STATS[UNREADABLE].fetch_add(skipped, Relaxed);
            }
            STATS[DIAG_US].fetch_add(started.elapsed().as_micros() as u64, Relaxed);
            true
        };
        #[cfg(not(feature = "diagnostics"))]
        let modelled = false;
        if !modelled {
            let skipped = take_readable(ring, at, |a, b| runs.push((a, b)));
            if skipped != 0 {
                STATS[UNREADABLE].fetch_add(skipped, Relaxed);
            }
        }
        for (a, b) in runs {
            let (offset, to, len) = (offset + a, to + a, b - a);
            inner.queued_bytes += len;
            STATS[QUEUED_BYTES].fetch_add(len, Relaxed);
            if let Some(Queued { source: Source::Ring(last), at: last_to, len: last_len }) = inner.queued.last_mut()
                && *last + *last_len == offset
                && *last_to + *last_len == to
            {
                *last_len += len;
                continue;
            }
            inner.queued.push(Queued { source: Source::Ring(offset), at: to, len });
        }
        return;
    }
    // The ring could not be freed (the fence could not be waited for): upload memory of its own.
    STATS[OWN].fetch_add(1, Relaxed);
    let own = committed(&f.device, D3D12_HEAP_TYPE_UPLOAD, len, D3D12_RESOURCE_STATE_GENERIC_READ).and_then(|own| {
        let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut runs: Vec<(u64, u64)> = Vec::new();
        // SAFETY: a live upload buffer of `len` bytes, read into then unmapped.
        unsafe {
            own.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut data))?;
            let bytes = std::slice::from_raw_parts_mut(data as *mut u8, len as usize);
            let skipped = take_readable(bytes, at, |a, b| runs.push((a, b)));
            if skipped != 0 {
                STATS[UNREADABLE].fetch_add(skipped, Relaxed);
            }
            // (Diagnostics: the model is read back from upload memory here, slowly; this path is the rare one.)
            #[cfg(feature = "diagnostics")]
            for &(a, b) in &runs {
                check::model_wrote(f.start, f.end, at + a, &bytes[a as usize..b as usize]);
            }
            own.Unmap(0, None);
        }
        Ok((own, runs))
    });
    match own {
        Ok((own, runs)) => {
            for (a, b) in runs {
                inner.queued_bytes += b - a;
                STATS[QUEUED_BYTES].fetch_add(b - a, Relaxed);
                inner.queued.push(Queued { source: Source::Own(own.clone(), a), at: to + a, len: b - a });
            }
        }
        Err(e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::error!("{HEAP_FEED_ENV}: no upload memory for an announced range ({e}); the card misses those bytes (said once)"));
        }
    }
}

/// Before a host submission on `queue` (the submitting thread): the copies queued so far go to the copy queue, and
/// `queue` waits on the card for every copy sent so far.
pub(crate) fn send(queue: &ID3D12CommandQueue) {
    if !feeding() || !FILLED.load(Relaxed) {
        return;
    }
    let Some(f) = FEED.get() else { return };
    let started = std::time::Instant::now();
    let mut inner = f.inner.lock().unwrap_or_else(PoisonError::into_inner);
    drain(f, &mut inner);
    if !inner.queued.is_empty()
        && let Err(e) = submit(f, &mut inner)
    {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::error!("{HEAP_FEED_ENV}: the copies could not be sent ({e}); the card misses those bytes (said once)"));
        inner.queued.clear();
        inner.queued_bytes = 0;
    }
    let value = inner.value;
    drop(inner);
    if value != 0 {
        // Whether the copies are still running when the submission goes: then the card waits for them (the wait is
        // on the card; its length is not seen here, only how often).
        // SAFETY: our fence.
        if unsafe { f.fence.GetCompletedValue() } < value {
            STATS[CARD_WAITS].fetch_add(1, Relaxed);
        }
        let waiting = std::time::Instant::now();
        // SAFETY: the host's queue and our fence, both live.
        let _ = unsafe { queue.Wait(&f.fence, value) };
        STATS[WAIT_US].fetch_add(waiting.elapsed().as_micros() as u64, Relaxed);
    }
    STATS[SEND_US].fetch_add(started.elapsed().as_micros() as u64, Relaxed);
}

/// The 64 KiB pages around title memory `[start, start + len)`, as `[at, end)`.
fn around(start: u64, len: u64) -> (u64, u64) {
    const K64: u64 = 64 << 10;
    (start & !(K64 - 1), (start + len.max(1)).next_multiple_of(K64))
}

/// The heap is not fed, for good: said once, why ([`refused`]).
static NOT_FED: AtomicBool = AtomicBool::new(false);

/// The heap is not fed from now on, for `why`: its buffers are copied and refreshed as before (said once).
fn refused(why: &str) {
    if !NOT_FED.swap(true, SeqCst) {
        tracing::warn!("{HEAP_FEED_ENV}: the title's graphics heap is not fed, its buffers are copied and refreshed as before: {why}");
    }
}

/// Whether the heap may be fed: every hook in, the twin not asked for (said once when not).
fn allowed() -> bool {
    if NOT_FED.load(Relaxed) {
        return false;
    }
    if !all_hooked() {
        refused("not every hook of the title's announcements is in (another build, or an entry not as expected: the loader said which)");
        return false;
    }
    if crate::heap_twin::asked() {
        refused("LEONIDA_HEAP_TWIN is on, and the twin keeps the same part of the heap");
        return false;
    }
    true
}

/// Title memory `[start, start + len)` placed in the card buffer, if it lies in the fed part (the buffer made and
/// filled first if it is not): a placed buffer is not a copy, nothing watches or refreshes it. `None` leaves the
/// caller to do what it did before (`crate::port::place_for`): with the switch off, outside the fed part, or when the
/// heap is not fed ([`allowed`], or the buffer could not be made: today's path for all of it, said once).
pub(crate) fn place_for(start: u64, len: u64, window: bool) -> Option<crate::inplace::Placed> {
    if !asked() {
        return None;
    }
    let (at, end) = around(start, len);
    if !inside(PART[0].load(Relaxed), PART[1].load(Relaxed), at, end - at) {
        return None;
    }
    if !allowed() {
        return None;
    }
    if !ensure() || !FILLED.load(SeqCst) {
        refused("its buffer in the card's memory could not be made or filled (said above)");
        return None;
    }
    let f = FEED.get()?;
    match placed(&f.device, &f.heap, at - f.start, end - at) {
        Ok(buffer) => {
            crate::inplace::counted(window, len);
            // SAFETY: a live buffer.
            let gpu = unsafe { buffer.GetGPUVirtualAddress() } + (start - at);
            Some(crate::inplace::Placed { buffer, heap: f.heap.clone(), gpu, bias: start - at })
        }
        Err(e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!("{HEAP_FEED_ENV}: a buffer not placed in the fed heap ({e}): copied as before (said once)"));
            None
        }
    }
}

/// Diagnostics, `LEONIDA_HEAP_FEED_CHECK=1`: a model in the PC's memory of every byte fed (the first fill's
/// included), compared with title memory at each flip over the fed part but the card's own ranges and the transient
/// pool (whose pages of contexts still recording differ rightly). A difference is a CPU write no announcement
/// carried: the card holds older bytes there. Each is counted once (the model takes the title's bytes after the
/// count). Each 4 KiB page found differing is said (the first 64, then at powers of two) by what can name it
/// without an address: the part of the heap by the protection the title asked for it (0x8404, 0x2404, 0x2004 in
/// the fed part), the offset in the heap and in the page, the bytes that differ and their span, and the event of
/// the last note that covered the page. The frame line sums the bytes and pages by part. Expected: 0. (The
/// compare reads title memory while other threads of the title may write it: a count that does not repeat at the
/// same place may be such a race.)
#[cfg(feature = "diagnostics")]
mod check {
    use super::*;

    /// `LEONIDA_HEAP_FEED_CHECK=1`, read once.
    pub(super) fn asked() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var("LEONIDA_HEAP_FEED_CHECK").is_ok_and(|v| v.trim() == "1"))
    }

    /// The model of the fed part, made at the first byte fed.
    static MODEL: Mutex<Vec<u8>> = Mutex::new(Vec::new());

    /// Since the last line: compares, MB compared, differing bytes, differing 4 KiB pages, microseconds.
    pub(super) static CHECKED: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
    /// Pages said so far (the first ones, then at powers of two).
    static SAID: AtomicU64 = AtomicU64::new(0);
    const SAID_FIRST: u64 = 64;

    /// The parts of the graphics heap by the protection the title asks (`leonida-hle`'s `memclass`); a page of
    /// none of them counts in the last place.
    pub(super) const PARTS: [u32; 5] = [0x1004, 0x1404, 0x8404, 0x2404, 0x2004];
    /// Since the last line, by part: differing bytes, differing pages.
    pub(super) static BY_PART: [[AtomicU64; 2]; PARTS.len() + 1] = [const { [const { AtomicU64::new(0) }; 2] }; PARTS.len() + 1];

    /// The place of `protect` in [`PARTS`] (the last place: another, or none known).
    pub(super) fn part_index(protect: Option<u32>) -> usize {
        protect.and_then(|p| PARTS.iter().position(|&q| q == p)).unwrap_or(PARTS.len())
    }

    /// Per 4 KiB page of the fed part, the event of the last note that covered it, plus one (0: none yet).
    static PAGE_EVENT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

    /// A note of `[at, at + len)` for `event` was taken: its pages remember the event.
    pub(super) fn noted(start: u64, end: u64, at: u64, len: u64, event: u8) {
        if !asked() || len == 0 || at < start || at + len > end {
            return;
        }
        let mut pages = PAGE_EVENT.lock().unwrap_or_else(PoisonError::into_inner);
        if pages.is_empty() {
            pages.resize((end - start).div_ceil(4096) as usize, 0);
        }
        let (first, last) = (((at - start) / 4096) as usize, ((at + len - 1 - start) / 4096) as usize);
        pages[first..=last].fill(event.saturating_add(1));
    }

    /// The name of the event of the last note of page `page` (from the fed part's start).
    fn last_note(page: usize) -> &'static str {
        let pages = PAGE_EVENT.lock().unwrap_or_else(PoisonError::into_inner);
        match pages.get(page).copied().unwrap_or(0) {
            0 => "none",
            e => EVENTS.get(e as usize - 1).copied().unwrap_or("?"),
        }
    }

    /// The distance most often seen between the starts of the runs of differing bytes in a page (0: one run): a
    /// field written in every record of an array shows the array's stride.
    pub(super) fn stride_of(title: &[u8], model: &[u8]) -> usize {
        let mut starts = Vec::new();
        let mut inside = false;
        for (i, (a, b)) in title.iter().zip(model).enumerate() {
            let differs = a != b;
            if differs && !inside {
                starts.push(i);
            }
            inside = differs;
        }
        let mut counts: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
        for w in starts.windows(2) {
            *counts.entry(w[1] - w[0]).or_default() += 1;
        }
        counts.into_iter().max_by_key(|&(d, n)| (n, std::cmp::Reverse(d))).map_or(0, |(d, _)| d)
    }

    /// Of a page's bytes `title` against `model`: the first differing byte's offset, the bytes that differ, and
    /// their span (first to last). `None`: equal.
    pub(super) fn page_difference(title: &[u8], model: &[u8]) -> Option<(usize, usize, usize)> {
        let first = title.iter().zip(model).position(|(a, b)| a != b)?;
        let last = title.iter().zip(model).rposition(|(a, b)| a != b).unwrap_or(first);
        let n = title[first..=last].iter().zip(&model[first..=last]).filter(|(a, b)| a != b).count();
        Some((first, n, last - first + 1))
    }

    /// Title memory `[at, at + len)` was just fed: the model takes it.
    /// Title memory `[at, at + len)` into the model by [`take_readable`] (the model made at the first byte),
    /// each readable run then to `each` as its offsets in the range and its bytes in the model; the pages left out.
    pub(super) fn model_take(start: u64, end: u64, at: u64, len: u64, mut each: impl FnMut(u64, u64, &[u8])) -> u64 {
        let mut model = MODEL.lock().unwrap_or_else(PoisonError::into_inner);
        if model.is_empty() {
            model.resize((end - start) as usize, 0);
        }
        let from = (at - start) as usize;
        let part = &mut model[from..from + len as usize];
        let mut runs = Vec::new();
        let skipped = take_readable(part, at, |a, b| runs.push((a, b)));
        for (a, b) in runs {
            each(a, b, &part[a as usize..b as usize]);
        }
        skipped
    }

    pub(super) fn model_wrote(start: u64, end: u64, at: u64, bytes: &[u8]) {
        if !asked() {
            return;
        }
        let mut model = MODEL.lock().unwrap_or_else(PoisonError::into_inner);
        if model.is_empty() {
            model.resize((end - start) as usize, 0);
        }
        let from = (at - start) as usize;
        model[from..from + bytes.len()].copy_from_slice(bytes);
    }

    /// The differing runs of `title` against `model`, joined across gaps shorter than 16 bytes: `(offset, bytes
    /// differing, end)`.
    pub(super) fn differing(title: &[u8], model: &[u8]) -> Vec<(usize, usize, usize)> {
        let mut runs: Vec<(usize, usize, usize)> = Vec::new();
        // By 64 bytes first: most of it is equal.
        for (c, (t, m)) in title.chunks(64).zip(model.chunks(64)).enumerate() {
            if t == m {
                continue;
            }
            for (i, (a, b)) in t.iter().zip(m).enumerate() {
                if a == b {
                    continue;
                }
                let at = c * 64 + i;
                match runs.last_mut() {
                    Some((_, n, end)) if at < *end + 16 => {
                        *n += 1;
                        *end = at + 1;
                    }
                    _ => runs.push((at, 1, at + 1)),
                }
            }
        }
        runs
    }

    /// At a flip: the fed part compared with the model (see the module).
    pub(super) fn at_flip(start: u64, end: u64, transient: (u64, u64)) {
        if !asked() {
            return;
        }
        let started = std::time::Instant::now();
        let mut holes = CARDS.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if transient.1 > transient.0 {
            holes.push(transient);
        }
        let holes = sorted_joined(holes);
        let mut model = MODEL.lock().unwrap_or_else(PoisonError::into_inner);
        if model.is_empty() {
            return;
        }
        let (mut compared, mut bytes, mut pages) = (0u64, 0u64, 0u64);
        for (a, b) in committed_runs(start as usize, end as usize) {
            for (from, to) in less(a as u64, b as u64, &holes) {
                let (from, to) = (from as usize, to as usize);
                // SAFETY: committed, readable title memory (just asked).
                let title = unsafe { std::slice::from_raw_parts(from as *const u8, to - from) };
                let at = from - start as usize;
                let runs = differing(title, &model[at..at + (to - from)]);
                compared += (to - from) as u64;
                // The pages the runs touch, each once.
                let mut faulty: Vec<usize> = Vec::new();
                for &(offset, n, run_end) in &runs {
                    bytes += n as u64;
                    for page in (from + offset) / 4096..=(from + run_end - 1) / 4096 {
                        if faulty.last() != Some(&page) {
                            faulty.push(page);
                        }
                    }
                }
                pages += faulty.len() as u64;
                for page in faulty {
                    let (p_from, p_to) = ((page * 4096).max(from), (page * 4096 + 4096).min(to));
                    let (t, m) = (&title[p_from - from..p_to - from], &model[p_from - start as usize..p_to - start as usize]);
                    let Some((first, n, span)) = page_difference(t, m) else { continue };
                    let stride = stride_of(t, m);
                    // What wrote it: shaders whose bytes landed in title memory lately (`crate::watch`, 600 frames),
                    // or else the CPU.
                    let class = if crate::watch::landed_lately(page * 4096, 4096, 600) { "gpu landed" } else { "cpu" };
                    let protect = protection_of((page * 4096) as u64);
                    let part = part_index(protect);
                    BY_PART[part][0].fetch_add(n as u64, Relaxed);
                    BY_PART[part][1].fetch_add(1, Relaxed);
                    let said = SAID.fetch_add(1, Relaxed) + 1;
                    if said <= SAID_FIRST || said.is_power_of_two() {
                        // Never an address: the place by its offsets in the heap and in the page.
                        let heap_offset = p_from + first - (start as usize - crate::heap_twin::PREFIX);
                        tracing::warn!(
                            part = protect.map_or_else(|| "unknown".to_string(), |p| format!("{p:#x}")),
                            heap_offset = format_args!("{heap_offset:#x}"),
                            page_offset = format_args!("{:#x}", (p_from + first) % 4096),
                            bytes = n,
                            span,
                            stride,
                            class,
                            last_note = last_note((page * 4096 - start as usize) / 4096),
                            "{HEAP_FEED_ENV}_CHECK: a page of the fed heap holds title bytes no note carried, found at a flip (page {said})"
                        );
                    }
                }
                model[at..at + (to - from)].copy_from_slice(title);
            }
        }
        CHECKED[0].fetch_add(1, Relaxed);
        CHECKED[1].fetch_add(compared, Relaxed);
        CHECKED[2].fetch_add(bytes, Relaxed);
        CHECKED[3].fetch_add(pages, Relaxed);
        CHECKED[4].fetch_add(started.elapsed().as_micros() as u64, Relaxed);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn differing_runs_join_close_bytes() {
            let model = vec![0u8; 256];
            let mut title = model.clone();
            title[3] = 1;
            title[10] = 1;
            title[100] = 1;
            title[200] = 1;
            title[201] = 1;
            assert_eq!(differing(&title, &model), [(3, 2, 11), (100, 1, 101), (200, 2, 202)]);
            assert!(differing(&model, &model).is_empty());
        }

        #[test]
        fn a_differing_page_is_said_by_its_offset_bytes_and_span() {
            let model = vec![0u8; 4096];
            let mut title = model.clone();
            assert_eq!(page_difference(&title, &model), None);
            title[0x40] = 1;
            title[0x48] = 2;
            title[0x4f] = 3;
            assert_eq!(page_difference(&title, &model), Some((0x40, 3, 0x10)));
            assert_eq!(part_index(Some(0x2404)), 3);
            // One byte in each record of 48: the stride is seen.
            let mut records = model.clone();
            for at in (0x30..4096).step_by(48) {
                records[at] = 7;
            }
            assert_eq!(stride_of(&records, &model), 48);
            assert_eq!(page_difference(&records, &model), Some((0x30, 85, 4033)));
            assert_eq!(stride_of(&model, &model), 0);
            assert_eq!(part_index(Some(0x4)), PARTS.len());
            assert_eq!(part_index(None), PARTS.len());
        }
    }
}

/// The calls per frame of each hook that was called, as "name n".
fn calls_line(calls: &[u64], frames: f64) -> String {
    let f = frames.max(1.0);
    calls
        .iter()
        .zip(HOOKS)
        .filter(|(n, _)| **n != 0)
        .map(|(n, name)| format!("{name} {:.1}", *n as f64 / f))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The fed bytes per event as "name MB (ranges)", per frame, the largest first.
fn events_line(ranges: &[u64], bytes: &[u64], frames: f64) -> String {
    let f = frames.max(1.0);
    let mut by: Vec<(u64, u64, &str)> =
        ranges.iter().zip(bytes).zip(EVENTS).filter(|((r, _), _)| **r != 0).map(|((r, b), name)| (*b, *r, name)).collect();
    by.sort_by_key(|e| std::cmp::Reverse(e.0));
    by.iter().map(|(b, r, name)| format!("{name} {:.2} MB ({:.0})", *b as f64 / 1e6 / f, *r as f64 / f)).collect::<Vec<_>>().join(", ")
}

/// With the frame line: the announcements heard per frame, and what the feed did with them.
pub(crate) fn line(frames: f64) {
    let calls: Vec<u64> = CALLS.iter().map(|c| c.swap(0, Relaxed)).collect();
    if calls.iter().any(|&n| n != 0) {
        let all = if all_hooked() { "all hooks in" } else { "not all hooks in" };
        tracing::info!("graphics heap announcements ({HEAP_FEED_ENV}, {all}), calls per frame: {}", calls_line(&calls, frames));
    }
    if !feeding() {
        return;
    }
    let f = frames.max(1.0);
    let ranges: Vec<u64> = FED_RANGES.iter().map(|c| c.swap(0, Relaxed)).collect();
    let bytes: Vec<u64> = FED_BYTES.iter().map(|c| c.swap(0, Relaxed)).collect();
    let st = STATS.each_ref().map(|c| c.swap(0, Relaxed) as f64 / f);
    let flips = FLIPS.swap(0, Relaxed);
    #[allow(unused_mut)]
    let mut check = String::new();
    #[cfg(feature = "diagnostics")]
    if check::asked() {
        let c = check::CHECKED.each_ref().map(|c| c.swap(0, Relaxed));
        let by_part: Vec<String> = check::BY_PART
            .iter()
            .enumerate()
            .map(|(i, p)| (i, p[0].swap(0, Relaxed), p[1].swap(0, Relaxed)))
            .filter(|&(_, _, pages)| pages != 0)
            .map(|(i, bytes, pages)| {
                let part = check::PARTS.get(i).map_or_else(|| "unknown".to_string(), |p| format!("{p:#x}"));
                format!("{part} {bytes} bytes in {pages} pages")
            })
            .collect();
        check = format!(
            "; check (LEONIDA_HEAP_FEED_CHECK): {} compares, {:.0} MB, {} bytes in {} pages of 4 KiB not announced (expected 0) [{}], {:.2} ms per frame",
            c[0],
            c[1] as f64 / 1e6,
            c[2],
            c[3],
            by_part.join(", "),
            c[4] as f64 / 1000.0 / f
        );
    }
    tracing::info!(
        "the fed graphics heap ({HEAP_FEED_ENV}), per frame: {:.0} ranges noted, {:.2} MB [{}]; {:.3} ms noting (the hooks, title threads);          {:.1} drains of {:.0} notes into {:.0} joined ranges ({:.2} MB), {:.2} ms draining (ours; {:.2} of it the check's); {:.1} ranges cut by the card's own          ({:.3} MB left out), {:.1} outside the fed part, {:.1} into upload memory of their own (ring full); {:.2} notes refused (ring of          notes full), {:.2} whole syncs for them; {:.2} pages left out unreadable (unmapped since noted), {:.2} waits for the upload \
         ring; {:.1} sends of {:.0} copies (CopyBufferRegion; of {:.0} queued; {:.0} ranges folded into whole pages), {:.1} sends while copies ran (the card waits on them), {:.3} ms in the queue's Wait call, {:.2} ms sending (submitting thread, its drain included);          {:.1} steps of ours writing where nothing says (not fed); {flips} flips{check}",
        ranges.iter().sum::<u64>() as f64 / f,
        bytes.iter().sum::<u64>() as f64 / 1e6 / f,
        events_line(&ranges, &bytes, frames),
        st[HOOK_NS] / 1e6,
        st[DRAINS],
        st[TAKEN],
        st[JOINED],
        st[QUEUED_BYTES] / 1e6,
        st[DRAIN_US] / 1000.0,
        st[DIAG_US] / 1000.0,
        st[CARD_PIECES],
        st[CARD_BYTES] / 1e6,
        st[OUTSIDE],
        st[OWN],
        st[NOT_NOTED],
        st[WHOLE],
        st[UNREADABLE],
        st[RING_WAITS],
        st[SENDS],
        st[COPIES],
        st[QUEUED_COPIES],
        st[WIDENED],
        st[CARD_WAITS],
        st[WAIT_US] / 1000.0,
        st[SEND_US] / 1000.0,
        UNKNOWN.swap(0, Relaxed) as f64 / f,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_names_the_hooks_called_per_frame() {
        let mut calls = [0u64; HOOKS.len()];
        calls[0] = 2;
        calls[16] = 300;
        assert_eq!(calls_line(&calls, 2.0), "flip 1.0, write-back 150.0");
        assert_eq!(calls_line(&[0; HOOKS.len()], 2.0), "");
    }

    #[test]
    fn the_cards_own_ranges_are_sorted_and_joined() {
        let holes = sorted_joined(vec![(0x300, 0x400), (0x100, 0x180), (0x170, 0x200), (0x900, 0x900)]);
        assert_eq!(holes, [(0x100, 0x200), (0x300, 0x400)]);
    }

    #[test]
    fn a_range_is_cut_to_the_fed_part() {
        assert_eq!(clip(0x1000, 0x2000, 0x800, 0x1000), Some((0x1000, 0x1800)));
        assert_eq!(clip(0x1000, 0x2000, 0x1800, 0x1000), Some((0x1800, 0x2000)));
        assert_eq!(clip(0x1000, 0x2000, 0x2000, 0x10), None);
        assert_eq!(clip(0x1000, 0x2000, u64::MAX - 1, 0x10), None);
        assert!(inside(0x1000, 0x2000, 0x1000, 0x1000));
        assert!(!inside(0x1000, 0x2000, 0x1000, 0x1001));
        assert!(!inside(0, 0, 0, 0));
        assert_eq!(around(0x34e1_0040, 0x100), (0x34e1_0000, 0x34e2_0000));
    }

    #[test]
    fn the_ring_hands_out_whole_runs_and_waits_for_its_tail() {
        let mut head = 0;
        assert_eq!(ring_take(&mut head, 0, 0x100), Some(0));
        assert_eq!(ring_take(&mut head, 0, RING - 0x100), Some(0x100));
        // Full until the tail moves.
        assert_eq!(ring_take(&mut head, 0, 1), None);
        assert_eq!(head, RING);
        assert_eq!(ring_take(&mut head, 0x100, 0x100), Some(0));
        // A run that does not fit before the end starts again at 0, once the tail is past.
        let mut head = RING - 0x10;
        assert_eq!(ring_take(&mut head, RING - 0x10, 0x20), Some(0));
        assert_eq!(head, RING + 0x20);
        assert_eq!(ring_take(&mut head, 0, RING + 1), None);
    }

    #[test]
    fn off_unless_asked() {
        if asked() {
            return;
        }
        title_heap_reserved(crate::heap_twin::KIND, 0x3431_0000, crate::heap_twin::TOTAL);
        assert_eq!(PART[1].load(SeqCst), 0);
        written(0x34e1_0000, 0x100, 0);
        assert!(!feeding());
        assert!(place_for(0x34e1_0000, 0x100, false).is_none());
    }

    #[test]
    fn the_events_are_said_the_largest_first() {
        let mut ranges = [0u64; EVENTS.len()];
        let mut bytes = [0u64; EVENTS.len()];
        (ranges[0], bytes[0]) = (20, 2_000_000);
        (ranges[5], bytes[5]) = (4, 8_000_000);
        assert_eq!(events_line(&ranges, &bytes, 2.0), "materials 4.00 MB (2), write-backs 1.00 MB (10)");
    }

    /// A range whose page the title unmapped after its note is left out, not a fault.
    #[test]
    fn a_page_unmapped_since_its_note_fails_the_take() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        // SAFETY: a reservation of our own, its first page committed; released at the end.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 0x2_0000, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        // SAFETY: as above.
        assert!(!unsafe { VirtualAlloc(base as *const _, 0x1000, MEM_COMMIT, PAGE_READWRITE) }.is_null());
        // SAFETY: the committed page.
        unsafe { std::ptr::write_bytes(base as *mut u8, 0x5a, 0x1000) };
        let mut out = vec![0u8; 0x100];
        assert!(take_title(&mut out, base as u64 + 0x40));
        assert!(out.iter().all(|&b| b == 0x5a));
        // Reserved, not committed: as a page unmapped since its note.
        assert!(!take_title(&mut out, base as u64 + 0x1_0000));
        // Across the end of the committed page.
        assert!(!take_title(&mut out, base as u64 + 0x1000 - 0x80));
        // SAFETY: our reservation.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    /// A piece with a page unmapped in its middle: both neighbours are taken, only that page is left out.
    #[test]
    fn a_missing_page_leaves_its_neighbours_taken() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        // SAFETY: a reservation of our own, three pages committed, the middle one decommitted; released at the end.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 0x1_0000, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        // SAFETY: as above.
        unsafe {
            assert!(!VirtualAlloc(base as *const _, 0x3000, MEM_COMMIT, PAGE_READWRITE).is_null());
            std::ptr::write_bytes(base as *mut u8, 0x11, 0x1000);
            std::ptr::write_bytes((base + 0x2000) as *mut u8, 0x33, 0x1000);
            assert_ne!(VirtualFree((base + 0x1000) as *mut _, 0x1000, MEM_DECOMMIT), 0);
        }
        // From the middle of the first page to the middle of the third.
        let mut out = vec![0u8; 0x2000];
        let mut runs = Vec::new();
        let skipped = take_readable(&mut out, base as u64 + 0x800, |a, b| runs.push((a, b)));
        assert_eq!(skipped, 1);
        assert_eq!(runs, [(0, 0x800), (0x1800, 0x2000)]);
        assert!(out[..0x800].iter().all(|&b| b == 0x11));
        assert!(out[0x1800..].iter().all(|&b| b == 0x33));
        // Whole, all of it in one run.
        let mut runs = Vec::new();
        assert_eq!(take_readable(&mut out[..0x400], base as u64, |a, b| runs.push((a, b))), 0);
        assert_eq!(runs, [(0, 0x400)]);
        // SAFETY: our reservation.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    #[test]
    fn a_hook_number_out_of_range_is_ignored() {
        heard(HOOKS.len());
        heard(usize::MAX);
    }
}
