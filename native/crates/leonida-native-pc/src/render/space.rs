//! The title's address space on the card (`docs/PC_RENDER.md`, "Memory").
//!
//! The engine keeps one kind of address for the processor and the graphics chip, does arithmetic on it and stores it in views, tables and
//! root arguments. So the card gets the same space: reserved buffers ("windows") over every address the title can have ([`SPAN`]). A window
//! begins every [`STEP`] and is twice as long, so whatever begins in one and is no longer than a step ends in it; the byte at title address
//! `a` is byte `a % STEP` of window `a / STEP`. Turning an address into the card's is one table entry and one addition.
//!
//! (One buffer over all of it would do without the table, and shaders and address writes take it, but the driver of the card this was
//! written on cuts the offsets of copy commands to 32 bits: a copy from 5 GiB read what lies at 1 GiB. No offset here passes 32 bits.)
//!
//! Card memory stands behind the parts that hold buffers, [`GRANULE`] by granule (the pages the engine's streaming allocator works in),
//! from the first time a buffer lies there ([`Space::hold`]) to a few frames after the last one there went ([`Space::let_go`]). It is
//! memory of the card that the processor writes in place (an upload heap on the card, "resizable BAR"), in heaps of [`HEAP`] bytes that go
//! back to the card some seconds after the last buffer in them went (a thread makes them ahead and lets them go, [`Space::work`]): what the
//! engine writes for the
//! card is copied there once, at the end of its write window, with no staging, no copy list and no order between queues to keep. That is
//! right for the reason it was right on the console: the engine never writes what a list in flight still reads. The engine's block for a
//! frame's small things is that memory itself as far as the engine only writes there ([`Space::arena`]): nothing of it is copied. What it
//! reads there too is ordinary memory, with a copy on the card ([`super::cached`]).
//!
//! What processor and card both use at any time (results the processor reads, memory it writes with no window around it) is the title's own
//! memory on the card too: a buffer of ours lies over it in place ([`Space::show`]), so both see each other's writes as on the console. The
//! card reaches it over the bus, which is for small things. (The driver takes such memory for buffers of their own and not for the windows'
//! tiles; so an address in it leads to the buffer over it.) The title's heaps are sections of Windows', which are opened whole and by their
//! handles: opening memory by its address loses what others write there meanwhile ([`crate::system::pieces`]). But only the granules somebody
//! asked for are the title's from then on, and who asked is kept ([`Wants`]): where nobody needs that memory (any more), a buffer that does not
//! either gets the card's instead ([`Space::hold`]). Else the engine's largest buffers would end up behind the bus, one after the other.
//! (With one of AMD's cards under Linux it is opened portion by portion: [`portions`].)
//!
//! The finished programs name constants by a short address, below 2 GiB ([`SHORT`]). Constants that lie higher get a second address there
//! that shows the same memory ([`Space::short`]): addresses nobody else is given, because we take them from the process first. What is
//! shown in place has none, however low it lies: constants there (the engine writes a draw's into heaps of the frame's in its own memory) are
//! copied into memory of ours that has ([`Space::near`]).
//!
//! The card counts a typed view's texels from its buffer's beginning. Texels of three floats begin on any four bytes of the game's buffers,
//! and a window's beginning is no multiple of 12. So the windows can begin one or two granules earlier as well ([`Space::on_twelve`]): a
//! granule is 4 bytes more than a multiple of 12, and one of the three fits.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::Memory::*;
use windows::core::{HSTRING, Interface};

use super::cached::Cached;
use super::card;
use super::cvv;
use super::fast::Map;
use super::files;
use super::files_card::Stretches;
use super::mapper::{Mapper, Row};
use super::mirror::{Marks, Mirror};
use super::ours::{self, Kind};
use super::slow::{self, On};
use super::views::Mapped;
use crate::d3d::err;
use crate::system::pieces;

mod close_up;
mod portions;
use portions::{Behind, Opened};

/// Title addresses lie below this, as all of a program's do. (The title's own heaps lie where Windows puts them: terabytes up.)
pub(crate) const SPAN: u64 = 1 << 47;
/// How far apart the windows begin, and the longest thing that surely lies in one.
pub(crate) const STEP: u64 = 2 << 30;
/// How much is given memory at a time: a tile of the card's.
pub(crate) const GRANULE: u64 = 64 << 10;
/// Granules between the beginnings of two windows.
const PER: u64 = STEP / GRANULE;

/// How long a window is.
///
/// D3DMetal keeps no more than 32 bits of a buffer's length for its raw views: over one of 4 GiB they have no bytes at all, and whatever a program reads
/// through them is nought (measured on macOS 26.7 with D3DMetal 4.0 beta 4; views of texels and of constants are right). So on a Mac a window ends one
/// granule sooner.
const fn wide(mac: bool) -> u64 {
    if mac { 2 * STEP - GRANULE } else { 2 * STEP }
}
/// The size of a heap whose granules are dealt out one by one, unless `LEONIDA_NATIVE_RENDER_HEAP_MB` says 1, 2 or 4 ([`heap_bytes`]). One granule in
/// use keeps all of it, so smaller ones leave less of them half empty, and cost no more to make. But with heaps of 1 MiB a player's card drew 10.8 fps
/// where it had drawn 25, and 24 without memory of this kind.
const HEAP: u64 = 4 << 20;
/// Fewer bytes than this are read as they come.
const STREAMED: usize = 128;

/// Copies what the processor sees of the card's memory. It is not kept in the processor's caches, and a plain load goes over the bus for its own few bytes
/// alone; one that streams brings 64 at once. From ordinary memory both do the same. (Origin: NOTICE.md.) `LEONIDA_NATIVE_STREAM_READS=0`: plain loads.
///
/// # Safety
/// `from` can be read and `to` written for `len` bytes, and they do not overlap.
unsafe fn copy_from_card(from: *const u8, to: *mut u8, len: usize) {
    static STREAMS: OnceLock<bool> = OnceLock::new();
    if len >= STREAMED && *STREAMS.get_or_init(|| std::is_x86_feature_detected!("avx2") && super::stays_on("LEONIDA_NATIVE_STREAM_READS")) {
        // SAFETY: the processor has AVX2; the rest is the caller's.
        unsafe { stream_from(from, to, len) };
    } else {
        // SAFETY: the caller's.
        unsafe { std::ptr::copy_nonoverlapping(from, to, len) };
    }
}

/// # Safety
/// As [`copy_from_card`], and the processor has AVX2.
#[target_feature(enable = "avx2")]
unsafe fn stream_from(from: *const u8, to: *mut u8, len: usize) {
    use std::arch::x86_64::{_mm_mfence, _mm256_storeu_si256, _mm256_stream_load_si256};
    let mut at = ((from as usize).wrapping_neg() & 31).min(len);
    // SAFETY: what comes first brings `from` to a multiple of 32; every load and store stays inside the two stretches.
    unsafe {
        std::ptr::copy_nonoverlapping(from, to, at);
        // (Loads that stream may go ahead of others: not ahead of whatever was read or written before.)
        _mm_mfence();
        while len - at >= 32 {
            let v = _mm256_stream_load_si256(from.add(at).cast());
            _mm256_storeu_si256(to.add(at).cast(), v);
            at += 32;
        }
        std::ptr::copy_nonoverlapping(from.add(at), to.add(at), len - at);
    }
}

fn heap_bytes() -> u64 {
    static IS: OnceLock<u64> = OnceLock::new();
    *IS.get_or_init(|| heap_said(std::env::var("LEONIDA_NATIVE_RENDER_HEAP_MB").ok().as_deref()))
}
fn heap_said(value: Option<&str>) -> u64 {
    match value.and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(mib @ (1 | 2 | 4)) => mib << 20,
        _ => HEAP,
    }
}
/// Frames such a heap stays with nothing in it.
const KEPT: u64 = 300;
/// They go back one by one, so far apart: Windows takes 0.25 ms for each MiB, nobody else gets to the card's memory meanwhile, and after a fast drive
/// there are a hundred at once.
const BETWEEN: std::time::Duration = std::time::Duration::from_millis(4);
/// With fewer free granules than this, heaps are made ahead of need ...
const LOW: usize = (32 << 20) / GRANULE as usize;
/// ... and so many bytes of heaps with nothing in them stay for good. (No less than [`LOW`], or what goes back is made ahead again at once.)
const SPARE: u64 = 48 << 20;
/// [`LOW`] while the card is short of memory, or has little ([`card::small`]).
const LOW_SHORT: usize = LOW / 2;
/// `LEONIDA_NATIVE_RENDER_RESERVE_IN_HOLES=0`: the reserve is empty heaps on such cards too, as many as [`LOW`] is.
fn in_holes() -> bool {
    static IS: OnceLock<bool> = OnceLock::new();
    *IS.get_or_init(|| unless_off("LEONIDA_NATIVE_RENDER_RESERVE_IN_HOLES")) && (card::no_stock() || card::small())
}
fn unless_off(name: &str) -> bool {
    !std::env::var(name).is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}
fn low() -> usize {
    if in_holes() { LOW_SHORT } else { LOW }
}
/// Whether a heap with nothing in it stays, one of `tiles` granules. `empty`: how many bytes such heaps have in all; `free`: how many granules are free,
/// wherever they lie; `reserve`: with fewer of them heaps are made ahead ([`Space::reserve`]). Where the holes in heaps something lies in are a reserve
/// (`in_holes`) no more stays than that needs, and a quarter: or what goes back is made again at once.
fn stays_empty(short: bool, in_holes: bool, reserve: usize, empty: u64, free: usize, tiles: usize) -> bool {
    let bytes = reserve as u64 * GRANULE;
    match (in_holes, short) {
        (true, _) => free < tiles + reserve + reserve / 4,
        (_, true) => empty <= bytes,
        _ => empty <= SPARE.max(bytes + bytes / 2),
    }
}

/// The reserve follows what single frames took lately, up to so much: on a card that is short of memory, on one that has little, and on any other. (Loading
/// takes hundreds of MiB in one frame, and nobody plays then. And where the card is short Windows puts something away for each heap: one of 4 MiB took
/// 20 ms of a frame on an RTX 4070 with 8 GB. So a little more is kept there as well.)
const FOLLOWS_TO: [usize; 3] = [(32 << 20) / GRANULE as usize, (48 << 20) / GRANULE as usize, (96 << 20) / GRANULE as usize];
/// So many frames count together. What one frame took is known for that long at least, and for twice as long at the most.
const TOGETHER: u64 = 600;

/// How many granules single frames took out of the free ones.
#[derive(Default)]
struct Taken {
    frame: u64,
    now: usize,
    /// The most of one frame, among those that count together with this one and among those before.
    most: [usize; 2],
}

impl Taken {
    /// The frame is this one.
    fn comes_to(&mut self, frame: u64) {
        match (frame / TOGETHER).saturating_sub(self.frame / TOGETHER) {
            0 => {}
            1 => self.most = [0, self.most[0]],
            _ => self.most = [0; 2],
        }
        if frame != self.frame {
            (self.frame, self.now) = (frame, 0);
        }
    }

    fn one(&mut self, frame: u64) {
        self.comes_to(frame);
        self.now += 1;
        self.most[0] = self.most[0].max(self.now);
    }

    /// The most one frame took lately, as far as the books are.
    fn most(&self) -> usize {
        self.most[0].max(self.most[1])
    }
}

/// The reserve when a frame took `most` lately: that and a quarter, but no less than `least`.
fn reserve_for(most: usize, least: usize, small: bool, short: bool) -> usize {
    let [if_short, if_small, else_] = FOLLOWS_TO;
    let to = if short { if_short } else if small { if_small } else { else_ };
    (most + most / 4).min(to).max(least)
}

/// Ordinary memory in the place of the card's, which the processor writes in place and the card reads over the bus. (origin: NOTICE.md)
const SPILL: D3D12_HEAP_PROPERTIES = D3D12_HEAP_PROPERTIES { CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE, ..cvv::ORDINARY };
/// The largest card this is for.
const SPILLS: u64 = 8 << 30;
/// So many bytes of buffers a card of that size keeps on it while Ray Reconstruction makes the pictures, before it is short: its own targets come late.
const BUFFERS_WITH_RR: u64 = 1792 << 20;
/// Whether what no hole takes goes into ordinary memory ([`SPILL`]): on a card of 8 GB that is short of memory. Something has to go there then, and else
/// Windows chooses what, late, and brings it back later still. `on_card`: the bytes of buffers there are on it.
fn spills(short: bool, room: Option<u64>, rr: bool, on_card: u64) -> bool {
    room.is_some_and(|room| room <= SPILLS) && (short || rr && on_card >= BUFFERS_WITH_RR)
}

/// So much is made ahead before the world is there, where the card has [`FIRST_ROOM`] free: the first buffers take about 890 MiB, 400 of them in one
/// frame. (origin: NOTICE.md)
const FIRST: u64 = 832 << 20;
const FIRST_ROOM: u64 = 6 << 30;
/// The most blocks of the title's memory that the card is shown.
const SHOWS: usize = 4096;
/// See [`slice`]. (A view of 12-byte texels begins up to two granules in front of its bytes, and who has an address alone looks at what lies behind it.)
const SLICE: u64 = 4 << 20;
const LONG: u64 = 64 << 20;
const IN_FRONT: u64 = 2;
const BEHIND: u64 = 1 << 20;
/// How much is taken at the most until two kinds of memory lie in a row.
const TRIED: u64 = 3 << 30;
/// Frames after which no list reads what was let go any more.
const FRAMES: u64 = 6;
/// In [`Part::shown_at`]: nobody needs the title's own memory there (any more).
const LOOSE: u16 = 1 << 15;
/// Likewise: nobody but those who had an address alone ([`Wants::Always`]). A buffer of the card's may take the place of either.
const NAMED: u16 = 1 << 14;
/// What is left of it is the block's number and one.
const BLOCK: u16 = NAMED - 1;
/// Addresses below this have the short form.
pub(crate) const SHORT: u64 = 0x7fff_0000;
/// `MEM_TOP_DOWN`: from the highest free addresses on (low ones are what the title gets for its own 32-bit requests).
const MEM_TOP_DOWN: u32 = 0x10_0000;
/// We leave alone what lies below this.
pub(super) const LOWEST: u64 = 256 << 20;
/// How much of them we ask for, the first that is to be had.
const SECOND: [u64; 5] = [1 << 30, 768 << 20, 512 << 20, 256 << 20, 128 << 20];
/// So many granules of them, or an eighth where there are few, are never second addresses: memory of ours lies there that is taken late
/// ([`Space::near`]), above all the copies of the constants that got none ([`super::kept`]). In a long game the others do run out.
const ASIDE: u32 = (64 << 20) / GRANULE as u32;

/// Memory of the card's alone, for buffers where the processor cannot write it in place.
const UNSEEN: D3D12_HEAP_PROPERTIES = D3D12_HEAP_PROPERTIES {
    Type: D3D12_HEAP_TYPE_DEFAULT,
    CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
    MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
    CreationNodeMask: 0,
    VisibleNodeMask: 0,
};
/// In [`Part::granules`]: there is such memory.
const NO_ADDRESS: usize = 1;

/// Memory of the card that the processor writes in place.
const UPLOAD: D3D12_HEAP_PROPERTIES = D3D12_HEAP_PROPERTIES {
    Type: D3D12_HEAP_TYPE_GPU_UPLOAD,
    CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
    MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
    CreationNodeMask: 0,
    VisibleNodeMask: 0,
};

struct Heap {
    heap: ID3D12Heap,
    /// Kept: its mapping is where the processor writes.
    _whole: ID3D12Resource,
    /// (0: the processor does not see it.)
    cpu: usize,
    bytes: u64,
    /// It is ordinary memory in the place of the card's ([`SPILL`]).
    spill: bool,
}

/// A heap by its number.
struct Tiles {
    /// (Gone when nothing was in it for a while.)
    heap: Option<Heap>,
    /// How many of its tiles are dealt out.
    used: u32,
    /// Entries for this heap still in the empty queue, including stale ones.
    queued: usize,
    /// For each tile the places in the windows it was mapped to; some show another one by now. None for a heap that is somebody's as a whole:
    /// that stays for good.
    shows: Vec<Vec<Place>>,
    /// What lies in it is moving out, and nobody gets a place in it ([`close_up`]); and the frame until which that is not tried.
    closing: bool,
    left_alone: u64,
}

impl Tiles {
    fn whole(heap: Heap) -> Tiles {
        Tiles { heap: Some(heap), used: 0, queued: 0, shows: Vec::new(), closing: false, left_alone: 0 }
    }
    fn dealt(heap: Heap) -> Tiles {
        let tiles = (heap.bytes / GRANULE) as usize;
        Tiles { heap: Some(heap), used: 0, queued: 0, shows: vec![Vec::new(); tiles], closing: false, left_alone: 0 }
    }
    fn emptied(&mut self, now: u64, n: u32) -> (u64, u32, Instant) {
        self.queued += 1;
        (now, n, Instant::now())
    }
    fn there(&self) -> &Heap {
        self.heap.as_ref().expect("a heap something lies in is there")
    }
}

/// A granule of a window: its step, how many granules the window begins earlier, and the number in it.
type Place = (u32, u8, u32);

/// The block the engine writes its frames' data into, in one piece for the processor: the arena, and the frame heaps behind it.
struct Arena {
    /// Where the processor sees it.
    cpu: u64,
    /// Its title address, and its length.
    address: u64,
    len: u64,
    /// How much from its beginning on holds constants, and the address of that below [`SHORT`] (0: none).
    named: u64,
    short: u64,
    /// How much from its beginning on is memory of the card, which the processor writes in place.
    on_card: u64,
    /// The rest, which the processor reads too.
    cached: Option<Cached>,
    /// What of the arena's pages is to go to the card, where they lie in its own memory.
    pages: Option<Arc<Marks>>,
    /// None of it was the title's own memory shown in place when it was made; it cannot become that later ([`Space::lies_in`]).
    apart: bool,
}

/// Second addresses, below [`SHORT`].
struct Second {
    /// Our stretch of addresses: its beginning and its granules.
    from: u64,
    granules: u32,
    /// So many of them are for all, the rest is aside.
    shared: u32,
    /// The first of them for some granules in a row (the first one's number and how many).
    of: Map<(u64, u32), u32>,
    /// All of them that show a granule, each with the granules in a row it was given for.
    at: Map<u64, Vec<(u32, (u64, u32))>>,
    /// What nobody has, in granules: rows of any length that end beside each other are one again. (tikD1337's pull request 1237. By their length
    /// alone, a long game had only short ones left, and the lasting copies of constants found no room.)
    free: Stretches,
    /// The same at the end, for memory of ours alone ([`ASIDE`]).
    aside: Stretches,
}

struct Backing {
    second: Option<Second>,
    heaps: Vec<Tiles>,
    /// Numbers of heaps that are gone.
    vacant: BTreeSet<u32>,
    /// Heaps whose last granule went, in which frame and when.
    empty: VecDeque<(u64, u32, Instant)>,
    /// Heaps nothing leads to any more once the queue has come so far.
    gone: VecDeque<(u64, Heap)>,
    /// What each place in the windows shows that was ever mapped: heap and tile.
    shown: Map<Place, (u32, u32)>,
    /// Tiles with nothing in them: heap and number.
    free: BTreeSet<(u32, u32)>,
    taken: Taken,
    /// Those of heaps beside the card ([`SPILL`]): dealt out only where new ones would be.
    beside: BTreeSet<(u32, u32)>,
    /// Where each granule's memory lies.
    places: Map<u64, (u32, u32)>,
    /// The buffers that processor and card both use ([`Wants::Buffer`]), by address: their bytes, and how many of them begin there.
    both: BTreeMap<u64, (u64, u32)>,
    /// How many hold each granule that somebody holds.
    held: Map<u64, u32>,
    /// How many need the title's own memory in each granule that somebody needs it in ([`Wants`]).
    meant: Map<u64, Meant>,
    /// Granules the last holder left, and in which frame.
    leaving: VecDeque<(u64, u64)>,
    /// The last frame each of them was left in: one can be held and left again before its first turn comes.
    left: Map<u64, u64>,
    /// Granules that have only what [`Space::copy_for_now`] put there: some bytes of the title's, and nothing around them.
    copied: BTreeSet<u64>,
    /// The portions of the title's own memory that are open, by block and number ([`portions`]).
    open: BTreeMap<(usize, usize), Opened>,
    /// Those that were closed, which go when the queue has come so far.
    closed: VecDeque<(u64, Opened)>,
}

/// Who needs the title's own memory in a granule.
#[derive(Default)]
struct Meant {
    /// How many buffers that processor and card both use lie in it.
    buffers: u32,
    named: Option<Named>,
}

/// Bytes of a granule that were named by an address alone.
struct Named {
    who: &'static str,
    /// The first of them in the granule, and the one behind the last.
    from: u32,
    to: u32,
    /// The frame it began in.
    frame: u64,
}

/// Why somebody has the title's own memory shown in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wants {
    /// Somebody (by this name) has only an address, of which nobody said what lies there: processor and card both use it, until a buffer of the
    /// card's alone is announced over it.
    Always(&'static str),
    /// A buffer that both use lies there, until [`Space::no_longer`].
    Buffer,
    /// Nobody said what lies there. A buffer may, soon.
    Perhaps,
}

/// `LEONIDA_NATIVE_RENDER_SPACE=1`: the log has every address that is named without a buffer, and every buffer that lies with others.
fn says() -> bool {
    static SAYS: OnceLock<bool> = OnceLock::new();
    *SAYS.get_or_init(|| std::env::var_os("LEONIDA_NATIVE_RENDER_SPACE").is_some_and(|v| v == "1"))
}

/// Tiles in a row, in a window and in a heap.
#[derive(Clone, Copy)]
struct Run {
    window: u64,
    /// The window begins so many granules before its step (nearly always none).
    earlier: u32,
    to: u32,
    heap: u32,
    from: u32,
    tiles: u32,
}

/// Tiles to be mapped, those in a row as one.
#[derive(Default)]
struct Runs(Vec<Run>);

impl Runs {
    fn add(&mut self, window: u64, earlier: u32, to: u32, (heap, from): (u32, u32)) {
        match self.0.last_mut() {
            Some(r) if (r.window, r.earlier, r.heap) == (window, earlier, heap) && r.to + r.tiles == to && r.from + r.tiles == from => r.tiles += 1,
            _ => self.0.push(Run { window, earlier, to, heap, from, tiles: 1 }),
        }
    }
}

struct Window {
    resource: ID3D12Resource,
    va: u64,
}

/// What is known of the granules from one window's beginning to the next one's. Made when the first of them is used.
struct Part {
    window: OnceLock<Window>,
    /// The same that begin one and two granules earlier, for views of 12-byte texels.
    earlier: [OnceLock<Window>; 2],
    /// In which of those each granule is shown: its own step's (bits 0 and 1), the step's before (bits 2 and 3). It stays so when its memory
    /// goes: the next one's is shown there too.
    in_earlier: Box<[AtomicU8]>,
    /// The processor's address of the memory behind each granule (0: none yet, or not yet mapped in the granule's own window; [`NO_ADDRESS`]: memory it
    /// does not see).
    granules: Box<[AtomicUsize]>,
    /// Whether the window before the granule's own has it too (in its second half: something that crosses the seam lies there).
    also_before: Box<[AtomicBool]>,
    /// For each granule the block of the title's own memory that stands for it (its number and one, and [`LOOSE`] or [`NAMED`]; 0: none).
    shown_at: Box<[AtomicU16]>,
    /// How often each granule was written, or got other memory.
    written: Box<[AtomicU32]>,
    /// The frame in which somebody last said that the card writes there, and one ([`Space::card_writes`]; 0: nobody did).
    card_writes: Box<[AtomicU32]>,
    /// The second address of each granule for itself, as [`Second::of`] has it (its number and one; 0: none).
    second: Box<[AtomicU32]>,
}

fn granules(address: u64, end: u64) -> (u64, u64) {
    (address / GRANULE * GRANULE, end.next_multiple_of(GRANULE))
}

fn overlap(from: u64, to: u64, at: u64, end: u64) -> u64 {
    to.min(end).saturating_sub(from.max(at))
}

/// Snapshot after a failed decommit. Only published blocks hold both the heap and its buffer.
pub(crate) fn retained(at: usize, bytes: usize, began: Instant) -> String {
    use std::fmt::Write;

    let Some(space) = super::hooks::space() else {
        return "no renderer".into();
    };
    let end = at.saturating_add(bytes) as u64;
    let mut found = String::new();
    for shown in space.shown.iter().map_while(OnceLock::get) {
        let Some(opened) = shown.opened else { continue };
        let (from, to) = (shown.from, shown.to);
        let shared = overlap(from, to, at as u64, end);
        if shared == 0 {
            continue;
        }
        if !found.is_empty() {
            found.push_str(", ");
        }
        let _ = write!(found, "[{from:#x}, {to:#x}) overlap={shared:#x}");
        match began.checked_duration_since(opened) {
            Some(age) => {
                let _ = write!(found, " opened {} ms before decommit", age.as_millis());
            }
            None => found.push_str(" opened after decommit began"),
        }
    }
    if found.is_empty() {
        found.push_str("none");
    }
    found
}

/// Stretches (where, how long) as text, those that touch as one. Not more than a line of the log bears.
fn runs(mut all: Vec<(u64, u64)>) -> String {
    const MOST: usize = 40;
    all.sort_unstable();
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for (at, len) in all {
        match runs.last_mut() {
            Some((_, end)) if at <= *end => *end = (*end).max(at + len),
            _ => runs.push((at, at + len)),
        }
    }
    let mut text: Vec<_> = runs.iter().take(MOST).map(|(from, to)| format!("{from:#x} to {to:#x}")).collect();
    if runs.len() > MOST {
        text.push(format!("{} more", runs.len() - MOST));
    }
    if text.is_empty() { "nowhere".into() } else { text.join(", ") }
}

#[path = "lent.rs"]
mod lent;

/// A buffer over a block of the title's own memory.
struct Shown {
    resource: ID3D12Resource,
    va: u64,
    from: u64,
    to: u64,
    /// Where in the heap that is.
    at: u64,
    /// The same without its first granule, and without the first two, for views of 12-byte texels.
    later: [OnceLock<ID3D12Resource>; 2],
    memory: Behind,
    /// When opening by address succeeded here. Pieces, and what is opened portion by portion, have no timestamp.
    opened: Option<Instant>,
    /// It is no piece ([`pieces`]): the portions of it that are open are lent.
    lent: bool,
    flags: D3D12_RESOURCE_FLAGS,
}

/// See the module.
pub(crate) struct Space {
    device: ID3D12Device,
    /// How long the windows are ([`wide`]).
    wide: u64,
    /// One for every [`STEP`] of the span.
    parts: Box<[OnceLock<Box<Part>>]>,
    shown: Box<[OnceLock<Shown>]>,
    /// Runs of pages that come and go.
    lent: lent::Lent,
    backing: Mutex<Backing>,
    /// Whoever reads or writes a granule's memory has this to read: nobody does while it changes ([`close_up`]). (In front of `backing`.)
    writing: RwLock<()>,
    copier: Mutex<Option<close_up::Copier>>,
    closes: close_up::Counts,
    mapper: Arc<Mapper>,
    /// The processor cannot write the card's memory in place: what it writes goes by copies ([`Mapper::carry`]).
    copies: bool,
    /// What the card wrote at one of its addresses it does not see at another of the same memory: a Mac's. So the arena has one address there, its short one,
    /// for all that is done with it ([`Self::low`]), and what lists copy goes to every address ([`Self::elsewhere`]).
    one: bool,
    /// Of a long piece of the title's memory the card is shown [`slice`]s: what it is shown stays locked in a Mac's memory (D3DMetal has no `Evict`), and the
    /// longest have a gigabyte of which it needs a few MiB.
    slices: bool,
    /// Whether there are any [`Backing::copied`].
    any_copied: AtomicBool,
    /// There the card has the frames' data in memory of its own, too, as far as the engine says when it is done with them ([`super::mirror`]).
    pub(super) frames_on_card: bool,
    /// And the arena's pages, as far as contexts fill them ([`super::filled`]).
    pub(super) pages_on_card: bool,
    /// The reserve follows what frames take ([`Self::reserve`]; `LEONIDA_NATIVE_RENDER_RESERVE_FOLLOWS=0`: it is as large as ever).
    follows: bool,
    /// Somebody is in [`Space::work`], and is to look at the books.
    worker: AtomicBool,
    called: Condvar,
    /// Where the stretch of second addresses begins (0: there is none).
    second_from: u64,
    frame: AtomicU64,
    /// [`Space::gone`].
    gone: AtomicU64,
    arena: OnceLock<Arena>,
    pub(crate) counts: Counts,
}

/// Since the start.
#[derive(Default)]
pub(crate) struct Counts {
    pub(crate) backed: AtomicU64,
    pub(crate) given_back: AtomicU64,
    /// Bytes in heaps now, and at the most.
    pub(crate) heaps: AtomicU64,
    pub(crate) heaps_most: AtomicU64,
    /// Those of them that are ordinary memory in place of the card's ([`Space::copies`]).
    pub(crate) beside: AtomicU64,
    pub(crate) heaps_gone: AtomicU64,
    /// Bytes of heaps that are ordinary memory because the card was short ([`SPILL`]).
    pub(crate) spilled: AtomicU64,
    /// Heaps made ahead, and by whoever needed one at once.
    pub(crate) ahead: AtomicU64,
    pub(crate) at_once: AtomicU64,
    pub(crate) mappings: AtomicU64,
    pub(crate) mapping_us: AtomicU64,
    /// Granules a second window has too.
    pub(crate) over_seams: AtomicU64,
    pub(crate) writes: AtomicU64,
    pub(crate) written: AtomicU64,
    /// Writes by copies whose bytes did not lie at the same address of the title's ([`Space::read`] looks there).
    pub(crate) from_elsewhere: AtomicU64,
    /// Addresses that lie past the span (nothing was done for them).
    pub(crate) outside: AtomicU64,
    /// Blocks of the title's own memory shown to the card, their bytes, and requests that did not work.
    pub(crate) shows: AtomicU64,
    pub(crate) shown: AtomicU64,
    pub(crate) not_shown: AtomicU64,
    /// Granules shown in place that got memory of the card instead.
    pub(crate) instead: AtomicU64,
    /// Buffers of the card's alone that lie in the title's own memory, because something needs that in the same 64 KiB.
    pub(crate) with_others: AtomicU64,
    /// Those of them that begin in the card's memory and end in the title's.
    in_two: AtomicU64,
    /// Copies of bytes no buffer is announced for, and those made where memory stood behind the address already.
    copied: AtomicU64,
    copied_again: AtomicU64,
    /// Blocks that came from somewhere else than the title's heaps.
    pub(crate) by_address: AtomicU64,
    /// Granules with a second address now, and constants that got none.
    pub(crate) second: AtomicU64,
    pub(crate) no_second: AtomicU64,
    /// Granules seen from a window that begins earlier.
    pub(crate) earlier: AtomicU64,
    /// Portions of the title's own memory that were opened, closed again, and could not be opened ([`portions`]).
    portions_opened: AtomicU64,
    portions_closed: AtomicU64,
    portions_refused: AtomicU64,
}

