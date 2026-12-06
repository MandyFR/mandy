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

/// Why a range is final, by the loader's numbers (`leonida_loader::heapfeed::Event`), for the line.
const EVENTS: [&str; 11] = [
    "write-backs",
    "flips",
    "transient releases",
    "transient kicks",
    "retired transient pages",
    "materials",
    "record pool",
    "draw records",
    "instance lists",
    "writes of ours",
    "remaps",
];
/// Ours: a write of the layer's own into the fed part ([`layer_wrote`]); and pages the title mapped anew there
/// ([`remapped`]).
const LAYER: usize = 9;
const REMAP: usize = 10;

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
static STATS: [AtomicU64; 15] = [const { AtomicU64::new(0) }; 15];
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
    for &(a, b) in &runs {
        // SAFETY: committed, readable title memory (just asked); the upload buffer holds `total` bytes.
        unsafe { std::ptr::copy_nonoverlapping(a as *const u8, (data as *mut u8).add(offset), b - a) };
        #[cfg(feature = "diagnostics")]
        check::model_wrote(f.start, f.end, a as u64, (b - a) as u64);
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
    let copies = queued.len() as u64;
    for q in queued {
        let (source, offset) = match q.source {
            Source::Ring(offset) => (f.ring.clone(), offset),
            Source::Own(buffer, offset) => {
                inner.own.push((value, buffer.clone()));
                (buffer, offset)
            }
        };
        // SAFETY: both buffers live; the range lies in each (cut to the fed part, taken in the source).
        unsafe { list.CopyBufferRegion(&f.card, q.at, &source, offset, q.len) };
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
    let taken = notes.drain(|n| {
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

/// The thread that takes the notes while the title runs, so that the submitting thread finds few left: every
/// millisecond (or the timer's step), and the copies go to the copy queue once a quarter of the upload ring waits
/// (its bytes come back only once the copy queue is past them).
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
        if inner.queued_bytes >= RING / 4
            && let Err(e) = submit(f, &mut inner)
        {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::error!("{HEAP_FEED_ENV}: the copies could not be sent ({e}); the card misses those bytes (said once)"));
            inner.queued.clear();
            inner.queued_bytes = 0;
        }
    }
}

/// A write of the layer's own into title memory `[at, at + len)` (a copy it made for the title): fed as the
/// title's.
pub(crate) fn layer_wrote(at: usize, len: usize) {
    if feeding() {
        written(at as u64, len as u64, LAYER);
    }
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
    let to = at - f.start;
    inner.queued_bytes += len;
    STATS[QUEUED_BYTES].fetch_add(len, Relaxed);
    reclaim(f, inner);
    let tail = inner.tail;
    if let Some(offset) = ring_take(&mut inner.head, tail, len) {
        // SAFETY: committed title memory the title just announced; the ring's bytes `[offset, offset + len)`,
        // which no copy in flight reads.
        unsafe { std::ptr::copy_nonoverlapping(at as *const u8, (f.mapped as *mut u8).add(offset as usize), len as usize) };
        #[cfg(feature = "diagnostics")]
        check::model_wrote(f.start, f.end, at, len);
        if let Some(Queued { source: Source::Ring(last), at: last_to, len: last_len }) = inner.queued.last_mut()
            && *last + *last_len == offset
            && *last_to + *last_len == to
        {
            *last_len += len;
            return;
        }
        inner.queued.push(Queued { source: Source::Ring(offset), at: to, len });
        return;
    }
    // The ring is full: upload memory of its own.
    STATS[OWN].fetch_add(1, Relaxed);
    let own = committed(&f.device, D3D12_HEAP_TYPE_UPLOAD, len, D3D12_RESOURCE_STATE_GENERIC_READ).and_then(|own| {
        let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
        // SAFETY: a live upload buffer of `len` bytes, written whole then unmapped; committed title memory.
        unsafe {
            own.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut data))?;
            std::ptr::copy_nonoverlapping(at as *const u8, data as *mut u8, len as usize);
            own.Unmap(0, None);
        }
        Ok(own)
    });
    match own {
        Ok(own) => {
            #[cfg(feature = "diagnostics")]
            check::model_wrote(f.start, f.end, at, len);
            inner.queued.push(Queued { source: Source::Own(own, 0), at: to, len });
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
        // SAFETY: the host's queue and our fence, both live.
        let _ = unsafe { queue.Wait(&f.fence, value) };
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
/// count), and the first ones are said with their place. Expected: 0. (The compare reads title memory while other
/// threads of the title may write it: a count that does not repeat at the same place may be such a race.)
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
    /// Differences said so far (the first ones, then at powers of two).
    static SAID: AtomicU64 = AtomicU64::new(0);

    /// Title memory `[at, at + len)` was just fed: the model takes it.
    pub(super) fn model_wrote(start: u64, end: u64, at: u64, len: u64) {
        if !asked() {
            return;
        }
        let mut model = MODEL.lock().unwrap_or_else(PoisonError::into_inner);
        if model.is_empty() {
            model.resize((end - start) as usize, 0);
        }
        let from = (at - start) as usize;
        // SAFETY: title memory the caller just read.
        let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, len as usize) };
        model[from..from + len as usize].copy_from_slice(bytes);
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
                let mut last_page = usize::MAX;
                for &(offset, n, run_end) in &runs {
                    bytes += n as u64;
                    for page in (from + offset) / 4096..=(from + run_end - 1) / 4096 {
                        if page != last_page {
                            pages += 1;
                            last_page = page;
                        }
                    }
                    let said = SAID.fetch_add(1, Relaxed) + 1;
                    if said <= 16 || said.is_power_of_two() {
                        tracing::warn!(
                            address = format_args!("{:#x}", from + offset),
                            offset = format_args!("{:#x}", at + offset),
                            bytes = n,
                            span = run_end - offset,
                            "{HEAP_FEED_ENV}_CHECK: title bytes of the fed heap no announcement carried, found at a flip (difference {said})"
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
        check = format!(
            "; check (LEONIDA_HEAP_FEED_CHECK): {} compares, {:.0} MB, {} bytes in {} pages of 4 KiB not announced (expected 0), {:.2} ms per frame",
            c[0],
            c[1] as f64 / 1e6,
            c[2],
            c[3],
            c[4] as f64 / 1000.0 / f
        );
    }
    tracing::info!(
        "the fed graphics heap ({HEAP_FEED_ENV}), per frame: {:.0} ranges noted, {:.2} MB [{}]; {:.3} ms noting (the hooks, title threads);          {:.1} drains of {:.0} notes into {:.0} joined ranges ({:.2} MB), {:.2} ms draining (ours); {:.1} ranges cut by the card's own          ({:.3} MB left out), {:.1} outside the fed part, {:.1} into upload memory of their own (ring full); {:.2} notes refused (ring of          notes full), {:.2} whole syncs for them; {:.1} sends of {:.0} copies, {:.2} ms sending (submitting thread, its drain included);          {flips} flips{check}",
        ranges.iter().sum::<u64>() as f64 / f,
        bytes.iter().sum::<u64>() as f64 / 1e6 / f,
        events_line(&ranges, &bytes, frames),
        st[HOOK_NS] / 1e6,
        st[DRAINS],
        st[TAKEN],
        st[JOINED],
        st[QUEUED_BYTES] / 1e6,
        st[DRAIN_US] / 1000.0,
        st[CARD_PIECES],
        st[CARD_BYTES] / 1e6,
        st[OUTSIDE],
        st[OWN],
        st[NOT_NOTED],
        st[WHOLE],
        st[SENDS],
        st[COPIES],
        st[SEND_US] / 1000.0,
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

    #[test]
    fn a_hook_number_out_of_range_is_ignored() {
        heard(HOOKS.len());
        heard(usize::MAX);
    }
}