// SAFETY: D3D12 objects are free-threaded; the rest is atomics and a mutex.
unsafe impl Send for Space {}
// SAFETY: as above.
unsafe impl Sync for Space {}

pub(super) fn buffer_desc(bytes: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
    }
}

/// The stretch [`keep_low`] took, until there is a space for it.
static TAKEN: Mutex<Option<Second>> = Mutex::new(None);

/// Takes the low addresses as the program begins. Where Windows deals addresses out from the lowest on (a PC on which its randomizing of them is
/// switched off), all that drivers and the engine take while the game starts lies there, and nothing is left when the renderer asks.
pub(crate) fn keep_low() {
    *TAKEN.lock().unwrap_or_else(|e| e.into_inner()) = low_addresses();
}

/// Takes a stretch of low addresses out of the process: nobody else is given them as long as it lives.
#[cfg(not(test))]
fn second() -> Option<Second> {
    let taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner()).take();
    let found = taken.or_else(low_addresses);
    if found.is_none() {
        tracing::error!("PC renderer: no low addresses are to be had: {}", who_has(LOWEST, SHORT));
    }
    found
}

/// The same for tests, of which many have a space at the same time, more than there are low addresses for: it waits until one of them is through.
#[cfg(test)]
fn second() -> Option<Second> {
    let until = Instant::now() + std::time::Duration::from_secs(300);
    loop {
        let found = low_addresses();
        if found.is_some() || Instant::now() > until {
            return found;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// How much of the addresses between these two is free, how much of it in one piece, and what lies in the rest: the largest, for the log.
fn who_has(from: u64, to: u64) -> String {
    const MIB: u64 = 1 << 20;
    let (mut free, mut most, mut others) = (0, 0, BTreeMap::<u64, (u64, u32)>::new());
    let mut at = from;
    while at < to {
        let mut m = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: a plain query into our own structure.
        if unsafe { VirtualQuery(Some(at as *const _), &mut m, size_of_val(&m)) } == 0 {
            break;
        }
        let end = (m.BaseAddress as u64 + m.RegionSize as u64).min(to);
        if m.State == MEM_FREE {
            (free, most) = (free + (end - at), most.max(end - at));
        } else {
            others.entry(m.AllocationBase as u64).or_insert((0, m.Type.0)).0 += end - at;
        }
        at = end.max(at + 1);
    }
    let count = others.len();
    let mut others: Vec<_> = others.into_iter().collect();
    others.sort_by_key(|&(_, (bytes, _))| std::cmp::Reverse(bytes));
    let kind = |of: u32| if of == MEM_IMAGE.0 { "a program" } else if of == MEM_MAPPED.0 { "a file" } else { "memory" };
    let largest: Vec<_> = others.iter().take(6).map(|&(at, (bytes, of))| format!("{} MiB at {at:#x} ({})", bytes / MIB, kind(of))).collect();
    format!("{} MiB of {} are free, {} in one piece; {count} others have the rest: {}", free / MIB, (to - from) / MIB, most / MIB, largest.join(", "))
}

fn low_addresses() -> Option<Second> {
    for bytes in SECOND {
        let mut within =
            MEM_ADDRESS_REQUIREMENTS { LowestStartingAddress: LOWEST as *mut _, HighestEndingAddress: (SHORT - 1) as *mut _, Alignment: 0 };
        let mut parameter = MEM_EXTENDED_PARAMETER::default();
        parameter.Anonymous1._bitfield = MemExtendedParameterAddressRequirements.0 as u64;
        parameter.Anonymous2.Pointer = (&raw mut within).cast();
        // SAFETY: a plain reservation; the parameters live for the call.
        let at = unsafe { VirtualAlloc2(None, None, bytes as usize, MEM_RESERVE | VIRTUAL_ALLOCATION_TYPE(MEM_TOP_DOWN), PAGE_NOACCESS.0, Some(&mut [parameter])) } as u64;
        if at != 0 {
            // (Reservations begin on granules.)
            let granules = (bytes / GRANULE) as u32;
            return Some(Second::new(at, granules, ASIDE.min(granules / 8)));
        }
    }
    None
}

impl Drop for Space {
    fn drop(&mut self) {
        self.mapper.end();
    }
}

impl Drop for Second {
    fn drop(&mut self) {
        if self.from == 0 {
            return;
        }
        // SAFETY: our own reservation, with nothing committed in it.
        let _ = unsafe { VirtualFree(self.from as *mut _, 0, MEM_RELEASE) };
    }
}

impl Backing {
    /// The free granules a heap's belong to, by its number.
    fn free_as(&mut self, heap: u32) -> &mut BTreeSet<(u32, u32)> {
        if self.heaps[heap as usize].heap.as_ref().is_some_and(|h| h.spill) { &mut self.beside } else { &mut self.free }
    }

    /// One holder less in `frame`.
    fn let_go(&mut self, g: u64, frame: u64) {
        let Some(held) = self.held.get_mut(&g) else { return };
        *held -= 1;
        if *held == 0 {
            self.held.remove(&g);
            self.left.insert(g, frame);
            self.leaving.push_back((frame, g));
        }
    }

    /// The next granule nobody has held for [`FRAMES`] frames, since it was left for the last time, and when that was.
    fn over(&mut self, now: u64) -> Option<(u64, u64)> {
        while let Some(&(since, g)) = self.leaving.front()
            && since + FRAMES <= now
        {
            self.leaving.pop_front();
            if self.left.get(&g) != Some(&since) {
                continue;
            }
            self.left.remove(&g);
            // (Held again since: it leaves another time.)
            if !self.held.contains_key(&g) {
                return Some((g, since));
            }
        }
        None
    }
}

impl Second {
    /// `granules` from the address `from` on (0: numbers only, for tests), the last `aside` of them for memory of ours alone.
    fn new(from: u64, granules: u32, aside: u32) -> Second {
        let shared = granules - aside;
        let (free, aside) = (Stretches::of(shared.into()), Stretches::between(shared.into(), aside.into()));
        Second { from, granules, shared, of: Map::default(), at: Map::default(), free, aside }
    }

    /// For memory of ours: from what is for all while there is some.
    fn for_ours(&mut self, count: u64) -> Option<u64> {
        self.free.take(count).or_else(|| self.aside.take(count))
    }

    /// `n` comes from [`Second::for_ours`] and was not used.
    fn not_for_ours(&mut self, n: u64, count: u64) {
        if n < u64::from(self.shared) { self.free.give(n, count) } else { self.aside.give(n, count) }
    }

    /// The memory behind a granule is gone: so are the second addresses with it. How many granules of them.
    fn forget(&mut self, granule: u64) -> u64 {
        let mut gone = 0;
        while let Some(&(_, row)) = self.at.get(&granule).and_then(|all| all.last()) {
            let Some(from) = self.of.remove(&row) else {
                self.at.remove(&granule);
                break;
            };
            let (first, count) = row;
            self.free.give(from.into(), count.into());
            for g in first..first + u64::from(count) {
                if let Some(all) = self.at.get_mut(&g) {
                    all.retain(|&(_, other)| other != row);
                    if all.is_empty() {
                        self.at.remove(&g);
                    }
                }
            }
            gone += u64::from(count);
        }
        gone
    }
}

/// What of a piece of the title's memory the card is shown for the bytes from `address` to `end`: whole [`SLICE`]s, with [`IN_FRONT`] before them and [`BEHIND`]
/// after; of one that is no longer than [`LONG`] all.
fn slice((from, to): (u64, u64), address: u64, end: u64) -> (u64, u64) {
    if to - from <= LONG {
        return (from, to);
    }
    let first = (address - from).saturating_sub(IN_FRONT * GRANULE) / SLICE * SLICE;
    (from + first, (from + (end - from + BEHIND).next_multiple_of(SLICE)).min(to))
}

/// Whether the card gets a part of the frames' data in memory of its own, too: where what the processor writes goes by copies, unless somebody says no.
fn frames_on_card(copies: bool, said: Option<&str>) -> bool {
    copies && !said.is_some_and(|v| matches!(v.trim(), "0" | "off"))
}

impl Space {
    pub(crate) fn new(device: &ID3D12Device) -> Result<Space, String> {
        Space::made(device, !cvv::has(device))
    }

    /// One for a card whose memory the processor cannot write in place, whatever this one can.
    #[cfg(test)]
    pub(super) fn by_copies(device: &ID3D12Device) -> Result<Space, String> {
        Space::made(device, true)
    }

    fn made(device: &ID3D12Device, copies: bool) -> Result<Space, String> {
        let second = second();
        Ok(Space {
            second_from: second.as_ref().map_or(0, |s| s.from),
            device: device.clone(),
            wide: wide(crate::panels::on_mac()),
            parts: (0..SPAN / STEP).map(|_| OnceLock::new()).collect(),
            shown: (0..SHOWS).map(|_| OnceLock::new()).collect(),
            lent: lent::Lent::new(),
            backing: Mutex::new(Backing {
                second,
                heaps: Vec::new(),
                vacant: BTreeSet::new(),
                empty: VecDeque::new(),
                gone: VecDeque::new(),
                shown: Map::default(),
                free: BTreeSet::new(),
                taken: Taken::default(),
                beside: BTreeSet::new(),
                places: Map::default(),
                held: Map::default(),
                meant: Map::default(),
                both: BTreeMap::new(),
                leaving: VecDeque::new(),
                left: Map::default(),
                copied: BTreeSet::new(),
                open: BTreeMap::new(),
                closed: VecDeque::new(),
            }),
            writing: RwLock::new(()),
            copier: Mutex::default(),
            closes: close_up::Counts::default(),
            mapper: if copies { Mapper::with_copies(device) } else { Mapper::new(device) }?,
            copies,
            one: !copies && crate::panels::on_mac(),
            slices: crate::panels::on_mac() && std::env::var("LEONIDA_NATIVE_TITLE_SLICES").map_or_else(|_| super::limit::on_a_small_mac(), |v| v.trim() != "0"),
            any_copied: AtomicBool::new(false),
            frames_on_card: frames_on_card(copies, std::env::var("LEONIDA_NATIVE_RENDER_FRAMES_ON_CARD").ok().as_deref()),
            // (Tests write into the pages and tell nobody; the one that is about them turns it on.)
            pages_on_card: !cfg!(test) && frames_on_card(copies, std::env::var("LEONIDA_NATIVE_RENDER_PAGES_ON_CARD").ok().as_deref()),
            // (The tests count heaps; the one that is about this turns it on.)
            follows: !cfg!(test) && unless_off("LEONIDA_NATIVE_RENDER_RESERVE_FOLLOWS"),
            worker: AtomicBool::new(false),
            called: Condvar::new(),
            frame: AtomicU64::new(0),
            gone: AtomicU64::new(0),
            arena: OnceLock::new(),
            counts: Counts::default(),
        })
    }

    /// Who puts the memory there: queues that run lists wait for it ([`Mapper::wanted`]).
    pub(crate) fn mapper(&self) -> &Arc<Mapper> {
        &self.mapper
    }

    #[inline]
    fn part(&self, step: u64) -> Option<&Part> {
        self.parts.get(step as usize)?.get().map(|p| &**p)
    }

    /// The same, made if nothing of it was used yet. (`step` lies in the span.)
    fn part_of(&self, step: u64) -> &Part {
        self.parts[step as usize].get_or_init(|| {
            Box::new(Part {
                window: OnceLock::new(),
                earlier: Default::default(),
                in_earlier: (0..PER).map(|_| AtomicU8::new(0)).collect(),
                granules: (0..PER).map(|_| AtomicUsize::new(0)).collect(),
                also_before: (0..PER).map(|_| AtomicBool::new(false)).collect(),
                shown_at: (0..PER).map(|_| AtomicU16::new(0)).collect(),
                written: (0..PER).map(|_| AtomicU32::new(0)).collect(),
                card_writes: (0..PER).map(|_| AtomicU32::new(0)).collect(),
                second: (0..PER).map(|_| AtomicU32::new(0)).collect(),
            })
        })
    }

    /// Where the processor finds a granule's memory (0: it has none).
    #[inline]
    fn granule(&self, g: u64) -> usize {
        self.part(g / PER).map_or(0, |p| p.granules[(g % PER) as usize].load(Acquire))
    }

    fn set_granule(&self, g: u64, cpu: usize) {
        let p = self.part_of(g / PER);
        p.granules[(g % PER) as usize].store(cpu, Release);
        p.written[(g % PER) as usize].fetch_add(1, Release);
        if cpu == 0 {
            self.gone.fetch_add(1, Release);
        }
    }

    /// A number that changes when memory behind an address went, or is other memory than it was: what [`Self::lasting`] said before holds no longer. (It
    /// changes behind the change itself: who asks for the number first and for the memory then never has an old answer with a new number.)
    #[inline]
    pub(crate) fn gone(&self) -> u64 {
        self.gone.load(Acquire)
    }

    /// The bytes have memory behind them, and so has a stretch around them, in one piece for the card: from where to where, and the card's address of its
    /// beginning. That is so until [`Self::gone`] is another number. (Of what is opened portion by portion nobody can say that.)
    pub(crate) fn lasting(&self, address: u64, len: u64) -> Option<(u64, u64, u64)> {
        if len == 0 || self.in_portions(address) || !self.backed(address, len) {
            return None;
        }
        let (whole, end) = granules(address, address + len);
        let from = if self.backed(whole, GRANULE) { whole } else { address };
        let to = if self.backed(from, end - from) { end } else { address + len };
        match self.va(from) {
            0 => None,
            va => Some((from, to, va)),
        }
    }

    /// A number that changes when somebody has written one of the 64 KiB these bytes lie in ([`Self::write`]). `None`: nobody would see it (the
    /// title's own memory shown in place, the block of the frames' data), or there is no memory.
    pub(crate) fn stamp(&self, address: u64, len: u64) -> Option<u64> {
        if len == 0 || !Self::holds(address, len) || self.shown(address).is_some() || self.in_arena(address) {
            return None;
        }
        let mut all = 0;
        for g in address / GRANULE..=(address + len - 1) / GRANULE {
            let (p, i) = (self.part(g / PER)?, (g % PER) as usize);
            if p.granules[i].load(Acquire) == 0 {
                return None;
            }
            all += u64::from(p.written[i].load(Acquire));
        }
        Some(all)
    }

    fn also_before(&self, g: u64) -> bool {
        self.part(g / PER).is_some_and(|p| p.also_before[(g % PER) as usize].load(Acquire))
    }

    fn set_also_before(&self, g: u64, it: bool) {
        self.part_of(g / PER).also_before[(g % PER) as usize].store(it, Release);
    }

    /// The block of the title's own memory that stands for an address.
    #[inline]
    fn shown(&self, address: u64) -> Option<&Shown> {
        match usize::from(self.shown_at(address / GRANULE) & BLOCK) {
            0 => None,
            n if n > SHOWS => self.lent.get(n - SHOWS - 1),
            n => self.shown[n - 1].get(),
        }
    }

    /// See [`Part::shown_at`].
    #[inline]
    fn shown_at(&self, g: u64) -> u16 {
        self.part(g / PER).map_or(0, |p| p.shown_at[(g % PER) as usize].load(Acquire))
    }

    /// The title's own memory is shown at an address, and no buffer that both use lies there: a buffer of the card's may, soon, and then it is other
    /// memory at another address of the card's. Or the card has a copy, and the title's own is shown soon ([`Self::lend`]).
    #[inline]
    pub(crate) fn may_go(&self, address: u64) -> bool {
        address < SPAN && (self.shown_at(address / GRANULE) & (LOOSE | NAMED) != 0 || self.lent.may_come(address))
    }

    /// The window an address lies in, if there is one yet.
    #[inline]
    fn window_at(&self, address: u64) -> Option<&Window> {
        self.part(address / STEP)?.window.get()
    }

    /// The one address of a byte of the arena, where that has one alone: its short address.
    ///
    /// A Mac's card keeps what it wrote under the address it was written at, and no barrier of D3DMetal's makes it seen at another address of the same
    /// memory, not even at the end of a list; only a card that has nothing to do forgets it. In the arena programs of the card's write by views and
    /// others read by short addresses, and could be given what was there before. (Measured: `docs/macos.md`, "Two addresses of one memory".)
    #[inline]
    fn low(&self, address: u64) -> Option<u64> {
        let b = self.arena.get().filter(|b| self.one && b.short != 0)?;
        let at = address.wrapping_sub(b.address);
        (at < b.len).then(|| b.short + at)
    }

    /// The buffer an address lies in and the place in it (below [`STEP`]). `None` where nothing was ever put.
    #[inline]
    pub(crate) fn place(&self, address: u64) -> Option<(&ID3D12Resource, u64)> {
        if let Some(s) = self.shown(address) {
            return Some((&s.resource, address - s.from));
        }
        let address = self.low(address).unwrap_or(address);
        Some((&self.window_at(address)?.resource, address % STEP))
    }

    /// Where else some bytes are shown, on a Mac: at each second address and in the windows that begin earlier. (A buffer, the place in it, and which of
    /// the bytes: from where on, how many.) What a list copies there it has to copy to all of them, for what the card wrote at one address it does not see
    /// at another ([`Self::low`]).
    pub(crate) fn elsewhere(&self, address: u64, len: u64) -> Vec<(ID3D12Resource, u64, u64, u64)> {
        let mut all = Vec::new();
        if !self.one || len == 0 || !Self::holds(address, len) || self.shown(address).is_some() || self.low(address).is_some() {
            return all;
        }
        let b = self.lock();
        for g in address / GRANULE..=(address + len - 1) / GRANULE {
            let from = (g * GRANULE).max(address);
            let run = ((g + 1) * GRANULE).min(address + len) - from;
            let second = b.second.as_ref().map(|s| (s.from, s.at.get(&g).cloned().unwrap_or_default()));
            for at in second.into_iter().flat_map(|(first, all)| all.into_iter().map(move |(n, _)| first + u64::from(n) * GRANULE)) {
                if let Some(w) = self.window_at(at) {
                    all.push((w.resource.clone(), at % STEP + from % GRANULE, from - address, run));
                }
            }
            for (step, earlier, tile) in self.seen_earlier(g) {
                if let Some(w) = self.part(step).and_then(|p| p.earlier[earlier as usize - 1].get()) {
                    all.push((w.resource.clone(), u64::from(tile) * GRANULE + from % GRANULE, from - address, run));
                }
            }
        }
        all
    }

    /// How many bytes from an address on lie in the buffer [`Self::place`] says.
    pub(crate) fn room(&self, address: u64) -> u64 {
        if let Some(s) = self.shown(address) {
            return s.to - address;
        }
        // (Behind the arena's end lies something else there.)
        match self.arena.get().filter(|_| self.low(address).is_some()) {
            Some(b) => b.address + b.len - address,
            None => self.wide - address % STEP,
        }
    }

    /// The longest thing that lies in one window wherever it begins.
    fn longest(&self) -> u64 {
        self.wide - STEP
    }

    /// How many of `len` bytes from an address on have the same kind of memory, and lie in that buffer.
    pub(crate) fn run(&self, address: u64, len: u64) -> u64 {
        let of = |g| self.shown_at(g) & BLOCK;
        let (first, last) = (address / GRANULE, (address + len.max(1) - 1) / GRANULE);
        let end = (first + 1..=last).find(|&g| of(g) != of(first)).map_or(address + len, |g| g * GRANULE);
        (end - address).min(self.room(address))
    }

    /// The card's address of a title address (0 where nothing was ever put).
    #[inline]
    pub(crate) fn va(&self, address: u64) -> u64 {
        if let Some(s) = self.shown(address) {
            return s.va + (address - s.from);
        }
        let address = self.low(address).unwrap_or(address);
        self.window_at(address).map_or(0, |w| w.va + address % STEP)
    }

    pub(super) fn device(&self) -> &ID3D12Device {
        &self.device
    }

    /// The kinds of memory that lie behind windows and that the processor writes ([`super::alike`]).
    pub(super) fn kinds(&self) -> Vec<(&'static str, D3D12_HEAP_PROPERTIES)> {
        let cards = (!self.copies).then_some(("the card's memory", UPLOAD));
        cards.into_iter().chain([("ordinary memory", cvv::ORDINARY)]).collect()
    }

    /// Some granules of each kind of memory that the processor and the card both see ([`super::alike`]).
    pub(super) fn both(&self) -> Vec<super::alike::Both> {
        /// How many of each kind, about.
        const SOME: usize = 48;
        /// So many blocks of the title's memory.
        const BLOCKS: usize = 8;
        let mut all = Vec::new();
        let b = self.lock();
        let mut take = |g: u64, what: &dyn Fn(usize) -> &'static str| {
            let Some(&(heap, tile)) = b.places.get(&g) else { return };
            let Some(h) = b.heaps[heap as usize].heap.as_ref().filter(|h| h.cpu != 0) else { return };
            let Some((resource, at)) = self.place(g * GRANULE) else { return };
            let cpu = h.cpu + (u64::from(tile) * GRANULE) as usize;
            all.push(super::alike::Both { what: what(cpu), resource: resource.clone(), at, cpu, _holds: Some(h._whole.clone()) });
        };
        if let Some(a) = self.arena.get() {
            let first = a.address / GRANULE;
            for g in (0..a.len / GRANULE).step_by((a.len / GRANULE) as usize / (2 * SOME) + 1) {
                let own = a.cpu + g * GRANULE;
                take(first + g, &|cpu| if cpu as u64 == own { "the frames' data" } else { "its copy on the card" });
            }
        }
        let others = b.places.len() / SOME + 1;
        for g in b.places.keys().filter(|&&g| !self.in_arena(g * GRANULE)).step_by(others) {
            take(*g, &|_| "memory behind buffers");
        }
        drop(b);
        // (What was not opened when it was new came from somewhere else, and may go again.)
        let now = self.frames();
        for s in self.shown.iter().filter_map(OnceLock::get).filter(|s| s.opened.is_none() && !s.lent).take(BLOCKS) {
            // (Of a block that is opened by portions what was asked for lately: no other is sure to be there when the card looks.)
            let granules = || (0..(s.to - s.from) / GRANULE).filter(move |g| s.asked_lately(s.from + g * GRANULE, now));
            for g in granules().step_by(granules().count() / SOME + 1) {
                let from = g * GRANULE;
                all.push(super::alike::Both { what: "the title's own memory", resource: s.resource.clone(), at: from, cpu: (s.from + from) as usize, _holds: None });
            }
        }
        all
    }

    /// Where the card has all of this, for the report of a card that stopped where nobody says which address it could not read. (Under Wine the
    /// system's own log has that address, and it is of the same kind.)
    pub(crate) fn whereabouts(&self) -> String {
        let shown = self.shown.iter().filter_map(OnceLock::get).map(|s| (s.va, s.to - s.from));
        let windows = self.parts.iter().filter_map(OnceLock::get).flat_map(|p| [&p.window, &p.earlier[0], &p.earlier[1]]).filter_map(OnceLock::get);
        format!("the title's own memory at {}; windows at {}", runs(shown.collect()), runs(windows.map(|w| (w.va, 2 * STEP)).collect()))
    }

    /// The same one by one, with what each is ([`super::behind`]).
    pub(super) fn stretches(&self) -> Vec<super::behind::Stretch> {
        let shown = self.shown.iter().filter_map(OnceLock::get).map(|s| (s.va, s.to - s.from, "the title's own memory, shown in place"));
        let windows = self.parts.iter().filter_map(OnceLock::get).flat_map(|p| [&p.window, &p.earlier[0], &p.earlier[1]]).filter_map(OnceLock::get);
        shown.chain(windows.map(|w| (w.va, 2 * STEP, "windows for the title's buffers"))).collect()
    }

    /// What lies at one of the card's addresses, for the report of a card that stopped.
    pub(crate) fn what_is(&self, va: u64) -> Option<String> {
        if let Some(s) = self.shown.iter().filter_map(OnceLock::get).find(|s| va.wrapping_sub(s.va) < s.to - s.from) {
            return Some(format!("the title's own memory at {:#x}, shown in place ({:#x} to {:#x})", s.from + (va - s.va), s.from, s.to));
        }
        for (step, p) in self.parts.iter().enumerate().filter_map(|(step, p)| Some((step as u64, p.get()?))) {
            for (earlier, w) in [&p.window, &p.earlier[0], &p.earlier[1]].into_iter().enumerate().filter_map(|(i, w)| Some((i as u64, w.get()?))) {
                if va.wrapping_sub(w.va) >= self.wide {
                    continue;
                }
                let address = (step * STEP + (va - w.va)).wrapping_sub(earlier * GRANULE);
                let g = address / GRANULE;
                // (Nobody waits for a lock when everything has stopped.)
                let books = self.backing.try_lock().ok();
                let held = books.as_ref().map_or("?".into(), |b| b.held.get(&g).copied().unwrap_or(0).to_string());
                let shows = books.as_ref().is_some_and(|b| b.shown.contains_key(&(step as u32, earlier as u8, ((va - w.va) / GRANULE) as u32)));
                return Some(format!(
                    "the title's {address:#x} in the window of {:#x} that begins {earlier} granules early: {}, held by {held}, {} there{}",
                    step * STEP,
                    if self.granule(g) == 0 { "no memory of its own" } else { "memory behind it" },
                    if shows { "a tile is shown" } else { "nothing is shown" },
                    if self.in_arena(address) { ", the frames' data" } else { "" },
                ));
            }
        }
        None
    }

    /// Of an address nobody knows: how far below it what of the space ends that is nearest, and what that is, for a read past the end of something.
    pub(crate) fn nearest_below(&self, va: u64) -> Option<(u64, String)> {
        let shown = self.shown.iter().filter_map(OnceLock::get).map(|s| (s.va + (s.to - s.from), format!("the title's memory shown in place ({:#x} to {:#x})", s.from, s.to)));
        let windows = self.parts.iter().enumerate().filter_map(|(step, p)| Some((step as u64, p.get()?))).flat_map(|(step, p)| {
            let all = [&p.window, &p.earlier[0], &p.earlier[1]].into_iter().enumerate();
            all.filter_map(move |(i, w)| w.get().map(|w| (w.va + 2 * STEP, format!("the window of {:#x} that begins {i} granules early", step * STEP))))
        });
        let below = shown.chain(windows).filter(|(end, _)| *end <= va).max_by_key(|(end, _)| *end);
        below.map(|(end, what)| (va - end, what))
    }

    /// The same for an address nothing was put at yet: a view may name it (what has no memory reads as nothing).
    pub(crate) fn place_of_any(&self, address: u64) -> Option<(&ID3D12Resource, u64)> {
        if address >= SPAN {
            return None;
        }
        if self.shown(address).is_none() && self.window_at(address).is_none() {
            let _one = self.lock();
            self.window(address / STEP).ok()?;
        }
        self.place(address)
    }

    /// The title address of one the processor used: the engine writes its arena where the card's memory is mapped, and hands such a
    /// pointer on as the address in places.
    #[inline]
    pub(crate) fn title_address(&self, a: u64) -> u64 {
        match self.arena.get() {
            Some(b) if a.wrapping_sub(b.cpu) < b.len => b.address + (a - b.cpu),
            _ => a,
        }
    }

    /// The engine is done with a stretch of memory the processor reads too: the card is to see it ([`Cached::written_back`]). `false`: it is
    /// memory of another kind, where the card sees everything as soon as it is written.
    ///
    /// # Safety
    /// See there.
    pub(crate) unsafe fn written_back(&self, at: usize, bytes: usize) -> bool {
        // SAFETY: the caller's.
        self.arena.get().and_then(|b| b.cached.as_ref()).is_some_and(|c| unsafe { c.written_back(at, bytes) })
    }

    /// The same for a large stretch in which others may be at work ([`Cached::written_back_whole`]).
    ///
    /// # Safety
    /// See there.
    pub(crate) unsafe fn written_back_whole(&self, at: usize, bytes: usize) {
        if let Some(c) = self.cached() {
            // SAFETY: the caller's.
            unsafe { c.written_back_whole(at, bytes) };
        }
    }

    /// The same for the persistent lasting-data pool (`turns.rs`), using [`Cached::written_back_lasting`].
    ///
    /// # Safety
    /// See there.
    pub(crate) unsafe fn written_back_lasting(&self, at: usize, bytes: usize) {
        if let Some(c) = self.cached() {
            // SAFETY: the caller's.
            unsafe { c.written_back_lasting(at, bytes) };
        }
    }

    /// Bytes at a title address in the block of [`Self::arena`] were written in place, and are done with.
    pub(crate) fn in_place(&self, address: u64, len: u64) {
        if self.in_arena(address)
            && let Some(at) = self.pointer(address)
        {
            // SAFETY: in the block, which is one piece for the processor.
            unsafe { self.written_back(at as usize, len as usize) };
        }
    }

    /// Bytes of the arena's pages were written, by the address the processor wrote them at, for lists that are submitted from now on.
    pub(crate) fn page_filled(&self, at: usize, bytes: usize) {
        if let Some(b) = self.arena.get()
            && let Some(pages) = &b.pages
        {
            let off = (at as u64).wrapping_sub(b.cpu);
            if off < pages.len as u64 {
                pages.add(off as usize, bytes.min(pages.len - off as usize));
            }
        }
    }

    /// The part of the frames' data the processor reads too.
    pub(crate) fn cached(&self) -> Option<&Cached> {
        self.arena.get()?.cached.as_ref()
    }

    /// The bytes at a title address are in the block of [`Self::arena`].
    #[inline]
    pub(crate) fn in_arena(&self, address: u64) -> bool {
        self.arena.get().is_some_and(|b| address.wrapping_sub(b.address) < b.len)
    }

    fn lock(&self) -> MutexGuard<'_, Backing> {
        slow::locked(&self.backing, On::SpaceBooks)
    }

    /// The window of a step, made at its first use (under the backing's lock).
    fn window(&self, at: u64) -> Result<&Window, String> {
        self.window_from(at, 0)
    }

    /// The same, or the one that begins one or two granules before the step does.
    ///
    /// On a Mac all three are made at once: made later, for the first view that needs one, they would be memory that lists which were sent before do not know,
    /// and may read all the same ([`super::fresh`]). (Seen in play: the card gave up a tenth of a second after the arena's were made.)
    fn window_from(&self, at: u64, earlier: u32) -> Result<&Window, String> {
        if at >= SPAN / STEP {
            return Err("past the span".into());
        }
        let part = self.part_of(at);
        let cell = if earlier == 0 { &part.window } else { &part.earlier[earlier as usize - 1] };
        if let Some(w) = cell.get() {
            return Ok(w);
        }
        if earlier == 0 && self.wide != wide(false) {
            self.window_from(at, 1)?;
            self.window_from(at, 2)?;
        }
        let bytes = self.wide;
        #[cfg(test)]
        let bytes = crate::d3d::tests::longest(bytes);
        let desc = buffer_desc(bytes, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let mut resource: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation.
        unsafe { self.device.CreateReservedResource(&desc, D3D12_RESOURCE_STATE_COMMON, None, &mut resource) }.map_err(err("a window"))?;
        let resource = resource.ok_or("no window")?;
        // SAFETY: a name for reports; the text is copied.
        let _ = unsafe { resource.SetName(&HSTRING::from(format!("window {:#x} -{earlier}", at * STEP))) };
        // SAFETY: a plain query.
        let va = unsafe { resource.GetGPUVirtualAddress() };
        if self.wide != wide(false) {
            // (On a Mac: macOS tells no more of an address the card could not read than its number.)
            tracing::info!("PC renderer: a window of the title's addresses: {:#x} from {:#x} on, {earlier} granules early, is {va:#x} to {:#x} on the card", self.wide, at * STEP, va + self.wide);
        }
        Ok(cell.get_or_init(|| Window { resource, va }))
    }

    /// Where else a granule is shown: the windows that begin earlier (the step, how many granules), and its place in them.
    fn seen_earlier(&self, g: u64) -> impl Iterator<Item = (u64, u32, u32)> + use<> {
        let bits = self.part(g / PER).map_or(0, |p| p.in_earlier[(g % PER) as usize].load(Acquire));
        (0..4u32).filter(move |b| bits >> b & 1 != 0).map(move |b| {
            let (step, earlier) = (g / PER - u64::from(b / 2), b % 2 + 1);
            (step, earlier, (g - step * PER) as u32 + earlier)
        })
    }

    /// A place for a view of 12-byte texels that begins at an address: a buffer, the place in it, a multiple of 12, and how many bytes lie
    /// there from it on. The `len` bytes are shown there from now on, with whatever memory they have or get. `None`: the address is no
    /// multiple of 4, it lies outside, or in the first granules of a block of the title's own memory, which has nothing in front.
    pub(crate) fn on_twelve(&self, address: u64, len: u64) -> Option<(&ID3D12Resource, u64, u64)> {
        let (buffer, at) = self.place_of_any(address)?;
        let (off, room) = ((at % 12) as u32, self.room(address));
        if off == 0 {
            return Some((buffer, at, room));
        }
        if off % 4 != 0 {
            return None;
        }
        if let Some(s) = self.shown(address) {
            let later = off / 4;
            let from = u64::from(later) * GRANULE;
            if at < from {
                return None;
            }
            let cell = &s.later[later as usize - 1];
            if cell.get().is_none() {
                match &s.memory {
                    Behind::Whole(heap) => {
                        let made = self.over(heap, s.at + from, s.to - s.from - from, s.flags).ok()?;
                        let _ = cell.set(made);
                    }
                    Behind::Portions(_) => self.begins_later(s, later as usize - 1)?,
                }
            }
            return Some((cell.get()?, at - from, room));
        }
        let earlier = 3 - off / 4;
        // (The arena's one address, if it has one, is below the first step. The books have its memory by the title's: so many granules further on.)
        let title = address / GRANULE;
        let address = self.low(address).unwrap_or(address);
        let further = title - address / GRANULE;
        let (step, more) = (address / STEP, u64::from(earlier) * GRANULE);
        // (The last granules of the window's second half have moved out of it.)
        let last = ((address + len.max(1) - 1) / GRANULE).min(step * PER + self.wide / GRANULE - 1 - u64::from(earlier));
        let bit = |g: u64| 1u8 << (earlier - 1 + 2 * (g / PER - step) as u32);
        let fresh = |g: &u64| self.part(g / PER).is_none_or(|p| p.in_earlier[(g % PER) as usize].load(Acquire) & bit(*g) == 0);
        if (address / GRANULE..=last).any(|g| fresh(&g)) {
            let mut b = self.lock();
            let all: Vec<u64> = (address / GRANULE..=last).filter(fresh).collect();
            let mut runs = Runs::default();
            for g in &all {
                if let Some(&tile) = b.places.get(&(g + further)) {
                    runs.add(step, earlier, (g - step * PER) as u32 + earlier, tile);
                }
            }
            self.window_from(step, earlier).ok()?;
            self.map(&mut b, runs.0).ok()?;
            for &g in &all {
                self.part_of(g / PER).in_earlier[(g % PER) as usize].fetch_or(bit(g), Release);
            }
            self.counts.earlier.fetch_add(all.len() as u64, Relaxed);
        }
        Some((&self.part(step)?.earlier[earlier as usize - 1].get()?.resource, at + more, room - more))
    }

    /// Whether the bytes lie in the span, all of them.
    #[inline]
    pub(crate) fn holds(address: u64, len: u64) -> bool {
        address != 0 && address < SPAN && len <= SPAN - address
    }

    /// The granules some bytes touch, each with whether the window the bytes begin in holds it in its second half.
    fn touched(address: u64, len: u64) -> impl Iterator<Item = (u64, bool)> {
        let own = address / STEP;
        (address / GRANULE..=(address + len.max(1) - 1) / GRANULE).map(move |g| (g, g * GRANULE / STEP != own))
    }

    /// Whether memory stands behind all of the bytes, in the window they begin in too. (What of the title's own was closed is open again then: who asks
    /// this gives the card the address next. Not for one who has the lock: [`Self::backed_locked`].)
    pub(crate) fn backed(&self, address: u64, len: u64) -> bool {
        if !Self::holds(address, len) {
            return false;
        }
        if let Some(s) = self.shown(address) {
            return self.stays_open(s, address, len);
        }
        let first = address / GRANULE;
        let last = (address + len.max(1) - 1) / GRANULE;
        if first == last {
            return self.granule(first) != 0;
        }
        // A part stays in its OnceLock. Reuse it for the range, but read each granule afresh.
        if first / PER == last / PER {
            let Some(part) = self.part(first / PER) else { return false };
            let range = (first % PER) as usize..=(last % PER) as usize;
            return part.granules[range].iter().all(|g| g.load(Acquire) != 0);
        }
        // Over a seam, the first window must show the following granules too.
        Self::touched(address, len)
            .all(|(g, over)| self.granule(g) != 0 && (!over || self.also_before(g)))
    }

    /// Shows the title's own memory at these bytes to the card in place: from now on both see what the other writes there. Where memory of
    /// the card stands behind them already it stays (`Ok(false)`).
    pub(crate) fn show(&self, address: u64, len: u64, wants: Wants) -> Result<bool, String> {
        if !Self::holds(address, len) || len > self.longest() {
            self.counts.outside.fetch_add(1, Relaxed);
            return Err(format!("{address:#x} and {len} bytes behind it have no window"));
        }
        // (All of it is, and whoever needs it for good has said so.)
        let there = |(g, _)| self.shown_at(g) != 0 && (wants == Wants::Perhaps || self.shown_at(g) & LOOSE == 0);
        let end = address + len.max(1);
        let in_one = || self.shown(address).is_some_and(|s| self.stays_open(s, address, len));
        if wants != Wants::Buffer && Self::touched(address, len).all(there) && in_one() {
            return Ok(true);
        }
        // (Where pages are lent: see there.)
        let _still = self.lent.may_come(address).then(|| self.lent_changes());
        let mut b = self.lock();
        if Self::touched(address, len).any(|(g, _)| b.places.contains_key(&g)) {
            return Ok(false);
        }
        if let Err(why) = self.show_locked(&mut b, address, len, &wants) {
            self.counts.not_shown.fetch_add(1, Relaxed);
            return Err(why);
        }
        if wants == Wants::Buffer {
            let (bytes, count) = b.both.entry(address).or_default();
            (*bytes, *count) = ((*bytes).max(len), *count + 1);
        }
        if wants != Wants::Perhaps {
            for (g, _) in Self::touched(address, len) {
                let meant = b.meant.entry(g).or_default();
                if let Wants::Always(who) = wants {
                    let begin = g * GRANULE;
                    let (from, to) = ((address.max(begin) - begin) as u32, (end.min(begin + GRANULE) - begin) as u32);
                    let named = meant.named.get_or_insert_with(|| Named { who, from, to, frame: self.frame.load(Relaxed) });
                    (named.from, named.to) = (named.from.min(from), named.to.max(to));
                } else {
                    meant.buffers += 1;
                }
                let bits = if meant.buffers == 0 { NAMED } else { 0 };
                self.needed(g, bits);
            }
        }
        if says()
            && let Wants::Always(who) = wants
        {
            tracing::info!("space: {who} names {len} bytes at {address:#x}, frame {}", self.frame.load(Relaxed));
        }
        Ok(true)
    }

    /// The buffer is gone that both used ([`Wants::Buffer`]).
    pub(crate) fn no_longer(&self, address: u64, len: u64) {
        let mut b = self.lock();
        self.was_used(address, len);
        if let Some((_, count)) = b.both.get_mut(&address) {
            *count -= 1;
            if *count == 0 {
                b.both.remove(&address);
            }
        }
        for (g, _) in Self::touched(address, len) {
            let Some(meant) = b.meant.get_mut(&g) else { continue };
            meant.buffers = meant.buffers.saturating_sub(1);
            if meant.buffers == 0 {
                let named = meant.named.is_some();
                if !named {
                    b.meant.remove(&g);
                }
                self.needed(g, if named { NAMED } else { LOOSE });
            }
        }
    }

    /// Writes down who needs a granule of the title's memory that is shown: [`LOOSE`], [`NAMED`], or nought for buffers that both use.
    fn needed(&self, g: u64, bits: u16) {
        // (Under the lock, as all that changes it.)
        let at = &self.part_of(g / PER).shown_at[(g % PER) as usize];
        at.store(at.load(Relaxed) & BLOCK | bits, Release);
    }

    #[cfg(test)]
    pub(crate) fn opened_by_address(&self) -> u64 {
        self.counts.by_address.load(Relaxed)
    }

    /// How many bytes from an address on lie in a buffer that processor and card both use ([`Wants::Buffer`]). `None`: in no such buffer.
    pub(crate) fn left_of_buffer(&self, address: u64) -> Option<u64> {
        let b = self.lock();
        let (&from, (len, _)) = b.both.range(..=address).next_back()?;
        (from + len).checked_sub(address).filter(|&left| left != 0)
    }

    /// The card sees the title's own memory at an address.
    pub(crate) fn is_shown(&self, address: u64) -> bool {
        address < SPAN && self.shown(address).is_some()
    }

    /// The card sees the title's own memory in some of the 64 KiB these bytes touch.
    pub(super) fn any_shown(&self, address: u64, len: u64) -> bool {
        Self::holds(address, len) && Self::touched(address, len).any(|(g, _)| self.shown_at(g) != 0)
    }

    /// Nothing is mapped where the card finds these bytes, not even what a buffer left behind that is gone ([`Self::frame`]): they read as noughts.
    pub(super) fn shows_nothing(&self, address: u64, len: u64) -> bool {
        let (b, own) = (self.lock(), address / STEP);
        let there = |g: u64| b.shown.contains_key(&(own as u32, 0, (g - own * PER) as u32)) || self.seen_earlier(g).next().is_some();
        Self::holds(address, len) && !Self::touched(address, len).any(|(g, _)| there(g))
    }

    /// `asks`: who, for the log.
    fn show_locked(&self, b: &mut Backing, address: u64, len: u64, asks: &dyn std::fmt::Debug) -> Result<(), String> {
        let end = address + len.max(1);
        // (A slice has room on both sides of what it was made for, and is to stay short: it does not grow by what it touches.)
        let (low, high, has) = if self.slices { (address, end, self.block_with(address, end)) } else { self.with_what_it_touches(address, end) };
        // (Opened already, maybe while the card had memory of its own for these bytes.)
        if let Some(n) = has {
            self.open_portions(b, n, address, end)?;
            self.goes_to(b, n, low, high);
            self.lies_in(n, address, end);
            return Ok(());
        }
        let blocks = self.counts.shows.load(Relaxed) as usize;
        let cell = self.shown.get(blocks).ok_or("too many blocks of the title's memory")?;
        // (Some of what was shown may be gone by now: then only what is asked for.)
        let made = match self.open(low, high, asks) {
            Err(_) if (low, high) != (address, end) => {
                if let Some(n) = self.block_with(address, end) {
                    self.open_portions(b, n, address, end)?;
                    self.lies_in(n, address, end);
                    return Ok(());
                }
                self.open(address, end, asks)?
            }
            made => made?,
        };
        let (from, to) = (made.from, made.to);
        // (Of what is opened by portions those are counted that are open.)
        let whole = if matches!(made.memory, Behind::Whole(_)) { to - from } else { 0 };
        let _ = cell.set(made);
        self.counts.shows.fetch_add(1, Relaxed);
        self.counts.shown.fetch_add(whole, Relaxed);
        self.open_portions(b, blocks, address, end)?;
        self.goes_to(b, blocks, low.max(from), high.min(to));
        self.lies_in(blocks, address, end);
        Ok(())
    }

    /// The first block that has all of these bytes. (At the beginning of a slice there is nothing in front.)
    fn block_with(&self, from: u64, to: u64) -> Option<usize> {
        let blocks = self.counts.shows.load(Relaxed) as usize;
        let holds = |s: &Shown| s.from <= from && to <= s.to && (s.at == 0 || s.from + IN_FRONT * GRANULE <= from);
        self.shown.iter().take(blocks).position(|s| s.get().is_some_and(holds))
    }

    /// The bytes one block has to have for these to be shown, and which has them. What is shown already stays in one block with all it was shown with: a
    /// thing may lie over the end of its granule, and would begin in a block that ends there if another took the next granule alone. The card then read on
    /// behind the block, and was lost. (Most often all that is touched lies in the one block that has these bytes, and there is nothing to bring along.)
    fn with_what_it_touches(&self, address: u64, end: u64) -> (u64, u64, Option<usize>) {
        let (mut low, mut high) = (address, end);
        loop {
            let (mut first, mut one, mut from, mut to) = (None, true, low, high);
            for g in low / GRANULE..high.div_ceil(GRANULE) {
                let Some((n, s)) = self.block_at(g * GRANULE).and_then(|n| Some((n, self.shown[n].get()?))) else { continue };
                one &= *first.get_or_insert(n) == n;
                (from, to) = (from.min(s.from), to.max(s.to));
            }
            match first.filter(|_| one).and_then(|n| Some((n, self.shown[n].get()?))) {
                Some((n, s)) if s.from <= low && high <= s.to => return (low, high, Some(n)),
                _ if (from, to) == (low, high) => return (low, high, self.block_with(low, high)),
                _ => (low, high) = (from, to),
            }
        }
    }

    /// What is shown of these bytes is so in block `n` from now on. Who needs it stays as it was.
    fn goes_to(&self, b: &mut Backing, n: usize, from: u64, to: u64) {
        for g in from / GRANULE..to.div_ceil(GRANULE) {
            let before = self.shown_at(g);
            if before & BLOCK != 0 && before & BLOCK != n as u16 + 1 {
                // (It says itself what it cannot open.)
                let _ = self.open_portions(b, n, g * GRANULE, (g + 1) * GRANULE);
                self.part_of(g / PER).shown_at[(g % PER) as usize].store((n as u16 + 1) | before & !BLOCK, Release);
                self.gone.fetch_add(1, Release);
            }
        }
    }

    /// These bytes are those of block `n` of the title's memory from now on, but for the granules the card has memory of its own for. As far as
    /// this knows nobody needs those to be that were not yet.
    fn lies_in(&self, n: usize, from: u64, to: u64) {
        for g in from / GRANULE..to.div_ceil(GRANULE) {
            if self.granule(g) == 0 {
                let loose = match self.shown_at(g) {
                    0 => LOOSE,
                    before => before & !BLOCK,
                };
                let before = self.part_of(g / PER).shown_at[(g % PER) as usize].swap((n as u16 + 1) | loose, Release);
                if before & BLOCK != 0 {
                    self.gone.fetch_add(1, Release);
                }
            }
        }
    }

    /// Opens the title's memory with these bytes in it for the card.
    fn open(&self, address: u64, end: u64, asks: &dyn std::fmt::Debug) -> Result<Shown, String> {
        let device: ID3D12Device13 = self.device.cast().map_err(err("a device that opens memory in place"))?;
        let (from, to, heap, opened, piece) = match pieces::around(address as usize) {
            Some(piece) if end > piece.to as u64 => return Err(format!("bytes in two pieces of the title's memory at {address:#x}, {} bytes", end - address)),
            Some(pieces::Piece { from, to, .. }) if pieces::later() && (from | to) as u64 % GRANULE == 0 => {
                return self.by_portions(from as u64, to as u64, false);
            }
            Some(piece @ pieces::Piece { heap: Some(_), .. }) => {
                let (from, to, heap) = (piece.from, piece.to, piece.heap.clone().expect("matched"));
                // (It was opened when it was new, and let go until somebody wants to see it.)
                let its = heap.cast::<ID3D12Pageable>().map_err(err("a heap that comes and goes"))?;
                let call = super::asked::begins(super::asked::What::Resident, "the title's memory", (piece.to - piece.from) as u64);
                // SAFETY: a heap over memory that stays.
                unsafe { device.MakeResident(&[Some(its)]) }.map_err(err("memory of the title's in reach of the card"))?;
                drop(call);
                piece.shown();
                let whole = (from as u64, to as u64);
                let (from, to) = if self.slices { self.beside_others(slice(whole, address, end), address, end) } else { whole };
                if (from, to) == whole {
                    ours::counted(Kind::of_shown(piece.stayed), &heap, to - from);
                }
                (from, to, heap, None, Some((whole, piece.stayed)))
            }
            // Memory that came from somewhere else: no more of it than somebody asks for, because of what that does to it (see [`pieces`]).
            _ => {
                /// How many are told of; with `LEONIDA_NATIVE_RENDER_SPACE=1` all.
                const TOLD: u64 = 16;
                let (from, to) = Self::committed(address, end)?;
                let tell = self.counts.by_address.fetch_add(1, Relaxed) < TOLD || says();
                if pieces::later() {
                    if tell {
                        tracing::info!("space: [{from:#x}, {to:#x}) is opened by its address while somebody uses it: {} bytes at {address:#x} for {asks:?}", end - address);
                    }
                    return self.by_portions(from, to, true);
                }
                let call = super::asked::begins(super::asked::What::Opened, "the title's memory", to - from);
                // SAFETY: committed memory of the title's, whole granules of one allocation.
                let heap: windows::core::Result<ID3D12Heap> = unsafe {
                    device.OpenExistingHeapFromAddress1(from as *const _, (to - from) as usize)
                };
                drop(call);
                let opened = Instant::now();
                if tell {
                    let result = match &heap {
                        Ok(_) => "opened".to_string(),
                        Err(e) => format!("failed: {e}"),
                    };
                    tracing::warn!(
                        "space: OpenExistingHeapFromAddress1 [{from:#x}, {to:#x}): {result}, \
                         {} bytes at {address:#x} for {asks:?}",
                        end - address
                    );
                }
                let heap = heap.map_err(err("opening memory in place"))?;
                ours::counted(Kind::Shown, &heap, to - from);
                // SAFETY: a live heap. (Named for the record of where the card was when it stopped.)
                let _ = unsafe { heap.SetName(&HSTRING::from(format!("title memory {from:#x}..{to:#x} (opened by its address)"))) };
                (from, to, heap, Some(opened), None)
            }
        };
        let at = piece.map_or(0, |((begin, _), _)| from - begin);
        // Memory the processor writes combined is for the card to read only.
        let both = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER;
        let made = |flags| self.over(&heap, at, to - from, flags).map(|r| (r, flags));
        let (resource, flags) = made(both).or_else(|_| made(D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER))?;
        if let Some((_, stayed)) = piece.filter(|&(whole, _)| whole != (from, to)) {
            ours::counted(Kind::of_shown(stayed), &resource, to - from);
        }
        // SAFETY: a plain query.
        let va = unsafe { resource.GetGPUVirtualAddress() };
        Ok(Shown {
            resource,
            va,
            from,
            to,
            at,
            later: Default::default(),
            memory: Behind::Whole(heap),
            opened,
            lent: false,
            flags,
        })
    }

    /// Of a slice for the bytes from `address` to `end` what no block shows yet, as far as they and what they need in front allow: the card does not see at one
    /// address what it wrote at another ([`Self::low`]).
    fn beside_others(&self, (mut from, mut to): (u64, u64), address: u64, end: u64) -> (u64, u64) {
        let first = (address / GRANULE).saturating_sub(IN_FRONT) * GRANULE;
        for s in self.shown.iter().map_while(OnceLock::get) {
            if s.to <= from || to <= s.from {
                continue;
            }
            if s.to <= address {
                from = from.max(s.to.min(first));
            } else if s.from >= end {
                to = to.min(s.from);
            }
        }
        (from, to)
    }

    /// The whole granules some bytes lie in, if there is memory behind them that was asked for at one time.
    fn committed(address: u64, end: u64) -> Result<(u64, u64), String> {
        let (from, to) = granules(address, end);
        let (mut at, mut allocation) = (from, None);
        while at < to {
            let mut m = MEMORY_BASIC_INFORMATION::default();
            // SAFETY: a plain query into our own structure.
            let known = unsafe { VirtualQuery(Some(at as *const _), &mut m, size_of_val(&m)) } != 0;
            let good = known && m.State == MEM_COMMIT && m.Protect & (PAGE_NOACCESS | PAGE_GUARD) == PAGE_PROTECTION_FLAGS(0);
            if !good || *allocation.get_or_insert(m.AllocationBase) != m.AllocationBase {
                return Err(format!("no committed memory of the title's in one piece at {address:#x}, {} bytes ({from:#x} to {to:#x})", end - address));
            }
            at = m.BaseAddress as u64 + m.RegionSize as u64;
        }
        Ok((from, to))
    }

    /// A buffer over some of a heap that is the title's own memory. (`from` is a whole number of granules.)
    fn over(&self, heap: &ID3D12Heap, from: u64, bytes: u64, flags: D3D12_RESOURCE_FLAGS) -> Result<ID3D12Resource, String> {
        let mut resource: Option<ID3D12Resource> = None;
        // SAFETY: a plain buffer inside the heap.
        unsafe { self.device.CreatePlacedResource(heap, from, &buffer_desc(bytes, flags), D3D12_RESOURCE_STATE_COMMON, None, &mut resource) }
            .map_err(err("a buffer over memory in place"))?;
        resource.ok_or("no buffer over memory in place".into())
    }

    /// Puts memory behind the bytes where none is yet. It returns when lists on any queue may use them.
    pub(crate) fn back(&self, address: u64, len: u64) -> Result<(), String> {
        if self.backed(address, len) {
            return Ok(());
        }
        self.back_locked(&mut self.lock(), address, len, false)
    }

    /// A buffer lies in the bytes from now on that only the card uses, and the processor where the engine says so: memory stands behind them until it
    /// is let go. `Ok(true)`: some of them were the title's own memory shown in place, and are the card's now, elsewhere: whatever names them by the
    /// card's address has to be told.
    pub(crate) fn hold(&self, address: u64, len: u64) -> Result<bool, String> {
        self.hold_as(address, len, false)
    }

    /// `for_now`: it is no buffer, but a copy that [`Self::copy_for_now`] makes.
    fn hold_as(&self, address: u64, len: u64, for_now: bool) -> Result<bool, String> {
        let mut b = self.lock();
        let shown = Self::holds(address, len) && len <= self.longest() && Self::touched(address, len).any(|(g, _)| self.shown_at(g) != 0);
        // Something else may lie in the same 64 KiB that needs the title's memory there, or was given it because of such a one. What was only named by
        // addresses in this buffer was this buffer, before the engine said so, or is gone: no two things lie at one address.
        let end = address + len.max(1);
        let others = |b: &Backing, g: u64| {
            let mine = |n: &Named| address <= g * GRANULE + u64::from(n.from) && g * GRANULE + u64::from(n.to) <= end;
            self.shown_at(g) != 0
                && (b.held.contains_key(&g) || b.meant.get(&g).is_some_and(|m| m.buffers != 0 || m.named.as_ref().is_some_and(|n| !mine(n))))
        };
        let with = Self::touched(address, len).map(|(g, _)| g).find(|&g| shown && others(&b, g));
        let needed = with.is_some();
        if let Some(g) = with {
            /// How many are told of; with `LEONIDA_NATIVE_RENDER_SPACE=1` all.
            const TOLD: u64 = 32;
            if says() || self.counts.with_others.load(Relaxed) < TOLD {
                let held = b.held.get(&g).copied().unwrap_or(0);
                let (buffers, named) = b.meant.get(&g).map_or((0, None), |m| (m.buffers, m.named.as_ref()));
                let named = named.map(|n| format!(", {} named its bytes {}..{} in frame {}", n.who, n.from, n.to, n.frame)).unwrap_or_default();
                tracing::info!(
                    "space: {len} bytes of the card's at {address:#x} lie with others in the title's memory, frame {}: in the 64 KiB at {:#x} are {held} \
                     others of the card's and {buffers} buffers both use{named}",
                    self.frame.load(Relaxed),
                    g * GRANULE
                );
            }
            // Then all of it is that, as far as it goes: a buffer has one address on the card. (Where that cannot be, what is left gets the card's.)
            self.counts.with_others.fetch_add(1, Relaxed);
            if self.show_locked(&mut b, address, len, &"what lies there with others").is_err() {
                self.counts.not_shown.fetch_add(1, Relaxed);
            }
        }
        if shown && !needed {
            for (g, _) in Self::touched(address, len) {
                b.meant.remove(&g);
            }
        }
        self.back_locked(&mut b, address, len, shown && !needed)?;
        if needed && !self.backed_locked(&mut b, address, len) {
            /// How many are told of.
            const TOLD: u64 = 16;
            if self.counts.in_two.fetch_add(1, Relaxed) < TOLD {
                tracing::warn!("space: {len} bytes at {address:#x} begin in the card's memory and end in the title's: no address of the card's has them all");
            }
        }
        for (g, _) in Self::touched(address, len) {
            let held = b.held.entry(g).or_default();
            *held += 1;
            // (What a buffer lies in is filled by whoever writes the buffer.)
            if !for_now {
                b.copied.remove(&g);
            } else if *held == 1 {
                b.copied.insert(g);
            }
        }
        self.any_copied.store(!b.copied.is_empty(), Release);
        Ok(shown && !needed)
    }

    /// Memory stands behind the bytes, but in some of it there is only what [`Self::copy_for_now`] put there: perhaps other bytes of the same 64 KiB,
    /// or these as they were some frames ago. (origin: NOTICE.md)
    pub(crate) fn only_copied(&self, address: u64, len: u64) -> bool {
        if !self.any_copied.load(Acquire) || !Self::holds(address, len) || self.shown(address).is_some() {
            return false;
        }
        let b = self.lock();
        Self::touched(address, len).any(|(g, _)| b.copied.contains(&g))
    }

    /// The card gets a copy of bytes of streamed memory that no buffer is announced for (any more), for the lists of the frames until nobody reads them.
    ///
    /// Shown in place, the page would be opened by its address for good. Whatever lies there next would be the title's memory too, and a buffer that
    /// begins in the 64 KiB before it, where the card has memory of its own, would have its end nowhere.
    pub(crate) fn copy_for_now(&self, address: u64, len: u64) -> Result<(), String> {
        if Self::holds(address, len) && self.is_lent(address, len) {
            // (The card reads it where it is.)
            return Ok(());
        }
        let mut there = vec![0; len as usize];
        if !files::copied(address, &mut there) {
            return Err(format!("no memory of the title's to copy at {address:#x}, {len} bytes"));
        }
        let again = self.backed(address, len);
        self.hold_as(address, len, true)?;
        let mut done = Ok(());
        let (mut from, end) = (address, address + len);
        while from < end && done.is_ok() {
            // (Where the title's own memory is shown the bytes are there, and by now perhaps newer ones.)
            let shown = self.shown_at(from / GRANULE) != 0;
            let mut to = (from / GRANULE + 1) * GRANULE;
            while to < end && (self.shown_at(to / GRANULE) != 0) == shown {
                to += GRANULE;
            }
            let to = to.min(end);
            if !shown {
                // SAFETY: our own bytes.
                done = unsafe { self.write(from, there[(from - address) as usize..].as_ptr(), to - from) };
            }
            from = to;
        }
        self.let_go(address, len);
        self.counts.copied.fetch_add(1, Relaxed);
        self.counts.copied_again.fetch_add(u64::from(again), Relaxed);
        done
    }

    /// The buffer that lay there is gone.
    pub(crate) fn let_go(&self, address: u64, len: u64) {
        if !Self::holds(address, len) {
            return;
        }
        let mut b = self.lock();
        self.was_used(address, len);
        // (Under the lock: the frames of those that leave go up from first to last.)
        let frame = self.frame.load(Relaxed);
        for (g, _) in Self::touched(address, len) {
            b.let_go(g, frame);
        }
    }

    /// How many frames there were.
    pub(crate) fn frames(&self) -> u64 {
        self.frame.load(Relaxed)
    }

    /// A frame ended: memory nobody has held for [`FRAMES`] of them is free for others.
    pub(crate) fn frame(&self) {
        let now = self.frame.fetch_add(1, Relaxed) + 1;
        let mut b = self.lock();
        b.taken.comes_to(now);
        while let Some((g, since)) = b.over(now) {
            self.card_wrote(g, since);
            if let Some(tile) = b.places.remove(&g) {
                if b.copied.remove(&g) {
                    self.any_copied.store(!b.copied.is_empty(), Release);
                }
                let heap = &mut b.heaps[tile.0 as usize];
                heap.used -= 1;
                let closing = heap.closing;
                if heap.used == 0 && !closing {
                    let entry = heap.emptied(now, tile.0);
                    b.empty.push_back(entry);
                }
                // Its old place in the window still shows the tile until the address is used again: nothing reads there.
                self.set_granule(g, 0);
                self.set_also_before(g, false);
                if !closing {
                    b.free_as(tile.0).insert(tile);
                }
                if let Some(second) = &mut b.second {
                    if let Some(p) = self.part(g / PER) {
                        p.second[(g % PER) as usize].store(0, Release);
                    }
                    let gone = second.forget(g);
                    self.counts.second.fetch_sub(gone, Relaxed);
                }
                self.counts.given_back.fetch_add(GRANULE, Relaxed);
            }
        }
        self.heaps_go(&mut b, now);
        let closed = self.closed(&mut b);
        if self.worker.load(Acquire) {
            let to_do = self.wants_more(&b) || b.gone.front().is_some_and(|(sent, _)| *sent <= self.mapper.done());
            drop(b);
            if to_do {
                self.called.notify_one();
            }
        } else {
            let gone = self.past(&mut b, usize::MAX);
            drop(b);
            self.let_heaps_go(gone);
        }
        if !closed.is_empty() {
            slow::freed(closed);
        }
    }

    /// Makes heaps ahead of need and gives those nothing leads to any more back to the card, until the process ends: a heap takes a millisecond
    /// or two either way, which nobody who loads or draws should wait. (Where nobody is in here it happens where it comes up.)
    pub(crate) fn work(&self) {
        self.worker.store(true, Release);
        if unless_off("LEONIDA_NATIVE_RENDER_FIRST_HEAPS")
            && let Err(why) = self.first_heaps()
        {
            tracing::warn!(why, "PC renderer: no more memory of the card's for the first buffers");
        }
        loop {
            if let Err(why) = self.round(true) {
                // (Whoever needs one at once will say the same, and what went wrong for it.)
                tracing::warn!(why, "PC renderer: no memory of the card's ahead of need");
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
        }
    }

    /// One round of that; `wait`: until there is something to do. Whether there was.
    fn round(&self, wait: bool) -> Result<bool, String> {
        let (gone, more) = {
            let mut b = self.lock();
            loop {
                let (gone, more) = (self.past(&mut b, 1), self.wants_more(&b));
                if more || !gone.is_empty() {
                    break (gone, more);
                }
                if !wait {
                    return Ok(false);
                }
                b = self.called.wait(b).unwrap_or_else(|e| e.into_inner());
            }
        };
        let rests = wait && !more && !gone.is_empty();
        self.let_heaps_go(gone);
        if rests {
            std::thread::sleep(BETWEEN);
        }
        if more {
            let heap = self.heap_to_deal()?;
            self.counts.ahead.fetch_add(1, Relaxed);
            Self::deal(&mut self.lock(), heap);
        }
        Ok(true)
    }

    /// [`spills`] as things are; never where the processor does not reach the card's memory, for there a buffer's bytes take another way.
    /// Only with `LEONIDA_NATIVE_RENDER_BUFFERS_BESIDE=1`: on an RTX 4070 of 8 GB at 1440p, 600 MiB of buffers read over the bus cost the card 10 ms a
    /// frame (27 ms without them, 37 with), more than what Windows moves out by itself.
    fn spills(&self) -> bool {
        static IS: OnceLock<bool> = OnceLock::new();
        let on_card = self.counts.heaps.load(Relaxed).saturating_sub(self.counts.spilled.load(Relaxed));
        !self.copies && spills(card::short(), card::room(), super::rr::on(), on_card) && (cfg!(test) || *IS.get_or_init(|| std::env::var("LEONIDA_NATIVE_RENDER_BUFFERS_BESIDE").is_ok_and(|v| v.trim() == "1")))
    }

    /// Whether heaps are to be made ahead: not on a card that is short where what comes goes beside it ([`spills`]).
    fn wants_more(&self, b: &Backing) -> bool {
        b.free.len() < self.reserve(b) && !self.spills()
    }

    /// How many granules are to be free, so that whoever needs some does not wait until Windows has made a heap. A frame that took more than there were made the
    /// rest itself, one heap after the other, with the books in its hands. Where one frame takes that much the next such frame is not far.
    fn reserve(&self, b: &Backing) -> usize {
        let least = low();
        if self.follows { reserve_for(b.taken.most(), least, card::small(), card::short() || card::no_stock()) } else { least }
    }

    /// The first buffers' heaps, while the engine starts and nobody waits for them ([`FIRST`]).
    fn first_heaps(&self) -> Result<(), String> {
        let began = Instant::now();
        let made = |c: &Counts| c.ahead.load(Relaxed) + c.at_once.load(Relaxed);
        let before = made(&self.counts);
        while made(&self.counts) * heap_bytes() < FIRST && self.frames() < 150 && !super::frames::world_drawn() && !card::short() {
            // (Windows is asked every 64 MiB.)
            if made(&self.counts) % ((64 << 20) / heap_bytes()) == 0 && !card::memory_used().is_some_and(|[used, room]| room.saturating_sub(used) >= FIRST_ROOM) {
                break;
            }
            let heap = self.heap_to_deal()?;
            self.counts.ahead.fetch_add(1, Relaxed);
            let (now, mut b) = (self.frames(), self.lock());
            let n = Self::deal(&mut b, heap);
            // (One that nothing ever lies in goes back as others do.)
            let entry = b.heaps[n as usize].emptied(now, n);
            b.empty.push_back(entry);
        }
        tracing::info!("PC renderer: {} heaps for the first buffers made ahead in {} ms", made(&self.counts) - before, began.elapsed().as_millis());
        Ok(())
    }

    /// Heaps nothing leads to any more, out of the books: `most` of them.
    fn past(&self, b: &mut Backing, most: usize) -> Vec<Heap> {
        if b.gone.is_empty() {
            return Vec::new();
        }
        let done = self.mapper.done();
        let count = b.gone.iter().take(most).take_while(|(sent, _)| *sent <= done).count();
        b.gone.drain(..count).map(|(_, h)| h).collect()
    }

    fn let_heaps_go(&self, gone: Vec<Heap>) {
        self.counts.heaps.fetch_sub(gone.iter().map(|h| h.bytes).sum(), Relaxed);
        self.counts.spilled.fetch_sub(gone.iter().filter(|h| h.spill).map(|h| h.bytes).sum(), Relaxed);
        self.counts.heaps_gone.fetch_add(gone.len() as u64, Relaxed);
        if !gone.is_empty() {
            slow::freed(gone);
        }
    }

    /// The granules of a heap are there for whoever needs some.
    fn deal(b: &mut Backing, heap: Heap) -> u32 {
        let tiles = (heap.bytes / GRANULE) as u32;
        let n = b.vacant.pop_first().unwrap_or(b.heaps.len() as u32);
        match b.heaps.get_mut(n as usize) {
            Some(t) => *t = Tiles::dealt(heap),
            None => b.heaps.push(Tiles::dealt(heap)),
        }
        b.free_as(n).extend((0..tiles).map(|t| (n, t)));
        n
    }

    /// Heaps nothing was in for [`KEPT`] frames, or for too long by the clock ([`card::is_done_with`]), go back to the card, but for those that stay ([`stays_empty`]).
    fn heaps_go(&self, b: &mut Backing, now: u64) {
        let (mut going, mut spared) = (Vec::new(), Vec::new());
        let idle = |t: &Tiles| t.used == 0 && t.heap.is_some() && !t.shows.is_empty();
        // Under the backing lock only the heaps retired below can change this count.
        let mut remaining = None;
        let reserve = self.reserve(b);
        while let Some(&(since, n, at)) = b.empty.front()
            && (since + KEPT <= now || card::is_done_with(at))
        {
            b.empty.pop_front();
            let tiles = &mut b.heaps[n as usize];
            tiles.queued -= 1;
            // Only the last return can retire a heap that ran empty more than once.
            if tiles.queued != 0 || !idle(tiles) {
                continue;
            }
            // (One beside the card is no reserve.)
            let bytes = |t: &Tiles| t.heap.as_ref().map_or(0, |h| if h.spill { 0 } else { h.bytes });
            let left = remaining.get_or_insert_with(|| b.heaps.iter().filter(|t| idle(t)).map(bytes).sum::<u64>());
            let its = bytes(&b.heaps[n as usize]);
            if its != 0 && stays_empty(card::no_stock(), in_holes(), reserve, *left, b.free.len(), b.heaps[n as usize].shows.len()) {
                spared.push(b.heaps[n as usize].emptied(now, n));
            } else if let Some(heap) = self.nothing_leads_to(b, n) {
                going.push(heap);
                *left -= its;
            }
        }
        b.empty.extend(spared);
        if !going.is_empty() {
            let after = self.mapper.sent();
            b.gone.extend(going.into_iter().map(|h| (after, h)));
        }
    }

    /// Takes a heap with nothing in it out of the books. Every place that still shows some of it shows nothing from now on: it reads as noughts.
    fn nothing_leads_to(&self, b: &mut Backing, n: u32) -> Option<Heap> {
        let tiles = &mut b.heaps[n as usize];
        let heap = tiles.heap.take()?;
        let free = if heap.spill { &mut b.beside } else { &mut b.free };
        let mut places: Vec<Place> = Vec::new();
        for (t, shows) in std::mem::take(&mut tiles.shows).into_iter().enumerate() {
            free.remove(&(n, t as u32));
            places.extend(shows.into_iter().filter(|p| b.shown.get(p) == Some(&(n, t as u32)) && b.shown.remove(p).is_some()));
        }
        b.vacant.insert(n);
        places.sort_unstable();
        for of_window in places.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
            let (step, earlier, _) = of_window[0];
            let Ok(window) = self.window_from(step.into(), earlier.into()) else { continue };
            let rows: Vec<Row> = of_window.chunk_by(|a, b| a.2 + 1 == b.2).map(|r| Row { to: r[0].2, from: 0, tiles: r.len() as u32 }).collect();
            self.mapper.map(&window.resource, None, &rows);
        }
        Some(heap)
    }

    /// (Under the backing's lock. `instead`: also behind what is shown in place, which it is no longer then.)
    fn back_locked(&self, b: &mut Backing, address: u64, len: u64, instead: bool) -> Result<(), String> {
        if !Self::holds(address, len) || len > self.longest() {
            self.counts.outside.fetch_add(1, Relaxed);
            return Err(format!("{address:#x} and {len} bytes behind it have no window"));
        }
        if !instead && self.backed_locked(b, address, len) {
            return Ok(());
        }
        let began = std::time::Instant::now();
        let (mut fresh, mut over_seam): (Vec<u64>, Vec<u64>) = (Vec::new(), Vec::new());
        let mut runs = Runs::default();
        for (g, over) in Self::touched(address, len) {
            // (Shown in place: that is its memory.)
            if !instead && self.shown_at(g) != 0 {
                continue;
            }
            if self.granule(g) == 0 {
                // (A mapping that failed half way left a place without a window: it is used now.)
                if !b.places.contains_key(&g) {
                    // (Holes on the card before either grows.)
                    let mut beside = b.free.is_empty() && self.spills();
                    if if beside { b.beside.is_empty() } else { b.free.is_empty() } {
                        let hurry = std::time::Instant::now();
                        let heap = if beside { self.heap_beside() } else { None };
                        beside = heap.is_some();
                        Self::deal(b, heap.map_or_else(|| self.heap_to_deal(), Ok)?);
                        self.counts.at_once.fetch_add(1, Relaxed);
                        slow::spent(On::Heaps, hurry);
                    }
                    // (The first ones first: the heaps behind them run empty.)
                    let tile = if beside { b.beside.pop_first() } else { b.free.pop_first() }.ok_or("no tile")?;
                    b.taken.one(self.frames());
                    b.heaps[tile.0 as usize].used += 1;
                    b.places.insert(g, tile);
                }
                runs.add(g / PER, 0, (g % PER) as u32, b.places[&g]);
                if let Some(second) = &b.second {
                    for &(n, _) in second.at.get(&g).into_iter().flatten() {
                        runs.add(second.from / STEP, 0, (second.from % STEP / GRANULE) as u32 + n, b.places[&g]);
                    }
                }
                for (step, earlier, to) in self.seen_earlier(g) {
                    runs.add(step, earlier, to, b.places[&g]);
                }
                fresh.push(g);
            }
            if over && !self.also_before(g) {
                let before = address / STEP;
                runs.add(before, 0, (g - before * PER) as u32, b.places[&g]);
                over_seam.push(g);
            }
        }
        self.map(b, runs.0)?;
        if self.wants_more(b) && self.worker.load(Acquire) {
            self.called.notify_one();
        }
        self.counts.backed.fetch_add(fresh.len() as u64 * GRANULE, Relaxed);
        self.counts.over_seams.fetch_add(over_seam.len() as u64, Relaxed);
        for g in fresh {
            let (heap, tile) = b.places[&g];
            let cpu = match b.heaps[heap as usize].there().cpu {
                0 => NO_ADDRESS,
                cpu => cpu + tile as usize * GRANULE as usize,
            };
            if instead && self.shown_at(g) != 0 {
                // (What else lies there and was never announced is there still. If some of it cannot be read, nobody ever wrote it.)
                if cpu == NO_ADDRESS {
                    let mut there = vec![0; GRANULE as usize];
                    files::copied(g * GRANULE, &mut there);
                    let window = self.window(g / PER)?;
                    // SAFETY: our own bytes, and a granule that was just asked to have memory.
                    unsafe { self.mapper.carry(&window.resource, g % PER * GRANULE, g * GRANULE, there.as_ptr(), GRANULE) }?;
                } else {
                    // SAFETY: memory of ours that nobody else has yet.
                    files::copied(g * GRANULE, unsafe { std::slice::from_raw_parts_mut(cpu as *mut u8, GRANULE as usize) });
                }
                self.counts.instead.fetch_add(1, Relaxed);
            }
            self.set_granule(g, cpu);
            if self.part_of(g / PER).shown_at[(g % PER) as usize].swap(0, Release) != 0 {
                self.gone.fetch_add(1, Release);
            }
        }
        for g in over_seam {
            self.set_also_before(g, true);
        }
        self.counts.mapping_us.fetch_add(began.elapsed().as_micros() as u64, Relaxed);
        slow::spent(On::Mapping, began);
        Ok(())
    }

    /// Shows the runs' tiles in their windows. Queues that run lists wait for it ([`Mapper::before`]); nobody does here.
    fn map(&self, b: &mut Backing, mut runs: Vec<Run>) -> Result<(), String> {
        if runs.is_empty() {
            return Ok(());
        }
        // (A call takes as many as there are of one window and one heap, and costs as much as for one.)
        let of = |r: &Run| (r.window, r.earlier, r.heap);
        runs.sort_by_key(of);
        for some in runs.chunk_by(|a, b| of(a) == of(b)) {
            let w = self.window_from(some[0].window, some[0].earlier)?;
            let rows: Vec<Row> = some.iter().map(|r| Row { to: r.to, from: r.from, tiles: r.tiles }).collect();
            self.mapper.map(&w.resource, Some(&b.heaps[some[0].heap as usize].there().heap), &rows);
        }
        for r in &runs {
            for i in 0..r.tiles {
                let (place, tile) = ((r.window as u32, r.earlier as u8, r.to + i), (r.heap, r.from + i));
                b.shown.insert(place, tile);
                if let Some(shows) = b.heaps[r.heap as usize].shows.get_mut(tile.1 as usize) {
                    if shows.len() > 4 {
                        shows.retain(|p| *p != place && b.shown.get(p) == Some(&tile));
                    }
                    shows.push(place);
                }
            }
        }
        self.counts.mappings.fetch_add(runs.len() as u64, Relaxed);
        Ok(())
    }

    /// Memory of its own behind the block of the engine's frames, for good; it returns where the processor finds it, in one piece. (Once.) The
    /// first `named` bytes are the arena's pages, with constants in them. What lies before `read` the processor only writes: that is memory
    /// of the card. The rest it reads too (lists of things placed in the world, for one, some thousands a frame): that is ordinary memory for
    /// the processor and other memory for the card, which gets there what the engine is done with ([`Self::written_back`]).
    ///
    /// Windows puts the block anywhere, over the beginning of a window too: then what lies behind that is in both, as with buffers.
    pub(crate) fn arena(&self, address: u64, len: u64, named: u64, read: u64) -> Result<usize, String> {
        if address % GRANULE != 0 || !Self::holds(address, len) || len == 0 || len > self.longest() {
            return Err(format!("an arena of {len} bytes at {address:#x} does not begin on a granule, or has no window"));
        }
        let tiles = len.div_ceil(GRANULE);
        let mut b = self.lock();
        let (from, to) = (address / GRANULE, address / GRANULE + tiles);
        if (from..to).any(|g| b.places.contains_key(&g)) || self.arena.get().is_some() {
            return Err("something lies in the arena already".into());
        }
        // (The tile both kinds share is of the second.)
        let card = (read / GRANULE).min(tiles);
        let own = tiles - card;
        let (heaps, on_card) = self.in_a_row(card * GRANULE, own * GRANULE)?;
        let cpu = heaps[0].1.cpu;
        // (All of it the card's: nothing is left that would need a copy there.)
        let (card, own) = if on_card == tiles * GRANULE { (tiles, 0) } else { (card, own) };
        let copy = (own != 0).then(|| self.heap(own * GRANULE)).transpose()?;
        if let Some(c) = &copy {
            // (Memory of a new heap is nought most of the time only: a driver gave one with what another space had left there. What the engine writes a
            // part of a unit of would take the rest of it to the card.)
            // SAFETY: both are mapped, that long at the least, and nobody else knows of them yet.
            unsafe {
                std::ptr::write_bytes((cpu + (card * GRANULE) as usize) as *mut u8, 0, (own * GRANULE) as usize);
                std::ptr::write_bytes(c.cpu as *mut u8, 0, (own * GRANULE) as usize);
            }
        }
        // SAFETY: two mappings that stay (below), on 64 KiB each, both nought.
        let mut cached = copy.as_ref().map(|c| unsafe { Cached::new(cpu + (card * GRANULE) as usize, c.cpu, (own * GRANULE) as usize) });
        let (mut copy, mut mirror) = (copy, None);
        if self.frames_on_card && copy.is_some() {
            // (Nought too, as the copy. Without room on the card it stays as it was.)
            match self.heap_of(own * GRANULE, UNSEEN, D3D12_HEAP_FLAG_NONE) {
                Ok(there) => {
                    let marks = Arc::new(Marks::new((own * GRANULE) as usize));
                    cached = cached.map(|c| c.marking(marks.clone()));
                    mirror = copy.replace(there).map(|c| (marks, c));
                }
                Err(why) => tracing::warn!(why, "PC renderer: the frames' data stays beside the card"),
            }
        }
        // (Whole granules of them: the arena's pages are 128 KiB each. What the processor wrote there is copied from where they lay.)
        let paged = if self.pages_on_card && self.frames_on_card && on_card == 0 { (named / GRANULE).min(card) } else { 0 };
        let pages = (paged != 0).then(|| self.heap_of(paged * GRANULE, UNSEEN, D3D12_HEAP_FLAG_NONE)).and_then(|there| {
            there.inspect_err(|why| tracing::warn!(why, "PC renderer: the pages of the frames' data stay beside the card")).ok()
        });
        let paged = if pages.is_some() { paged } else { 0 };
        let of_the_frames = |heap: &Heap| {
            ours::counted(Kind::Frames, &heap.heap, heap.bytes);
            ours::lies(Kind::Frames, &heap._whole, heap.bytes);
        };
        // (What of it lies beside the card stays what the processor writes in place.)
        if on_card != 0 {
            of_the_frames(&heaps[0].1);
        }
        copy.iter().filter(|_| mirror.is_some() || !self.copies).chain(&pages).for_each(of_the_frames);
        let pages = pages.map(|there| (there, Arc::new(Marks::new((paged * GRANULE) as usize)), heaps[0].1._whole.clone(), heaps[0].1.heap.clone()));
        let first = b.heaps.len() as u32;
        b.heaps.extend(heaps.into_iter().map(|(_, h)| Tiles::whole(h)));
        let second = b.heaps.len() as u32;
        b.heaps.extend(copy.map(Tiles::whole));
        let third = b.heaps.len() as u32;
        let pages = pages.map(|(there, marks, from, heap)| {
            b.heaps.push(Tiles::whole(there));
            (marks, from, heap)
        });
        let mut runs = Vec::new();
        let begins_in = address / STEP;
        let mut over_seam = Runs::default();
        for (heap, skip, tile, count) in [(third, 0, 0, paged), (first, paged, paged, card - paged), (second, 0, card, own)].into_iter().filter(|(.., count)| *count != 0) {
            runs.push(Run { window: begins_in, earlier: 0, to: (address % STEP / GRANULE + tile) as u32, heap, from: skip as u32, tiles: count as u32 });
            for t in 0..count {
                let (g, place) = (from + tile + t, (heap, (skip + t) as u32));
                b.places.insert(g, place);
                if g / PER != begins_in {
                    over_seam.add(g / PER, 0, (g % PER) as u32, place);
                }
                runs.extend(self.seen_earlier(g).map(|(window, earlier, to)| Run { window, earlier, to, heap, from: (skip + t) as u32, tiles: 1 }));
            }
        }
        runs.extend(over_seam.0);
        self.map(&mut b, runs)?;
        for g in (from..to).filter(|g| g / PER != begins_in) {
            self.set_also_before(g, true);
            self.counts.over_seams.fetch_add(1, Relaxed);
        }
        for (tile, g) in (from..to).enumerate() {
            *b.held.entry(g).or_default() += 1;
            self.set_granule(g, cpu + tile * GRANULE as usize);
        }
        drop(b);
        // (Where it has but one address, all of it has that one.)
        let named = if self.one { len } else { named };
        if mirror.is_some() || pages.is_some() {
            let (to, at) = self.place(address).ok_or("an arena without a window")?;
            let of = |marks, from, heap, tile| Mirror { marks, from, _heap: heap, to: to.clone(), at: at + tile * GRANULE };
            let all = mirror.map(|(marks, beside)| of(marks, beside._whole, beside.heap, card));
            self.mapper.mirrors(all.into_iter().chain(pages.clone().map(|(marks, from, heap)| of(marks, from, heap, 0))).collect());
        }
        let short = self.short(address, named).unwrap_or(0);
        let _ = self.arena.set(Arena { apart: (from..to).all(|g| self.shown_at(g) == 0), cpu: cpu as u64, address, len, named, short, on_card, cached, pages: pages.map(|p| p.0) });
        Ok(cpu)
    }

    /// Memory of ours the processor writes in place, with an address below [`SHORT`] too: what is written there the programs can name.
    pub(crate) fn near(&self, bytes: u64) -> Result<Mapped, String> {
        let count = bytes.div_ceil(GRANULE);
        // (The addresses first: with none left somebody asks again and again, and a heap is dear.)
        let (at, short) = {
            let mut b = self.lock();
            let second = b.second.as_mut().ok_or("no low addresses are to be had")?;
            self.window(second.from / STEP)?;
            let mib = u64::from(second.granules) * GRANULE >> 20;
            let at = second.for_ours(count).ok_or_else(|| format!("{mib} MiB of low addresses are too few"))?;
            (at, second.from + at * GRANULE)
        };
        let h = self.heap(count * GRANULE).inspect_err(|_| {
            if let Some(second) = &mut self.lock().second {
                second.not_for_ours(at, count);
            }
        })?;
        let (resource, cpu) = (h._whole.clone(), h.cpu);
        let mut b = self.lock();
        let n = b.heaps.len() as u32;
        b.heaps.push(Tiles::whole(h));
        self.map(&mut b, vec![Run { window: short / STEP, earlier: 0, to: (short % STEP / GRANULE) as u32, heap: n, from: 0, tiles: count as u32 }])?;
        // SAFETY: a plain question.
        Ok(Mapped { va: unsafe { resource.GetGPUVirtualAddress() }, cpu, resource, bytes: count * GRANULE, short })
    }

    /// The card's address and short address (0: none) of bytes that are already backed for good in memory shown in place or in the arena.
    /// `None`: use the general backing, short and address lookups.
    #[inline]
    pub(crate) fn known_bytes(&self, address: u64, len: u64) -> Option<(u64, u64)> {
        if len == 0 {
            return None;
        }
        let end = address.checked_add(len)?;
        let b = self.arena.get();
        // (What a draw brings itself lies there, nearly all of it.)
        let within = |b: &&Arena| address.wrapping_sub(b.address) < b.len && end - b.address <= b.len;
        if !b.is_some_and(|b| b.apart && within(&b))
            && let Some(s) = self.shown(address)
        {
            return self.stays_open(s, address, len).then(|| (s.va + (address - s.from), 0));
        }
        let b = b.filter(within)?;
        let offset = address - b.address;
        // (On a Mac all of it has one address: its short one.)
        let va = self.va(address);
        if va == 0 {
            return None;
        }
        if address % 16 != 0 {
            return Some((va, 0));
        }
        if end <= SHORT {
            return Some((va, address));
        }
        if offset < b.named && b.short != 0 {
            return Some((va, b.short + offset));
        }
        None
    }

    /// An address below [`SHORT`] that means the same bytes: the address itself where it is one. `None`: they have none (the title's own
    /// memory shown in place has one address only, and the window over that shows nothing).
    pub(crate) fn short(&self, address: u64, len: u64) -> Option<u64> {
        if self.shown(address).is_some() {
            return None;
        }
        if address + len <= SHORT {
            return Some(address);
        }
        if let Some(b) = self.arena.get()
            && address.wrapping_sub(b.address) < b.named
        {
            return (b.short != 0).then(|| b.short + (address - b.address));
        }
        let found = self.second(address, len);
        if found.is_none() {
            self.counts.no_second.fetch_add(1, Relaxed);
        }
        found
    }

    /// Which second address an address below [`SHORT`] is, if it is one: its granule, counted from the beginning of their stretch.
    pub(crate) fn second_at(&self, short: u64) -> Option<usize> {
        (self.second_from != 0 && (self.second_from..SHORT).contains(&short)).then(|| ((short - self.second_from) / GRANULE) as usize)
    }

    /// As after hours of play: every second address is given to somebody.
    #[cfg(test)]
    pub(super) fn none_left(&self) {
        let mut b = self.lock();
        let second = b.second.as_mut().expect("low addresses");
        second.free = Stretches::default();
    }

    fn second(&self, address: u64, len: u64) -> Option<u64> {
        if !Self::holds(address, len) || self.shown(address).is_some() {
            return None;
        }
        let first = address / GRANULE;
        let count = ((address + len.max(1) - 1) / GRANULE - first + 1) as u32;
        // Constants of a draw, nearly always: inside one granule that has its second address already.
        let alone = if count == 1 { self.part(first / PER).map(|p| &p.second[(first % PER) as usize]) } else { None };
        if let Some(n) = alone.map(|a| a.load(Acquire)).filter(|&n| n != 0) {
            return Some(self.second_from + u64::from(n - 1) * GRANULE + address % GRANULE);
        }
        let mut b = self.lock();
        let b = &mut *b;
        let second = b.second.as_mut()?;
        let (from, window) = (second.from, second.from / STEP);
        let place = |n: u32| Some(from + u64::from(n) * GRANULE + address % GRANULE);
        let known = |n: u32| {
            if let Some(a) = alone {
                a.store(n + 1, Release);
            }
        };
        if let Some(&n) = second.of.get(&(first, count)) {
            known(n);
            return place(n);
        }
        self.window(window).ok()?;
        // (Below the granules there are.)
        let n = second.free.take(count.into())? as u32;
        let mut runs = Vec::new();
        for (k, g) in (first..first + u64::from(count)).enumerate() {
            second.at.entry(g).or_default().push((n + k as u32, (first, count)));
            // (Without memory yet: it is shown here too as soon as it has some.)
            if let Some(&(heap, tile)) = b.places.get(&g) {
                runs.push(Run { window, earlier: 0, to: ((from % STEP) / GRANULE) as u32 + n + k as u32, heap, from: tile, tiles: 1 });
            }
        }
        second.of.insert((first, count), n);
        self.counts.second.fetch_add(u64::from(count), Relaxed);
        if !runs.is_empty() {
            self.map(b, runs).ok()?;
        }
        known(n);
        place(n)
    }

    /// Memory of the card and ordinary memory behind it, in one piece for the processor. Where the first lies the driver says. The card never sees the
    /// other (it has a copy), so that needs no heap. Addresses for both are kept beforehand ([`Kept`]): the driver takes the first free ones that are long
    /// enough, as a rule those. Else it is asked for at the first one's end. If something lies there, both are heaps: made one after the
    /// other they are mapped in a row unless something else is mapped in between. (Where that was the only way no pair
    /// of thirteen lay so in one start of six: 2 to 4 frames a second less, all the while the game ran.) (Windows gives them rising
    /// addresses, and Linux falling ones: there it is the next try's memory of the card that lies before this one's other.) Else ordinary memory for all of it: slower for the card, and right. Where it is not right
    /// ([`super::alike::ordinary_is_wrong`]), the card's for all of it: much slower for the processor. And how much from its beginning on is the card's.
    fn in_a_row(&self, card: u64, own: u64) -> Result<(Vec<(u64, Heap)>, u64), String> {
        let ordinary = cvv::ORDINARY;
        if own == 0 {
            return Ok((vec![(card, self.heap(card)?)], if self.copies { 0 } else { card }));
        }
        if card != 0 && !self.copies {
            // (What does not fit is kept until the end: it fills the holes between others' addresses that the next would go to.)
            /// What was made for the search. The count of heaps goes down again by those that go with it.
            struct Tried<'a> {
                space: &'a Space,
                long: [u64; 2],
                cards: Vec<Heap>,
                others: Vec<Heap>,
            }
            impl Drop for Tried<'_> {
                fn drop(&mut self) {
                    self.space.counts.heaps.fetch_sub(self.cards.len() as u64 * self.long[0] + self.others.len() as u64 * self.long[1], Relaxed);
                }
            }
            let mut tried = Tried { space: self, long: [card, own], cards: Vec::new(), others: Vec::new() };
            let Tried { cards, others, .. } = &mut tried;
            // (Which way it went, so that players' logs show how often each one does.)
            let found = |how: &str, tries: usize| tracing::info!("PC renderer: the frames' data lies in a row {how}, at try {tries}");
            while cards.len() < 64 && (cards.len() as u64 + 1) * (card + own) <= TRIED {
                // (Kept for the two of them: nothing else can come in between.)
                let kept = Kept::new(card as usize, own as usize);
                let first = self.heap(card)?;
                let how = if kept.is_some_and(|kept| kept.taken(first.cpu)) {
                    Some("at the addresses kept for it")
                } else {
                    ordinary_at(first.cpu + card as usize, own as usize).then_some("where the card's memory ends")
                };
                if let Some(how) = how {
                    found(how, cards.len() + 1);
                    // (It counts with the heaps, as the block that is one does.)
                    let now = self.counts.heaps.fetch_add(own, Relaxed) + own;
                    self.counts.heaps_most.fetch_max(now, Relaxed);
                    return Ok((vec![(card, first)], card));
                }
                cards.push(first);
                others.push(self.heap_of(own, ordinary, D3D12_HEAP_FLAG_NONE)?);
                let at = |all: &[Heap]| all.iter().map(|h| h.cpu).collect::<Vec<_>>();
                if let Some((a, b)) = one_after_the_other(&at(cards), &at(others), card as usize) {
                    found("as two heaps", cards.len());
                    return Ok((vec![(card, cards.swap_remove(a)), (own, others.swap_remove(b))], card));
                }
            }
            let at = |all: &[Heap]| all.iter().map(|h| format!("{:#x}", h.cpu)).collect::<Vec<_>>().join(" ");
            tracing::info!("PC renderer: no memory of the card's ({} MiB) lies right before ordinary memory: at {}; and at {}", card >> 20, at(cards), at(others));
            drop(tried);
            if super::alike::ordinary_is_wrong(&self.device) {
                return Ok((vec![(card + own, self.heap(card + own)?)], card + own));
            }
        }
        Ok((vec![(card + own, self.heap_of(card + own, ordinary, D3D12_HEAP_FLAG_NONE)?)], 0))
    }

    /// Memory the processor writes in place: the card's, or where that cannot be, ordinary memory that the card reads over the bus.
    fn heap(&self, bytes: u64) -> Result<Heap, String> {
        if self.copies {
            let heap = self.heap_of(bytes, cvv::ORDINARY, D3D12_HEAP_FLAG_NONE)?;
            self.counts.beside.fetch_add(bytes, Relaxed);
            return Ok(heap);
        }
        self.heap_of(bytes, UPLOAD, D3D12_HEAP_FLAG_NONE)
    }

    /// Memory of the card's for buffers, whose granules are dealt out.
    fn heap_to_deal(&self) -> Result<Heap, String> {
        self.heap_of(heap_bytes(), if self.copies { UNSEEN } else { UPLOAD }, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED)
    }

    /// The same beside the card, if the PC has the memory for it.
    fn heap_beside(&self) -> Option<Heap> {
        if !super::limit::ordinary_has(heap_bytes()) {
            return None;
        }
        let made = self.heap_of(heap_bytes(), SPILL, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED);
        if let Ok(heap) = &made {
            self.counts.spilled.fetch_add(heap.bytes, Relaxed);
        }
        made.ok()
    }

    fn heap_of(&self, bytes: u64, properties: D3D12_HEAP_PROPERTIES, flags: D3D12_HEAP_FLAGS) -> Result<Heap, String> {
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: bytes,
            Properties: properties,
            Alignment: D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT as u64,
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS | flags,
        };
        let mut whole: Option<ID3D12Resource> = None;
        // SAFETY: plain creations; the whole heap as one buffer gives the processor's address of it, mapped for good.
        unsafe {
            let heap = if properties.Type == D3D12_HEAP_TYPE_GPU_UPLOAD {
                cvv::heap(&self.device, &desc, Kind::Heaps)?
            } else {
                let mut heap: Option<ID3D12Heap> = None;
                let call = super::asked::begins(super::asked::What::Heap, "buffers", bytes);
                self.device.CreateHeap(&desc, &mut heap).map_err(err("a heap"))?;
                drop(call);
                heap.ok_or("no heap")?
            };
            // (`cvv::heap` counts its own.)
            match properties {
                D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, .. } => {}
                SPILL => ours::counted(Kind::Buffers, &heap, bytes),
                UNSEEN => ours::counted(Kind::Heaps, &heap, bytes),
                _ => ours::counted(Kind::Written, &heap, bytes),
            }
            // (Named for the record of where the card was when it stopped.)
            let _ = heap.SetName(&HSTRING::from(format!(
                "space heap of {} MiB ({})",
                bytes >> 20,
                if properties.MemoryPoolPreference == D3D12_MEMORY_POOL_L0 { "beside the card" } else { "on the card" }
            )));
            if properties.MemoryPoolPreference != D3D12_MEMORY_POOL_L0 {
                card::stays(&self.device, &heap, super::stale::buffers_go_last());
            }
            self.device
                .CreatePlacedResource(&heap, 0, &buffer_desc(bytes, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS), D3D12_RESOURCE_STATE_COMMON, None, &mut whole)
                .map_err(err("a heap's buffer"))?;
            let whole = whole.ok_or("no buffer over the heap")?;
            let kind = match properties {
                D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, .. } => cvv::counts_as(&self.device, Kind::Heaps),
                SPILL => Kind::Buffers,
                UNSEEN => Kind::Heaps,
                _ => Kind::Written,
            };
            ours::lies(kind, &whole, bytes);
            let mut cpu = std::ptr::null_mut();
            if properties.Type != D3D12_HEAP_TYPE_DEFAULT {
                whole.Map(0, None, Some(&mut cpu)).map_err(err("a heap's mapping"))?;
            }
            let now = self.counts.heaps.fetch_add(bytes, Relaxed) + bytes;
            self.counts.heaps_most.fetch_max(now, Relaxed);
            Ok(Heap { heap, _whole: whole, cpu: cpu as usize, bytes, spill: properties == SPILL })
        }
    }

    /// The memory behind a title address is the card's, and the processor does not see it.
    #[inline]
    fn unseen(&self, address: u64) -> bool {
        self.copies && self.granule(address / GRANULE) == NO_ADDRESS && self.shown(address).is_none()
    }

    /// Where the processor finds the byte at a title address (as far as its granule goes). `None`: there is no memory, or none it sees.
    #[inline]
    pub(crate) fn pointer(&self, address: u64) -> Option<*mut u8> {
        if address >= SPAN {
            return None;
        }
        if self.shown(address).is_some() {
            return Some(address as *mut u8);
        }
        let base = self.granule(address / GRANULE);
        (base > NO_ADDRESS).then(|| (base + (address % GRANULE) as usize) as *mut u8)
    }

    /// Copies the bytes at a title address to `to`. `false`: there is no memory behind some of them.
    ///
    /// # Safety
    /// `to` has room for `len` bytes, and nobody writes the bytes meanwhile.
    pub(crate) unsafe fn read(&self, address: u64, to: *mut u8, len: u64) -> bool {
        let mut done = 0;
        while done < len {
            let at = address + done;
            let n = (GRANULE - at % GRANULE).min(len - done);
            let _stays = self.writing.read();
            let Some(from) = self.pointer(at) else {
                // (The engine writes its buffers in its own memory, from where they were copied.)
                // SAFETY: the caller's room.
                if !self.unseen(at) || !files::copied(at, unsafe { std::slice::from_raw_parts_mut(to.add(done as usize), n as usize) }) {
                    return false;
                }
                done += n;
                continue;
            };
            // SAFETY: inside one granule, which has memory; the caller's for the other side.
            unsafe { copy_from_card(from, to.add(done as usize), n as usize) };
            done += n;
        }
        true
    }

    /// Copies the processor's bytes at `from` to a title address on the card.
    ///
    /// # Safety
    /// `from` is readable for `len` bytes.
    pub(crate) unsafe fn write(&self, address: u64, from: *const u8, len: u64) -> Result<(), String> {
        self.back(address, len)?;
        let mut done = 0u64;
        while done < len {
            let at = address + done;
            let mut n = (GRANULE - at % GRANULE).min(len - done);
            // SAFETY: `n` bytes stay in the granule; the source is the caller's.
            let from = unsafe { from.add(done as usize) };
            let _stays = self.writing.read();
            if self.pointer(at).is_none() && !self.unseen(at) {
                // (It begins in the title's memory, and nobody asked for the rest of it there.)
                self.back(at, n)?;
            }
            if self.unseen(at) {
                // (All that lies in a row in this window goes in one.)
                while n < len - done && !(at + n).is_multiple_of(STEP) && self.unseen(at + n) {
                    n += GRANULE.min(len - done - n);
                }
                let (window, place) = self.place(at).ok_or("a granule without a window")?;
                // SAFETY: the caller's bytes; memory stands behind all of these granules in their own window.
                unsafe { self.mapper.carry(window, place, at, from, n) }?;
                if let Some(p) = self.part(at / STEP) {
                    let first = (at % STEP / GRANULE) as usize;
                    p.written[first..=first + ((at % GRANULE + n - 1) / GRANULE) as usize].iter().for_each(|w| _ = w.fetch_add(1, Release));
                }
                if from as u64 != at {
                    self.counts.from_elsewhere.fetch_add(1, Relaxed);
                }
                done += n;
                continue;
            }
            let to = self.pointer(at).ok_or("a granule without memory")?;
            // (Memory shown in place is its own source.)
            if from != to {
                // SAFETY: as above; what is not the same place does not overlap.
                unsafe { std::ptr::copy_nonoverlapping(from, to, n as usize) };
                if let Some(p) = self.part(at / STEP) {
                    p.written[(at % STEP / GRANULE) as usize].fetch_add(1, Release);
                }
            }
            done += n;
        }
        self.in_place(address, len);
        self.counts.writes.fetch_add(1, Relaxed);
        self.counts.written.fetch_add(len, Relaxed);
        Ok(())
    }

    /// Bytes of the heaps, without what of the frames' data lies in ordinary memory.
    pub(super) fn bytes_on_card(&self) -> u64 {
        self.counts.heaps.load(Relaxed).saturating_sub(self.arena.get().map_or(0, |b| b.len - b.on_card) + self.counts.beside.load(Relaxed))
    }

    /// Bytes nobody has of the heaps on the card that are dealt out.
    pub(super) fn free_on_card(&self) -> u64 {
        self.lock().free.len() as u64 * GRANULE
    }

    /// The counters in one line.
    pub(crate) fn line(&self) -> String {
        let c = &self.counts;
        let mib = |v: &AtomicU64| v.load(Relaxed) >> 20;
        let (for_good, (dealt, empty, half), portions, (reserve, most)) = {
            let b = self.lock();
            let of = b.heaps.iter().filter(|t| t.heap.is_some() && !t.shows.is_empty());
            let heaps = of.fold((0, 0, 0), |(n, empty, half), t| {
                let used = u64::from(t.used) * GRANULE;
                let bytes = t.shows.len() as u64 * GRANULE;
                (n + (bytes >> 20), empty + u64::from(used == 0), half + u64::from(used != 0 && used < bytes / 2))
            });
            let ahead = [self.reserve(&b), b.taken.most()].map(|granules| granules as u64 * GRANULE >> 20);
            (b.meant.values().filter(|m| m.named.is_some()).count(), heaps, self.open_for(&b), ahead.into())
        };
        format!(
            "space: {} MiB behind addresses, {} MiB in heaps ({dealt} of them dealt out in pieces: {empty} heaps empty, {half} not half full; {} MiB of heaps beside the card; {} made ahead, {} \
             when needed at once, with {reserve} MiB to be free now and {most} MiB taken by one frame lately; at most {}; {} went back; {} mappings, {} ms, {} granules over a seam), {} writes with {} MiB, {} outside; title memory shown in place: {} blocks, {} MiB, {} opened by their address, {} refused; {} granules of it got the card's instead, {} are named by addresses alone, {} buffers of the card's lay there with others",
            (c.backed.load(Relaxed) - c.given_back.load(Relaxed)) >> 20,
            mib(&c.heaps),
            mib(&c.spilled),
            c.ahead.load(Relaxed),
            c.at_once.load(Relaxed),
            mib(&c.heaps_most),
            c.heaps_gone.load(Relaxed),
            c.mappings.load(Relaxed),
            c.mapping_us.load(Relaxed) / 1000,
            c.over_seams.load(Relaxed),
            c.writes.load(Relaxed),
            mib(&c.written),
            c.outside.load(Relaxed),
            c.shows.load(Relaxed),
            mib(&c.shown),
            c.by_address.load(Relaxed),
            c.not_shown.load(Relaxed),
            c.instead.load(Relaxed),
            for_good,
            c.with_others.load(Relaxed)
        ) + &format!(
            "; {} copies for rays of what no buffer is announced for, {} of them where others lay already; {} granules with a second address, {} constants \
             without one, {} granules in windows for texels of 12 bytes",
            c.copied.load(Relaxed),
            c.copied_again.load(Relaxed),
            c.second.load(Relaxed),
            c.no_second.load(Relaxed),
            c.earlier.load(Relaxed)
        ) + &portions
            + &self.arena.get().map_or(String::new(), |b| {
                let cached = b.cached.as_ref().map_or(String::new(), |c| format!(", the last {} MiB with a copy {}: {}", c.len() >> 20, if self.frames_on_card { "beside the card and another on it" } else { "on the card" }, c.line()));
                format!("; the frames' data: {} MiB of the card's and {} MiB of ordinary memory{cached}", b.on_card >> 20, (b.len - b.on_card) >> 20)
            })
            + &self.lent_line()
            + "; "
            + &self.mapper.line()
            + &if self.copies { format!(", {} of their writes from other memory; {} MiB beside the card in place of its own", c.from_elsewhere.load(Relaxed), mib(&c.beside)) } else { String::new() }
            + &cvv::left(&self.device).map_or_else(String::new, |(all, free)| format!("; NVIDIA's driver shows the processor {} MiB of the card's memory, {} of them free", all >> 20, free >> 20))
            + &self.closed_up()
    }
}

/// Addresses for memory of the card's and ordinary memory right after it. The first are free, for the driver to find; nobody gets the second.
struct Kept {
    at: usize,
    first: usize,
    second: usize,
}

impl Kept {
    /// `None`: Windows has no such addresses, or cannot keep any in two pieces.
    fn new(first: usize, second: usize) -> Option<Self> {
        // SAFETY: a new reservation, cut in two; the first piece goes back.
        unsafe {
            let at = VirtualAlloc2(None, None, first + second, MEM_RESERVE | MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS.0, None);
            if at.is_null() {
                return None;
            }
            if VirtualFree(at, first, VIRTUAL_FREE_TYPE(MEM_RELEASE.0 | MEM_PRESERVE_PLACEHOLDER.0)).is_err() {
                let _ = VirtualFree(at, 0, MEM_RELEASE);
                return None;
            }
            let kept = Self { at: at as usize, first, second };
            VirtualFree(at, 0, MEM_RELEASE).is_ok().then_some(kept)
        }
    }

    /// Whether the card's memory came to the first of them. Then ordinary memory of nought lies behind it, for good.
    fn taken(self, by: usize) -> bool {
        if by != self.at {
            return false;
        }
        let at = (self.at + self.first) as *const _;
        // SAFETY: memory in place of our own reservation, all of it.
        let got = unsafe { VirtualAlloc2(None, Some(at), self.second, MEM_RESERVE | MEM_COMMIT | MEM_REPLACE_PLACEHOLDER, PAGE_READWRITE.0, None) };
        if got.is_null() {
            return false;
        }
        std::mem::forget(self);
        true
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        // SAFETY: our own reservation, with nothing in it.
        let _ = unsafe { VirtualFree((self.at + self.first) as *mut _, 0, MEM_RELEASE) };
    }
}

/// Ordinary memory of nought at this very address, for good. `false`: something lies there.
fn ordinary_at(at: usize, bytes: usize) -> bool {
    // SAFETY: new memory where there is none, or nothing happens. What came elsewhere (the address was rounded) goes back at once.
    unsafe {
        let got = VirtualAlloc(Some(at as *const _), bytes, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if !got.is_null() && got as usize != at {
            let _ = VirtualFree(got, 0, MEM_RELEASE);
        }
        got as usize == at
    }
}

/// Which of `first`, each `long`, ends where one of `second` begins.
fn one_after_the_other(first: &[usize], second: &[usize], long: usize) -> Option<(usize, usize)> {
    first.iter().enumerate().find_map(|(a, at)| Some((a, second.iter().position(|b| *b == at + long)?)))
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION};

    use super::*;
    use crate::render::testgpu::{Gpu, committed};

    #[test]
    fn decommit_overlaps_only_the_opened_granules() {
        let start = 2 << 20;
        let (from, to) = granules(start, start + 2_058_240);
        assert_eq!((from, to), (start, start + 32 * GRANULE));
        let shared = |at, end| overlap(from, to, at, end);
        assert_eq!(shared(from - GRANULE, from), 0);
        assert_eq!(shared(to, to + GRANULE), 0);
        assert_eq!(shared(from, to), 32 * GRANULE);
        assert_eq!(shared(to - GRANULE, to), GRANULE);
        assert_eq!(shared(from - GRANULE, from + GRANULE), GRANULE);
        assert_eq!(shared(to - GRANULE, to + GRANULE), GRANULE);
        assert_eq!(shared(from - GRANULE, to + GRANULE), 32 * GRANULE);
    }

    #[test]
    fn what_streams_is_the_same_bytes_from_every_place_to_every_place() {
        const AROUND: u8 = 0xa5;
        let have: Vec<u8> = (0..4096u32 + 192).map(|i| (i.wrapping_mul(31) >> 3) as u8).collect();
        let mut got = vec![AROUND; have.len()];
        for n in [0, 1, 31, 32, 127, 128, 129, 255, 256, 4096 + 17] {
            for from in 0..64 {
                for to in [32, 32 + from, 32 + (from + 13) % 64] {
                    got.fill(AROUND);
                    // SAFETY: both stretches lie inside their vectors.
                    unsafe { copy_from_card(have.as_ptr().add(from), got.as_mut_ptr().add(to), n) };
                    assert!(got[to..to + n] == have[from..from + n], "{n} bytes from {from} to {to}");
                    assert!(got[..to].iter().chain(&got[to + n..]).all(|&b| b == AROUND), "{n} bytes from {from} to {to}");
                }
            }
        }
    }

    #[test]
    fn stretches_that_touch_are_told_as_one() {
        assert_eq!(runs(Vec::new()), "nowhere");
        assert_eq!(runs(vec![(0x3000, 0x1000), (0x1000, 0x1000), (0x2000, 0x800), (0x2400, 0x100)]), "0x1000 to 0x2800, 0x3000 to 0x4000");
        assert!(runs((0..50).map(|i| (i << 20, 1)).collect()).ends_with(", 10 more"));
    }

    /// Different bytes for every place: a command that takes a wrong one must not find the same.
    fn bytes_of(n: usize, len: u32) -> Vec<u8> {
        (0..len).map(|i| (i.wrapping_mul(31).wrapping_add(n as u32 * 0x9e37) >> 3) as u8 ^ n as u8).collect()
    }

    /// (The length of a buffer that raw views see on a Mac has 32 bits.)
    #[test]
    fn a_windows_length_fits_what_keeps_it_and_the_longest_thing_fits_the_window() {
        assert_eq!((wide(false), wide(true) >> 32, wide(true) % GRANULE), (4 << 30, 0, 0));
        for wide in [wide(false), wide(true)] {
            let (longest, last) = (wide - STEP, STEP - 1);
            assert!((last + longest).div_ceil(GRANULE) <= wide / GRANULE, "{longest} bytes from a step's last one on");
        }
    }

    #[test]
    fn the_log_names_who_has_the_low_addresses() {
        const BYTES: u64 = 8 << 20;
        // SAFETY: a plain reservation, which goes again below.
        let at = unsafe { VirtualAlloc(None, BYTES as usize, MEM_RESERVE, PAGE_NOACCESS) } as u64;
        assert_ne!(at, 0);
        assert_eq!(who_has(at, at + BYTES), format!("0 MiB of 8 are free, 0 in one piece; 1 others have the rest: 8 MiB at {at:#x} (memory)"));
        // SAFETY: the reservation above, with nothing in it.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) }.unwrap();
        assert!(who_has(LOWEST, SHORT).contains("MiB of 1791 are free"), "{}", who_has(LOWEST, SHORT));
    }

    #[test]
    fn a_granule_that_goes_takes_every_row_along_it_is_in() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let (g, end) = (6u64 << 30, (6u64 << 30) + GRANULE);
        // Alone, with the one before it, with the one after it, and that one alone.
        let rows = [(g, 64), (g - 32, 64), (end - 32, 64), (end, 64)];
        for (address, _) in rows {
            space.hold(address & !(GRANULE - 1), GRANULE).expect("held");
        }
        let short = rows.map(|(address, len)| space.short(address, len).expect("a short address"));
        assert_eq!(space.counts.second.load(Relaxed), 6);
        // (Two of them begin in it.)
        space.let_go(g, GRANULE);
        space.let_go(g, GRANULE);
        (0..FRAMES + 1).for_each(|_| space.frame());
        let b = space.lock();
        let second = b.second.as_ref().unwrap();
        assert_eq!((space.counts.second.load(Relaxed), second.of.len(), second.at.len()), (1, 1, 1));
        let rest = u64::from(second.shared);
        assert_eq!(second.free.all(), [(0, 5), (6, rest - 6)], "what went is one piece");
        drop(b);
        assert_eq!(space.short(end, 64), Some(short[3]), "the other one keeps its own");
    }

    #[test]
    fn backing_checks_include_holes_and_the_first_byte_across_a_seam() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let seam = 5 * STEP;
        let start = seam - 3 * GRANULE;
        space.back(start, 1).expect("first granule");
        space.back(seam - 1, 1).expect("third granule");
        assert!(space.backed(start, GRANULE));
        assert!(!space.backed(start + GRANULE, 0));
        assert!(!space.backed(start, 3 * GRANULE));
        assert_eq!(space.known_bytes(start + 1, 3 * GRANULE - 1), None);
        space.back(start + GRANULE, 1).expect("middle granule");
        assert!(space.backed(start + GRANULE, 0));
        assert!(space.backed(start, 3 * GRANULE));
        assert_eq!(space.known_bytes(start + 1, 3 * GRANULE - 1), None, "known without a look are the arena's alone");
        space.back(seam, 1).expect("next window");
        assert!(space.backed(seam, 1));
        assert!(!space.backed(start, 3 * GRANULE + 1));
        space.back(seam - 1, 2).expect("both windows");
        assert!(space.backed(start, 3 * GRANULE + 1));
        drop(space); // Submit and settle the pending mappings before checking the debug queue.
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// Whoever keeps what is said of some memory is told by a number when that is over: when the memory goes, and when other memory takes its place.
    #[test]
    fn what_is_said_of_memory_holds_until_the_number_changes() {
        let Some(gpu) = Gpu::get() else { return };
        let (books, space) = (ours::tests::own_books(), Space::new(&gpu.device).expect("the space"));
        let at = 5 * STEP + 7 * GRANULE;
        assert_eq!((space.lasting(at, 4), space.lasting(0, 4)), (None, None));
        space.hold(at, 2 * GRANULE).expect("held");
        let (gone, va) = (space.gone(), space.va(at));
        assert_eq!(space.lasting(at + 100, 8), Some((at, at + GRANULE, va)));
        assert_eq!(space.lasting(at + 100, GRANULE), Some((at, at + 2 * GRANULE, va)));
        assert_eq!((space.lasting(at + 100, 2 * GRANULE), space.lasting(at + 100, 0)), (None, None));
        // Others come and go; what is let go stays until no list reads it.
        space.hold(at + 9 * GRANULE, 64).expect("held");
        space.let_go(at, 2 * GRANULE);
        space.frame();
        assert_eq!((space.gone(), space.lasting(at, 8)), (gone, Some((at, at + GRANULE, va))));
        (0..FRAMES + 1).for_each(|_| space.frame());
        assert_eq!((space.gone() != gone, space.lasting(at, 8)), (true, None));
        // The title's own memory shown in place, and then a buffer of the card's there.
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        let piece = pieces::new(16 << 20, 0).expect("a piece") as u64 + 3 * GRANULE;
        assert_eq!(space.show(piece + 512, 8, Wants::Always("a test")), Ok(true));
        // (With AMD's cards, or if it is asked for, it stayed in reach from when it was new.)
        let its = Kind::of_shown(pieces::around(piece as usize).expect("the piece").stayed);
        assert_eq!((books.of(its), books.of(Kind::Kept)), ([1, 16 << 20, 0], [0; 3]), "the whole piece is shown, however little was asked for");
        let (gone, va) = (space.gone(), space.va(piece));
        assert_eq!(space.lasting(piece + 512, 8).map(|(from, _, at)| at + (piece - from)), Some(va));
        assert_eq!(space.hold(piece, 4096), Ok(true));
        assert!(space.gone() != gone && space.va(piece) != va);
        assert_eq!(space.lasting(piece, 8), Some((piece, piece + GRANULE, space.va(piece))));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn what_lies_high_has_a_short_address_with_the_same_bytes() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let gib = 1u64 << 30;
        assert_eq!(space.short(0x2ff3_0100, 256), Some(0x2ff3_0100), "what is low is its own");
        // Written first, then named; named first, then written; over a granule's end.
        let places = [(5 * gib + 0x100, 256u64), (9 * gib + 0x2_0400, 1024), (7 * gib + GRANULE - 512, 1024)];
        let all: Vec<Vec<u8>> = places.iter().enumerate().map(|(n, p)| bytes_of(n, p.1 as u32)).collect();
        // SAFETY: our own vectors, here and below.
        unsafe { space.write(places[0].0, all[0].as_ptr(), places[0].1) }.expect("written");
        let short: Vec<u64> = places.iter().map(|&(a, n)| space.short(a, n).expect("a short address")).collect();
        for (n, &(address, len)) in places.iter().enumerate().skip(1) {
            unsafe { space.write(address, all[n].as_ptr(), len) }.expect("written");
        }
        for (n, &(address, len)) in places.iter().enumerate() {
            assert!(short[n] + len <= SHORT && short[n] % GRANULE == address % GRANULE);
            let (window, at) = space.place(short[n]).expect("a window");
            assert!(gpu.read_buffer(window, at, len) == all[n], "place {n}: other bytes at its short address");
            assert_eq!(space.short(address, len), Some(short[n]), "it stays the same");
        }
        // Another in the same granule shares it, found without the lock.
        {
            let _held = space.lock();
            assert_eq!(space.short(places[0].0 + 256, 256), Some(short[0] + 256));
        }
        assert_eq!(space.counts.second.load(Relaxed), 4);
        // Memory that goes takes its second address along, and what comes there next is seen there again.
        space.hold(places[0].0, 256).expect("held");
        space.let_go(places[0].0, 256);
        (0..FRAMES + 1).for_each(|_| space.frame());
        assert_eq!(space.counts.second.load(Relaxed), 3);
        let again = bytes_of(9, 256);
        assert_eq!(space.part(places[0].0 / STEP).unwrap().second[(places[0].0 % STEP / GRANULE) as usize].load(Relaxed), 0);
        let named = space.short(places[0].0, 256).expect("a short address");
        unsafe { space.write(places[0].0, again.as_ptr(), 256) }.expect("written");
        let (window, at) = space.place(named).expect("a window");
        assert!(gpu.read_buffer(window, at, 256) == again);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
        println!("{}", space.line());
    }

    #[test]
    fn what_the_processor_writes_the_card_reads_at_the_same_address_and_back() {
        let Some(gpu) = Gpu::seen() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let gib = 1u64 << 30;
        // Over a granule's end, the same places 4 GiB apart, over the seam of two windows, right behind it, and at the top.
        let places =
            [gib + 4, 5 * gib + 4, 9 * gib + 4, 5 * GRANULE - 8, 4 * gib + 12, 6 * gib - 32_768, 6 * gib + 16_384, 31 * gib, 2925 * gib + 8, SPAN - 70_000];
        let all: Vec<Vec<u8>> = (0..places.len()).map(|n| bytes_of(n, 70_000)).collect();
        for (&address, bytes) in places.iter().zip(&all) {
            // SAFETY: our own vector.
            unsafe { space.write(address, bytes.as_ptr(), bytes.len() as u64) }.expect("written");
        }
        // The place behind the seam was written last, through the other window, and lies inside the one over it.
        let mut over = all[5].clone();
        over[49_152..].copy_from_slice(&all[6][..70_000 - 49_152]);
        for (n, &address) in places.iter().enumerate() {
            let want = if n == 5 { &over } else { &all[n] };
            let (window, at) = space.place(address).expect("a window");
            assert!(gpu.read_buffer(window, at, 70_000) == *want, "place {n} at {address:#x}: the card read something else");
        }
        // The card writes, the processor reads its bytes in place.
        for (n, &address) in places.iter().enumerate().filter(|(n, _)| *n != 6) {
            let turned: Vec<u8> = all[n].iter().map(|b| !b).collect();
            let (window, at) = space.place(address).expect("a window");
            gpu.write_buffer(window, at, &turned);
            let p = space.pointer(address).expect("memory");
            // SAFETY: the first bytes, inside the granule.
            let first = unsafe { std::slice::from_raw_parts(p, 8) }.to_vec();
            assert_eq!(first, turned[..8], "at {address:#x}, read in place");
        }
        assert!(space.counts.over_seams.load(Relaxed) == 1 && space.back(SPAN - 4, 8).is_err() && !Space::holds(0, 4));
        assert!(space.place(60 * gib).is_none() && space.va(60 * gib) == 0);
        assert!(space.place_of_any(60 * gib + 8).is_some_and(|p| p.1 == 8) && !space.backed(60 * gib, 4) && space.place_of_any(SPAN).is_none());
        println!("{}", space.line());
    }

    /// The same places where the processor cannot write the card's memory: by copies, in the order they were written in.
    #[test]
    fn without_resizable_bar_the_card_reads_what_the_processor_wrote_last() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::by_copies(&gpu.device).expect("the space");
        let gib = 1u64 << 30;
        let places = [gib + 4, 5 * gib + 4, 5 * GRANULE - 8, 6 * gib - 32_768, 6 * gib + 16_384, 2925 * gib + 8, SPAN - 70_000];
        let all: Vec<Vec<u8>> = (0..places.len()).map(|n| bytes_of(n, 70_000)).collect();
        for turn in 0..3u8 {
            for (&address, bytes) in places.iter().zip(&all) {
                // (Each is written over at once, by other bytes: the last ones are what counts. They may change as soon as they were written.)
                for add in [100 + turn, turn] {
                    let mut now: Vec<u8> = bytes.iter().map(|b| b.wrapping_add(add)).collect();
                    // SAFETY: our own vector.
                    unsafe { space.write(address, now.as_ptr(), now.len() as u64) }.expect("written");
                    now.fill(0xee);
                }
            }
            for (n, &address) in places.iter().enumerate() {
                let mut want: Vec<u8> = all[n].iter().map(|b| b.wrapping_add(turn)).collect();
                if n == 3 {
                    // (The next one lies inside it, and was written behind it, through the other window.)
                    let next = &all[4];
                    want[49_152..].iter_mut().zip(next).for_each(|(w, b)| *w = b.wrapping_add(turn));
                }
                let (window, at) = space.place(address).expect("a window");
                assert!(gpu.read_buffer(window, at, 70_000) == want, "turn {turn}, place {n} at {address:#x}: the card read something else");
                assert!(space.pointer(address).is_none() && space.backed(address, 70_000), "it is there, and the processor does not see it");
            }
        }
        let (a, b) = (space.stamp(places[0], 8), space.stamp(places[1], 8));
        // SAFETY: as above.
        unsafe { space.write(places[0], all[0].as_ptr(), 8) }.expect("written");
        assert!(space.stamp(places[0], 8) != a && space.stamp(places[1], 8) == b, "who keeps a copy sees that it is old");
        // More than one piece of memory for copies has, and more than is sent at once.
        let large: Vec<u8> = (0..40u32 << 20).map(|i| (i >> 3 ^ i >> 17) as u8).collect();
        // SAFETY: as above.
        unsafe { space.write(20 * gib + 12, large.as_ptr(), large.len() as u64) }.expect("written");
        let (window, at) = space.place(20 * gib + 12).expect("a window");
        assert!(gpu.read_buffer(window, at, large.len() as u64) == large);
        println!("{}", space.line());
    }

    /// There the processor reads the engine's own bytes, which the copies were made of.
    #[test]
    fn without_resizable_bar_a_buffer_is_read_in_the_titles_memory() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::by_copies(&gpu.device).expect("the space");
        let own = bytes_of(3, 200_000);
        let address = own.as_ptr() as u64;
        space.hold(address, own.len() as u64).expect("held");
        // SAFETY: our own vector.
        unsafe { space.write(address, own.as_ptr(), own.len() as u64) }.expect("written");
        let mut back = vec![0; 150_000];
        // SAFETY: the room is that long.
        assert!(unsafe { space.read(address + 100, back.as_mut_ptr(), 150_000) } && back == own[100..150_100]);
        let (window, at) = space.place(address).expect("a window");
        assert!(gpu.read_buffer(window, at, 200_000) == own);
        assert_eq!(space.counts.from_elsewhere.load(Relaxed), 0);
        // Where nobody wrote, and where the title has no memory, there is nothing to read.
        space.hold(1 << 33, 64).expect("held");
        // SAFETY: as above.
        assert!(!unsafe { space.read(1 << 33, back.as_mut_ptr(), 8) } && !unsafe { space.read(7 << 33, back.as_mut_ptr(), 8) });
        // What the processor writes all the time it still sees, and the card too: tables, and the block of the frames' data.
        let near = space.near(100_000).expect("low memory");
        // SAFETY: inside the mapping.
        unsafe { (near.cpu as *mut u32).add(5).write_volatile(77) };
        assert_eq!(gpu.read_buffer(&near.resource, 20, 4), 77u32.to_le_bytes());
        let (frames, len, read) = (3u64 << 34, 300 * GRANULE, 200 * GRANULE);
        let cpu = space.arena(frames, len, GRANULE, read).expect("the arena");
        for at in [8, read - 8, read + 8, len - 8] {
            // SAFETY: inside the block, which is mapped for good.
            unsafe {
                ((cpu + at as usize) as *mut u64).write_volatile(at ^ 0x55);
                space.written_back(cpu + at as usize, 8);
            }
            let (window, place) = space.place(frames + at).expect("a window");
            assert_eq!(gpu.read_buffer(window, place, 8), (at ^ 0x55).to_le_bytes(), "the frames' data at {at:#x}");
        }
        assert_eq!(space.bytes_on_card(), space.counts.heaps.load(Relaxed) - len - space.counts.beside.load(Relaxed));
        println!("{}", space.line());
    }

    #[test]
    fn with_resizable_bar_the_frames_data_stays_as_it_was() {
        for said in [None, Some("1"), Some("0"), Some("off")] {
            assert!(!frames_on_card(false, said), "{said:?}");
        }
        assert!([None, Some("1"), Some("")].iter().all(|said| frames_on_card(true, *said)));
        assert!([Some("0"), Some(" off ")].iter().all(|said| !frames_on_card(true, *said)));
    }

    /// Its memory goes with it: who still has the mapper then sends no copy there. (The card would write to what is another's by now.)
    #[test]
    fn nothing_is_copied_to_a_space_that_is_gone() {
        // (Alone: whoever runs a list sends what every space of the card has to send, and the second would go before the space does.)
        let Some(gpu) = Gpu::alone() else { return };
        let mut space = Space::by_copies(&gpu.device).expect("the space");
        space.frames_on_card = true;
        let own = space.arena(3 << 34, 4 * GRANULE, GRANULE, GRANULE).expect("the arena") + GRANULE as usize;
        let (mapper, sent) = (space.mapper.clone(), |m: &Mapper| m.copies_sent());
        // SAFETY: inside the block, which is mapped for as long as the space is there.
        assert!(unsafe { space.written_back(own, 64) });
        let first = sent(&mapper);
        assert!(first != 0, "it goes");
        // SAFETY: as above.
        assert!(unsafe { space.written_back(own, 64) });
        drop(space);
        mapper.before(&gpu.queue).expect("nothing to wait for");
        assert_eq!(sent(&mapper), first, "and this does not");
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// There the card can have the frames' data in memory of its own: it sees all of it that the engine said it is done with, and nothing else.
    #[test]
    fn without_resizable_bar_the_frames_data_goes_to_the_cards_own_memory() {
        let Some(gpu) = Gpu::get() else { return };
        const READ: u64 = 100 * GRANULE;
        const LEN: u64 = 300 * GRANULE;
        // (The second lies over the border of two windows.)
        for frames in [3u64 << 34, 0x2b_0000_0000 - 200 * GRANULE] {
            let mut space = Space::by_copies(&gpu.device).expect("the space");
            space.frames_on_card = true;
            let cpu = space.arena(frames, LEN, GRANULE, READ).expect("the arena");
            let own = cpu + READ as usize;
            // SAFETY: inside the block, which is mapped for good; nobody else is there.
            let mine = unsafe { std::slice::from_raw_parts_mut(own as *mut u8, (LEN - READ) as usize) };
            let seen = || {
                let (window, at) = space.place(frames + READ).expect("a window");
                gpu.read_buffer(window, at, LEN - READ)
            };
            let sent = || space.mapper.line();
            assert!(seen().iter().all(|b| *b == 0), "nought at the beginning");
            let mut must = vec![0u8; mine.len()];
            for turn in 0..3usize {
                mine.copy_from_slice(&bytes_of(turn, mine.len() as u32));
                // Something small, over the edge of two units, one byte, and a large stretch: each alone with the next list.
                for (off, n) in [(1000, 92), (64 * 77 - 3, 9), (mine.len() - 1, 1), (3_000_000, 2_000_001)] {
                    // SAFETY: as above.
                    unsafe { if n < 100 { assert!(space.written_back(own + off, n)) } else { space.written_back_whole(own + off, n) } };
                    must[off..off + n].copy_from_slice(&mine[off..off + n]);
                    let card = seen();
                    let other: Vec<usize> = (0..must.len()).filter(|&i| card[i] != must[i]).collect();
                    // (What the copy beside the card has there, and whether more of it is what nobody wrote.)
                    let found = || {
                        let (beside, first) = (space.cached().expect("the copy").beside(), other[0]);
                        let strange: Vec<usize> = (0..must.len()).filter(|&i| beside[i] != must[i]).collect();
                        let part = |all: &[u8]| all[first..(first + 48).min(all.len())].iter().map(|b| format!("{b:02x}")).collect::<String>();
                        let (at, whole) = (strange.first(), strange.len());
                        format!("the card has {}, the copy beside it {}, which is strange in {whole} places from {at:?} to {:?}", part(&card), part(&beside), strange.last())
                    };
                    assert!(
                        other.is_empty(),
                        "turn {turn}, {n} bytes at {off}: the card read something else in {} places, {:?} to {:?}; {}; now {}; {}",
                        other.len(),
                        other.first(),
                        other.last(),
                        found(),
                        if seen() == must { "right" } else { "still" },
                        sent()
                    );
                }
                // What the card wrote there meanwhile is overwritten too, though the engine says the same again.
                let (window, at) = space.place(frames + READ).expect("a window");
                gpu.run(|l| {
                    // SAFETY: inside the block, which the card's memory lies behind for good.
                    unsafe { l.WriteBufferImmediate(1, &D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: window.GetGPUVirtualAddress() + at + 4_000_000, Value: 0xdead_beef }, None) };
                });
                assert_eq!(gpu.read_buffer(window, at + 4_000_000, 4), 0xdead_beefu32.to_le_bytes());
                // SAFETY: as above.
                unsafe { space.written_back_whole(own + 3_000_000, 2_000_001) };
                assert!(seen() == must, "turn {turn}: what the card wrote is still there");
            }
            // SAFETY: as above.
            unsafe { space.written_back_lasting(own, mine.len()) };
            assert!(seen() == *mine, "all of it");
            // A word that the processor says behind it: it is on its way before any list is submitted.
            mine[500] ^= 1;
            let before = sent();
            // SAFETY: as above, and a plain creation.
            let word: ID3D12Fence = unsafe {
                assert!(space.written_back(own + 500, 1));
                gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence")
            };
            let _ = space.mapper.says(&word, 1);
            assert!(sent() != before, "{before}");
            assert!(seen() == *mine);
            // What the processor only writes lies where it did, and is seen at once.
            // SAFETY: as above.
            unsafe { ((cpu + 64) as *mut u32).write_volatile(77) };
            let (window, at) = space.place(frames + 64).expect("a window");
            assert_eq!(gpu.read_buffer(window, at, 4), 77u32.to_le_bytes());
            assert_eq!(space.bytes_on_card(), LEN - READ);
            println!("{}", sent());
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// And there the pages of its beginning can lie in the card's memory too: the card sees what contexts filled of them, and nothing else.
    #[test]
    fn without_resizable_bar_filled_pages_go_to_the_cards_own_memory() {
        let Some(gpu) = Gpu::get() else { return };
        const NAMED: u64 = 40 * GRANULE;
        const READ: u64 = 100 * GRANULE;
        const LEN: u64 = 160 * GRANULE;
        // (The second lies over the border of two windows, within the pages.)
        for frames in [3u64 << 34, 0x2b_0000_0000 - 20 * GRANULE] {
            let books = ours::tests::own_books();
            let mut space = Space::by_copies(&gpu.device).expect("the space");
            (space.frames_on_card, space.pages_on_card) = (true, true);
            let cpu = space.arena(frames, LEN, NAMED, READ).expect("the arena");
            assert_eq!((books.of(Kind::Frames), books.of(Kind::Heaps)), ([2, LEN - READ + NAMED, 0], [0; 3]), "its pages and what lies behind them");
            assert_eq!(books.of(Kind::Written)[1], LEN + (LEN - READ), "all of it lies beside the card too, and what lies behind the pages has a copy there");
            // SAFETY: inside the block, which is mapped for good; nobody else is there.
            let mine = unsafe { std::slice::from_raw_parts_mut(cpu as *mut u8, READ as usize) };
            let seen = |from: u64, len: u64| {
                let (window, at) = space.place(frames + from).expect("a window");
                gpu.read_buffer(window, at, len)
            };
            mine.copy_from_slice(&bytes_of(5, READ as u32));
            // Behind the pages the card sees at once what is written; of the pages nothing yet.
            assert!(seen(NAMED, READ - NAMED) == mine[NAMED as usize..], "behind the pages");
            assert!(seen(0, NAMED).iter().all(|b| *b == 0), "nobody said that a page is filled");
            let mut must = vec![0u8; NAMED as usize];
            for (off, n) in [(64 * 9, 640), (20 * GRANULE as usize - 128, 256), (NAMED as usize - 64, 64)] {
                space.page_filled(cpu + off, n);
                must[off..off + n].copy_from_slice(&mine[off..off + n]);
                assert!(seen(0, NAMED) == must, "{n} bytes at {off}: the card read something else");
            }
            // What is no page is nobody's.
            space.page_filled(cpu + NAMED as usize, 64);
            space.page_filled(cpu - 64, 64);
            space.page_filled(cpu, NAMED as usize + 5000);
            assert!(seen(0, NAMED) == mine[..NAMED as usize], "all of them");
            // The part that the processor reads too goes as it did.
            // SAFETY: as above.
            unsafe {
                ((cpu + READ as usize + 64) as *mut u32).write_volatile(77);
                assert!(space.written_back(cpu + READ as usize + 64, 4));
            }
            assert_eq!(seen(READ + 64, 4), 77u32.to_le_bytes());
            assert_eq!(space.bytes_on_card(), LEN - READ + NAMED);
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// The engine closes a list in the middle of a pass and goes on in the tables the pass has already.
    #[test]
    fn without_resizable_bar_the_card_sees_what_a_pass_writes_into_its_tables_behind_a_close() {
        use super::super::filled::{Filled, again};
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};
        const PAGE: usize = 128 << 10;
        const NAMED: u64 = 4 * GRANULE;
        const READ: u64 = 8 * GRANULE;
        const LEN: u64 = 12 * GRANULE;
        let Some(gpu) = Gpu::get() else {
            println!("skipped: no card (LEONIDA_NATIVE_TEST_CARD=1)");
            return;
        };
        // SAFETY: plain questions.
        let card = unsafe { CreateDXGIFactory1::<IDXGIFactory4>().and_then(|f| f.EnumAdapterByLuid::<IDXGIAdapter1>(gpu.device.GetAdapterLuid())).and_then(|card| card.GetDesc1()) };
        println!("the card: {}", String::from_utf16_lossy(&card.expect("the card").Description).trim_end_matches('\0'));
        let mut space = Space::by_copies(&gpu.device).expect("the space");
        (space.frames_on_card, space.pages_on_card) = (true, true);
        let frames = 3u64 << 34;
        let cpu = space.arena(frames, LEN, NAMED, READ).expect("the arena");
        // SAFETY: inside the block, which is mapped for good; nobody else is there.
        let write = |at: usize, what: u8, n: usize| unsafe { std::ptr::write_bytes(at as *mut u8, what, n) };
        let seen = |at: usize, n: u64| {
            let (window, place) = space.place(frames + (at - cpu) as u64).expect("a window");
            gpu.read_buffer(window, place, n)
        };
        let mut filled = Filled::default();
        filled.page(0, cpu, PAGE);
        // The three tables, taken from the page's end downwards; the pass fills the beginning of each.
        let tables = [cpu + PAGE - 0x6000, cpu + PAGE - 0xa000, cpu + PAGE - 0x1_6000];
        tables.iter().for_each(|&at| write(at, 1, 0x100));
        let mut had = [0; 3];
        let mut close = |place: usize, now: [usize; 3]| {
            filled.ends(place).chain(again(std::mem::replace(&mut had, now), now)).for_each(|(at, n)| space.page_filled(at, n));
        };
        close(tables[2], tables);
        assert!(tables.iter().all(|&at| seen(at, 0x100) == [1; 0x100]), "what it wrote before the close");
        // It goes on behind that, in another list, and closes that in its middle too.
        tables.iter().for_each(|&at| write(at + 0x100, 2, 0x100));
        close(tables[2], tables);
        assert_eq!(tables.map(|at| seen(at + 0x100, 0x100) == [2; 0x100]), [true; 3], "what it wrote behind the first close");
        // The pass is over: it gives them back before its last list is closed.
        tables.iter().for_each(|&at| write(at + 0x200, 3, 0x100));
        close(tables[2], [0; 3]);
        assert_eq!(tables.map(|at| seen(at + 0x200, 0x100) == [3; 0x100]), [true; 3], "what it wrote behind the last close but one");
        // Words that are no tables' addresses: nothing is read through them, and nothing on the card changes.
        let before = seen(cpu, LEN);
        for wild in [5, cpu - 0x4000, cpu + NAMED as usize, cpu + LEN as usize + 64, usize::MAX - 0x100] {
            write(cpu, 9, 64);
            close(tables[2], [wild; 3]);
            close(tables[2], [0; 3]);
            assert!(seen(cpu, LEN) == before, "{wild:#x} is taken for a table's address");
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn memory_goes_with_the_last_buffer_and_serves_the_next() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let (a, b) = (3u64 << 30, 40u64 << 30);
        // Two buffers share a granule; the first one's end leaves it to the other.
        space.hold(a, 3 * GRANULE + 100).expect("held");
        space.hold(a + 3 * GRANULE + 256, 1000).expect("held");
        space.let_go(a, 3 * GRANULE + 100);
        for _ in 0..FRAMES {
            assert!(space.backed(a, 4), "lists in flight still read it");
            space.frame();
        }
        assert!(!space.backed(a, 4) && !space.backed(a + 2 * GRANULE, 4) && space.backed(a + 3 * GRANULE, 1256));
        // Held again before it left: it stays.
        space.let_go(a + 3 * GRANULE + 256, 1000);
        space.hold(a + 3 * GRANULE, 8).expect("held");
        (0..2 * FRAMES).for_each(|_| space.frame());
        assert!(space.backed(a + 3 * GRANULE, 8));
        // What was given back serves another address, and the first one gets other memory when it is used again.
        let all: Vec<Vec<u8>> = (0..2).map(|n| bytes_of(n + 40, 3 * GRANULE as u32)).collect();
        for (&address, bytes) in [b, a].iter().zip(&all) {
            // SAFETY: our own vector.
            unsafe { space.write(address, bytes.as_ptr(), bytes.len() as u64) }.expect("written");
        }
        for (&address, bytes) in [b, a].iter().zip(&all) {
            let (window, at) = space.place(address).expect("a window");
            assert!(gpu.read_buffer(window, at, bytes.len() as u64) == *bytes, "at {address:#x}");
        }
        assert_eq!((space.counts.heaps.load(Relaxed), space.counts.given_back.load(Relaxed)), (HEAP, 3 * GRANULE));
        println!("{}", space.line());
    }

    /// Times for people: what the card takes to read, all over 768 MiB, out of heaps of several sizes.
    #[test]
    #[ignore = "a measurement"]
    fn what_heaps_of_a_size_cost_the_card() {
        const ALL: u64 = 768 << 20;
        let source = "ByteAddressBuffer from : register(t0); RWByteAddressBuffer to : register(u0);
            [RootSignature(\"SRV(t0), UAV(u0)\")] [numthreads(64, 1, 1)] void main(uint3 at : SV_DispatchThreadID) {
                uint n = at.x * 2654435761u + 1u, sum = 0u;
                for (uint i = 0u; i < 256u; i++) { n = n * 1664525u + 1013904223u; sum += from.Load((((n >> 4) ^ (sum & 1u)) % (768u << 18)) * 4u); }
                to.InterlockedAdd(0u, sum);
            }";
        let (Some(gpu), Some(code)) = (Gpu::get(), super::super::pipelines::tests::compiled("cs_6_6", source)) else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let to = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        // SAFETY: plain creations; every list runs to its end before what it uses goes.
        unsafe {
            let signature: ID3D12RootSignature = gpu.device.CreateRootSignature(0, &code).unwrap();
            let shader = D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() };
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC { pRootSignature: std::mem::transmute_copy(&signature), CS: shader, ..Default::default() };
            let pipeline: ID3D12PipelineState = gpu.device.CreateComputePipelineState(&desc).unwrap();
            for (kind, properties) in [("the processor writes in place", UPLOAD), ("the card's alone", UNSEEN), ("beside the card", SPILL)] {
                for mib in [4u64, 1, 2, 2, 1, 4] {
                    let bytes = mib << 20;
                    let mut buffer: Option<ID3D12Resource> = None;
                    gpu.device.CreateReservedResource(&buffer_desc(ALL, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS), D3D12_RESOURCE_STATE_COMMON, None, &mut buffer).unwrap();
                    let buffer = buffer.unwrap();
                    let heaps: Vec<Heap> = (0..ALL / bytes).map(|_| space.heap_of(bytes, properties, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED).expect("a heap")).collect();
                    let tiles = (bytes / GRANULE) as u32;
                    for (n, heap) in heaps.iter().enumerate() {
                        space.mapper.map(&buffer, Some(&heap.heap), &[Row { to: n as u32 * tiles, from: 0, tiles }]);
                    }
                    space.mapper.tell().expect("told");
                    crate::render::mapper::tests::before(&gpu.device, &gpu.queue);
                    let round = || {
                        let began = std::time::Instant::now();
                        gpu.run(|l| {
                            l.SetComputeRootSignature(&signature);
                            l.SetPipelineState(&pipeline);
                            l.SetComputeRootShaderResourceView(0, buffer.GetGPUVirtualAddress());
                            l.SetComputeRootUnorderedAccessView(1, to.GetGPUVirtualAddress());
                            l.Dispatch(2048, 1, 1);
                        });
                        began.elapsed().as_secs_f64() * 1e3
                    };
                    let mut all: Vec<f64> = (0..9).map(|_| round()).collect();
                    all.sort_by(f64::total_cmp);
                    println!("{kind}: {:4} heaps of {mib} MiB: {:7.2} ms, {:7.2} at the least", heaps.len(), all[4], all[0]);
                }
            }
        }
    }

    /// Times for people: what heaps of several sizes cost.
    #[test]
    #[ignore = "a measurement"]
    fn what_a_heap_costs() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let window = space.window(9).expect("a window").resource.clone();
        for mib in [1u64, 2, 4, 8, 16, 64] {
            let (bytes, count) = (mib << 20, (512 / mib).min(128));
            let began = std::time::Instant::now();
            let heaps: Vec<Heap> = (0..count).map(|_| space.heap_of(bytes, UPLOAD, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED).expect("a heap")).collect();
            let made = began.elapsed();
            let mut b = space.lock();
            let first = b.heaps.len() as u32;
            b.heaps.extend(heaps.into_iter().map(Tiles::whole));
            let tiles = (bytes / GRANULE) as u32;
            let began = std::time::Instant::now();
            for n in 0..count as u32 {
                space.map(&mut b, vec![Run { window: 9, earlier: 0, to: 0, heap: first + n, from: 0, tiles: tiles.min(16) }]).expect("mapped");
                space.mapper.tell().expect("told");
            }
            let mapped = began.elapsed();
            crate::render::mapper::tests::before(&gpu.device, &gpu.queue);
            gpu.run(|_| {});
            let gone: Vec<Tiles> = b.heaps.split_off(first as usize);
            drop(b);
            let began = std::time::Instant::now();
            drop(gone);
            let each = |d: std::time::Duration| d.as_secs_f64() * 1e6 / count as f64;
            println!("{mib:3} MiB, {count:3} of them: made in {:6.0} us, mapped in {:5.0} us, gone in {:5.0} us each", each(made), each(mapped), each(began.elapsed()));
        }
        // Scattered tiles one by one, and all at once.
        {
            let heap = space.heap_of(HEAP, UPLOAD, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED).expect("a heap");
            let rows: Vec<Row> = (0..32).map(|n| Row { to: 2 * n, from: 2 * n, tiles: 1 }).collect();
            let took = |rows: &[Row]| {
                let began = std::time::Instant::now();
                for _ in 0..100 {
                    space.mapper.map(&window, Some(&heap.heap), rows);
                    space.mapper.tell().expect("told");
                }
                began.elapsed().as_secs_f64() * 1e4
            };
            println!("a mapping's call with its signal {:.1} us, with 32 rows {:.1} us", took(&rows[..1]), took(&rows));
            space.mapper.settle();
        }
        drop(window);
        // Memory only the card sees, alone and with textures.
        for mib in [1u64, 2, 8, 64] {
            let count = (512 / mib).min(64);
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: mib << 20,
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS | D3D12_HEAP_FLAG_CREATE_NOT_ZEROED,
                ..Default::default()
            };
            let began = std::time::Instant::now();
            let all: Vec<ID3D12Heap> = (0..count)
                .map(|_| {
                    let mut h = None;
                    // SAFETY: a plain creation.
                    unsafe { gpu.device.CreateHeap(&desc, &mut h) }.unwrap();
                    h.unwrap()
                })
                .collect();
            let made = began.elapsed();
            let began = std::time::Instant::now();
            drop(all);
            let each = |d: std::time::Duration| d.as_secs_f64() * 1e6 / count as f64;
            println!("{mib:3} MiB of the card's alone: made in {:6.0} us, gone in {:5.0} us each", each(made), each(began.elapsed()));
        }
        for (name, side, format, flags) in [("1024 depth", 1024u32, 53u32, 2u32), ("2048 colour", 2048, 10, 1), ("2048 for shaders", 2048, 10, 4), ("256 for shaders", 256, 28, 4)] {
            let textures = super::super::textures::Textures::new(&gpu.device).unwrap();
            let shape = [3, 0, 0, 0, side, 0, side, 1 | 1 << 16, format, 1, 0, 0, flags, 0u32];
            let began = std::time::Instant::now();
            (0..32).for_each(|n| drop(textures.of(0x1000 * (n + 1), &shape).expect("a texture")));
            println!("{name}: {:.0} us each; {}", began.elapsed().as_secs_f64() * 1e6 / 32.0, textures.line().chars().take(40).collect::<String>());
        }
    }

    #[test]
    fn the_reserve_is_in_the_holes_while_the_card_is_short() {
        for bytes in [1u64 << 20, 2 << 20, HEAP] {
            let tiles = (bytes / GRANULE) as usize;
            let enough = LOW_SHORT + LOW_SHORT / 4;
            assert!(stays_empty(false, false, LOW, SPARE, 1 << 20, tiles) && !stays_empty(false, false, LOW, SPARE + bytes, 0, tiles), "with room as ever");
            assert!(stays_empty(false, false, 2 * LOW, 2 * SPARE, 0, tiles) && !stays_empty(false, false, 2 * LOW, 2 * SPARE + bytes, 0, tiles), "more where frames take more");
            for short in [false, true] {
                assert!(!stays_empty(short, true, LOW_SHORT, bytes, enough + tiles, tiles), "the holes are enough: even the last one goes");
                assert!(stays_empty(short, true, LOW_SHORT, 1 << 40, enough + tiles - 1, tiles), "or it would be made again");
            }
            let as_low = LOW as u64 * GRANULE;
            assert!(stays_empty(true, false, LOW, as_low, 1 << 20, tiles) && !stays_empty(true, false, LOW, as_low + bytes, 0, tiles), "switched off");
        }
        assert_eq!([None, Some(" 2 "), Some("1"), Some("4"), Some("3"), Some("x")].map(heap_said), [HEAP, 2 << 20, 1 << 20, 4 << 20, HEAP, HEAP]);
    }

    #[test]
    fn only_a_small_card_that_is_short_has_buffers_beside_it() {
        const GIB: u64 = 1 << 30;
        for room in [None, Some(8 * GIB + 1), Some(24 * GIB)] {
            assert!(!spills(true, room, true, 9 * GIB), "{room:?}");
        }
        let small = Some(7 * GIB);
        assert!(spills(true, small, false, 0) && !spills(false, small, false, 9 * GIB));
        assert!(!spills(false, small, true, BUFFERS_WITH_RR - 1) && spills(false, small, true, BUFFERS_WITH_RR));
    }

    /// Heaps of other sizes and beside the card deal out what they have, hold what is written, and are counted for what they are.
    #[test]
    fn heaps_beside_the_card_hold_what_the_card_has_no_room_for() {
        let Some(gpu) = Gpu::get() else { return };
        let books = ours::tests::own_books();
        // Where the processor does not reach the card's memory, what it writes in place lies beside the card. (Not on a Mac: its processor does, and behind a
        // space of this kind D3DMetal comes to the end of no list that reads another one's memory.)
        if !crate::panels::on_mac() {
            let copies = Space::by_copies(&gpu.device).expect("the space");
            let its = copies.heap(3 << 20).expect("a heap");
            assert_eq!((books.of(Kind::Written), copies.counts.beside.load(Relaxed)), ([1, 3 << 20, 0], 3 << 20));
            drop((its, copies));
            assert_eq!(books.of(Kind::Written), [0; 3]);
        }
        let space = Space::new(&gpu.device).expect("the space");
        if space.copies {
            return;
        }
        let small = 1u64 << 20;
        let before = space.counts.heaps.load(Relaxed);
        // (On a Mac each mapper has a tile of noughts.)
        let [tiles, noughts, _] = books.of(Kind::Heaps);
        assert_eq!(tiles != 0, crate::panels::on_mac());
        // (One lock for both: two in one line would wait for each other.)
        let left = || {
            let b = space.lock();
            [b.free.len(), b.beside.len()]
        };
        {
            let mut b = space.lock();
            for (bytes, properties) in [(small, UPLOAD), (HEAP, UPLOAD), (small, SPILL)] {
                let heap = space.heap_of(bytes, properties, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED).expect("a heap");
                assert_eq!(heap.spill, properties == SPILL);
                Space::deal(&mut b, heap);
            }
            space.counts.spilled.fetch_add(small, Relaxed);
            assert_eq!((books.of(Kind::Buffers), books.of(Kind::Heaps), books.of(Kind::Written)), ([1, small, 0], [tiles + 2, noughts + HEAP + small, 0], [0; 3]));
            drop(b);
            assert_eq!(space.free_on_card(), HEAP + small, "without what lies beside it");
            let b = space.lock();
            assert_eq!([b.free.len() as u64, b.beside.len() as u64], [(HEAP + small) / GRANULE, small / GRANULE]);
        }
        // What is asked for takes the card's, and never those beside it while the card has room.
        let (at, len) = (3u64 << 30, (HEAP + small) as u32);
        space.hold(at, len.into()).expect("held");
        assert_eq!(left(), [0, (small / GRANULE) as usize]);
        // The card is taken to be short: the next lies beside it, and is read from there.
        card::TEST_SHORT.set(Some((true, 8 << 30)));
        let beyond = 9u64 << 30;
        space.hold(beyond, 3 * GRANULE).expect("held");
        card::TEST_SHORT.set(None);
        assert_eq!((space.lock().beside.len() as u64, space.counts.at_once.load(Relaxed)), (small / GRANULE - 3, 0));
        for (at, len) in [(at, len), (beyond, 3 * GRANULE as u32)] {
            let bytes = bytes_of(at as usize >> 28, len);
            // SAFETY: our own vector.
            unsafe { space.write(at, bytes.as_ptr(), len.into()) }.expect("written");
            let (window, from) = space.place(at).expect("a window");
            assert!(gpu.read_buffer(window, from, len.into()) == bytes, "{at:#x}");
        }
        // It goes back among its own, and the heap is counted out as what it was.
        space.let_go(beyond, 3 * GRANULE);
        (0..FRAMES).for_each(|_| space.frame());
        assert_eq!(left(), [0, (small / GRANULE) as usize]);
        let gone = space.nothing_leads_to(&mut space.lock(), 2).expect("the one beside the card");
        assert!(gone.spill && space.lock().beside.is_empty());
        space.let_heaps_go(vec![gone]);
        assert_eq!(books.of(Kind::Buffers), [0; 3]);
        assert_eq!([space.counts.spilled.load(Relaxed), space.counts.heaps.load(Relaxed) - before], [0, HEAP + small]);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn only_the_last_empty_entry_can_retire_a_heap() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let mut b = space.lock();
        for _ in 0..SPARE / HEAP + 2 {
            Space::deal(&mut b, space.heap(HEAP).expect("a heap"));
        }
        // Heap zero ran empty twice. Its first entry must yield to heaps one and two.
        for n in (0..(SPARE / HEAP) as u32 + 2).chain([0]) {
            let entry = b.heaps[n as usize].emptied(0, n);
            b.empty.push_back(entry);
        }
        space.heaps_go(&mut b, KEPT);
        assert_eq!(b.vacant.iter().copied().collect::<Vec<_>>(), [1, 2]);
        assert_eq!(b.gone.len(), 2);
        assert_eq!(b.empty.len() as u64, SPARE / HEAP);
        assert_eq!(b.empty.back().unwrap().1, 0);
        // Spare entries are counted again. A reused heap number starts with no entries.
        Space::deal(&mut b, space.heap(HEAP).expect("a replacement"));
        assert_eq!(b.heaps[1].queued, 0);
        space.heaps_go(&mut b, 2 * KEPT);
        assert!(b.heaps[3].heap.is_none());
        assert_eq!(b.gone.len(), 3);
        assert_eq!(b.empty.len() as u64, SPARE / HEAP - 1);
        assert!(b.empty.iter().all(|&(_, n, _)| b.heaps[n as usize].queued == 1));
    }

    #[test]
    fn heaps_with_nothing_in_them_go_back_and_nothing_leads_to_them() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        // So many stay in any case: they are used by something, and let go at the end only.
        let spare = 60u64 << 30;
        space.hold(spare, SPARE).expect("held");
        let there = || (space.counts.heaps.load(Relaxed) / HEAP - SPARE / HEAP, space.counts.heaps_gone.load(Relaxed));
        let frames = |n: u64| (0..n).for_each(|_| space.frame());
        let put = |address: u64, seed: usize, len: u32| {
            space.hold(address, len.into()).expect("held");
            let bytes = bytes_of(seed, len);
            // SAFETY: our own vector.
            unsafe { space.write(address, bytes.as_ptr(), len.into()) }.expect("written");
            bytes
        };
        let seen = |address: u64, len: u64| {
            let (window, at) = space.place(address).expect("a window");
            gpu.read_buffer(window, at, len)
        };
        // The first fills a heap. The second lies in two others, over a seam between two windows, and has a second address and one for texels
        // of twelve bytes.
        let (a, b, c) = (3u64 << 30, (40u64 << 30) - (1 << 20), 50u64 << 30);
        put(a, 1, HEAP as u32);
        let of_b = put(b, 2, (HEAP + 4 * GRANULE) as u32);
        let before = b / STEP * STEP + STEP;
        assert_eq!(before, 40 << 30);
        let short = space.short(b, 64).expect("a second address");
        assert!(seen(short, 64) == of_b[..64]);
        let (twelve, at, _) = (0..3).filter_map(|n| space.on_twelve(b + 4 * n, 24)).find(|(w, ..)| w.as_raw() != space.place(b).unwrap().0.as_raw()).expect("another window");
        assert_eq!(at % 12, 0);
        assert_eq!(there(), (3, 0));
        // Both go. The third lies in the first heap then, and takes the second address the second one had. (The spare ones are empty as well: of
        // all with nothing in them so many stay.)
        space.let_go(a, HEAP);
        space.let_go(b, HEAP + 4 * GRANULE);
        frames(FRAMES);
        let of_c = put(c, 3, 100);
        assert_eq!(space.short(c, 64), Some(short), "a second address is used again");
        assert!(seen(short, 64) == of_c[..64]);
        assert!(seen(b + GRANULE, 64) == of_b[GRANULE as usize..][..64], "nobody reads there, but it is still to be seen");
        space.let_go(spare, SPARE);
        frames(FRAMES + KEPT - 1);
        assert_eq!(there(), (3, 0));
        frames(FRAMES + 1);
        // (When the queue has come by: it is told of what was mapped when lists are submitted.)
        assert_eq!(there(), (3, 0));
        gpu.run(|_| {});
        frames(1);
        assert_eq!(there(), (1, 2), "two of the fourteen empty ones went");
        for from in [b + GRANULE, before + GRANULE] {
            assert_eq!(seen(from, 64), vec![0; 64], "nothing is behind {from:#x}");
        }
        assert_eq!(gpu.read_buffer(twelve, at, 24), vec![0; 24]);
        assert!(seen(short, 64) == of_c[..64] && seen(c, 100) == of_c, "what leads elsewhere by now stays");
        // Used again, they have memory again, and a new heap has the number of one that went.
        let more = 2 + SPARE / HEAP;
        let of_b = put(b, 4, (more * HEAP) as u32);
        assert!(seen(b, 3 * HEAP / 2) == of_b[..(3 * HEAP / 2) as usize]);
        assert!(seen(before, 1 << 20) == of_b[1 << 20..2 << 20]);
        assert!(seen(b + (more - 1) * HEAP, 64) == of_b[((more - 1) * HEAP) as usize..][..64]);
        assert!(seen(short, 64) == of_c[..64]);
        assert_eq!((there(), space.lock().heaps.len()), ((3, 2), (SPARE / HEAP) as usize + 3));
        println!("{}", space.line());
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn heaps_are_made_ahead_and_let_go_by_another_thread() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        space.worker.store(true, Release);
        let c = &space.counts;
        let now = || [&c.ahead, &c.at_once, &c.heaps_gone].map(|n| n.load(Relaxed));
        // (The rounds of that thread, one by one.)
        let work = || while space.round(false).expect("a round") {};
        work();
        let low = (LOW as u64 * GRANULE).div_ceil(HEAP);
        assert_eq!(now(), [low, 0, 0]);
        // Whoever takes no more than is there makes nothing; what was taken is made up for. Who takes more makes the rest themselves.
        let a = 3u64 << 30;
        space.hold(a, low * HEAP).expect("held");
        assert_eq!(now(), [low, 0, 0]);
        work();
        assert_eq!(now(), [2 * low, 0, 0]);
        space.hold(a + (1 << 30), (low + 1) * HEAP).expect("held");
        assert_eq!(now(), [2 * low, 1, 0]);
        // Everything goes, in time; the frames only say so, and the thread does it.
        space.let_go(a, low * HEAP);
        space.let_go(a + (1 << 30), (low + 1) * HEAP);
        (0..FRAMES + KEPT).for_each(|_| space.frame());
        gpu.run(|_| {});
        std::thread::sleep(std::time::Duration::from_millis(50));
        space.frame();
        assert_eq!(now(), [2 * low, 1, 0]);
        work();
        assert_eq!(now(), [2 * low, 1, 2 * low + 1 - SPARE / HEAP]);
        assert_eq!(c.heaps.load(Relaxed), SPARE);
        println!("{}", space.line());
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }

    /// Pages that come and go are shown under numbers behind the blocks' (`lent`): whoever looks for a block of theirs finds none, and does not look past the last.
    #[test]
    fn pages_that_come_and_go_are_in_no_block() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let at = 5u64 << 30;
        let g = at / GRANULE;
        space.part_of(g / PER).shown_at[(g % PER) as usize].store((SHOWS as u16 + 7) | LOOSE, Release);
        assert_eq!(space.block_at(at), None);
        assert_eq!(space.with_what_it_touches(at + 16, at + 100), (at + 16, at + 100, None));
        space.part_of(g / PER).shown_at[(g % PER) as usize].store(0, Release);
    }

    #[test]
    fn the_most_a_frame_took_is_known_for_a_while() {
        let mut t = Taken::default();
        (0..5).for_each(|_| t.one(7));
        (0..3).for_each(|_| t.one(8));
        assert_eq!(t.most(), 5);
        // For as many frames as count together at least, whenever it was in them, and gone after twice as many.
        t.one(TOGETHER - 1);
        t.comes_to(2 * TOGETHER - 1);
        assert_eq!(t.most(), 5);
        t.one(2 * TOGETHER - 1);
        t.comes_to(2 * TOGETHER);
        assert_eq!(t.most(), 1);
        t.comes_to(5 * TOGETHER);
        assert_eq!(t.most(), 0);
        // (A frame's number is told late, never early: one that comes behind the next one's counts there.)
        t.one(5 * TOGETHER);
        t.one(5 * TOGETHER - 1);
        assert_eq!(t.most(), 1);
        let [short, small, large] = FOLLOWS_TO;
        assert_eq!([0, LOW, 1 << 20].map(|most| reserve_for(most, LOW, false, false)), [LOW, LOW + LOW / 4, large]);
        assert_eq!([0, LOW_SHORT, 1 << 20].map(|most| reserve_for(most, LOW_SHORT, true, false)), [LOW_SHORT, LOW_SHORT + LOW_SHORT / 4, small]);
        assert_eq!([(0, LOW_SHORT, true), (1 << 20, LOW_SHORT, true), (1 << 20, LOW, false)].map(|(most, least, is_small)| reserve_for(most, least, is_small, true)), [LOW_SHORT, short, short]);
        assert!(short >= LOW, "never less than without this");
    }

    /// What one frame took is there for the next that takes as much: nobody makes heaps in the middle of it.
    #[test]
    fn the_reserve_follows_what_a_frame_took() {
        let Some(gpu) = Gpu::get() else { return };
        for follows in [false, true] {
            let mut space = Space::new(&gpu.device).expect("the space");
            space.follows = follows;
            space.worker.store(true, Release);
            let at_once = || space.counts.at_once.load(Relaxed);
            let work = || while space.round(false).expect("a round") {};
            work();
            // (More than there is, and room for it in the reserve at its largest.)
            let takes = 2 * LOW as u64 * GRANULE;
            space.hold(3 << 30, takes).expect("held");
            let first = at_once();
            assert_eq!(first, takes.div_ceil(HEAP) - (LOW as u64 * GRANULE).div_ceil(HEAP));
            space.frame();
            work();
            space.hold(4 << 30, takes).expect("held");
            assert_eq!(at_once() - first, if follows { 0 } else { first }, "{follows}");
            // Once no frame takes that much any more it goes back to what it was.
            space.frame();
            (0..2 * TOGETHER).for_each(|_| space.frame());
            assert_eq!(space.reserve(&space.lock()), low());
        }
    }

    #[test]
    fn memory_in_a_row_is_found_whichever_way_addresses_go() {
        const LONG: [usize; 2] = [0x780_0000, 0x640_0000];
        // One of each in turn: rising as on Windows, falling as on Linux, and with something else in between now and then.
        let given = |falling: bool, holes: &[usize]| {
            let (mut at, mut all) = (0x7f00_0000_0000usize, [Vec::new(), Vec::new()]);
            for n in 0..6 {
                let (long, hole) = (LONG[n % 2], if holes.contains(&n) { 0x1_0000 } else { 0 });
                at = if falling { at - long - hole } else { at + hole };
                all[n % 2].push(at);
                at += if falling { 0 } else { long };
            }
            all
        };
        let found = |[a, b]: [Vec<usize>; 2]| one_after_the_other(&a, &b, LONG[0]);
        assert_eq!((found(given(false, &[])), found(given(true, &[]))), (Some((0, 0)), Some((1, 0))));
        assert_eq!((found(given(false, &[1])), found(given(true, &[2]))), (Some((1, 1)), Some((2, 1))));
        assert_eq!((found(given(false, &[1, 3, 5])), found(given(true, &[2, 4]))), (None, None));
    }

    #[test]
    fn nothing_comes_between_the_two_whose_addresses_are_kept() {
        const LONG: [usize; 2] = [88 << 20, 100 << 20];
        let state = |at: usize| {
            let mut m = MEMORY_BASIC_INFORMATION::default();
            // SAFETY: it only asks.
            assert_ne!(unsafe { VirtualQuery(Some(at as *const _), &mut m, size_of_val(&m)) }, 0);
            m.State
        };
        // SAFETY: memory of the test's, which goes back below.
        let taken = |at: usize| unsafe { VirtualAlloc(Some(at as *const _), LONG[0], MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        // (Another test's thread may take what is free: then again.)
        let (at, kept) = (0..64)
            .find_map(|_| {
                let kept = Kept::new(LONG[0], LONG[1]).expect("addresses");
                let (at, second) = (kept.at, kept.at + LONG[0]);
                assert_eq!(state(second), MEM_RESERVE);
                assert!(!ordinary_at(second, LONG[1]), "somebody else got what is kept");
                (taken(at) == at).then_some((at, kept))
            })
            .expect("the first piece is free");
        assert!(kept.taken(at));
        let second = at + LONG[0];
        assert_eq!(state(second), MEM_COMMIT);
        // SAFETY: both pieces are there, in a row.
        unsafe {
            let over = std::slice::from_raw_parts_mut((second - 8) as *mut u8, 16);
            assert!(over.iter().all(|b| *b == 0));
            over.fill(7);
            assert_eq!(*((second + LONG[1] - 1) as *const u8), 0);
            VirtualFree(at as *mut _, 0, MEM_RELEASE).expect("freed");
            VirtualFree(second as *mut _, 0, MEM_RELEASE).expect("freed");
        }
        // What came elsewhere is not taken for it.
        assert!(!Kept::new(LONG[0], LONG[1]).expect("addresses").taken(8 << 16));
    }

    #[test]
    fn the_arena_is_the_cards_memory_in_one_piece() {
        let Some(gpu) = Gpu::seen() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        // The engine's own: 216 pages of 128 KiB.
        let (address, len) = (0x2ff3_0000u64, 216u64 << 17);
        // (What is read back begins inside a tile.)
        let cpu = space.arena(address, len, 40 << 17, (100 << 17) + 5000).expect("the arena");
        println!("{}", space.line());
        let bytes = bytes_of(77, 5_000_000);
        // SAFETY: inside the arena's mapping.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (cpu + 8_000_000) as *mut u8, bytes.len()) };
        let (window, at) = space.place(address + 8_000_000).expect("a window");
        assert!(gpu.read_buffer(window, at, bytes.len() as u64) == bytes, "the card read something else");
        assert!(space.in_arena(address) && space.in_arena(address + len - 1) && !space.in_arena(address + len) && !space.in_arena(address - 1));
        assert_eq!((space.title_address(cpu as u64 + 8_000_000), space.title_address(cpu as u64 + len)), (address + 8_000_000, cpu as u64 + len));
        let inside = address + 256;
        assert_eq!(space.known_bytes(inside, 64), Some((space.va(inside), space.short(inside, 64).expect("a short address"))));
        assert_eq!(space.known_bytes(inside + 4, 64), Some((space.va(inside + 4), 0)));
        let beyond = address + 8_000_000;
        assert_eq!(space.known_bytes(beyond, 64), Some((space.va(beyond), space.short(beyond, 64).expect("a low address"))));
        assert_eq!(space.known_bytes(SHORT + 4096, 64), None);
        assert_eq!(space.known_bytes(0, 64), None);
        assert_eq!((space.title_address(address), space.pointer(address + 70_000)), (address, Some((cpu + 70_000) as *mut u8)));
        assert!(space.arena(address, len, len, len).is_err() && space.arena(address + 4, 100, 100, 100).is_err());
        // Over the seam to what the processor reads too: the card sees that part when the engine says so.
        const BEFORE: usize = 3000;
        let seam = address + (100 << 17) - BEFORE as u64;
        let own = cpu + (seam - address) as usize;
        // SAFETY: inside the arena's mapping.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), own as *mut u8, 200_000) };
        let (window, at) = space.place(seam).expect("a window");
        let seen = gpu.read_buffer(window, at, 200_000);
        assert!(seen[..BEFORE] == bytes[..BEFORE] && seen[BEFORE..].iter().all(|b| *b == 0), "the card read something else before");
        // SAFETY: as above, and nobody writes there.
        assert!(unsafe { space.written_back(own, 200_000) } && !unsafe { space.written_back(cpu, 200_000) });
        assert!(gpu.read_buffer(window, at, 200_000) == bytes[..200_000], "the card read something else over the seam");
        // What is written for the engine there is seen at once.
        // SAFETY: memory of the test's.
        unsafe { space.write(seam + 50_000, bytes[7..].as_ptr(), 70_000) }.expect("written");
        assert!(gpu.read_buffer(window, at + 50_000, 70_000) == bytes[7..70_007], "the card read something else afterwards");
        // SAFETY: as above.
        assert!(unsafe { std::slice::from_raw_parts((own + 50_000) as *const u8, 70_000) } == &bytes[7..70_007], "the processor read something else");
        assert_eq!(space.arena.get().map(|b| b.on_card), Some(100 << 17), "the two heaps do not lie in a row");
        // All of it to be read, or nothing: one kind of memory.
        for read in [0, len] {
            let space = Space::new(&gpu.device).expect("the space");
            let cpu = space.arena(address, len, 1 << 17, read).expect("the arena");
            let last = cpu + len as usize - 4;
            // SAFETY: as above.
            assert_eq!(unsafe { (last as *mut u32).write(77); space.written_back(last, 4) }, read == 0);
            let (window, at) = space.place(address + len - 4).expect("a window");
            assert_eq!((gpu.read_buffer(window, at, 4), space.arena.get().map(|b| b.on_card)), (vec![77, 0, 0, 0], Some(read)));
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// Where Windows puts the engine's block, it can lie over the beginning of a window: a PC did so at nearly every start, and there was no world.
    #[test]
    fn the_arena_may_lie_over_the_border_of_two_windows() {
        let Some(gpu) = Gpu::get() else { return };
        const PAGE: u64 = 128 << 10;
        const BORDER: u64 = 0x2b_0000_0000;
        let (address, len) = (BORDER - 20 * PAGE - GRANULE, 64 * PAGE);
        assert!(address / STEP + 1 == (address + len - 1) / STEP && BORDER % STEP == 0);
        let bytes = bytes_of(5, len as u32);
        let of = |at: u64, len: u64| &bytes[(at - address) as usize..][..len as usize];
        // The border among what the processor only writes, and among what it reads too.
        for read in [50 * PAGE, 10 * PAGE] {
            let space = Space::new(&gpu.device).expect("the space");
            let cpu = space.arena(address, len, 40 * PAGE, read).expect("the arena");
            // SAFETY: the arena's mapping, all of it; and then what the engine says it is done with.
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), cpu as *mut u8, bytes.len());
                assert!(space.written_back(cpu + read as usize, (len - read) as usize));
            }
            let seen = |at: u64, len: u64| {
                let (window, place) = space.place(at).expect("a window");
                assert!(space.room(at) >= len);
                gpu.read_buffer(window, place, len)
            };
            assert!(seen(address, len) == bytes, "all of it from the window it begins in");
            for at in [BORDER - 100, BORDER, BORDER + 70_004, address + len - 5000] {
                assert!(seen(at, 5000) == of(at, 5000), "{at:#x}");
                assert!(space.backed(at, 5000) && space.in_arena(at) && space.pointer(at) == Some((cpu + (at - address) as usize) as *mut u8));
            }
            assert_eq!(space.place(BORDER - 4).unwrap().0.as_raw() == space.place(BORDER).unwrap().0.as_raw(), space.one);
            // Constants there have their short address, on both sides.
            for at in [address + 256, BORDER - 256, BORDER, BORDER + 512] {
                let short = space.short(at, 256).expect("a second address");
                assert!(short < SHORT && seen(short, 256) == of(at, 256), "{at:#x}");
            }
            // Texels of twelve bytes over the border.
            let (window, at, _) = (0..3).filter_map(|n| space.on_twelve(BORDER - 24 + 4 * n, 48)).find(|(w, ..)| w.as_raw() != space.place(address).unwrap().0.as_raw()).expect("another window");
            let there = gpu.read_buffer(window, at, 48);
            assert!((0..3).any(|n| there == of(BORDER - 24 + 4 * n, 48)) && at % 12 == 0);
            assert!(space.arena(address, len, len, len).is_err());
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn on_a_mac_all_windows_of_a_step_are_made_at_once() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        space.back(5u64 << 30, 4096).expect("backed");
        let part = space.part(2).expect("the step");
        assert_eq!(part.earlier.each_ref().map(|w| w.get().is_some()), [crate::panels::on_mac(); 2]);
    }

    /// What the title copies into a buffer is seen at its short address, and where texels of twelve bytes are read.
    #[test]
    fn on_a_mac_what_is_copied_is_seen_at_every_address() {
        let Some(gpu) = Gpu::get() else { return };
        if !crate::panels::on_mac() {
            return;
        }
        let space = Space::new(&gpu.device).expect("the space");
        // Over the end of a granule.
        let (address, len) = ((5u64 << 30) + 0x1_f000, 0x2004u64);
        space.hold(address, len).expect("held");
        let short = space.short(address, len).expect("a short address");
        let (low, from) = space.place(short).map(|(w, at)| (w.clone(), at)).expect("a window");
        let (twelve, begins) = (0..3).filter_map(|n| space.on_twelve(address + 4 * n, len - 8).map(|(w, at, _)| (w.clone(), at, 4 * n))).find(|(.., n)| *n != 0).map(|(w, at, n)| (w, at - n)).expect("another window");
        let plain = |flags| super::super::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 0x1_0000, flags);
        let (news, back) = (plain(D3D12_RESOURCE_FLAG_NONE), plain(D3D12_RESOURCE_FLAG_NONE));
        let mut old = [0; 2];
        for value in 1..=20u32 {
            gpu.write_buffer(&news, 0, &value.to_le_bytes().repeat(len as usize / 4));
            // SAFETY: an open list, and live buffers.
            gpu.run(|l| unsafe {
                l.CopyBufferRegion(&back, 0, &low, from, len);
                l.CopyBufferRegion(&back, 0x8000, &twelve, begins, len);
                super::super::crash::all_done(l);
                let (window, at) = space.place(address).expect("a window");
                l.CopyBufferRegion(window, at, &news, 0, len);
                for (other, at, more, run) in space.elsewhere(address, len) {
                    l.CopyBufferRegion(&other, at, &news, more, run);
                }
                super::super::crash::all_done(l);
                l.CopyBufferRegion(&back, 0, &low, from, len);
                l.CopyBufferRegion(&back, 0x8000, &twelve, begins, len);
            });
            for (n, at) in [0, 0x8000].into_iter().enumerate() {
                old[n] += u32::from(gpu.read_buffer(&back, at, len).chunks(4).any(|w| w != value.to_le_bytes()));
            }
        }
        assert_eq!(old, [0, 0], "of 20 times the card read what was there before: at the short address, and as texels of twelve bytes");
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// D3DMetal has no barrier that makes what was written at one of the card's addresses seen at another of the same memory. So on a Mac the arena, where
    /// the card writes too and programs read by short addresses, has one.
    #[test]
    fn on_a_mac_the_card_reads_in_the_arena_what_it_just_wrote() {
        let Some(gpu) = Gpu::get() else { return };
        if !crate::panels::on_mac() {
            return;
        }
        let space = Space::new(&gpu.device).expect("the space");
        let (address, len) = ((5u64 << 30) + 0x930_0000, 24u64 << 20);
        space.arena(address, len, 1 << 20, 16 << 20).expect("the arena");
        const BYTES: u64 = 4096;
        let back = super::super::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 2 * BYTES, D3D12_RESOURCE_FLAG_NONE);
        // SAFETY: descriptor heaps of our own, one shader-visible and one the clear reads; the buffers live to the end.
        unsafe {
            let heap = |flags| -> ID3D12DescriptorHeap {
                gpu.device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, Flags: flags, NodeMask: 0 })
                    .expect("a heap")
            };
            let (seen, plain) = (heap(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE), heap(D3D12_DESCRIPTOR_HEAP_FLAG_NONE));
            // Among its pages, in what the processor only writes, and in what it reads too.
            for at in [address + 0x1_0100, address + (9 << 20), address + (20 << 20)] {
                let (window, place) = space.place(at).expect("a window");
                let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_TYPELESS,
                    ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_UAV { FirstElement: place / 4, NumElements: (BYTES / 4) as u32, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() },
                    },
                };
                let (handle, shown) = (plain.GetCPUDescriptorHandleForHeapStart(), seen.GetCPUDescriptorHandleForHeapStart());
                [handle, shown].into_iter().for_each(|h| gpu.device.CreateUnorderedAccessView(window, None, Some(&desc), h));
                let short = space.short(at, BYTES).expect("a short address");
                let (low, from) = space.place(short).expect("a window");
                let old = (1..=20u32)
                    .filter(|&value| {
                        gpu.run(|l| {
                            l.SetDescriptorHeaps(&[Some(seen.clone())]);
                            l.CopyBufferRegion(&back, BYTES, low, from, BYTES);
                            super::super::crash::all_done(l);
                            l.ClearUnorderedAccessViewUint(seen.GetGPUDescriptorHandleForHeapStart(), handle, window, &[value; 4], &[]);
                            super::super::crash::all_done(l);
                            l.CopyBufferRegion(&back, 0, low, from, BYTES);
                        });
                        gpu.read_buffer(&back, 0, BYTES).chunks(4).any(|w| w != value.to_le_bytes())
                    })
                    .count();
                assert_eq!(old, 0, "of 20 times the card read what was there before, at {:#x} of the arena", at - address);
            }
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn an_address_and_a_view_reach_the_same_bytes() {
        let Some(gpu) = Gpu::seen() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let gib = 1u64 << 30;
        // SAFETY: a descriptor heap of our own, one shader-visible and one the clear reads; the buffers live to the end.
        unsafe {
            let heap = |flags| -> ID3D12DescriptorHeap {
                gpu.device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 8, Flags: flags, NodeMask: 0 })
                    .expect("a heap")
            };
            let (seen, plain) = (heap(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE), heap(D3D12_DESCRIPTOR_HEAP_FLAG_NONE));
            let size = gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            for (n, address) in [3 * gib + 256, 7 * gib + 256, 8 * gib - 4096, 127 * gib].into_iter().enumerate() {
                space.back(address, 8192).expect("backed");
                let (window, at) = space.place(address).expect("a window");
                let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_TYPELESS,
                    ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_UAV {
                            FirstElement: at / 4,
                            NumElements: 2048,
                            Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                            ..Default::default()
                        },
                    },
                };
                let mut handle = plain.GetCPUDescriptorHandleForHeapStart();
                handle.ptr += n * size as usize;
                let mut shown = seen.GetCPUDescriptorHandleForHeapStart();
                shown.ptr += n * size as usize;
                gpu.device.CreateUnorderedAccessView(window, None, Some(&desc), handle);
                gpu.device.CreateUnorderedAccessView(window, None, Some(&desc), shown);
                let mut card = seen.GetGPUDescriptorHandleForHeapStart();
                card.ptr += n as u64 * u64::from(size);
                let value = 0xabcd_0000 + n as u32;
                gpu.run(|l| {
                    l.SetDescriptorHeaps(&[Some(seen.clone())]);
                    l.ClearUnorderedAccessViewUint(card, handle, window, &[value; 4], &[]);
                });
                let p = space.pointer(address).expect("memory").cast::<u32>();
                assert_eq!((p.read_volatile(), p.add(512).read_volatile()), (value, value), "a view at {address:#x}");
                gpu.run(|l| l.WriteBufferImmediate(1, &D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: space.va(address), Value: !value }, None));
                assert_eq!(p.read_volatile(), !value, "a write by address at {address:#x}");
            }
        }
    }

    /// Whatever comes first: the view, the memory, or other memory.
    #[test]
    fn texels_of_twelve_bytes_begin_on_any_four() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let gib = 1u64 << 30;
        // In the middle of a step, in its first granule, over a seam, high up: their windows begin on different remainders of 12.
        let all = [5 * gib + 0x1_2340, 6 * gib + 0x100, 8 * gib - GRANULE - 0x200, 3000 * gib + 0x77_7000];
        let len = 3 * GRANULE;
        let same = |n: usize, address: u64, bytes: &[u8]| {
            for more in [0, 4, 8] {
                let (buffer, at, room) = space.on_twelve(address + more, len - more).expect("a place");
                assert!(at % 12 == 0 && room >= len - more);
                let read = gpu.read_buffer(buffer, at, len - more);
                assert!(read == bytes[more as usize..], "buffer {n}, {more} bytes further on");
            }
        };
        for (n, &address) in all.iter().enumerate() {
            if n % 2 == 0 {
                // Looked at before it has memory: nothing, as a view of nothing shows.
                same(n, address, &vec![0; len as usize]);
            }
            space.hold(address, len).expect("held");
            let bytes = bytes_of(n + 70, len as u32);
            // SAFETY: our own vector.
            unsafe { space.write(address, bytes.as_ptr(), len) }.expect("written");
            same(n, address, &bytes);
        }
        // All of it goes, others take the tiles in another order, and the first come again.
        all.iter().for_each(|&a| space.let_go(a, len));
        (0..=FRAMES).for_each(|_| space.frame());
        space.hold(50 * gib, 5 * GRANULE).expect("held");
        for (n, &address) in all.iter().enumerate().rev() {
            assert!(!space.backed(address, 4));
            space.hold(address, len).expect("held");
            let bytes = bytes_of(n + 90, len as u32);
            // SAFETY: as above.
            unsafe { space.write(address, bytes.as_ptr(), len) }.expect("written");
            same(n, address, &bytes);
        }
        assert!(space.on_twelve(5 * gib + 2, 100).is_none() && space.on_twelve(SPAN, 12).is_none());
        assert_eq!(gpu.complaints(), Vec::<String>::new());
        println!("{}", space.line());
    }

    #[test]
    fn mapping_costs_little_and_writing_is_fast() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let t = std::time::Instant::now();
        space.back(1 << 30, 256 << 20).expect("backed");
        let backed = t.elapsed();
        let from = vec![7u8; 64 << 20];
        let t = std::time::Instant::now();
        // SAFETY: our own vector.
        unsafe { space.write((1 << 30) + 4096, from.as_ptr(), from.len() as u64) }.expect("written");
        let s = t.elapsed();
        println!("256 MiB backed in {backed:?}; 64 MiB written in {s:?} ({:.1} GB/s)", from.len() as f64 / s.as_secs_f64() / 1e9);
    }

    /// Ordinary memory behind a window, between two pieces of the card's: both sides see each other's bytes, and the processor reads it at its
    /// own speed.
    #[test]
    fn ordinary_memory_lies_behind_a_window_too() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let size = 32u64 << 20;
        let own = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        };
        let heaps = [space.heap(size).expect("card"), space.heap_of(size, own, D3D12_HEAP_FLAG_NONE).expect("ordinary"), space.heap(size).expect("card")];
        let cpus = heaps.each_ref().map(|h| h.cpu);
        println!("the processor's addresses: {:x?}", cpus);
        let at = 5 * STEP;
        let mut b = space.lock();
        let tiles = (size / GRANULE) as u32;
        let first = b.heaps.len() as u32;
        b.heaps.extend(heaps.into_iter().map(Tiles::whole));
        let runs: Vec<Run> = (0..3).map(|n| Run { window: at / STEP, earlier: 0, to: n * tiles, heap: first + n, from: 0, tiles }).collect();
        space.map(&mut b, runs).expect("mapped");
        drop(b);
        let window = space.window(at / STEP).expect("a window").resource.clone();
        // What the processor writes at the seams the card reads through the window, and back.
        for n in 0..3u64 {
            let bytes = bytes_of(n as usize + 3, 4096);
            let to = (cpus[n as usize] + size as usize - 4096) as *mut u8;
            // SAFETY: the end of a mapped heap.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, 4096) };
            assert!(gpu.read_buffer(&window, (n + 1) * size - 4096, 4096) == bytes, "piece {n}");
            let turned: Vec<u8> = bytes.iter().map(|b| !b).collect();
            gpu.write_buffer(&window, (n + 1) * size - 4096, &turned);
            // SAFETY: as above.
            assert!(unsafe { std::slice::from_raw_parts(to, 4096) } == turned, "piece {n} back");
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
        for (n, name) in ["the card's memory", "ordinary memory"].into_iter().enumerate() {
            let began = std::time::Instant::now();
            let mut sum = 0u64;
            for i in 0..4096usize {
                // SAFETY: inside the heap.
                sum += u64::from(unsafe { ((cpus[n] + i * 64) as *const u32).read_volatile() });
            }
            let read = began.elapsed().as_nanos() / 4096;
            let mut to = vec![0u8; 1 << 18];
            let began = std::time::Instant::now();
            // SAFETY: as above.
            unsafe { std::ptr::copy_nonoverlapping(cpus[n] as *const u8, to.as_mut_ptr(), to.len()) };
            println!("{name}: {read} ns a read, 256 KiB copied out of it in {} us ({})", began.elapsed().as_micros(), sum & 1);
        }
    }

    #[test]
    fn the_titles_own_memory_is_seen_from_both_sides() {
        let Some(gpu) = Gpu::get() else { return };
        // A piece as the title's heaps are made of, and memory from somewhere else: a reservation with two committed runs in it.
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        let piece = pieces::new(20 << 20, 0).expect("a piece") as u64;
        let runs = 0x11_0000_0000u64;
        // SAFETY: memory of our own at a low address, as the title's is.
        unsafe {
            assert!(!VirtualAlloc(Some(runs as *const _), 64 << 20, MEM_RESERVE, PAGE_READWRITE).is_null(), "the test's addresses are taken");
            for (from, len) in [(0u64, 20usize << 20), (24 << 20, 1 << 20)] {
                assert!(!VirtualAlloc(Some((runs + from) as *const _), len, MEM_COMMIT, PAGE_READWRITE | PAGE_WRITECOMBINE).is_null());
            }
        }
        for (n, at) in [piece, runs].into_iter().enumerate() {
            let space = Space::new(&gpu.device).expect("the space");
            let a = at + (3 << 20) + 100;
            let show = |address, len| space.show(address, len, Wants::Always("a test"));
            assert!(!space.is_shown(a) && show(a, 200_000).expect("shown") && space.backed(a, 200_000) && show(a + 8, 100).expect("shown"));
            // (A piece is opened as a whole, and of the other no more than the granules the bytes lie in. Shown are those, and no others.)
            let (more, end) = (space.is_shown(at + (4 << 20)), if n == 0 { 20 << 20 } else { (3 << 20) + 4 * GRANULE });
            assert_eq!((more, space.room(a), space.counts.by_address.load(Relaxed)), (false, at + end - a, n as u64));
            let bytes = bytes_of(n + 9, 200_000);
            // SAFETY: inside the committed run.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), a as *mut u8, bytes.len()) };
            let (buffer, place) = space.place(a).expect("a buffer");
            assert!(gpu.read_buffer(buffer, place, 200_000) == bytes, "the card read something else");
            let turned: Vec<u8> = bytes.iter().map(|b| !b).collect();
            gpu.write_buffer(buffer, place, &turned);
            // SAFETY: as above.
            assert!(unsafe { std::slice::from_raw_parts(a as *const u8, 200_000) } == turned, "the processor read something else");
            assert_eq!((space.pointer(a), space.va(a + 4) - space.va(a)), (Some(a as *mut u8), 4));
            for more in [0, 4, 8] {
                let far = a + 2 * GRANULE + more;
                let (buffer, place, room) = space.on_twelve(far, 4000).expect("a place for three floats");
                assert_eq!((place % 12, room), (0, space.room(far)));
                let from = (far - a) as usize;
                assert!(gpu.read_buffer(buffer, place, 4000) == turned[from..][..4000], "{more} bytes further on it is something else");
            }
            // Bytes over the end of what is shown: more is opened, if there is more. Behind the memory: nothing.
            let over = at + (3 << 20) + 4 * GRANULE - 1000;
            assert!(show(over, 5000).expect("shown") && space.backed(over, 5000) && space.backed(a, 200_000));
            assert!(show(at + (20 << 20) - 8, 100).is_err());
            assert_eq!(space.counts.shows.load(Relaxed), 1 + n as u64);
            // What has memory of the card keeps it.
            let card = 70u64 << 30;
            space.hold(card, 100).expect("held");
            assert_eq!(show(card, 100), Ok(false));
            assert_eq!(gpu.complaints(), Vec::<String>::new());
            println!("{}", space.line());
        }
        let space = Space::new(&gpu.device).expect("the space");
        let show = |address, len| space.show(address, len, Wants::Always("a test"));
        assert!(show(runs + (20 << 20) - 8, 100).is_err() && show(runs + (30 << 20), 4).is_err());
        assert!(show(runs + (24 << 20) + 64, 4096).expect("shown"));
        let shown_at = runs + (24 << 20) + 64;
        assert_eq!(space.known_bytes(shown_at, 4096), Some((space.va(shown_at), 0)));
        assert_eq!(space.known_bytes(shown_at, 4096 + GRANULE), None);
        // A buffer with memory of the card in a piece, before the piece is opened: that comes to its place when the buffer has gone.
        let held = piece + 5 * GRANULE;
        space.hold(held, 100).expect("held");
        assert!(show(piece, 100).expect("shown") && !space.is_shown(held) && show(held, 8) == Ok(false));
        space.let_go(held, 100);
        (0..FRAMES + 1).for_each(|_| space.frame());
        assert!(!space.is_shown(held) && show(held, 8) == Ok(true) && space.is_shown(held));
        assert_eq!(space.counts.shows.load(Relaxed), 2, "a piece is opened once");
        drop(space);
        // (The driver may hold the pages for a moment longer than the heap over them is there: Windows does not take them back then.)
        let freed = (0..200).find(|&n| {
            std::thread::sleep(std::time::Duration::from_millis(u64::from(n > 0) * 10));
            // SAFETY: our own allocation, no longer used.
            unsafe { VirtualFree(runs as *mut _, 0, MEM_RELEASE) }.is_ok()
        });
        println!("freed at try {freed:?}");
        assert!(freed.is_some(), "not freed");
    }

    /// Triangles for a ray structure in streamed memory whose buffer is gone: opened in place, that page stayed the title's for good, and of the next
    /// buffer over its edge the card saw only the beginning.
    #[test]
    fn a_copy_for_now_leaves_streamed_memory_alone() {
        use windows::Win32::System::Memory::{MEM_COMMIT, MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        // SAFETY: a plain allocation.
        let at = unsafe { VirtualAlloc(None, 4 * GRANULE as usize, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
        assert_ne!(at, 0);
        let bytes = bytes_of(3, 4 * GRANULE as u32);
        // SAFETY: all of the allocation.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len()) };
        let card_reads = |address: u64, len: u64| {
            let (buffer, place) = space.place(address).expect("a place");
            gpu.read_buffer(buffer, place, len)
        };
        let input = at + 2 * GRANULE + 0xa2f0;
        space.copy_for_now(input, 7220).expect("copied");
        assert!(space.backed(input, 7220) && !space.is_shown(input));
        assert!(card_reads(input, 7220) == bytes[(input - at) as usize..][..7220]);
        // Other bytes of the same 64 KiB: memory stands behind them, and they are not there before they are copied as well.
        let beside = at + 2 * GRANULE + 0x5000;
        assert!(space.backed(beside, 512) && space.only_copied(beside, 512));
        assert!(card_reads(beside, 512) != bytes[(beside - at) as usize..][..512]);
        space.copy_for_now(beside, 512).expect("copied");
        assert!(card_reads(beside, 512) == bytes[(beside - at) as usize..][..512]);
        assert!(card_reads(input, 7220) == bytes[(input - at) as usize..][..7220], "the first ones are as they were");
        // The title writes something else there: the next copy has it.
        // SAFETY: inside the allocation.
        unsafe { std::ptr::write_bytes(beside as *mut u8, 0x5a, 512) };
        space.copy_for_now(beside, 512).expect("copied");
        assert!(card_reads(beside, 512) == [0x5a; 512]);
        assert_eq!([&space.counts.copied, &space.counts.copied_again].map(|n| n.load(Relaxed)), [3, 2]);
        // One that begins where a buffer lies and ends behind it is copied whole, each time; the buffer's own bytes are the buffer's.
        assert_eq!(space.hold(at + 64, 256), Ok(false));
        let over = at + GRANULE - 256;
        assert!(!space.only_copied(at + 64, 256) && !space.backed(over, 512));
        space.copy_for_now(over, 512).expect("copied");
        assert!(card_reads(over, 512) == bytes[(over - at) as usize..][..512]);
        assert!(space.only_copied(over, 512) && !space.only_copied(at + 64, 256));
        // The next buffer begins in the 64 KiB before, beside another of the card's, and ends behind those bytes: the card sees all of it.
        let (first, second, len) = (at + GRANULE + 64, at + GRANULE + 0xdc00, 19376);
        assert_eq!((space.hold(first, 256), space.hold(second, len)), (Ok(false), Ok(false)));
        assert!(!space.only_copied(second, len) && !space.only_copied(input, 7220), "a buffer lies there now");
        // SAFETY: inside the allocation.
        unsafe { space.write(second, second as *const u8, len) }.expect("written");
        assert!(space.backed(second, len) && card_reads(second, len) == bytes[(second - at) as usize..][..len as usize]);
        assert_eq!([&space.counts.by_address, &space.counts.with_others, &space.counts.in_two].map(|n| n.load(Relaxed)), [0; 3]);
        // Windows gets the page back, and what is gone cannot be copied.
        // SAFETY: a page of our own allocation that nobody uses any more.
        unsafe { VirtualFree((at + 2 * GRANULE) as *mut _, GRANULE as usize, MEM_DECOMMIT) }.expect("the page goes back");
        assert!(space.copy_for_now(input, 7220).is_err());
        // Nobody holds the last page: some frames after its copy there is neither memory nor a mark.
        let last = at + 3 * GRANULE + 8;
        space.copy_for_now(last, 64).expect("copied");
        assert!(space.only_copied(last, 64));
        (0..=FRAMES).for_each(|_| space.frame());
        assert!(!space.only_copied(last, 64) && !space.backed(last, 64));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
        // SAFETY: our own allocation, no longer used.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) }.expect("freed");
    }

    #[test]
    fn a_slice_holds_what_is_asked_for_with_room_on_both_sides() {
        const MIB: u64 = 1 << 20;
        let piece = (1 << 32, (1 << 32) + 96 * MIB);
        let of = |from: u64, len: u64| slice(piece, piece.0 + from, piece.0 + from + len);
        let at = |from: u64, to: u64| (piece.0 + from * MIB, piece.0 + to * MIB);
        assert_eq!([of(0, 1), of(21 * MIB, 4096), of(95 * MIB, MIB)], [at(0, 4), at(20, 24), at(92, 96)]);
        // Views of 12-byte texels need two granules in front, and whoever knows an address alone reads on behind it.
        assert_eq!([of(32 * MIB, 64), of(32 * MIB + 2 * GRANULE, 64), of(35 * MIB, 64)], [at(28, 36), at(32, 36), at(32, 40)]);
        assert_eq!(of(10 * MIB, 40 * MIB), at(8, 52), "however long it is");
        // A short piece is shown whole, as on every other card.
        let short = (1 << 32, (1 << 32) + 16 * MIB);
        assert_eq!(slice(short, short.0 + 5 * MIB, short.0 + 6 * MIB), short);
    }

    /// The card locks what it is shown in a Mac's memory: 1.2 GB for a few bytes of three long pieces.
    #[test]
    fn a_small_macs_card_is_shown_slices_of_a_long_piece() {
        let Some(gpu) = Gpu::get() else { return };
        const MIB: u64 = 1 << 20;
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        let piece = pieces::new(96 << 20, 0).expect("a piece") as u64;
        let mut space = Space::new(&gpu.device).expect("the space");
        space.slices = true;
        let fill = |from: u64, seed: usize, len: u32| {
            let bytes = bytes_of(seed, len);
            // SAFETY: inside the piece.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (piece + from) as *mut u8, bytes.len()) };
            bytes
        };
        let card_reads = |address: u64, len: u64| {
            let (buffer, place) = space.place(address).expect("a place");
            gpu.read_buffer(buffer, place, len)
        };
        let far = [(5 * MIB + 100, 1, 4096), (41 * MIB, 2, 70_000), (95 * MIB, 3, 65_536)];
        for (from, seed, len) in far {
            let bytes = fill(from, seed, len);
            assert_eq!(space.show(piece + from, len.into(), Wants::Always("a test")), Ok(true));
            assert!(card_reads(piece + from, len.into()) == bytes, "{from:#x}");
        }
        assert_eq!((space.counts.shows.load(Relaxed), space.counts.shown.load(Relaxed)), (3, 12 * MIB));
        // What lies in a slice already is in that one, and what the processor writes later is seen there.
        let (near, va) = (fill(42 * MIB, 4, 4096), space.va(piece + 41 * MIB));
        assert_eq!(space.show(piece + 42 * MIB, 4096, Wants::Perhaps), Ok(true));
        assert!(card_reads(piece + 42 * MIB, 4096) == near && space.va(piece + 42 * MIB) == va + MIB);
        // One that begins in a slice and ends behind it gets another, and is whole there; the next slice ends where that one begins.
        let over = fill(43 * MIB, 5, 2 << 20);
        assert_eq!(space.show(piece + 43 * MIB, 2 * MIB, Wants::Always("a test")), Ok(true));
        assert!(card_reads(piece + 43 * MIB, 2 * MIB) == over);
        let next = fill(66 * MIB, 6, 4096);
        assert_eq!(space.show(piece + 66 * MIB, 4096, Wants::Always("a test")), Ok(true));
        assert!(card_reads(piece + 66 * MIB, 4096) == next);
        assert_eq!(space.counts.shows.load(Relaxed), 5);
        // Texels of 12 bytes begin on any four, in a slice too.
        for from in [41 * MIB, 41 * MIB + 4, 41 * MIB + 8, 64 * MIB + 4] {
            let bytes = fill(from, 7, 1200);
            assert_eq!(space.show(piece + from, 1200, Wants::Always("a test")), Ok(true));
            let (buffer, at, room) = space.on_twelve(piece + from, 1200).expect("a view's place");
            assert!(at % 12 == 0 && room >= 1200 && gpu.read_buffer(buffer, at, 1200) == bytes);
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// The engine writes a buffer's views before it says that it made it, so the title's memory can be shown where a buffer of the card's alone is
    /// about to lie. (It was shown for good, and 16 MiB around it: then the engine's largest buffers lay behind the bus, one after the other.)
    #[test]
    fn a_buffer_gets_the_cards_memory_where_nobody_needs_the_titles() {
        let Some(gpu) = Gpu::get() else { return };
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        let piece = pieces::new(16 << 20, 0).expect("a piece") as u64;
        let space = Space::new(&gpu.device).expect("the space");
        let at = |granule: u64| piece + granule * GRANULE;
        // The title's processor writes a granule.
        let fill = |granule: u64, seed: usize| {
            let bytes = bytes_of(seed, GRANULE as u32);
            // SAFETY: inside the piece.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), at(granule) as *mut u8, bytes.len()) };
            bytes
        };
        let card_reads = |address: u64, len: u64| {
            let (buffer, place) = space.place(address).expect("a place");
            gpu.read_buffer(buffer, place, len)
        };
        // A view of bytes nobody has said anything about: their granules are the title's memory, no others, and nobody insists.
        let (first, second) = (fill(2, 5), fill(3, 6));
        assert_eq!(space.show(at(2) + 100, GRANULE, Wants::Perhaps), Ok(true));
        assert_eq!([1, 2, 3, 4].map(|g| (space.is_shown(at(g)), space.may_go(at(g)))), [(false, false), (true, true), (true, true), (false, false)]);
        let (before, va) = (space.place(at(2)).map(|(buffer, place)| (buffer.clone(), place)).expect("a place"), space.va(at(2) + 100));
        // The buffer is announced. It has the card's memory now, somewhere else, with all that lay in those granules.
        assert_eq!(space.hold(at(2) + 100, 2 * GRANULE), Ok(true));
        assert!((2..=4).all(|g| !space.is_shown(at(g)) && !space.may_go(at(g))) && space.backed(at(2) + 100, 2 * GRANULE));
        assert_ne!(space.va(at(2) + 100), va);
        assert!(card_reads(at(2), GRANULE) == first && card_reads(at(3), GRANULE) == second);
        // (A list on its way reads on where it was told to.)
        assert!(gpu.read_buffer(&before.0, before.1, GRANULE) == first);
        assert_eq!((space.hold(at(3) + 8, 16), space.show(at(3), 8, Wants::Always("a test"))), (Ok(false), Ok(false)), "from now on it stays there");

        // Where a buffer lies that both use, one of the card's that reaches into the same 64 KiB is the title's memory too, and all of it.
        assert_eq!(space.show(at(9) + 40, 64, Wants::Buffer), Ok(true));
        assert_eq!((space.may_go(at(9)), space.hold(at(8) + 8, 2 * GRANULE)), (false, Ok(false)));
        assert!((8..=10).all(|g| space.is_shown(at(g))) && space.backed(at(8) + 8, 2 * GRANULE));
        let bytes = fill(10, 7);
        assert!(card_reads(at(8) + 8, 2 * GRANULE)[2 * GRANULE as usize - 8..] == bytes[..8], "both see it at once");
        // The one both use goes. The other has no other memory for that, nor has one that comes beside it; the next that comes alone has the card's.
        space.no_longer(at(9) + 40, 64);
        assert_eq!((space.may_go(at(9)), space.hold(at(9) + 4096, 64), space.is_shown(at(9))), (true, Ok(false), true));
        space.let_go(at(8) + 8, 2 * GRANULE);
        space.let_go(at(9) + 4096, 64);
        assert_eq!(space.hold(at(9) + 4096, 64), Ok(true));
        assert_eq!([8, 9, 10].map(|g| space.is_shown(at(g))), [true, false, true]);
        // A copy goes as far as one kind of memory does.
        assert_eq!([(7, 10), (8, 0), (9, 0), (10, 5)].map(|(g, off)| space.run(at(g) + off, 3 * GRANULE)), [GRANULE - 10, GRANULE, GRANULE, GRANULE - 5]);
        assert_eq!(space.run(at(8) + 5, 8), 8);

        // Two that both use in one granule: until the second has gone too. And what is for good is for good.
        (0..2).for_each(|n| assert_eq!(space.show(at(20) + n * 256, 64, Wants::Buffer), Ok(true)));
        space.no_longer(at(20), 64);
        assert!(!space.may_go(at(20)));
        space.no_longer(at(20) + 256, 64);
        assert!(space.may_go(at(20)));
        // (What an address alone names stays beside others ...)
        assert_eq!(space.show(at(20), 8, Wants::Always("a test")), Ok(true));
        space.no_longer(at(20), 8);
        assert_eq!((space.may_go(at(20)), space.hold(at(20) + 64, 8), space.is_shown(at(20))), (true, Ok(false), true));
        // (... but not under a buffer of the card's that lies over all of it, in every granule.)
        let named = fill(31, 9);
        assert_eq!(space.show(at(30) + 512, 3 * GRANULE, Wants::Always("a test")), Ok(true));
        assert_eq!(space.show(at(30) + 256, 64, Wants::Always("a test")), Ok(true));
        assert_eq!(space.hold(at(30) + 256, 3 * GRANULE + 256), Ok(true));
        assert!((30..=33).all(|g| !space.is_shown(at(g))) && card_reads(at(31), GRANULE) == named);
        assert_eq!(space.show(at(30) + 512, 8, Wants::Always("a test")), Ok(false));
        assert_eq!((space.show(at(40), 2 * GRANULE, Wants::Always("a test")), space.hold(at(40), GRANULE + 8)), (Ok(true), Ok(false)), "more was named");
        let c = &space.counts;
        assert_eq!([&c.instead, &c.with_others, &c.shows].map(|n| n.load(Relaxed)), [3 + 4, 3 + 1, 1], "{}", space.line());
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// Things that lie over the end of a granule, each opened by its address after another: every one of them keeps a block it lies in as a whole. (The order
    /// and the sizes are those of the log of a lost RX 9070 XT: the fourth took the granule in the middle from the second, which then began in a block that
    /// ended before it did.)
    #[test]
    fn what_lies_over_two_granules_stays_in_one_block() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        const AT: u64 = 0x5_2100_0000;
        // SAFETY: new memory of the test's, at addresses nobody has.
        let there = unsafe { VirtualAlloc(Some(AT as *const _), 16 * GRANULE as usize, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
        assert_eq!(there, AT, "the test's addresses are free");
        let bytes = bytes_of(3, 16 * GRANULE as u32);
        // SAFETY: inside of it.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), AT as *mut u8, bytes.len()) };
        let whole = |(from, len): (u64, u64)| {
            let (buffer, place) = space.place(AT + from).expect("a place");
            space.backed(AT + from, len) && space.room(AT + from) >= len && gpu.read_buffer(buffer, place, len) == bytes[from as usize..][..len as usize]
        };
        assert_eq!(space.show(AT + 0x2_5c40, 7804, Wants::Always("a ray structure's input")), Ok(true));
        let held = [(0x2_7300, 14576), (0x1_d140, 21792), (0x2_de50, 10560), (0x1_4030, 37136), (0x2_abf0, 12896), (0, 81968), (0x2_2660, 19616)];
        for (n, &(from, len)) in held.iter().enumerate() {
            assert_eq!(space.hold(AT + from, len), Ok(false), "{n}");
            // (None of those before is cut short by the next.)
            for &one in &held[..=n] {
                assert!(whole(one), "{:#x} after {from:#x}", one.0);
            }
        }
        assert!(whole((0x2_5c40, 7804)));
        // One more inside takes none of them out of it either.
        assert_eq!(space.show(AT + 0x2_0010, 64, Wants::Always("a test")), Ok(true));
        assert!(held.into_iter().all(whole));
        // What lies apart from them has a block of its own, and they stay where they are.
        let (va, blocks) = (space.va(AT + 0x1_d140), space.counts.shows.load(Relaxed));
        assert_eq!(space.show(AT + 9 * GRANULE, 64, Wants::Always("a test")), Ok(true));
        assert_eq!((space.va(AT + 0x1_d140), space.counts.shows.load(Relaxed)), (va, blocks + 1));
        assert!(!space.is_shown(AT + 5 * GRANULE));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// Others are at work in the title's memory while it is opened for the card. (By its address it would lose some of what they write to the
    /// first bytes of its pages just then: a hundred and more of these counts for each block.)
    #[test]
    fn nothing_written_meanwhile_is_lost() {
        use std::sync::atomic::Ordering::AcqRel;
        let Some(gpu) = Gpu::get() else { return };
        const BYTES: usize = 16 << 20;
        const PAGES: usize = BYTES / 4096;
        let space = Space::new(&gpu.device).expect("the space");
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        for block in 0..6 {
            let at = pieces::new(BYTES, 0).expect("a piece");
            // SAFETY: the first word of each page of the piece, which only counts here.
            let counter = |n: usize| unsafe { &*((at + n % PAGES * 4096) as *const AtomicU64) };
            let stop = AtomicBool::new(false);
            let counted: u64 = std::thread::scope(|s| {
                let threads: Vec<_> = (0..12)
                    .map(|n| {
                        let (stop, counter) = (&stop, &counter);
                        s.spawn(move || {
                            let mut mine = 0;
                            while !stop.load(Relaxed) {
                                (mine..mine + 64).for_each(|m| _ = counter(n * 337 + m).fetch_add(1, AcqRel));
                                mine += 64;
                            }
                            mine as u64
                        })
                    })
                    .collect();
                std::thread::sleep(std::time::Duration::from_millis(3));
                assert_eq!(space.show(at as u64 + 100, 8, Wants::Always("a test")), Ok(true));
                std::thread::sleep(std::time::Duration::from_millis(3));
                stop.store(true, Relaxed);
                threads.into_iter().map(|t| t.join().unwrap()).sum()
            });
            let arrived: u64 = (0..PAGES).map(|n| counter(n).load(Relaxed)).sum();
            assert_eq!(counted, arrived, "block {block}: {} of {counted} counts are lost", counted - arrived);
        }
        assert_eq!(space.counts.by_address.load(Relaxed), 0);
    }

    /// What the card was shown goes with the program. (Windows keeps a section for good when a heap was opened by its handle, whatever is closed: the
    /// PC then had less memory after each start of the game, until its own next one.)
    #[test]
    fn nothing_stays_behind_when_the_program_ends() {
        const ENDS: &str = "LEONIDA_NATIVE_TEST_ENDS";
        const BYTES: usize = 128 << 20;
        let Some(gpu) = Gpu::get() else { return };
        if std::env::var_os(ENDS).is_some() {
            pieces::open_with(&gpu.device).expect("a device that opens memory");
            let space = Space::new(&gpu.device).expect("the space");
            let at = pieces::new(BYTES, 0).expect("a piece") as u64;
            assert_eq!((space.show(at, 100, Wants::Always("a test")), space.room(at)), (Ok(true), BYTES as u64));
            // As the game does, with everything open.
            std::process::exit(7);
        }
        // How much memory Windows has promised to everybody.
        let promised = || {
            let mut all = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
            // SAFETY: a plain query into our own structure.
            unsafe { K32GetPerformanceInfo(&mut all, all.cb) }.expect("Windows' figures");
            all.CommitTotal * all.PageSize
        };
        let of_this = ["--exact", "render::space::tests::nothing_stays_behind_when_the_program_ends", "--test-threads=1"];
        let mut left = Vec::new();
        // (Others come and go meanwhile, some with more than this, and Windows takes a moment. What stays behind does so each time.)
        let gone = (0..6).any(|_| {
            let before = promised();
            let ended = std::process::Command::new(std::env::current_exe().unwrap()).args(of_this).env(ENDS, "1").output().unwrap();
            assert_eq!(ended.status.code(), Some(7), "{}", String::from_utf8_lossy(&ended.stdout));
            (0..20).any(|n| {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let now = promised().saturating_sub(before) >> 20;
                if n == 19 {
                    left.push(now);
                }
                now < BYTES >> 21
            })
        });
        assert!(gone, "{left:?} MiB of {} stayed behind", BYTES >> 20);
    }

    /// (These three after tikD1337's pull request 1237.)
    #[test]
    fn second_addresses_that_went_are_one_piece_for_the_lasting_copies() {
        let mut s = Second::new(0, 74, 8);
        assert_eq!(s.for_ours(1), Some(0));
        let names = |s: &mut Second, g: u64, count: u32| {
            let n = s.free.take(count.into())? as u32;
            s.of.insert((g, count), n);
            (0..count).for_each(|k| s.at.entry(g + u64::from(k)).or_default().push((n + k, (g, count))));
            Some(n)
        };
        for g in 0..65 {
            assert_eq!(names(&mut s, g, 1), Some(g as u32 + 1));
        }
        assert_eq!(names(&mut s, 99, 1), None, "what is aside is not for names");
        assert_eq!((s.for_ours(8), s.for_ours(1)), (Some(66), None));
        s.not_for_ours(66, 8);
        assert_eq!((s.free.all(), s.aside.all()), (vec![], vec![(66, 8)]));
        // Every other one first: none of the holes is long enough for two.
        (0..65).step_by(2).for_each(|g| assert_eq!(s.forget(g), 1));
        assert_eq!(s.free.take(2), None);
        (1..65).step_by(2).for_each(|g| assert_eq!(s.forget(g), 1));
        assert_eq!(s.for_ours(64), Some(1));
        assert!(s.at.is_empty() && s.of.is_empty() && s.free.take(u64::MAX).is_none());
    }

    #[test]
    fn a_granule_goes_so_many_frames_after_it_was_left_for_the_last_time() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Space::new(&gpu.device).expect("the space");
        let mut b = space.lock();
        b.held.insert(7, 1);
        b.let_go(7, 10);
        b.held.insert(7, 1);
        b.let_go(7, 14);
        assert_eq!((b.over(10 + FRAMES), b.over(14 + FRAMES - 1)), (None, None));
        assert_eq!((b.over(14 + FRAMES), b.over(100)), (Some((7, 14)), None));
        // Twice in one frame: once.
        for _ in 0..2 {
            b.held.insert(8, 1);
            b.let_go(8, 110);
        }
        assert_eq!((b.over(110 + FRAMES), b.over(110 + FRAMES)), (Some((8, 110)), None));
        assert!(b.leaving.is_empty() && b.left.is_empty());
    }

    #[test]
    fn thousands_of_free_pieces_cost_no_time() {
        let mut s = Stretches::of(28_000);
        (0..28_000).for_each(|n| assert_eq!(s.take(1), Some(n)));
        (0..28_000).step_by(2).for_each(|n| s.give(n, 1));
        let began = Instant::now();
        for _ in 0..20_000 {
            let n = s.take(1).expect("one of them");
            s.give(n, 1);
        }
        assert!(began.elapsed().as_millis() < 500, "{:?}", began.elapsed());
        (1..28_000).step_by(2).for_each(|n| s.give(n, 1));
        assert_eq!(s.all(), [(0, 28_000)]);
    }
}
