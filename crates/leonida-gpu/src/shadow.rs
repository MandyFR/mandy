//! Host copies of title buffers (decision 0007, step 3 and "Copies of title
//! memory"). Title buffers are title memory, which the host GPU cannot
//! read, so a buffer a draw uses gets a persistent host buffer of its size
//! on first use (system memory shaders may also write), and the ranges each
//! submission reads (vertex, index and constant data, buffer views) are
//! brought up to date from title memory before it runs: the 64 KiB pages
//! the title wrote since they were last copied ([`crate::watch`]: write
//! watching, or read-only guards on physical-page views), all of it where
//! neither works. A title GPU address inside the buffer is the same offset
//! in its copy. Ranges shaders write go back to title memory after the
//! submission ([`Shadow::gpu_writes`]).
//!
//! Root views of the engine's size are taken exactly that far, whole
//! (`crate::rootsize`, `Shadow::take_exact`).
//! The rules about ranges shaders write are the same there.
//!
//! The copy-back of what shaders wrote runs on a thread of its own (the
//! relay), beside the submitting thread and outside the submission lock;
//! `crate::host::late` says what it does (it is off in the timing run;
//! what follows is not). So a copy keeps:
//!
//! - the ranges shaders may be writing are counted per submission
//!   ([`Flights`]): a range two flights declared stays closed to refreshes
//!   until both have been copied back;
//! - the merge of what the card wrote never stores into memory the card
//!   may be writing ([`merge_piece`]): what it learns goes into title
//!   memory and into the copy's reference (the snapshot, or the CPU's side
//!   of a copy in the card's memory), under that reference's lock. Into
//!   title memory it stores only the bytes the card changed: the title's
//!   threads may be writing the bytes between them ([`store_runs`]);
//! - what goes up to a copy in the card's memory is numbered
//!   ([`card_dirty`]), so that a merge can tell the title's bytes the card
//!   had not received from bytes the card wrote.
//!
//! The table of title buffers' lock, and the lock of the uploads waiting
//! ([`first_sends`]), protect what they hold; a host call that makes memory
//! is made with no such lock held, since the frame's threads wait for
//! them, and its result is stored under the lock with the entry looked up
//! again ([`lookup`], [`owned_upload`], `crate::staging`).
//!
//! shortcut: only the ranges draws are known to read are brought up to
//! date (vertex and index buffer views, constant buffers in tables, root
//! descriptors, buffer views in tables); buffers read through directly
//! indexed heaps keep what their first use copied.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::host::{HostList, host};
use crate::watch::PAGE;

pub(crate) mod cold_skip;
mod plan;
use plan::{plan_stale_piece_spans, plan_stale_spans};

/// A title buffer's host copy.
pub(crate) struct Shadow {
    pub(crate) buffer: ID3D12Resource,
    /// `buffer`'s bytes and creation flags, asked of the host once
    /// ([`Shadow::host_shape`]).
    host_shape: std::sync::OnceLock<(u64, windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAGS)>,
    data: *mut u8,
    gpu: u64,
    /// Where the title buffer starts and how long it is.
    start: u64,
    len: u64,
    /// Per page of title memory from `start`'s on: the write-watch asking
    /// after which it was last copied (0: never).
    copied: Mutex<Vec<u64>>,
    /// Per chunk of [`cold_skip`]: the journal's mark behind which a refresh left
    /// all its pages as last written, plus one; 0 none. Emptied where pages are
    /// noted never copied. Locked inside `copied`'s lock.
    verified: Mutex<Vec<u64>>,
    /// The taken buffers (`crate::wcheap`) whose bytes the pages noted in
    /// `copied` may lack ([`Shadow::takes_noted`]), as `[start, end)`.
    /// Locked inside `copied`'s lock.
    around: Mutex<Vec<(usize, usize)>>,
    /// Whether the memory is write-watched: unknown, yes, no.
    watched: AtomicU8,
    /// Ranges shaders of a submission not yet copied back may be writing:
    /// title memory there is older than the copy.
    pending: Mutex<Pending>,
    /// How many submissions not yet copied back declared each range of `pending` ([`Flights`]). Locked inside `pending`'s
    /// lock.
    flights: Mutex<Flights>,
    /// The copy's bytes before the submission ran, for the ranges its
    /// shaders write (`pending`), each at its offset in the copy: what the
    /// GPU wrote differs. Room for the whole copy; only those ranges' bytes
    /// are set (and read).
    before: Mutex<Option<Vec<u8>>>,
    /// When the copy was last asked for (`crate::host::moment`): a window
    /// outside buffers nothing asked for in a while, and nothing holds, is
    /// let go ([`let_go_idle`]).
    used: AtomicU64,
    /// The lowest and highest title address asked for in the copy (a
    /// window is 4 MiB whatever was asked: measured for the memory line).
    asked: [AtomicU64; 2],
    /// Asks for the copy that gave no length (root views: they read from
    /// their address to the copy's end, whatever lies there).
    unsized_asks: AtomicU64,
    /// A number no other copy has had. Its address is no name for a copy:
    /// one let go and another made may share it.
    id: u64,
    /// Frame stamp (`frame + 1`) when an unwatched copy was last refreshed
    /// whole by `draw::State::heap_buffers`; `0` means never refreshed
    /// ([`Shadow::whole_due`], [`advance_whole_stamp`]).
    whole_at: AtomicU64,
    /// With [`cards`], for a big title buffer: `buffer` is in the card's
    /// own memory, and this is the rest of the copy.
    card: Option<Card>,
    /// The frame a title buffer's copy was last asked for in (for the
    /// count of small copies asked for per frame, [`SMALL`]).
    seen: AtomicU64,
    /// A window of title memory outside buffers, not a title buffer's copy.
    window: bool,
    /// `buffer` is in the card's memory and `data` maps it there
    /// (write-combined, over the bus): the CPU writes it and must not read
    /// it ([`WINDOW_MAPPED_MOST`]).
    mapped: bool,
    /// The memory is the GPU's
    /// ([`Shadow::owned`]). `buffer` is in the card's memory and the only
    /// holder of the bytes; `data` is null and nothing is copied either way.
    owned: bool,
    /// Of such a copy: a buffer of the write-combined heap the GPU owns from
    /// its creation to its release (`crate::wcheap`), not the alias pool.
    taken: bool,
    /// Of such a copy: a buffer of pieces (`crate::pieces`), over the
    /// pieces' addresses of its slots, not a title buffer's.
    pieces: bool,
    /// Of such a copy: the title's graphics heap fed in the card's memory
    /// (`crate::heapfeed`, [`Shadow::fed_copy`]). Shaped as the copy of
    /// memory the GPU owns, but its truth is title memory, whose bytes go
    /// up to it at its making and at each range the title announces
    /// written; what shaders write stays in it.
    fed: bool,
    /// Of the fed heap: the host heap `buffer` is placed over, for buffers
    /// of the same bytes on another element grid ([`Shadow::on_element`]).
    lines: Option<Lines>,
    /// The copy's bytes in card memory the CPU maps, to be written and
    /// never read (`crate::cardwrite`): the fed heap's with
    /// `LEONIDA_FED_INPLACE`; a buffer object's and a taken buffer's (no
    /// readback object's, none of the alias pool's) with
    /// `LEONIDA_HOSTCOPY_INPLACE` ([`mapped_host_copy`]). `data` stays
    /// null: no reader of copies finds a CPU pointer here. Dropped with the
    /// copy, never cloned out of it: the mapping holds its buffer.
    inplace: Option<crate::cardwrite::CardBytes>,
    /// Of such a copy: a buffer object the CPU writes and the GPU only
    /// reads (`crate::bufobj`). Shaped as the copy of memory the GPU owns,
    /// but its truth is title memory, whose bytes go up to it at its first
    /// use and at each close of a write lock on it.
    uploaded: Option<Arc<crate::bufobj::Object>>,
    /// Of such a copy, with `LEONIDA_BUFOBJ_WRITTEN_PAGES`: what its last
    /// close asked the write watch ([`Pages`]).
    pages: Pages,
    /// Of a taken buffer's copy: a readback object (`crate::copyback`),
    /// whose ranges the lists declare written are copied back into title
    /// memory behind their submission.
    readback: Option<Arc<crate::copyback::readbacks::Readback>>,
    /// What the copy holds of final ranges (streamed chunks, the
    /// write-combined heap's buffers), and at which generation
    /// (`crate::finals`).
    held: crate::finals::Held,
    /// Its place in a heap shared with other copies (`crate::ownedslab`).
    slab: Option<crate::ownedslab::Placed>,
    /// Its first byte in `buffer`: 0, but for one placed there with a lead
    /// (`crate::ownedslab::Placed::lead`). `gpu`, `offset` and `offset_in` have it in.
    lead: u64,
    /// Whether it is in the PC's memory for want of room on the card, and
    /// may go there later (`crate::cardmem::placeline`).
    pub(crate) place: crate::cardmem::placeline::Mark,
    /// The list the write watch's answers for this copy are put in
    /// (`crate::watch::writes_into`), kept from one asking to the next so
    /// that a refresh allocates none ([`Shadow::lend_asking_list`]).
    asking_list: Mutex<Vec<(usize, u64)>>,
    /// Likewise the marks that come with them ([`cold_skip`]).
    marks_list: Mutex<Vec<(usize, u64)>>,
}

/// Entries of [`Shadow::asking_list`] kept between askings: a list grown
/// past this by a big range gives the rest back (16 KiB per copy at most).
const ASKING_LIST_KEPT: usize = 1024;

/// The list a refresh puts the write watch's answer in
/// ([`Shadow::lend_asking_list`]): the copy's own, or a new one where
/// another thread holds it or `LEONIDA_WATCH_LIST_REUSE` is 0. What is in it
/// is never read before an asking fills it (`crate::watch::writes_into`
/// empties it first).
enum AskingList<'a> {
    Kept(std::sync::MutexGuard<'a, Vec<(usize, u64)>>),
    Own(Vec<(usize, u64)>),
}

impl std::ops::Deref for AskingList<'_> {
    type Target = Vec<(usize, u64)>;
    fn deref(&self) -> &Self::Target {
        match self {
            AskingList::Kept(list) => list,
            AskingList::Own(list) => list,
        }
    }
}

impl std::ops::DerefMut for AskingList<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            AskingList::Kept(list) => list,
            AskingList::Own(list) => list,
        }
    }
}

impl Drop for AskingList<'_> {
    fn drop(&mut self) {
        if let AskingList::Kept(list) = self
            && list.capacity() > ASKING_LIST_KEPT
        {
            list.clear();
            list.shrink_to(ASKING_LIST_KEPT);
        }
    }
}

/// The host heap a copy's buffer is placed in, from [`LEAD`] to its end,
/// and the buffers placed in it from another 64 KiB line on
/// ([`Shadow::on_element`]).
struct Lines {
    heap: windows::Win32::Graphics::Direct3D12::ID3D12Heap,
    /// The copy's buffer's bytes; the heap has [`LEAD`] more below them.
    bytes: u64,
    /// By the heap byte it starts at: the buffer from there to the heap's
    /// end. Made at the first view that needs it and kept while the copy
    /// stands.
    made: Mutex<Vec<(u64, ID3D12Resource)>>,
}

/// Bytes of a fed heap's host heap below its copy's buffer: two 64 KiB
/// lines, from which buffers start before the copy, for typed views in
/// its first lines off the copy's element grid (12-byte elements move
/// 4 bytes a line, so two lines below reach every dword) ([`grid_start`]).
const LEAD: u64 = 2 << 16;

/// For a view `offset` bytes into a copy placed `lead` bytes into its host
/// heap, with elements of `element` bytes: the heap byte, on a 64 KiB line
/// and not the copy's own first byte, from which a buffer has the view's
/// first byte a whole number of elements in. Lines above the copy's start
/// are tried before those below it, nearest first. `None` if no line up to
/// the view's byte has it, or `element` is 0.
fn grid_start(offset: u64, element: u64, lead: u64) -> Option<u64> {
    const LINE: u64 = 1 << 16;
    if element == 0 {
        return None;
    }
    let at = lead.checked_add(offset)?;
    // The grid repeats within `element` lines either way.
    let above = (1..element).map(|k| lead + k * LINE);
    let below = (1..element).filter_map(|k| lead.checked_sub(k * LINE));
    above.chain(below).find(|&from| from <= at && (at - from).is_multiple_of(element))
}

/// What a copy in the card's memory ([`cards`]) has beside the buffer
/// shaders see.
struct Card {
    /// The CPU's side, in the PC's memory: what `data` maps. Title memory
    /// is copied into it as into any copy, and what changed in it goes to
    /// the card's side before the next submission.
    staging: ID3D12Resource,
    /// The card side's bytes as they were when the submission's shaders
    /// started, in the card's memory too: made when shader writes are
    /// first declared for the copy, and compared with the card's side, on
    /// the card, after each submission that declares some.
    before: Mutex<Option<ID3D12Resource>>,
    /// Offsets of the copy whose bytes changed on the CPU's side and have
    /// not gone to the card's side yet.
    dirty: Mutex<Vec<(usize, usize)>>,
    /// The offsets that went from `dirty` to the card's side, each with the number of the send that took it
    /// ([`card_dirty`]), kept until a fetch sent after it has been merged.
    /// Locked inside `dirty`'s lock.
    sent: Mutex<Vec<(usize, usize, u64)>>,
    /// The buffers' bytes (the title buffer's, rounded up to 64 KiB).
    size: u64,
}

/// Small title buffers' copies (under [`CARD_LEAST`]), alive
/// (they stay in the PC's memory). Then, since the frame-rate line that
/// last logged them (it takes them): 1/2 copies asked for (bound, or brought
/// up to date) in the card's memory and in the PC's only.
pub(crate) static SMALL: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Since the last frame line, why `Shadow::merge_under_writes` asked for
/// a settle: the copy not write-watched, the journal could not say what
/// the title wrote, no snapshot, more changed runs than a submission
/// takes for copies in the card's memory.
pub(crate) static MERGE_SETTLES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The host copies of big title buffers are in the card's own memory
/// (since one run showed it holds: the BVH skinning list went from 50.5 to
/// 4.5 ms on the card).
///
/// Every host copy was a buffer in the PC's memory that the card reads
/// and writes over the bus, so that our code can fill it and compare it.
/// The title's shaders read almost all their buffer data from a few big
/// title buffers (in the gameplay frame of one run, 190-330 MB of distinct
/// ranges of the 174 MB heap per list against 0-13 MB elsewhere), and a
/// skinning dispatch of ONE group of 32 threads took 1.8 ms on the card:
/// the time of some 170 loads one after the other, not of the
/// arithmetic.
///
/// A title buffer of [`CARD_LEAST`] bytes or more has two
/// sides. Shaders see `Shadow::buffer`, in the card's memory. The CPU's
/// side (`Card::staging`, what `Shadow::data` maps) takes title memory as
/// before, and the ranges that changed in it are copied to the card's side
/// before each submission (`Host::card_before`). What shaders wrote is
/// found on the card: after the submission's lists a compute pass of ours
/// compares each declared range, by 64 KiB piece, with the card side's
/// bytes from before (`Card::before`), and only the pieces that differ are
/// fetched and merged into title memory, byte by byte as
/// [`Shadow::copy_back_with`] does (`Host::card_back`, [`Shadow::card_merge`]).
/// No snapshot is taken and nothing is compared on the CPU for such a copy.
///
/// What it assumes: shaders write a copy only in
/// ranges declared as written. A write outside them is seen by later
/// shaders, as before, and goes back to the title the next time a declared
/// range holds its piece (before: never).
///
/// The smallest title buffer whose copy goes to the card's memory, in
/// bytes. One run's gameplay has ten title buffers of 16 MiB or more, 494
/// MB, and 1,650 MB of the card's budget free. From 1 MiB up and 1,024 MB
/// in all ([`CARD_MOST`]; it was 16 and 512): the shader writes of the
/// smaller buffers are then found by the card's hashes too, and with that
/// the first room's walls were drawn in every run.
pub(crate) const CARD_LEAST: u64 = 1 << 20;
/// The most bytes of copies in the card's memory (their "before" twins not
/// counted: a copy shaders write takes its size twice).
pub(crate) const CARD_MOST: u64 = 1024 << 20;

/// Bytes alive of copies' card sides, and of their "before" twins.
static CARD_BYTES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The copies in the card's memory.
static CARDED: Mutex<Vec<std::sync::Weak<Shadow>>> = Mutex::new(Vec::new());

/// Since the last frame line: bytes copied to card sides and the ranges
/// they were; pieces compared on the card, pieces fetched and their
/// bytes; the waits for the card the fetches added and their microseconds.
pub(crate) static CARD_STATS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

/// [`CARD_STATS`], taken; then the copies in the card's memory, their
/// bytes and their "before" twins' bytes.
pub(crate) fn card_stats() -> [u64; 10] {
    let mut out = [0u64; 10];
    for (i, stat) in CARD_STATS.iter().enumerate() {
        out[i] = stat.swap(0, Ordering::Relaxed);
    }
    out[7] = CARDED.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|w| w.strong_count() > 0).count() as u64;
    out[8] = CARD_BYTES[0].load(Ordering::Relaxed);
    out[9] = CARD_BYTES[1].load(Ordering::Relaxed);
    out
}

/// The bytes of the hashes kept on the card for a copy of `size` bytes: 16
/// for each 64 KiB piece (a copy that does not start on a piece boundary
/// has one piece more).
pub(crate) fn card_hash_bytes(size: u64) -> u64 {
    (size / PIECE as u64 + 2) * 16
}

/// A buffer of `size` bytes in the card's memory for a title buffer's
/// copy, if the copy is to be there: the size is at least [`CARD_LEAST`]
/// and below 1 GiB (the compare counts in 32 bits), and the
/// host has what it takes (`Host::card_ready`). `spilled`: set where it was
/// refused for want of room alone.
fn card_for(size: u64, spilled: &mut bool) -> Option<ID3D12Resource> {
    let (least, most) = (CARD_LEAST, CARD_MOST);
    if size < least || size >= 1 << 30 {
        return None;
    }
    let host = host()?;
    if !host.card_ready() {
        return None;
    }
    // Below the host RAM floor (Kelvaroq 0091/0099, ported) a new card
    // copy is not made either: the copy stays on the host. Uploads that
    // return host memory are never gated on this.
    if !crate::host::host_ram_ok() {
        return None;
    }
    // Only while the card has room by the layer's budget
    // (`crate::cardmem::may_place`), and [`CARD_MOST`] at most.
    if !crate::cardmem::may_place(size) {
        *spilled = true;
        return None;
    }
    if CARD_BYTES[0].fetch_add(size, Ordering::Relaxed) + size > most {
        CARD_BYTES[0].fetch_sub(size, Ordering::Relaxed);
        *spilled = true;
        return None;
    }
    let buffer = host.uav_buffer(crate::hostmem::Pool::Copies, size);
    if buffer.is_none() {
        CARD_BYTES[0].fetch_sub(size, Ordering::Relaxed);
    }
    buffer
}

/// The most bytes of windows outside buffers whose copies are buffers in
/// the card's memory that the CPU maps (a GPU upload heap: write-combined
/// over the large BAR): 4,096 MB.
///
/// Windows hold what draws and dispatches read from the title's own
/// allocator (root views, vertices, indices, views of memory): one run had
/// 1,452 of them alive, 5,976 MB, every one in the PC's memory, so every
/// such read crossed the bus (the walks' page directory, in that memory,
/// cost the walks 71 ms a frame against 12 in the card's). A mapped window
/// is one buffer: the refresh copies title memory into it as before, the
/// stores going over the bus as the card's copies do now ("sent up"), and
/// shaders read it in the card's memory. Nothing is staged, hashed or sent.
///
/// What it needs is that the CPU never reads the copy: the refresh writes
/// it, and the paths that read a copy are those for shader writes (the
/// snapshot before a submission, the compare and copy-back after), which
/// windows do not take (that run: "0.0 MB compared in 0 ranges of windows outside
/// buffers"; counted on the memory line if one does: it works, slowly),
/// and diagnostics.
///
/// A window is mapped while the bytes are under this number and the card
/// has room by the layer's budget, as for title buffers (`card_for`).
const WINDOW_MAPPED_MOST: u64 = 4096 << 20;

/// Mapped windows ([`WINDOW_MAPPED_MOST`]): bytes alive, windows made,
/// windows left in the PC's memory for room, and declarations of shader
/// writes to them (each makes the CPU read the copy over the bus).
pub(crate) static MAPPED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Bytes the CPU read from copies mapped in the card's memory (`data` of a
/// copy with `mapped`, write-combined over the bus) since the last
/// frame-rate line, by caller: a snapshot of a declared range (0), the
/// compare of the relay's landing and of a waited-for submission (1,
/// `find_all`), unused (2), the relay's merge (3), diagnostics (4:
/// `cpu_side`).
pub(crate) static MAPPED_READ: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// Counts `bytes` read by the CPU from a mapped copy, for `caller` of
/// [`MAPPED_READ`].
fn mapped_read(caller: usize, bytes: usize) {
    MAPPED_READ[caller].fetch_add(bytes as u64, Ordering::Relaxed);
}

/// What can lose or spoil bytes shaders wrote between their submission
/// and its landing, counted since the last frame-rate line (each also said
/// in a warning, the first few times):
///
/// 0. a declared range released (no longer closed to refreshes, its
///    snapshot free to be given back or taken again) by a landing flight
///    while another flight still in the air declared it too
///    (`crate::host`'s landing);
/// 1. a range a landing flight would have released twice, once as a range
///    its shaders write and once as a range its card copies write (it is
///    released once);
/// 2. a snapshot given back with parts still noted for
///    [`take_snapshots`] (they would be copied into memory handed to
///    another copy, and the range compared with nothing);
/// 3. unused;
/// 4. a landing's compare or merge of a declared range of a copy in the
///    PC's memory that found no snapshot: what shaders wrote there is not
///    put back;
/// 5. pieces a landing's merge left because title memory was not there
///    (for a copy in the card's memory: its CPU side took the card's bytes
///    and title memory did not);
/// 6. snapshot parts taken by [`take_snapshots`] (for scale);
/// 7. 4 KiB pieces of our writes into title memory
///    (`crate::host::write_mapped`) that failed: a page not there, or one
///    guarded again between its opening and the write
///    (`crate::watch::our_write`).
pub(crate) static RACE: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

/// Counts one of [`RACE`]'s kinds and, the first eight times of each,
/// says it with `what`.
pub(crate) fn race(kind: usize, what: impl FnOnce() -> String) {
    let n = RACE[kind].fetch_add(1, Ordering::Relaxed);
    static SAID: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
    if kind != 6 && SAID[kind].fetch_add(1, Ordering::Relaxed) < 8 {
        tracing::warn!(kind, count = n + 1, "shader-written bytes at risk: {}", what());
    }
}

/// A buffer of `size` bytes in the card's memory that the CPU maps, for a
/// window, if it is to be there ([`WINDOW_MAPPED_MOST`]). `spilled`: set
/// where a host that could was refused for want of room.
fn window_mapped_for(size: u64, spilled: &mut bool) -> Option<(ID3D12Resource, *mut u8)> {
    let host = host()?;
    let room = crate::cardmem::may_place(size);
    if !room || MAPPED[0].fetch_add(size, Ordering::Relaxed) + size > WINDOW_MAPPED_MOST {
        if room {
            MAPPED[0].fetch_sub(size, Ordering::Relaxed);
        }
        MAPPED[2].fetch_add(1, Ordering::Relaxed);
        *spilled = crate::cardmem::placeline::enabled() && host.card_mapped_kind().is_some();
        return None;
    }
    let made = host.card_mapped_buffer_as(crate::hostmem::Pool::Copies, size, true);
    if made.is_none() {
        MAPPED[0].fetch_sub(size, Ordering::Relaxed);
    } else {
        MAPPED[1].fetch_add(1, Ordering::Relaxed);
    }
    made
}

/// The most bytes of host copies alive in card memory the CPU maps
/// (`LEONIDA_HOSTCOPY_INPLACE`): past it copies are made and fed as before.
const HOSTCOPY_INPLACE_MOST: u64 = 1 << 30;

/// Bytes of such copies alive (on 64 KiB each): counted when one is made
/// ([`mapped_host_copy`]), given back when it is dropped
/// (`impl Drop for Shadow`).
pub(crate) static HOSTCOPY_LIVE: crate::cardwrite::Live = crate::cardwrite::Live::new();

/// Such copies made since the start, and those not made by reason.
pub(crate) static HOSTCOPY_INPLACE: crate::cardwrite::Tally = crate::cardwrite::Tally::new();

/// Which host copy is asked for in card memory the CPU maps.
#[derive(Clone, Copy)]
enum MappedCopy {
    /// A buffer object's ([`Shadow::uploaded_copy`]); `reuse`: its range in
    /// a shared heap may have been placed before. Such a range is zeroed
    /// when the buffer is placed, but for its first `first` bytes: those
    /// the copy's first upload writes, under [`OWNED_SENDS`] taken before
    /// the copy is stored where another thread finds it ([`first_sends`],
    /// [`upload_in_place`]). 0 where no such upload follows.
    Object { reuse: bool, first: u64 },
    /// A taken buffer's ([`Shadow::owned_copy`]).
    Taken,
}

/// Whether [`Shadow::owned_copy`] asks for its copy in card memory the CPU
/// maps: of a taken buffer (`taken`; no window, no other memory the GPU
/// owns: nothing uploads to those) that is no readback object (`readback`:
/// its uploads go on the graphics queue behind their writers, as before).
fn taken_in_place(taken: bool, readback: bool) -> bool {
    taken && !readback
}

/// With `asked` (`LEONIDA_HOSTCOPY_INPLACE`): a host copy's buffer of
/// `size` bytes (`crate::ownedslab::width`) in card memory the CPU maps, its mapping
/// (written, never read: `crate::cardwrite`), and its place in a shared
/// heap if it has one. Zeroed, but for the bytes a buffer object's copy
/// says its first upload writes, in a range placed before
/// ([`MappedCopy::Object`]). `None`, counted by reason and said the first
/// time, where it is not to be there (`crate::cardwrite::route`: no such
/// heaps, the NVAPI route, Wine, past [`HOSTCOPY_INPLACE_MOST`] alive, no
/// room on the card) or the host refused: the caller makes the copy as
/// before. The bytes are counted alive ([`HOSTCOPY_LIVE`]) until the copy
/// that takes the mapping is dropped (`impl Drop for Shadow`): the caller
/// puts it in a copy with nothing that can fail in between.
fn mapped_host_copy(
    asked: bool,
    size: u64,
    kind: MappedCopy,
) -> Option<(ID3D12Resource, crate::cardwrite::CardBytes, Option<crate::ownedslab::Placed>)> {
    mapped_host_copy_capped(asked, size, kind, HOSTCOPY_INPLACE_MOST)
}

/// [`mapped_host_copy`] with `most`, the most bytes of such copies alive (a
/// test hands a cap of its own to see each refusal).
fn mapped_host_copy_capped(
    asked: bool,
    size: u64,
    kind: MappedCopy,
    most: u64,
) -> Option<(ID3D12Resource, crate::cardwrite::CardBytes, Option<crate::ownedslab::Placed>)> {
    if !asked {
        return None;
    }
    let host = host()?;
    let (reuse, written, enhanced) = match kind {
        MappedCopy::Object { reuse, first } => (reuse, first, false),
        MappedCopy::Taken => (false, 0, true),
    };
    let room = || crate::cardmem::may_place(size);
    counted_mapped(&HOSTCOPY_LIVE, &HOSTCOPY_INPLACE, size, most, host.card_mapped_kind(), crate::host::on_wine(), room, || {
        // Each kind by the creation call it has outside card memory the
        // CPU maps, so its barrier model is the same: placed with other
        // such copies when small, else committed.
        crate::ownedslab::mapped_copy(size, reuse, written, enhanced).map(|(buffer, card, placed)| (buffer, card, Some(placed))).or_else(|| {
            let committed = if enhanced {
                host.owned_title_buffer_mapped(size)
            } else {
                host.uav_buffer_mapped(crate::hostmem::Pool::Copies, size)
            };
            committed.map(|(buffer, card)| (buffer, card, None))
        })
    })
}

/// What `make` makes, a host copy of `size` bytes in card memory the CPU
/// maps, counted around it: asked only where the copy may be there
/// (`crate::cardwrite::route` with the host's `kind` of such memory and
/// `wine`, then `most` bytes alive at most in `live`, then `room` on the
/// card), its bytes counted alive in `live` from the cap's answer on.
/// `None`, counted in `tally` by reason and said the first time, where it
/// may not be there or `make` made nothing (the host refused the heap, the
/// buffer or the mapping): the bytes the cap counted are then given back,
/// whichever of the two came after it. The counts and the host's answers
/// are the caller's, so that a test sees each way out with its own.
#[allow(clippy::too_many_arguments)]
fn counted_mapped<T>(
    live: &crate::cardwrite::Live,
    tally: &crate::cardwrite::Tally,
    size: u64,
    most: u64,
    kind: Option<crate::cardwrite::MappedKind>,
    wine: bool,
    room: impl FnOnce() -> bool,
    make: impl FnOnce() -> Option<T>,
) -> Option<T> {
    use crate::cardwrite::Refused;
    let refuse = |why: Refused| {
        if tally.refused(why) {
            tracing::info!(
                size,
                "host copies: one not made in card memory the CPU maps ({}): made and fed as before (said once)",
                why.words()
            );
        }
    };
    if let Err(why) = crate::cardwrite::route(kind, wine, || live.reserve(size, most), room) {
        // The cap passed and counted the bytes; the room then refused them.
        if why == Refused::NoRoom {
            live.release(size);
        }
        refuse(why);
        return None;
    }
    let made = make();
    if made.is_none() {
        live.release(size);
        refuse(Refused::Host);
    } else {
        tally.made(size);
    }
    made
}

/// The copies in the card's memory whose CPU side changed since they were
/// last asked: each with the changed offsets, in order and joined where
/// they touch. The ranges are taken: the caller copies them to the card's
/// side (`Host::card_before`).
///
/// `sent_as` is the number of the send that takes them
/// (`crate::host`'s order of the queue): each range is noted with it, in
/// the same lock that took it, so that a merge of pieces fetched before
/// that send knows the card did not hold these bytes yet
/// ([`Shadow::card_merge_relay`]). Notes of sends that every fetch still to
/// be merged came after are dropped.
pub(crate) fn card_dirty(sent_as: u64) -> Vec<(Arc<Shadow>, Vec<(usize, usize)>)> {
    let mut out = Vec::new();
    let mut carded = CARDED.lock().unwrap_or_else(|e| e.into_inner());
    let fetched = RELAY_FETCHED.load(Ordering::Acquire);
    carded.retain(|weak| {
        let Some(shadow) = weak.upgrade() else {
            return false;
        };
        let ranges = shadow
            .card
            .as_ref()
            .map(|c| {
                let mut dirty = c.dirty.lock().unwrap_or_else(|e| e.into_inner());
                let ranges = std::mem::take(&mut *dirty);
                let mut sent = c.sent.lock().unwrap_or_else(|e| e.into_inner());
                sent.retain(|s| s.2 > fetched);
                sent.extend(ranges.iter().map(|&(a, b)| (a, b, sent_as)));
                ranges
            })
            .unwrap_or_default();
        if !ranges.is_empty() {
            out.push((shadow, joined(ranges)));
        }
        true
    });
    out
}

/// Ranges in order, those that overlap or touch as one.
pub(crate) fn joined(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    ranges.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (from, to) in ranges {
        match out.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => out.push((from, to)),
        }
    }
    out
}

/// A declared range of a copy in the card's memory, as the compare on the
/// card takes it: its offsets in the copy, its first 64 KiB piece (pieces
/// are cut at multiples of 64 KiB of title memory; piece 0 holds offset
/// 0), how many pieces hold it, and where the copy starts in piece 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CardSpan {
    pub(crate) from: u32,
    pub(crate) to: u32,
    pub(crate) first: u32,
    pub(crate) pieces: u32,
    pub(crate) skew: u32,
}

/// [`CardSpan`] for offsets `[from, to)` (`from < to`) of a copy of title
/// memory from `start` on.
fn card_span_of(start: usize, from: usize, to: usize) -> CardSpan {
    let pieces = pieces_of(start, from, to);
    CardSpan {
        from: from as u32,
        to: to as u32,
        first: pieces.start as u32,
        pieces: pieces.len() as u32,
        skew: (start % PIECE) as u32,
    }
}

/// The offsets of piece `i` of `span` that lie in the span, for a copy of
/// `len` bytes of title memory from `start` on: what is fetched and merged
/// of a piece the compare found differing.
fn card_piece_of(start: usize, len: usize, span: &CardSpan, i: u32) -> (usize, usize) {
    let (lo, hi) = piece_at(start, len, (span.first + i) as usize);
    (lo.max(span.from as usize), hi.min(span.to as usize))
}

/// The submission being prepared (its number among those started): what
/// [`Shadow::writing`] counts a declared range for ([`Flights`]).
static PREPARED: AtomicU64 = AtomicU64::new(0);

/// A submission's preparing begins (`crate::host`, under the submission
/// lock).
pub(crate) fn preparing(number: u64) {
    PREPARED.store(number, Ordering::Relaxed);
}

/// The number of the last send of changed ranges to the
/// card (`crate::host`'s order of the queue) that every fetch still to be
/// merged came after. Notes of sends up to it are of no use any more.
static RELAY_FETCHED: AtomicU64 = AtomicU64::new(0);

/// A fetch sent after send `number` is the oldest one that may still be
/// merged ([`RELAY_FETCHED`]).
pub(crate) fn relay_fetched(number: u64) {
    RELAY_FETCHED.fetch_max(number, Ordering::AcqRel);
}

/// How many submissions that are not copied back yet declared each range shaders may be writing (range, count, the last
/// submission that declared it).
///
/// Without it a range declared by two flights was one entry, and the end
/// of the first flight's copy-back removed it while the second was still
/// writing: the next refresh would have put title bytes over what the
/// second flight's shaders were writing.
///
/// A map by range (one run: a list searched from the start at each of the
/// 6,900 declarations a frame, with every flight in the air holding its
/// ranges once the settles were gone).
/// A copy's ranges shaders may be writing ([`Shadow::writing`]), in the
/// order declared, with a set of them: whether a range is there already is
/// asked at every declaration (6,900 a frame in that run), and a list of the
/// ranges of every flight in the air was searched from the start each
/// time.
///
/// `closed` holds the ranges declared only by [`Shadow::closing`]: closed
/// to refreshes and with no snapshot (nothing of them is put back).
#[derive(Default)]
struct Pending {
    list: Vec<(usize, usize)>,
    set: crate::host::FastSet<(usize, usize)>,
    closed: crate::host::FastSet<(usize, usize)>,
}

impl Pending {
    fn contains(&self, range: &(usize, usize)) -> bool {
        self.set.contains(range)
    }

    fn push(&mut self, range: (usize, usize)) {
        if self.set.insert(range) {
            self.list.push(range);
        }
    }

    fn retain(&mut self, mut keep: impl FnMut(&(usize, usize)) -> bool) {
        let (set, closed) = (&mut self.set, &mut self.closed);
        self.list.retain(|r| {
            let kept = keep(r);
            if !kept {
                set.remove(r);
                closed.remove(r);
            }
            kept
        });
    }

    /// Whether `range` is declared only as closed ([`Shadow::closing`]).
    fn closed(&self, range: &(usize, usize)) -> bool {
        !self.closed.is_empty() && self.closed.contains(range)
    }
}

impl std::ops::Deref for Pending {
    type Target = [(usize, usize)];
    fn deref(&self) -> &[(usize, usize)] {
        &self.list
    }
}

#[derive(Default)]
struct Flights(crate::host::FastMap<(usize, usize), (u32, u64)>);

impl Flights {
    /// Submission `number` declares `range`: counted once for it, however
    /// often it declares it.
    fn declare(&mut self, range: (usize, usize), number: u64) {
        let f = self.0.entry(range).or_insert((0, 0));
        if f.0 == 0 || f.1 != number {
            f.0 += 1;
            f.1 = number;
        }
    }

    /// One submission that declared `ranges` (each once) is copied back:
    /// the ranges no other submission still holds.
    fn done(&mut self, ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
        let mut free = Vec::new();
        for range in ranges {
            match self.0.get_mut(range) {
                Some(f) => {
                    f.0 = f.0.saturating_sub(1);
                    if f.0 == 0 {
                        self.0.remove(range);
                        free.push(*range);
                    }
                }
                // Not counted (declared before anything counted): free.
                None => free.push(*range),
            }
        }
        free
    }
}

/// The merge of what the card wrote in a stretch of a copy. `now` is what
/// the card's memory holds there, read once; `was` is the copy's reference
/// for the stretch (its snapshot, or the CPU's side of a copy in the card's
/// memory): what the card's memory held when it was last looked at;
/// `title` is title memory as just read. Every byte the card changed
/// (`now` differs from `was`) goes into `title`; every other byte of
/// `title` keeps what was read, so a byte the title wrote and the card did
/// not keeps the title's value. The runs of changed bytes that title memory
/// did not already hold are added to `runs`, as (offset in the stretch plus
/// `at`, bytes): those, and only those, are stored into title memory
/// ([`store_runs`]). A byte between them is not stored, not even with the
/// value just read: a title thread may write it between the read and the
/// store, and nothing excludes it (title writes to write-watched memory
/// fault nowhere), so the store would undo the title's write.
///
/// Nothing is stored into `now`'s source here, and the relay's callers
/// store nothing there: the card may be writing it for a later flight at
/// this moment, and a store there, even of the value just read, could undo
/// that write. Each caller sets the reference itself. (The merge of a
/// waited-for submission stores the merged stretch back into the copy.)
fn merge_piece(now: &[u8], was: &[u8], title: &mut [u8], at: usize, runs: &mut Vec<(usize, usize)>) {
    for (a, n) in changed_runs(now, was) {
        let (card, title) = (&now[a..a + n], &mut title[a..a + n]);
        if title != card {
            title.copy_from_slice(card);
            runs.push((at + a, n));
        }
    }
}

/// Stores the runs of a merge ([`merge_piece`]) into title memory: `runs`
/// are (offset, bytes) in `bytes`, whose offset 0 is title address `start`,
/// in order. One [`crate::watch::our_write`] over the runs' cover, from the
/// first run's first byte to the last run's last: the notices of a layer
/// write (final ranges, buffer objects, the title's textures, the fed heap)
/// and the opening of the guarded blocks are made once for the cover, under
/// one hold of the guards' lock, and the runs are written one by one
/// inside it. The notices over the cover are more than was stored, never
/// less: each only makes its consumer take title memory again. The bytes
/// between runs are not written, so the kernel's write watch marks only
/// the pages of runs; a title write between them marks its own.
///
/// What it costs: one kernel write (`crate::host::write_mapped`) per run,
/// all of them inside the one hold of the guards' lock, which a title
/// write to a guarded block anywhere waits for. A stretch of values the
/// card changed in some bytes and not others (floats whose high byte
/// stays) is a run every few bytes ([`STORED`] counts them). The bytes
/// stored.
fn store_runs(start: usize, bytes: &[u8], runs: &[(usize, usize)]) -> usize {
    let (Some(&(first, _)), Some(&(last, n))) = (runs.first(), runs.last()) else {
        return 0;
    };
    crate::watch::our_write(start + first, last + n - first, || {
        for &(a, n) in runs {
            crate::host::write_mapped((start + a) as *mut u8, bytes[a..a + n].as_ptr(), n);
        }
    });
    let stored: usize = runs.iter().map(|&(_, n)| n).sum();
    #[cfg(feature = "diagnostics")]
    for (count, v) in STORED.iter().zip([1, runs.len(), last + n - first, stored]) {
        count.fetch_add(v as u64, Ordering::Relaxed);
    }
    stored
}

/// The title memory a merge reads and stores into, around the buffers the GPU
/// owns there (taken, `crate::wcheap`): their title bytes are not what the card
/// holds, and what a copy's refreshes leave alone ([`Shadow::takes_in`]) its
/// merges do too. A window over title memory lies over many of them, and the
/// stretch from the first byte the card changed to the last was read over them
/// (an error each time, `crate::regions::stale_read`) and told as written
/// ([`crate::watch::our_write`]), a run that went on into one stored there. From
/// the reading to the last store no buffer is taken (`crate::regions::hold_takes`):
/// one made and filled by the title between the two would have had the card's
/// older bytes put over its own, and its copy is made from those.
///
/// (origin: NOTICE.md)
struct Merging {
    /// The address of the stretch's first byte.
    start: usize,
    /// The buffers left alone, in address order.
    taken: Vec<(usize, usize)>,
    _held: Option<std::sync::RwLockReadGuard<'static, ()>>,
}

impl Merging {
    /// Reads title memory from `start` on into `title`; where a taken buffer
    /// lies, `title` gets `card`'s bytes (what the merge puts in: it finds
    /// nothing to store there). `None` if a part beside them is not there.
    fn read(start: usize, title: &mut [u8], card: &[u8]) -> Option<Merging> {
        Merging::read_as(crate::perf_flags::merge_around_taken(), start, title, card)
    }

    fn read_as(around: bool, start: usize, title: &mut [u8], card: &[u8]) -> Option<Merging> {
        let read = |from: usize, title: &mut [u8]| crate::host::read_into(from as *const u8, title);
        if !around {
            return read(start, title).then_some(Merging { start, taken: Vec::new(), _held: None });
        }
        let held = Some(crate::regions::hold_takes());
        let taken = crate::regions::taken_spans(start, title.len());
        if taken.is_empty() {
            return read(start, title).then_some(Merging { start, taken, _held: held });
        }
        // At one go, the buffers' bytes with the others (a read for each part between 40 buffers took half as long
        // again as the whole merge); part by part only where a page is missing, which may be one of theirs.
        let end = start + title.len();
        if !crate::host::read_title(start as *const u8, title)
            && !outside(start, end, taken.clone()).into_iter().all(|(a, b)| read(a, &mut title[a - start..b - start]))
        {
            return None;
        }
        let mut left = 0;
        for &(a, b) in &taken {
            let theirs = a.max(start) - start..b.min(end) - start;
            left += theirs.len();
            title[theirs.clone()].copy_from_slice(&card[theirs]);
        }
        crate::regions::merged_around(start, title.len(), left);
        Some(Merging { start, taken, _held: held })
    }

    /// [`store_runs`] of the merged stretch `bytes`, once for each part
    /// between the taken buffers: a run that goes on over one is cut there,
    /// and nothing over one is told as written.
    fn store(self, bytes: &[u8], runs: &[(usize, usize)]) -> usize {
        if self.taken.is_empty() || runs.is_empty() {
            return store_runs(self.start, bytes, runs);
        }
        let (mut stored, mut next, mut part) = (0, 0, Vec::new());
        for (a, b) in outside(self.start, self.start + bytes.len(), self.taken) {
            let (a, b) = (a - self.start, b - self.start);
            part.clear();
            while let Some(&(at, n)) = runs.get(next) {
                let (lo, hi) = (at.max(a), (at + n).min(b));
                if lo < hi {
                    part.push((lo, hi - lo));
                }
                if at + n > b {
                    // Goes on past this part: looked at again for the next.
                    break;
                }
                next += 1;
            }
            stored += store_runs(self.start, bytes, &part);
        }
        stored
    }
}

/// Diagnostics, since the last frame-rate line, of [`store_runs`]: stores,
/// their runs, the bytes from each store's first run to its last, and the
/// bytes stored ([`back_line`] says them).
#[cfg(feature = "diagnostics")]
static STORED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// `[from, to)` without the ranges of `skip`, in order.
pub(crate) fn outside(from: usize, to: usize, mut skip: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    skip.sort_unstable();
    let mut out = Vec::new();
    let mut at = from;
    for (a, b) in skip {
        if b <= at {
            continue;
        }
        if a >= to {
            break;
        }
        if a > at {
            out.push((at, a));
        }
        at = at.max(b);
    }
    if at < to {
        out.push((at, to));
    }
    out
}

/// Snapshot memory kept for reuse (already touched, so no page faults).
static POOL: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

/// An empty buffer with room for `n` bytes, from the pool if it has one
/// of about that size: a small copy's snapshot took the 174 MB buffer kept
/// for the big heap's, which then got another, until eight of them were
/// reserved (1.4 GB in one run).
fn pooled(n: usize) -> Vec<u8> {
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    let most = n.saturating_mul(4).max(1 << 20);
    let fit = pool
        .iter()
        .enumerate()
        .filter(|(_, v)| v.capacity() >= n && v.capacity() <= most)
        .min_by_key(|(_, v)| v.capacity())
        .map(|(i, _)| i);
    let mut v = match fit {
        Some(i) => pool.swap_remove(i),
        None => Vec::with_capacity(n),
    };
    v.clear();
    v
}

/// Maximum total capacity (64 MiB) and single-buffer ceiling retained in [`POOL`].
const SNAPSHOT_POOL_KEPT: usize = 64 << 20;

/// Returns a snapshot buffer to the pool: refuses zero-capacity buffers and
/// single buffers larger than [`SNAPSHOT_POOL_KEPT`], keeps at most 8 buffers
/// totaling at most [`SNAPSHOT_POOL_KEPT`] bytes, and drops evictions outside
/// [`POOL`]'s lock.
fn give_back(v: Vec<u8>) {
    if v.capacity() == 0 || v.capacity() > SNAPSHOT_POOL_KEPT {
        return;
    }
    let dropped = {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        pool.push(v);
        pool.sort_by_key(|v| std::cmp::Reverse(v.capacity()));
        let mut dropped = if pool.len() > 8 {
            pool.drain(8..).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let mut total = 0usize;
        let mut i = 0;
        while i < pool.len() {
            let next = total.saturating_add(pool[i].capacity());
            if next <= SNAPSHOT_POOL_KEPT {
                total = next;
                i += 1;
            } else {
                dropped.push(pool.remove(i));
            }
        }
        dropped
    };
    drop(dropped);
}

const NOT_WATCHED: u8 = 2;

// Fixed-size equality compiles to two SIMD comparisons on Windows x64.
// Only the first or last unequal chunk needs a byte-wise search.
const DIFF_CHUNK: usize = 32;

/// Where `a` and `b` first differ within their common length.
fn first_difference(a: &[u8], b: &[u8]) -> Option<usize> {
    let len = a.len().min(b.len());
    let (a_chunks, a_tail) = a[..len].as_chunks::<DIFF_CHUNK>();
    let (b_chunks, b_tail) = b[..len].as_chunks::<DIFF_CHUNK>();
    let (offset, a, b) = match a_chunks.iter().zip(b_chunks).position(|(x, y)| x != y) {
        Some(i) => (i * DIFF_CHUNK, &a_chunks[i][..], &b_chunks[i][..]),
        None => (len - a_tail.len(), a_tail, b_tail),
    };
    a.iter().zip(b).position(|(x, y)| x != y).map(|i| offset + i)
}

/// Where `a` and `b` last differ within their common length.
fn last_difference(a: &[u8], b: &[u8]) -> Option<usize> {
    let len = a.len().min(b.len());
    let (a_chunks, a_tail) = a[..len].as_chunks::<DIFF_CHUNK>();
    let (b_chunks, b_tail) = b[..len].as_chunks::<DIFF_CHUNK>();
    if let Some(i) = a_tail.iter().zip(b_tail).rposition(|(x, y)| x != y) {
        return Some(len - a_tail.len() + i);
    }
    let chunk = a_chunks.iter().zip(b_chunks).rposition(|(x, y)| x != y)?;
    a_chunks[chunk]
        .iter()
        .zip(&b_chunks[chunk])
        .rposition(|(x, y)| x != y)
        .map(|i| chunk * DIFF_CHUNK + i)
}

/// The unit shader writes are looked for and put back in.
const PIECE: usize = 64 << 10;

// The snapshots of a submission's shader-written ranges, and the compare
// that finds what the shaders wrote, run on several threads across ranges.
//
// Both ran range by range on the submitting thread, a range on several
// threads only if it was 16 MiB or more. The ranges left on the CPU's side
// since the big buffers went to the card are small and many: in one run,
// 7,024 declared ranges a frame, 375 MB of them compared after the card
// ran in 563 pieces of work, none of 16 MiB: 51 ms a frame of snapshots
// and 35 ms of comparing, one thread, bound by one core's memory speed.
//
// So a submission's snapshots are noted as it is prepared
// and taken together when its refreshes are done, just before it goes to
// the card ([`take_snapshots`]), and the compares of everything declared
// run together after the card ([`find_all`]), both cut into pieces of
// work of about 1 MiB for a few threads that are kept ([`wide`]). The
// bytes taken and the bytes compared are the same ones: a range's bytes
// cannot change between the moment it is declared and the end of the
// preparing (a declared range is left alone by every refresh, the title's
// own copies write title memory and not the copy, and the card runs the
// lists only afterwards).

type Job = Box<dyn FnOnce() + Send>;

/// Threads kept for [`wide`]: what they are to do, a batch to each call
/// of it, and the word that there is something.
struct Workers {
    jobs: Mutex<Vec<WideBatch>>,
    more: std::sync::Condvar,
}

/// The jobs of one call of [`wide`] not yet taken: the call's number and
/// the jobs.
struct WideBatch {
    id: u64,
    jobs: std::collections::VecDeque<Job>,
}

thread_local! {
    /// This thread's calls of [`wide`] are counted apart ([`wide_behind`]).
    static WIDE_BEHIND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The calling thread's calls of [`wide`] are counted apart from the
/// submitting side's ([`WIDE_POOL`]: the thread that lands flights).
pub(crate) fn wide_behind() {
    WIDE_BEHIND.with(|b| b.set(true));
}

/// Since the last frame-rate line, of [`wide`] calls of more than one job:
/// calls of the submitting side and their wall time (microseconds), the
/// time those callers waited for the kept threads after their own jobs;
/// the same for calls from behind ([`wide_behind`]); jobs of another call
/// run by a caller.
static WIDE_POOL: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

/// [`WIDE_POOL`], taken.
#[cfg(feature = "diagnostics")]
pub(crate) fn wide_stats() -> [u64; 7] {
    std::array::from_fn(|i| WIDE_POOL[i].swap(0, Ordering::Relaxed))
}

/// The next job: the first batch's; empty batches are let go.
fn next_job(batches: &mut Vec<WideBatch>) -> Option<Job> {
    let pick = batches.iter().position(|b| !b.jobs.is_empty())?;
    let job = batches[pick].jobs.pop_front();
    batches.retain(|b| !b.jobs.is_empty());
    job
}

fn workers() -> &'static Workers {
    static WORKERS: std::sync::OnceLock<Workers> = std::sync::OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    let workers = WORKERS.get_or_init(|| Workers {
        jobs: Mutex::new(Vec::new()),
        more: std::sync::Condvar::new(),
    });
    STARTED.call_once(|| {
        let n = leonida_core::processors().map_or(4, |n| n.get() / 4).clamp(2, 6);
        for i in 0..n {
            let work = crate::ending::waited_for(move || {
                crate::host::frame_thread();
                let workers = WORKERS.get().expect("made above");
                loop {
                    let job = {
                        let mut jobs = workers.jobs.lock().unwrap_or_else(|e| e.into_inner());
                        let _noted = crate::stall::doing(crate::stall::Doing::Idle, 0);
                        loop {
                            if let Some(job) = next_job(&mut jobs) {
                                break job;
                            }
                            jobs = workers.more.wait(jobs).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    let _zone = leonida_tracy::zone!("refresh job");
                    job();
                }
            });
            let _ = std::thread::Builder::new().name(format!("leonida-wide-{i}")).spawn(work);
        }
    });
    workers
}

/// Runs `jobs` on the kept threads and on this one, and returns when all
/// of them are done. The jobs copy and compare memory; one that panics on a
/// kept thread ends the run (`crate::ending::waited_for`).
fn wide(jobs: Vec<Job>) {
    let _zone = leonida_tracy::zone!("refreshes spread over threads");
    if jobs.len() < 2 {
        for job in jobs {
            job();
        }
        return;
    }
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let id = CALLS.fetch_add(1, Ordering::Relaxed);
    let behind = WIDE_BEHIND.with(|b| b.get());
    let started = std::time::Instant::now();
    let workers = workers();
    let left = Arc::new((Mutex::new(jobs.len()), std::sync::Condvar::new()));
    {
        let mut queue = workers.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let jobs = jobs
            .into_iter()
            .map(|job| {
                let left = left.clone();
                Box::new(move || {
                    job();
                    let mut n = left.0.lock().unwrap_or_else(|e| e.into_inner());
                    *n -= 1;
                    if *n == 0 {
                        left.1.notify_all();
                    }
                }) as Job
            })
            .collect();
        queue.push(WideBatch { id, jobs });
    }
    workers.more.notify_all();
    loop {
        let job = {
            let mut queue = workers.jobs.lock().unwrap_or_else(|e| e.into_inner());
            // Whatever is at the head of the line.
            let foreign = queue.iter().position(|b| !b.jobs.is_empty()).is_some_and(|i| queue[i].id != id);
            let job = next_job(&mut queue);
            if foreign && job.is_some() {
                WIDE_POOL[6].fetch_add(1, Ordering::Relaxed);
            }
            job
        };
        match job {
            Some(job) => {
                let _zone = leonida_tracy::zone!("refresh job");
                job()
            }
            None => break,
        }
    }
    let ran = started.elapsed();
    let mut n = left.0.lock().unwrap_or_else(|e| e.into_inner());
    let _noted = crate::stall::doing(crate::stall::Doing::WideWait, *n as u64);
    while *n > 0 {
        n = left.1.wait(n).unwrap_or_else(|e| e.into_inner());
    }
    drop(n);
    let at = if behind { 3 } else { 0 };
    WIDE_POOL[at].fetch_add(1, Ordering::Relaxed);
    WIDE_POOL[at + 1].fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
    WIDE_POOL[at + 2].fetch_add(started.elapsed().saturating_sub(ran).as_micros() as u64, Ordering::Relaxed);
}

/// [`wide`], for the host's own work on host copies (a submission's
/// refreshes, the merge of what shaders wrote to card copies).
pub(crate) fn wide_run(jobs: Vec<Box<dyn FnOnce() + Send>>) {
    wide(jobs);
}

/// About this many bytes to a piece of work for [`wide`].
const WIDE_JOB: usize = 1 << 20;

/// The snapshots noted while a submission is prepared
/// (from, to, bytes), taken by [`take_snapshots`].
static SNAPS: Mutex<Vec<(usize, usize, usize)>> = Mutex::new(Vec::new());

/// When a submission's refreshes are done and before its lists go to the
/// card: takes the snapshots [`Shadow::writing`] noted.
pub(crate) fn take_snapshots() {
    let _zone = leonida_tracy::zone!("snapshots of ranges shaders may write");
    let snaps = std::mem::take(&mut *SNAPS.lock().unwrap_or_else(|e| e.into_inner()));
    if snaps.is_empty() {
        return;
    }
    RACE[6].fetch_add(snaps.len() as u64, Ordering::Relaxed);
    #[cfg(feature = "diagnostics")]
    let _timed = Timed(std::time::Instant::now(), 9);
    #[cfg(feature = "diagnostics")]
    SNAP_STATS[8].fetch_add(1, Ordering::Relaxed);
    wide(copy_jobs(snaps));
}

/// With [`cold_skip`], since the last frame-rate line: pages of 64 KiB refreshes
/// looked at one by one, and those they passed over.
static COLD_SKIP: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Tells the diagnostics which ranges a refresh copies, and whether for the
/// first time.
#[cfg(feature = "diagnostics")]
fn said_why(why: &[(usize, usize, bool)]) {
    for &(x, y, first) in why {
        crate::regions::why(x, y, if first { crate::regions::Why::First } else { crate::regions::Why::Written });
        crate::askwhy::said(y - x);
    }
}

/// Diagnostics, since the last frame-rate line: refreshes around declared
/// ranges ([`Shadow::update`]) and the gaps they refreshed.
#[cfg(feature = "diagnostics")]
static GAPS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// [`GAPS`], taken.
#[cfg(feature = "diagnostics")]
pub(crate) fn gaps_stats() -> [u64; 2] {
    std::array::from_fn(|i| GAPS[i].swap(0, Ordering::Relaxed))
}

/// Diagnostics, since the last frame-rate line, of [`Shadow::writing`]:
/// calls (0), declared ranges they found in the copy (1), microseconds
/// waiting for the lock of `pending` (2), of the flights' counts (3), of
/// `before` (4), (5 unused); snapshot buffers made (6) and
/// the microseconds that took (7); [`take_snapshots`] calls (8) and their
/// microseconds (9); bytes noted for snapshots (10); flights' counted
/// ranges the calls found (11); calls that found the snapshot's memory
/// without `before`'s lock (12).
#[cfg(feature = "diagnostics")]
static SNAP_STATS: [AtomicU64; 13] = [const { AtomicU64::new(0) }; 13];

/// [`SNAP_STATS`], taken.
#[cfg(feature = "diagnostics")]
pub(crate) fn snap_stats() -> [u64; 13] {
    std::array::from_fn(|i| SNAP_STATS[i].swap(0, Ordering::Relaxed))
}

/// Diagnostics: adds the microseconds since its start to [`SNAP_STATS`]'s
/// slot when dropped.
#[cfg(feature = "diagnostics")]
struct Timed(std::time::Instant, usize);

#[cfg(feature = "diagnostics")]
impl Drop for Timed {
    fn drop(&mut self) {
        SNAP_STATS[self.1].fetch_add(self.0.elapsed().as_micros() as u64, Ordering::Relaxed);
    }
}

/// `m` locked; with diagnostics, the time spent waiting for it (only when
/// it was held) counted in [`SNAP_STATS`]'s slot `slot`.
fn locked<T>(m: &Mutex<T>, slot: usize) -> std::sync::MutexGuard<'_, T> {
    match m.try_lock() {
        Ok(g) => g,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            #[cfg(feature = "diagnostics")]
            let waiting = std::time::Instant::now();
            let g = m.lock().unwrap_or_else(|e| e.into_inner());
            #[cfg(feature = "diagnostics")]
            SNAP_STATS[slot].fetch_add(waiting.elapsed().as_micros() as u64, Ordering::Relaxed);
            #[cfg(not(feature = "diagnostics"))]
            let _ = slot;
            g
        }
    }
}

/// `copies` (from, to, bytes) as pieces of work of about [`WIDE_JOB`]
/// bytes each: long ones cut, short ones together.
fn copy_jobs(copies: Vec<(usize, usize, usize)>) -> Vec<Job> {
    let mut jobs: Vec<Job> = Vec::new();
    let mut group: Vec<(usize, usize, usize)> = Vec::new();
    let mut bytes = 0;
    let flush = |group: &mut Vec<(usize, usize, usize)>, jobs: &mut Vec<Job>| {
        let group = std::mem::take(group);
        if !group.is_empty() {
            jobs.push(Box::new(move || {
                for (src, dst, len) in group {
                    // SAFETY: the caller's ranges: a host copy's mapping and
                    // its snapshot, which do not overlap.
                    unsafe { std::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, len) };
                }
            }));
        }
    };
    for (src, dst, len) in copies {
        let mut at = 0;
        while at < len {
            let n = (WIDE_JOB - bytes).min(len - at);
            group.push((src + at, dst + at, n));
            at += n;
            bytes += n;
            if bytes >= WIDE_JOB {
                flush(&mut group, &mut jobs);
                bytes = 0;
            }
        }
    }
    flush(&mut group, &mut jobs);
    jobs
}

/// For each of `work` (a copy not in the card's memory
/// and a range `[address, end)` its shaders may have written, declared and
/// not yet done), the 64 KiB pieces that differ from the snapshot, as
/// [`Shadow::copy_back_with`] takes them; found on several threads.
pub(crate) fn find_all(work: &[(Arc<Shadow>, usize, usize)]) -> Vec<Vec<(usize, usize)>> {
    let _zone = leonida_tracy::zone!("what shaders wrote: find changed pieces");
    let scans = work
        .iter()
        .map(|(shadow, address, end)| {
            let (from, to) = shadow.inside(*address, end.saturating_sub(*address));
            if shadow.mapped {
                mapped_read(1, to.saturating_sub(from));
            }
            // The snapshot's memory stays until the range is done with
            // (`copy_back_done`), which comes after this.
            match shadow.before.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                Some(before) => (shadow.data as usize, before.as_ptr() as usize, shadow.start as usize, from, to),
                None => {
                    if from < to {
                        let id = shadow.id;
                        race(4, || format!("copy {id}: compare of {address:#x}..{end:#x} found no snapshot"));
                    }
                    (0, 0, 0, 0, 0)
                }
            }
        })
        .collect();
    find_pieces(scans)
}

/// For each of `scans` (where a copy's bytes are, where its snapshot's
/// are, the title address the copy starts at, offsets from and to): the
/// 64 KiB pieces (cut at multiples of 64 KiB of title memory, as
/// [`Shadow::differing`] cuts them) of `[from, to)` whose bytes differ, as
/// (offset, bytes) in order. On several threads ([`wide`]), in pieces of
/// work of about [`WIDE_JOB`] bytes that hold whole pieces.
fn find_pieces(scans: Vec<(usize, usize, usize, usize, usize)>) -> Vec<Vec<(usize, usize)>> {
    // What a job finds: (which scan, its place among that scan's jobs, the
    // pieces).
    type Found = Vec<(usize, usize, Vec<(usize, usize)>)>;
    // A job's part of a scan: the scan, then which and place.
    type Part = (usize, usize, usize, usize, usize, usize, usize);
    let found: Arc<Mutex<Found>> = Arc::default();
    let mut jobs: Vec<Job> = Vec::new();
    let mut group: Vec<Part> = Vec::new();
    let mut bytes = 0;
    let flush = |group: &mut Vec<Part>, jobs: &mut Vec<Job>| {
        let group = std::mem::take(group);
        if group.is_empty() {
            return;
        }
        let found = found.clone();
        jobs.push(Box::new(move || {
            let mut mine: Found = Vec::with_capacity(group.len());
            for (data, before, start, from, to, which, place) in group {
                let mut pieces = Vec::new();
                let mut at = from;
                while at < to {
                    let n = (PIECE - (start + at) % PIECE).min(to - at);
                    // SAFETY: inside the copy's mapping and its snapshot
                    // (which holds the copy's bytes at the copy's offsets);
                    // nothing writes either while a submission's results
                    // are compared.
                    let (now, old) = unsafe {
                        (
                            std::slice::from_raw_parts((data + at) as *const u8, n),
                            std::slice::from_raw_parts((before + at) as *const u8, n),
                        )
                    };
                    if now != old {
                        pieces.push((at, n));
                    }
                    at += n;
                }
                mine.push((which, place, pieces));
            }
            found.lock().unwrap_or_else(|e| e.into_inner()).extend(mine);
        }));
    };
    let count = scans.len();
    for (which, (data, before, start, from, to)) in scans.into_iter().enumerate() {
        let (mut at, mut place) = (from, 0);
        while at < to {
            // Cut where pieces end, so that every job sees whole pieces.
            let room = (WIDE_JOB - bytes).max(PIECE);
            let mut next = (at + room).min(to);
            if next < to {
                next -= (start + next) % PIECE;
                if next <= at {
                    next = (at + PIECE - (start + at) % PIECE).min(to);
                }
            }
            group.push((data, before, start, at, next, which, place));
            bytes += next - at;
            place += 1;
            at = next;
            if bytes >= WIDE_JOB {
                flush(&mut group, &mut jobs);
                bytes = 0;
            }
        }
    }
    flush(&mut group, &mut jobs);
    wide(jobs);
    let mut found = std::mem::take(&mut *found.lock().unwrap_or_else(|e| e.into_inner()));
    found.sort_unstable_by_key(|f| (f.0, f.1));
    let mut out = vec![Vec::new(); count];
    for (which, _, pieces) in found {
        out[which].extend(pieces);
    }
    out
}

/// Since the last frame-rate line, of the shader-written ranges looked for
/// on the CPU (copies not in the card's memory): bytes snapshotted in
/// windows outside buffers and in title buffers' copies; bytes compared in
/// windows, in buffers' copies, and of those in copies of 1 MiB or more;
/// ranges compared in windows and in buffers' copies.
static BACK_CLASS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

/// For the frame-rate line: where the CPU's search for shader writes goes
/// (per frame). A copy of a title buffer can go to the card's memory,
/// where the card does the search ([`CARD_LEAST`]); a
/// window outside buffers cannot as the code stands.
pub(crate) fn back_line(frames: f64) {
    let [looked, passed] = COLD_SKIP.each_ref().map(|n| n.swap(0, Ordering::Relaxed) as f64 / frames.max(1.0));
    tracing::debug!(
        "refreshes of host copies per frame: {looked:.0} pages of 64 KiB looked at, {passed:.0} passed over with nothing \
         written near them (LEONIDA_COLD_SKIP)"
    );
    #[cfg(feature = "diagnostics")]
    {
        let s = STORED.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
        if s[0] > 0.0 {
            tracing::debug!(
                "what the card changed, stored into title memory per frame: {:.1} stores of {:.1} runs, {:.1} KB stored \
                 of {:.1} KB from each store's first run to its last",
                s[0],
                s[1],
                s[3] / 1024.0,
                s[2] / 1024.0,
            );
        }
    }
    let c: Vec<f64> = BACK_CLASS.iter().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames).collect();
    if c.iter().all(|&v| v == 0.0) {
        return;
    }
    let mb = |v: f64| v / (1 << 20) as f64;
    tracing::debug!(
        "shader writes looked for on the CPU per frame: {:.1} MB compared in {:.0} ranges of windows outside buffers ({:.1} MB \
         snapshotted), {:.1} MB in {:.0} ranges of title buffers' copies ({:.1} MB snapshotted), of them {:.1} MB in copies \
         of 1 MiB or more (the card would look there)",
        mb(c[2]),
        c[5],
        mb(c[0]),
        mb(c[3]),
        c[6],
        mb(c[1]),
        mb(c[4]),
    );
}

/// What [`Shadow::copy_back_with`] does with a piece that differs from the
/// snapshot: `host` is the copy's bytes there, `old` the snapshot's. From
/// the first byte that differs to the last, title memory is read into
/// `title` (scratch, sized to that stretch) by `read` (the stretch's offset
/// in the piece, where to, the copy's bytes there), the GPU's bytes are put in ([`merge_piece`])
/// and `host` takes the result. The stretch's offset in the piece, with
/// `runs` (scratch) holding the runs to store, as offsets in the stretch
/// (the bytes are `title`'s); none if nothing differs or title memory is
/// not there.
fn back_piece(
    host: &mut [u8],
    old: &[u8],
    title: &mut Vec<u8>,
    runs: &mut Vec<(usize, usize)>,
    read: impl FnOnce(usize, &mut [u8], &[u8]) -> bool,
) -> Option<usize> {
    // From the first byte that differs to the last: title memory is read
    // there only (a shader that sets a few words of a piece cost a read, a
    // walk and a write of all 64 KiB of it).
    let first = first_difference(host, old)?;
    let last = last_difference(host, old).unwrap_or(first);
    let n = last + 1 - first;
    let (host, old) = (&mut host[first..=last], &old[first..=last]);
    title.clear();
    title.resize(n, 0);
    if !read(first, title, host) {
        return None;
    }
    // Title memory with the GPU's bytes put in; the copy takes the title's
    // bytes in turn (a title write after the read marks its page written,
    // and the copy's next refresh takes it).
    runs.clear();
    merge_piece(host, old, title, 0, runs);
    host.copy_from_slice(title);
    (!runs.is_empty()).then_some(first)
}

/// Since the last frame-rate line, of [`Shadow::merge_under_writes`]: pages
/// compared, changed runs put in, and their bytes.
static MERGED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// [`MERGED`], taken.
pub(crate) fn merged_stats() -> [u64; 3] {
    [0, 1, 2].map(|i| MERGED[i].swap(0, Ordering::Relaxed))
}

/// The runs of bytes where `now` differs from `was` (of one length), as
/// (offset, bytes) in order: every differing byte is in a run and no equal
/// byte is.
fn changed_runs_scalar(now: &[u8], was: &[u8]) -> Vec<(usize, usize)> {
    let n = now.len().min(was.len());
    let mut runs = Vec::new();
    let mut i = 0;
    while i < n {
        // Equal bytes, eight at a time while they last.
        while i + 8 <= n && now[i..i + 8] == was[i..i + 8] {
            i += 8;
        }
        while i < n && now[i] == was[i] {
            i += 1;
        }
        if i >= n {
            break;
        }
        let first = i;
        while i < n && now[i] != was[i] {
            i += 1;
        }
        runs.push((first, i - first));
    }
    runs
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn changed_runs_avx2(now: &[u8], was: &[u8]) -> Vec<(usize, usize)> {
    use std::arch::x86_64::{__m256i, _mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8};

    let n = now.len().min(was.len());
    let now_ptr = now.as_ptr();
    let was_ptr = was.as_ptr();
    let mut runs = Vec::new();
    let mut i = 0;
    while i < n {
        // Skip equal bytes 32 at a time using AVX2 unaligned loads.
        while i + 32 <= n {
            // SAFETY: i + 32 <= n <= now.len(), was.len(), and _mm256_loadu_si256
            // permits arbitrary byte alignment.
            let eq = unsafe {
                let a = _mm256_loadu_si256(now_ptr.add(i) as *const __m256i);
                let b = _mm256_loadu_si256(was_ptr.add(i) as *const __m256i);
                _mm256_movemask_epi8(_mm256_cmpeq_epi8(a, b)) as u32
            };
            if eq == u32::MAX {
                i += 32;
            } else {
                i += (!eq).trailing_zeros() as usize;
                break;
            }
        }
        while i + 8 <= n && now[i..i + 8] == was[i..i + 8] {
            i += 8;
        }
        while i < n && now[i] == was[i] {
            i += 1;
        }
        if i >= n {
            break;
        }
        let first = i;
        // Skip differing bytes 32 at a time using AVX2 unaligned loads.
        while i + 32 <= n {
            // SAFETY: i + 32 <= n <= now.len(), was.len().
            let eq = unsafe {
                let a = _mm256_loadu_si256(now_ptr.add(i) as *const __m256i);
                let b = _mm256_loadu_si256(was_ptr.add(i) as *const __m256i);
                _mm256_movemask_epi8(_mm256_cmpeq_epi8(a, b)) as u32
            };
            if eq == 0 {
                i += 32;
            } else {
                i += eq.trailing_zeros() as usize;
                break;
            }
        }
        while i < n && now[i] != was[i] {
            i += 1;
        }
        runs.push((first, i - first));
    }
    runs
}

fn changed_runs(now: &[u8], was: &[u8]) -> Vec<(usize, usize)> {
    #[cfg(target_arch = "x86_64")]
    {
        if now.len().min(was.len()) >= 32 && std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: runtime AVX2 feature check succeeded above.
            return unsafe { changed_runs_avx2(now, was) };
        }
    }
    changed_runs_scalar(now, was)
}

/// Host copies alive (also those only a list, a descriptor pass or a
/// snapshot still holds) and the bytes of title memory they copy.
pub(crate) static LIVE: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// Of them, copies of memory the GPU owns ([`Shadow::owned`]): how many,
/// their buffers' bytes in the card's memory, and how many are windows
/// outside buffers.
static OWNED_LIVE: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// For the reservations' lines: [`OWNED_LIVE`].
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn owned_copies() -> [u64; 3] {
    std::array::from_fn(|i| OWNED_LIVE[i].load(Ordering::Relaxed))
}

/// For the alias pool's line (`crate::regions::log_pool`): the copies of
/// memory the GPU owns that start in `[from, to)` and are not taken
/// buffers' ([`Shadow::owned`]), each once: its title memory (start,
/// length) and whether it is a window outside buffers. Read only.
#[cfg(feature = "diagnostics")]
pub(crate) fn owned_in(from: u64, to: u64) -> Vec<(u64, u64, bool)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut add = |s: &Arc<Shadow>| {
        if s.owned && !s.taken && !s.fed && !s.pieces && s.uploaded.is_none() && seen.insert(Arc::as_ptr(s) as usize) {
            out.push((s.start, s.len, s.window));
        }
    };
    for entry in buffers().range((from, 0)..(to, 0)) {
        if let Some(s) = &entry.1.shadow {
            add(s);
        }
    }
    for s in LOOSE.lock().unwrap_or_else(|e| e.into_inner()).range((from, 0)..(to, 0)) {
        add(s.1);
    }
    out
}

/// Of them, copies of taken buffers of the write-combined heap
/// ([`Shadow::taken`]): how many, and their buffers' bytes in the card's
/// memory.
static TAKEN_LIVE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// For the write-combined heap's lines: [`TAKEN_LIVE`].
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn taken_copies() -> [u64; 2] {
    std::array::from_fn(|i| TAKEN_LIVE[i].load(Ordering::Relaxed))
}

/// Copies of buffer objects of `crate::bufobj` ([`Shadow::uploaded_copy`]): how
/// many, and their buffers' bytes in the card's memory. Not among
/// [`OWNED_LIVE`].
static UPLOADED_LIVE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// For the buffer objects' lines: [`UPLOADED_LIVE`].
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn uploaded_copies() -> [u64; 2] {
    std::array::from_fn(|i| UPLOADED_LIVE[i].load(Ordering::Relaxed))
}

impl Drop for Shadow {
    fn drop(&mut self) {
        // Never counted (`Shadow::pieces`).
        if self.pieces {
            return;
        }
        LIVE[0].fetch_sub(1, Ordering::Relaxed);
        LIVE[1].fetch_sub(self.len, Ordering::Relaxed);
        // A host copy in card memory the CPU maps (not the fed heap, which
        // is not counted there): its bytes are no longer alive.
        if self.host_copy_in_place() {
            HOSTCOPY_LIVE.release(crate::ownedslab::width(self.len));
        }
        if self.owned && self.slab.is_some() {
            crate::ownedslab::holds(self.len, false);
        }
        let window = self.window;
        if self.mapped {
            MAPPED[0].fetch_sub(self.len, Ordering::Relaxed);
        }
        if self.uploaded.is_some() {
            UPLOADED_LIVE[0].fetch_sub(1, Ordering::Relaxed);
            UPLOADED_LIVE[1].fetch_sub(crate::ownedslab::width(self.len), Ordering::Relaxed);
        } else if self.fed {
            // Not among the copies of memory the GPU owns.
        } else if self.owned {
            OWNED_LIVE[0].fetch_sub(1, Ordering::Relaxed);
            OWNED_LIVE[1].fetch_sub(crate::ownedslab::width(self.len), Ordering::Relaxed);
            if window {
                OWNED_LIVE[2].fetch_sub(1, Ordering::Relaxed);
            }
            if self.taken {
                TAKEN_LIVE[0].fetch_sub(1, Ordering::Relaxed);
                TAKEN_LIVE[1].fetch_sub(crate::ownedslab::width(self.len), Ordering::Relaxed);
            }
        } else if self.card.is_none() && !window && !self.mapped && self.len.next_multiple_of(1 << 16) < CARD_LEAST {
            SMALL[0].fetch_sub(1, Ordering::Relaxed);
        }
        if let Some(card) = &mut self.card {
            CARD_BYTES[0].fetch_sub(card.size, Ordering::Relaxed);
            if card.before.get_mut().unwrap_or_else(|e| e.into_inner()).is_some() {
                CARD_BYTES[1].fetch_sub(card_hash_bytes(card.size), Ordering::Relaxed);
            }
        }
    }
}

/// The 64 KiB pieces, cut at multiples of 64 KiB of title memory, that
/// hold offsets `[from, to)` of a copy of memory from `start` on
/// (`from < to`); piece 0 holds offset 0.
fn pieces_of(start: usize, from: usize, to: usize) -> std::ops::Range<usize> {
    let first = start / PIECE;
    (start + from) / PIECE - first..(start + to - 1) / PIECE - first + 1
}

/// The offsets that piece `piece` holds of a copy of `len` bytes of memory
/// from `start` on.
fn piece_at(start: usize, len: usize, piece: usize) -> (usize, usize) {
    let first = start / PIECE;
    let lo = ((first + piece) * PIECE).saturating_sub(start);
    let hi = ((first + piece + 1) * PIECE - start).min(len);
    (lo, hi)
}

/// Copies of windows outside buffers let go since the start, and their
/// bytes.
static LET_GO: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// For the memory line: the windows let go since the start and their
/// bytes, and of the bytes of the windows alive, how many lie between the
/// lowest and the highest address ever asked for in each.
#[cfg(feature = "diagnostics")]
pub(crate) fn windows() -> [u64; 3] {
    let asked: u64 = {
        let loose = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
        loose
            .values()
            .map(|s| {
                let low = s.asked[0].load(Ordering::Relaxed);
                let high = s.asked[1].load(Ordering::Relaxed);
                high.saturating_sub(low)
            })
            .sum()
    };
    [LET_GO[0].load(Ordering::Relaxed), LET_GO[1].load(Ordering::Relaxed), asked]
}

/// For the memory line, of the windows alive: the bytes of their pages
/// ever copied from title memory (the rest of each window is memory the
/// host zeroed and nothing read: what a window made no bigger than what is
/// read would not hold); the windows a descriptor slot shows and their
/// bytes (they stay until the title writes the slot again); the windows a
/// list or a pass over the heap holds and their bytes; and the windows
/// asked for without a length (root views) and their bytes.
#[cfg(feature = "diagnostics")]
pub(crate) fn window_use() -> [u64; 7] {
    let mut out = [0u64; 7];
    let loose = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
    for s in loose.values() {
        let copied = s.copied.lock().unwrap_or_else(|e| e.into_inner());
        let pages = copied.iter().filter(|&&at| at != 0).count() as u64;
        out[0] += (pages * PAGE as u64).min(s.len);
        if crate::host::references(&s.buffer) > 1 {
            out[1] += 1;
            out[2] += s.len;
        }
        if Arc::strong_count(s) > 1 {
            out[3] += 1;
            out[4] += s.len;
        }
        if s.unsized_asks.load(Ordering::Relaxed) > 0 {
            out[5] += 1;
            out[6] += s.len;
        }
    }
    out
}

/// Whether the card's memory is at its target for [`let_go_idle`]: a
/// window whose copy is in it then goes after the shortest wait. The
/// target and reserve are those of the budget before a small card's
/// margin (`crate::cardmem`, `Figures::before_margin`): under the planned
/// budget an 8 GB card with a 7,300 MB budget would be at it from 5,940 MB
/// in use instead of 6,388, and those copies would go after 2 s instead of
/// 5 to 10 and be made again. The margin does not change how long they are
/// kept.
fn vram_tight(f: &crate::cardmem::Figures) -> bool {
    let f = f.before_margin();
    f.used + f.reserve() >= f.target()
}

/// Lets go of the copies of windows outside buffers that nothing names any
/// more. They were never freed, and the world's streaming keeps asking for
/// new ones: 648 windows (2.8 GB) when the cutscene began, 974 (4.3 GB)
/// eight minutes later. A window goes when
/// - only the table of windows holds its copy: no list not yet reset reads
///   or writes it, no pass over the heap keeps its range, no submission is
///   comparing it;
/// - only the copy holds its host buffer: no descriptor slot views it (a
///   slot keeps the buffer it views, `HostHeap::kept`), so no draw can read
///   it through a slot made earlier;
/// - nothing asked for it for `IDLE_MS` and `IDLE_FRAMES` frames.
///
/// The next read of that memory makes a new copy and copies the window
/// again. Called before a submission starts, by the thread that submits.
pub(crate) fn let_go_idle() {
    const IDLE_FRAMES: u64 = 4;
    let gone: Vec<Arc<Shadow>> = {
        // Held from the look to the removal: `loose` hands a copy out
        // under the same lock, so none is handed out in between.
        let mut map = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
        if map.is_empty() {
            return;
        }
        let idle_ms = crate::host::ram_idle_ms(crate::host::available_physical_ram());
        // With the card's memory at its target, a window whose copy is in
        // it goes after the shortest wait, whatever the PC's memory says.
        let tight = crate::cardmem::figures().is_some_and(|f| vram_tight(&f));
        let vram_idle_ms = if tight { idle_ms.min(2_000) } else { idle_ms };
        let idle: Vec<(u64, u64)> = map
            .iter()
            .filter(|(_, s)| {
                // A window of memory the GPU owns holds its bytes alone:
                // kept.
                let limit_ms = if s.mapped || s.card.is_some() { vram_idle_ms } else { idle_ms };
                !s.owned
                    && Arc::strong_count(s) == 1
                    && crate::host::long_ago(s.used.load(Ordering::Relaxed), limit_ms, IDLE_FRAMES)
                    && crate::host::references(&s.buffer) == 1
            })
            .map(|(key, _)| *key)
            .collect();
        idle.into_iter().filter_map(|key| map.remove(&key)).collect()
    };
    if !gone.is_empty() {
        let (went, bytes) = (gone.len(), gone.iter().map(|s| s.len).sum::<u64>());
        crate::host::trail(|| {
            format!("sweep: {went} host copies of windows of title memory let go ({} KiB), held by no list and no slot", bytes >> 10)
        });
    }
    for shadow in gone {
        LET_GO[0].fetch_add(1, Ordering::Relaxed);
        LET_GO[1].fetch_add(shadow.len, Ordering::Relaxed);
        // Hand off release-only Shadow drop to bounded leonida-reaper once
        // in-flight submissions complete (never blocks the submit thread).
        crate::host::retire_release(shadow.len as usize, shadow);
    }
}

/// Of windows outside buffers, each given as its copy (the `Arc`'s
/// address), its bytes, the holders of the `Arc` and the references on its
/// host buffer, each copy once: how many there are and their bytes; those
/// something holds beside their table (a list not yet reset, a pass over
/// the heap, a numbering of `crate::memory`) and their bytes; those a view
/// slot shows (a slot keeps the buffer it views) and their bytes. The last
/// two are what [`let_go_idle`] leaves however long nothing asked for them.
fn windows_held(windows: impl Iterator<Item = (usize, u64, usize, u32)>) -> [u64; 6] {
    let mut seen = std::collections::HashSet::new();
    let mut out = [0u64; 6];
    for (copy, bytes, holders, references) in windows {
        if !seen.insert(copy) {
            continue;
        }
        out[0] += 1;
        out[1] += bytes;
        if holders > 1 {
            out[2] += 1;
            out[3] += bytes;
        }
        if references > 1 {
            out[4] += 1;
            out[5] += bytes;
        }
    }
    out
}

/// Every build's memory line, once a minute and at the first report: the
/// process's memory beside what of the layer's grows with the time played
/// and what keeps it (a run whose memory grows for hours says here which of
/// these grew with it).
pub(crate) fn memory_line() {
    const EVERY_MS: u64 = 60_000;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    let next = NEXT.load(Ordering::Relaxed);
    if now < next || NEXT.compare_exchange(next, now + EVERY_MS, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return;
    }
    let windows = {
        let loose = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
        windows_held(loose.values().map(|s| {
            (Arc::as_ptr(s) as usize, s.len, Arc::strong_count(s), crate::host::references(&s.buffer))
        }))
    };
    let kept: u64 = POOL.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|v| v.capacity() as u64).sum();
    let numbered = crate::memory::held();
    let (started, finished) = crate::host::submissions();
    let waiting = crate::host::retired_waiting();
    tracing::info!(
        "memory: process {} MB private and resident; host copies of title memory {} alive {} MB; placed textures kept \
         {}; snapshot buffers kept {} MB; submissions started and not finished {}; objects waiting for one to finish {}{}",
        crate::host::private_resident() >> 20,
        LIVE[0].load(Ordering::Relaxed),
        LIVE[1].load(Ordering::Relaxed) >> 20,
        crate::resource::placed_textures(),
        kept >> 20,
        started.saturating_sub(finished),
        waiting,
        crate::host::commit_fields(crate::host::process_memory().1, crate::host::system_commit()),
    );
    tracing::info!(
        "  windows of title memory outside buffers {} alive {} MB ({} MB mapped in the card's memory), {} of them {} MB \
         held beside their table, {} of them {} MB shown by a view slot, {} let go so far {} MB",
        windows[0],
        windows[1] >> 20,
        MAPPED[0].load(Ordering::Relaxed) >> 20,
        windows[2],
        windows[3] >> 20,
        windows[4],
        windows[5] >> 20,
        LET_GO[0].load(Ordering::Relaxed),
        LET_GO[1].load(Ordering::Relaxed) >> 20,
    );
    tracing::info!(
        "  copies numbered for shaders that read title memory by address {} alive {} MB, {} of them {} MB named by \
         none lately, {} held by nothing else let go so far {} MB",
        numbered[0],
        numbered[1] >> 20,
        numbered[2],
        numbered[3] >> 20,
        numbered[4],
        numbered[5] >> 20,
    );
    crate::ownedslab::line();
}

/// For the memory line: host copies alive and their bytes, of them the
/// windows of memory outside buffers and their bytes, and the snapshot
/// buffers kept for reuse and the bytes they reserve.
#[cfg(feature = "diagnostics")]
pub(crate) fn memory() -> [u64; 6] {
    let (windows, window_bytes) = {
        let loose = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
        // Each copy once: a window may stand under several keys.
        let mut seen = std::collections::HashSet::new();
        let bytes: u64 = loose
            .values()
            .filter(|s| seen.insert(Arc::as_ptr(s) as usize))
            .map(|s| s.len)
            .sum();
        (seen.len() as u64, bytes)
    };
    let (kept, kept_bytes) = {
        let pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        (pool.len() as u64, pool.iter().map(|v| v.capacity() as u64).sum::<u64>())
    };
    [
        LIVE[0].load(Ordering::Relaxed),
        LIVE[1].load(Ordering::Relaxed),
        windows,
        window_bytes,
        kept,
        kept_bytes,
    ]
}

// SAFETY: D3D12 resources are free-threaded; `data` is a persistent mapping
// written only on the submitting thread.
unsafe impl Send for Shadow {}
// SAFETY: as above.
unsafe impl Sync for Shadow {}

/// Advances a monotonic frame gate where `0` means never run and `frame + 1`
/// stamps `frame`, admitting only strictly newer frames even under
/// out-of-order concurrent arrivals (e.g. `11, 10, 11`).
/// `saturating_add(1)` gives both `u64::MAX - 1` and `u64::MAX` the stamp
/// `u64::MAX`, which is admitted once.
fn advance_whole_stamp(whole_at: &AtomicU64, frame: u64) -> bool {
    let stamp = frame.saturating_add(1);
    whole_at.fetch_max(stamp, Ordering::Relaxed) < stamp
}

impl Shadow {
    /// The host GPU address of a title address inside the buffer.
    pub(crate) fn gpu(&self, address: u64) -> u64 {
        self.gpu + (address - self.start)
    }

    /// The title memory the copy is of: its start and length.
    pub(crate) fn span(&self) -> (u64, u64) {
        (self.start, self.len)
    }

    /// The offset of a title address in the host buffer, if it lies in the copy.
    pub(crate) fn offset_in(&self, address: u64) -> Option<u64> {
        address.checked_sub(self.start).filter(|&at| at < self.len).map(|at| self.lead + at)
    }

    /// Bytes from a title address to the buffer's end.
    pub(crate) fn left(&self, address: u64) -> u64 {
        (self.start + self.len).saturating_sub(address)
    }

    /// Bytes from a title address to the end of the host buffer: a copy in
    /// the card's memory is longer than its title buffer ([`Shadow::owned_copy`],
    /// [`Shadow::uploaded_copy`], `crate::ownedslab::width`), so a view the host
    /// wants on 256 bytes has room past the title's last byte.
    pub(crate) fn room(&self, address: u64) -> u64 {
        let width = if self.owned { crate::ownedslab::width(self.len) } else { self.len };
        (self.start + width).saturating_sub(address)
    }

    /// Whether the memory behind the copy turned out not to be write-watched:
    /// every refresh then copies its whole range.
    pub(crate) fn unwatched(&self) -> bool {
        self.watched.load(Ordering::Relaxed) == NOT_WATCHED
    }

    /// Whether this unwatched copy is due for its once-per-frame whole refresh
    /// at `frame`, atomically advancing its monotonic stamp when admitted.
    /// Reserving `0` for "never refreshed" admits frame `0` once while
    /// rejecting stale and duplicate frames.
    pub(crate) fn whole_due(&self, frame: u64) -> bool {
        advance_whole_stamp(&self.whole_at, frame)
    }

    /// The copy's own number (see the field).
    #[allow(dead_code)]
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// An answer of [`find`] the bind path kept (`crate::draw`) is used again: a window's use is noted
    /// as [`loose`] notes each ask, so that [`let_go_idle`] lets it go only
    /// after the idle time from its last use.
    pub(crate) fn used_again(&self) {
        if self.window {
            crate::host::note_used(&self.used);
        }
    }

    /// A use by `list` of `len` bytes at `address` of a copy it asked for
    /// already ([`Shadow::refresh`]) with nothing emptied since
    /// (`HostList::refresh_key`): the list holds the copy and brings it up
    /// to date, so what is left of the ask is the window's use noted
    /// ([`Shadow::used_again`]) and, for a buffer object's copy, the list's
    /// use of it while a write lock on it is open (a lock may open between
    /// two uses).
    pub(crate) fn used_by(self: &Arc<Self>, list: &HostList, address: u64, len: u64, ask: crate::askwhy::Ask) {
        self.place.asked(ask.who());
        self.used_again();
        if crate::poolheap::watch::on() && self.owned && !self.window {
            crate::poolheap::watch::used(list.id(), self.start as usize, false);
        }
        if let Some(object) = &self.uploaded
            && object.lock_open()
            && list.note_open_use(object)
        {
            #[cfg(feature = "diagnostics")]
            crate::bufobj::rings::used(object, address, len, len.min(self.start + self.len - address), ask.who_words());
        }
        #[cfg(not(feature = "diagnostics"))]
        let _ = (address, len, ask);
    }

    /// Whether the copy is a window of memory in no known buffer.
    #[cfg(feature = "diagnostics")]
    pub(crate) fn window(&self) -> bool {
        self.window
    }

    /// Offset of a title address from the host buffer's start.
    pub(crate) fn offset(&self, address: u64) -> u64 {
        self.lead + (address - self.start)
    }

    /// The copy's first byte in its buffer.
    pub(crate) fn lead(&self) -> u64 {
        self.lead
    }

    /// Brings `len` bytes at `address` up to date when `list` is submitted,
    /// and keeps the copy alive until the list is reset. `ask`: who asks,
    /// and what the title declared (diagnostics, `crate::askwhy`).
    pub(crate) fn refresh(self: &Arc<Self>, list: &HostList, address: u64, len: u64, ask: crate::askwhy::Ask) {
        let _zone = leonida_tracy::zone_fine!("mirror: refresh asked");
        self.place.asked(ask.who());
        // The layer's card buffer: only held.
        if self.owned {
            self.owned_use(list, address, len, ask);
            return;
        }
        let (address, len) = self.refreshed_range(address, len);
        list.defer_refresh(self, address, len, ask);
    }

    /// The range (address, bytes) [`Shadow::refresh`] of `len` bytes at
    /// `address` brings up to date: what of them the copy has.
    pub(crate) fn refreshed_range(&self, address: u64, len: u64) -> (usize, usize) {
        (address as usize, len.min(self.start + self.len - address) as usize)
    }

    /// Whether the copy is a buffer object's (`crate::bufobj`).
    pub(crate) fn of_object(&self) -> bool {
        self.uploaded.is_some()
    }

    /// Diagnostics (the bind path's repeat check, `crate::draw`): whether
    /// [`Shadow::refresh`] of `len` bytes at `address` in `list` would push
    /// nothing now: the list asked it since its refreshes were last emptied,
    /// or holds this copy whose card buffer is the layer's.
    #[cfg(feature = "diagnostics")]
    pub(crate) fn refresh_asked(self: &Arc<Self>, list: &HostList, address: u64, len: u64) -> bool {
        if self.owned {
            return list.holds_copy(self);
        }
        let len = len.min(self.start + self.len - address);
        list.refresh_asked(self, address as usize, len as usize)
    }

    /// Whether the copy's card buffer is the layer's own (memory the GPU
    /// owns, a buffer of pieces, and unlike [`Shadow::owned`] also a buffer
    /// object's copy and the fed heap): what a list needs of it is only
    /// that the list holds it ([`Shadow::owned_use`]).
    pub(crate) fn only_held(&self) -> bool {
        self.owned
    }

    /// An ask of `list` for `asked` bytes at `address` (by `ask`) of a copy
    /// whose card buffer is the layer's ([`Shadow::only_held`]): nothing to
    /// bring up to date; the copy, and with it its buffer, lives until the
    /// list is reset, and the submission's plan counts it as read by the
    /// list (`HostList::hold_copy`, once per list). Whether this was the
    /// list's first hold of it. A buffer object's copy also notes the use
    /// if a write lock on the object is open now: a list's read of it under
    /// an open lock is asked here, or follows an ask in the same list made
    /// while that lock was open (`crate::bufobj::opened`).
    pub(crate) fn owned_use(self: &Arc<Self>, list: &HostList, address: u64, asked: u64, ask: crate::askwhy::Ask) -> bool {
        let len = asked.min(self.start + self.len - address);
        let first = list.hold_copy(self);
        if crate::poolheap::watch::on() && !self.window {
            crate::poolheap::watch::used(list.id(), self.start as usize, false);
        }
        // A buffer object's copy: its truth is title memory, which is not
        // the GPU's. A list that uses it while a write lock on it is open is
        // noted (the open-lock count), and the first use of each list said
        // to the open-lock diagnostic of the two watched rings.
        if let Some(object) = &self.uploaded {
            if object.lock_open() && list.note_open_use(object) {
                #[cfg(feature = "diagnostics")]
                crate::bufobj::rings::used(object, address, asked, len, ask.who_words());
            }
            #[cfg(not(feature = "diagnostics"))]
            let _ = (address, len, asked, ask);
            return first;
        }
        // The fed heap: its truth is title memory, not the GPU's. With the
        // feed's check the list notes the read, for its submission.
        if self.fed {
            #[cfg(feature = "diagnostics")]
            if crate::heapfeed::check_on() {
                list.fed_read(address, len, ask);
            }
            return first;
        }
        #[cfg(feature = "diagnostics")]
        crate::regions::kept(address as usize, len as usize);
        #[cfg(not(feature = "diagnostics"))]
        let _ = (address, len);
        first
    }

    /// Brings exactly `len` bytes at `address` up to date when `list` is
    /// submitted, copied whole from title memory with nothing asked of the
    /// guards or the write watch ([`Shadow::take_exact`]): a root view read
    /// by the engine's size (`crate::rootsize`). Keeps the copy alive until
    /// the list is reset.
    pub(crate) fn refresh_exact(self: &Arc<Self>, list: &HostList, address: u64, len: u64, ask: crate::askwhy::Ask) {
        let _zone = leonida_tracy::zone_fine!("mirror: exact refresh asked");
        self.place.asked(ask.who());
        if self.owned {
            self.owned_use(list, address, len, ask);
            return;
        }
        let len = len.min(self.start + self.len - address);
        list.defer_exact(self, address as usize, len as usize, ask);
    }

    /// The host buffer's bytes and its creation flags: what every buffer
    /// view made on it is bounded and typed by. Asked of the host once, a
    /// call into it otherwise at every view.
    pub(crate) fn host_shape(&self) -> (u64, windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAGS) {
        *self.host_shape.get_or_init(|| {
            // SAFETY: a live buffer.
            let d = unsafe { self.buffer.GetDesc() };
            (d.Width, d.Flags)
        })
    }

    /// The title's graphics heap `[start, start + len)` fed, for a bench run
    /// alone: it stays so for the process.
    #[cfg(test)]
    pub(crate) fn feed_for_bench(start: u64, len: u64) {
        let fed = Arc::new(Shadow::fed_copy(start, len, false).expect("the fed copy"));
        assert!(crate::heapfeed::fill(&fed), "the first fill");
        assert!(crate::heapfeed::copy_holding(start, len).is_some_and(|f| Arc::ptr_eq(f, &fed)));
    }

    /// A copy of nothing, for a bench of what asks for copies.
    #[cfg(test)]
    pub(crate) fn for_bench(buffer: ID3D12Resource, data: *mut u8, start: u64, len: u64) -> Shadow {
        Shadow::new(buffer, data, 0, start, len)
    }

    fn new(buffer: ID3D12Resource, data: *mut u8, gpu: u64, start: u64, len: u64) -> Shadow {
        let pages = (start + len).div_ceil(PAGE as u64) - start / PAGE as u64;
        LIVE[0].fetch_add(1, Ordering::Relaxed);
        LIVE[1].fetch_add(len, Ordering::Relaxed);
        Shadow {
            buffer,
            host_shape: std::sync::OnceLock::new(),
            data,
            gpu,
            start,
            len,
            copied: Mutex::new(vec![0; pages as usize]),
            verified: Mutex::default(),
            around: Mutex::default(),
            watched: AtomicU8::new(0),
            pending: Mutex::default(),
            flights: Mutex::default(),
            before: Mutex::default(),
            used: AtomicU64::new(crate::host::moment()),
            asked: [AtomicU64::new(u64::MAX), AtomicU64::new(0)],
            unsized_asks: AtomicU64::new(0),
            id: {
                static NEXT: AtomicU64 = AtomicU64::new(1);
                NEXT.fetch_add(1, Ordering::Relaxed)
            },
            whole_at: AtomicU64::new(0),
            card: None,
            seen: AtomicU64::new(u64::MAX),
            window: false,
            mapped: false,
            owned: false,
            taken: false,
            pieces: false,
            fed: false,
            lines: None,
            inplace: None,
            lead: 0,
            uploaded: None,
            pages: Pages::default(),
            readback: None,
            held: Default::default(),
            slab: None,
            place: crate::cardmem::placeline::Mark::new(),
            asking_list: Mutex::default(),
            marks_list: Mutex::default(),
        }
    }

    /// The host copy object of a buffer of pieces (`crate::pieces`):
    /// `buffer` holds the pieces at addresses `[start, start + len)` (`start`
    /// on 64 KiB), and the copy is memory the GPU owns, as
    /// [`Shadow::owned_copy`]'s, with no page of it noted and not counted
    /// with the copies.
    pub(crate) fn pieces(buffer: ID3D12Resource, start: u64, len: u64) -> Shadow {
        // SAFETY: a live buffer.
        let gpu = unsafe { buffer.GetGPUVirtualAddress() };
        let mut shadow = Shadow::new(buffer, std::ptr::null_mut(), gpu, start, 0);
        LIVE[0].fetch_sub(1, Ordering::Relaxed);
        shadow.len = len;
        *shadow.watched.get_mut() = NOT_WATCHED;
        shadow.owned = true;
        shadow.pieces = true;
        shadow
    }

    /// Whether this is a buffer of pieces (`crate::pieces`).
    pub(crate) fn pieces_buffer(&self) -> bool {
        self.pieces
    }

    /// The host copy of `[start, start + len)`, memory the GPU owns
    /// (`crate::regions::owned`): a buffer in the card's memory of the
    /// copy's size on 64 KiB (`crate::ownedslab::width`), made zeroed, that no CPU maps. Shaped as a
    /// copy so that everything that binds, views or keeps one works on it
    /// unchanged; what copies does nothing ([`Shadow::refresh`],
    /// [`Shadow::gpu_writes`], [`Shadow::update`]).
    ///
    /// A buffer of the title's alias pool is placed in the pool's heap
    /// where its host copies share memory (`crate::poolheap`): its bytes
    /// are then another resource's outside its own passes, as on the
    /// console, and it is not zeroed. Another copy of 1 MiB or less is
    /// placed in a heap shared with other such copies, in a range never
    /// placed before (`crate::ownedslab`), so it is still zeroed.
    fn owned_copy(start: u64, len: u64, window: bool) -> Option<Shadow> {
        Shadow::owned_copy_asked(start, len, window, crate::perf_flags::hostcopy_inplace())
    }

    /// [`Shadow::owned_copy`] with `inplace`, whether a taken buffer's copy
    /// is asked for in card memory the CPU maps (a test asks without the
    /// switch).
    fn owned_copy_asked(start: u64, len: u64, window: bool, inplace: bool) -> Option<Shadow> {
        let size = len.next_multiple_of(1 << 16);
        let pooled = if window { None } else { crate::poolheap::buffer(start as usize, size) }.and_then(|place| {
            let buffer = match &place {
                crate::poolheap::Where::Placed(heap, offset) => host()?
                    .owned_title_buffer(size, Some((heap, *offset)))
                    .filter(|buffer| crate::poolheap::hold(buffer, heap)),
                // Reserved, its tiles mapped on the graphics queue before
                // anything uses it, the copy queue's copies of its bytes
                // included (`crate::poolheap`, "Tiles and the queues").
                crate::poolheap::Where::Tiled(pieces, tiles) => host()?
                    .owned_title_buffer_reserved(size)
                    .filter(|buffer| crate::poolheap::map(start as usize, buffer, pieces, tiles)),
            };
            if buffer.is_none() {
                crate::poolheap::refused();
            }
            buffer
        });
        let size = crate::ownedslab::width(len);
        let mut slab = None;
        let taken = !window && crate::regions::in_taken(start as usize, len as usize);
        let readback = if taken { crate::copyback::readbacks::of(start as usize, len as usize) } else { None };
        let mut card = None;
        // A taken buffer that is no readback object and was not placed in
        // the alias pool's heap: in card memory the CPU maps when asked and
        // possible (`LEONIDA_HOSTCOPY_INPLACE`), zeroed as a committed
        // buffer is. A buffer of the alias pool whose placement there was
        // refused (`crate::poolheap::refused`) comes here like any other:
        // it gets a copy of its own, as it did before this arm, fed by
        // uploads then and written in place now if it is a taken buffer.
        let pooled = pooled.or_else(|| {
            if !taken_in_place(taken, readback.is_some()) {
                return None;
            }
            let (buffer, bytes, placed) = mapped_host_copy(inplace, size, MappedCopy::Taken)?;
            slab = placed;
            card = Some(bytes);
            Some(buffer)
        });
        // Else placed with other copies (`crate::ownedslab`), zeroed as a
        // committed buffer is.
        let pooled = pooled.or_else(|| crate::copyslab::owned_buffer(size)).or_else(|| {
            let (heap, offset, placed) = crate::ownedslab::place(size)?;
            let buffer = host()?
                .owned_title_buffer(placed.lead() + size, Some((&heap, offset)))
                .filter(|buffer| crate::poolheap::hold(buffer, &heap))?;
            slab = Some(placed);
            Some(buffer)
        });
        let buffer = match pooled {
            Some(buffer) => buffer,
            None => host()?.owned_title_buffer(size, None)?,
        };
        crate::host::name(&buffer, || format!("title memory {start:#x}+{len:#x}, the GPU's"));
        let lead = slab.as_ref().map_or(0, crate::ownedslab::Placed::lead);
        // SAFETY: a live buffer.
        let gpu = unsafe { buffer.GetGPUVirtualAddress() } + lead;
        let mut shadow = Shadow::new(buffer, std::ptr::null_mut(), gpu, start, len);
        shadow.lead = lead;
        *shadow.watched.get_mut() = NOT_WATCHED;
        shadow.window = window;
        shadow.owned = true;
        if slab.is_some() {
            crate::ownedslab::holds(len, true);
        }
        shadow.slab = slab;
        shadow.inplace = card;
        shadow.taken = taken;
        OWNED_LIVE[0].fetch_add(1, Ordering::Relaxed);
        OWNED_LIVE[1].fetch_add(size, Ordering::Relaxed);
        if window {
            OWNED_LIVE[2].fetch_add(1, Ordering::Relaxed);
        }
        if shadow.taken {
            TAKEN_LIVE[0].fetch_add(1, Ordering::Relaxed);
            TAKEN_LIVE[1].fetch_add(size, Ordering::Relaxed);
            shadow.readback = readback;
        }
        tracing::trace!(
            start = format_args!("{start:#x}"),
            len,
            window,
            "host copy: of memory the GPU owns, made in the card's memory"
        );
        Some(shadow)
    }

    /// Whether the memory is the GPU's (`crate::regions::owned`): the
    /// copy is the only holder of its bytes, in the card's memory. Not a
    /// buffer object's copy ([`Shadow::uploaded_copy`]) nor the fed heap
    /// ([`Shadow::fed_copy`]): they have that shape, but title memory holds
    /// their bytes too, and the layer's readers read them there.
    pub(crate) fn owned(&self) -> bool {
        self.owned && self.uploaded.is_none() && !self.fed
    }

    /// The title's graphics heap fed (`crate::heapfeed`): a buffer in the
    /// card's memory of the heap's title buffer's size on 64 KiB, made
    /// zeroed, that no CPU maps, placed over a host heap of its own
    /// ([`Shadow::on_element`] places more in it). Shaped as [`Shadow::owned_copy`]'s, so that
    /// everything that binds, views or keeps a copy works on it unchanged:
    /// nothing refreshes it, guards it, compares it or copies it back
    /// ([`Shadow::refresh`], [`Shadow::gpu_writes`], [`Shadow::update`]);
    /// its bytes go up from title memory through the feed. Not counted with
    /// the copies of memory the GPU owns.
    ///
    /// With `inplace` (`LEONIDA_FED_INPLACE`) and a host that allows it, the
    /// heap is one of card memory the CPU maps and the copy keeps the
    /// buffer's mapping ([`Shadow::inplace`]): the feed writes there. Else
    /// as before.
    fn fed_copy(start: u64, len: u64, inplace: bool) -> Option<Shadow> {
        Shadow::fed_copy_capped(start, len, inplace, crate::heapfeed::INPLACE_MOST)
    }

    /// [`Shadow::fed_copy`] with `most`, the most bytes of the heap made in
    /// card memory the CPU maps (a test hands a cap of its own to see the
    /// copy made as before).
    fn fed_copy_capped(start: u64, len: u64, inplace: bool, most: u64) -> Option<Shadow> {
        let size = len.next_multiple_of(1 << 16);
        let host = host()?;
        let mapped = if inplace {
            host.uav_buffer_in_mapped_heap(crate::hostmem::Pool::FedHeap, size, LEAD, most, &crate::heapfeed::INPLACE)
        } else {
            None
        };
        let (buffer, heap, card) = match mapped {
            Some((buffer, heap, card)) => (buffer, heap, Some(card)),
            None => {
                // (Info: the switch is on by default, and many PCs have no such memory.)
                if inplace {
                    tracing::info!(
                        "the fed graphics heap: LEONIDA_FED_INPLACE is on and its card buffer is not in card memory the \
                         CPU maps; fed by copies as before ({})",
                        crate::heapfeed::INPLACE.words()
                    );
                }
                let (buffer, heap) = host.uav_buffer_in_heap(crate::hostmem::Pool::FedHeap, size, LEAD)?;
                (buffer, heap, None)
            }
        };
        crate::host::name(&buffer, || format!("the title's graphics heap {start:#x}+{len:#x}, fed in the card's memory"));
        // SAFETY: a live buffer.
        let gpu = unsafe { buffer.GetGPUVirtualAddress() };
        let mut shadow = Shadow::new(buffer, std::ptr::null_mut(), gpu, start, len);
        *shadow.watched.get_mut() = NOT_WATCHED;
        shadow.owned = true;
        shadow.fed = true;
        shadow.lines = Some(Lines { heap, bytes: size, made: Mutex::new(Vec::new()) });
        shadow.inplace = card;
        Some(shadow)
    }

    /// Whether the copy's bytes can be had in a buffer on another element
    /// grid ([`Shadow::on_element`]): the fed heap.
    pub(crate) fn has_grids(&self) -> bool {
        self.lines.is_some()
    }

    /// A host buffer showing the copy's bytes in which title address
    /// `address` lies a whole number of `element`s from the buffer's first
    /// byte: the buffer, the offset of `address` in it, and its bytes.
    /// `None` if the copy has no such buffer.
    ///
    /// A host typed buffer view begins a whole number of elements into its
    /// buffer (`FirstElement`); the console's begins at any address on 4
    /// bytes. The title's views of 12-byte elements (R32G32B32: the entity
    /// boxes `CS_ShadowTileClassify` reads, which the title puts on a
    /// transient page on 16 bytes each frame) are so on an element of the
    /// copy's buffer one time in three, and the other two the view read
    /// nothing. A buffer placed in the same host heap 64 KiB further moves
    /// the grid by 65,536 mod 12 = 4 bytes, so a buffer from the heap's 0th,
    /// 1st or 2nd line has such a view on an element.
    ///
    /// The fed heap's copy is placed in a heap of the layer's for this
    /// ([`Shadow::fed_copy`]), [`LEAD`] bytes up: the buffers from its other
    /// lines take no memory and show the copy's bytes, which
    /// reach the card through the copy's own buffer alone (the feed's
    /// copies, in submissions of their own ahead of the lists'; shaders'
    /// writes). No aliasing barrier is recorded between a list's write
    /// through the copy's buffer and its read of the same bytes through
    /// one of these, which D3D12 asks for of overlapping placed resources
    /// within one submission: the host is taken to read a buffer's bytes
    /// where they lie.
    ///
    /// A view in the copy's first lines has no line above the copy's start
    /// below it: its buffer starts in the [`LEAD`] lines below the copy,
    /// whose bytes no view reads (a view begins in the copy). Every other
    /// copy is a buffer of its own with no heap to place in: its views off
    /// its elements are left null. Unordered views off an element are not
    /// made here at all (`crate::descriptor::host` `buffer_uav`).
    pub(crate) fn on_element(&self, address: u64, element: u64) -> Option<(ID3D12Resource, u64, u64)> {
        let lines = self.lines.as_ref()?;
        let offset = address.checked_sub(self.start)?;
        let from = grid_start(offset, element, LEAD)?;
        let end = LEAD + lines.bytes;
        if from >= end {
            return None;
        }
        let bytes = end - from;
        let at = LEAD + offset - from;
        let mut made = lines.made.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(buffer) = made.iter().find(|m| m.0 == from) {
            return Some((buffer.1.clone(), at, bytes));
        }
        let buffer = host()?.uav_buffer_from(&lines.heap, from, bytes)?;
        crate::host::name(&buffer, || {
            format!("the title's graphics heap fed in the card's memory from {from:#x}, for typed views on an element")
        });
        tracing::debug!(
            "fed graphics heap: a buffer of {} MB placed at {from:#x} of its host heap of {} MB for typed buffer views of \
             {element}-byte elements on its element grid",
            bytes >> 20,
            end >> 20
        );
        made.push((from, buffer.clone()));
        Some((buffer, at, bytes))
    }

    /// Whether this is the fed heap ([`Shadow::fed_copy`]).
    pub(crate) fn fed(&self) -> bool {
        self.fed
    }

    /// The copy's bytes in card memory the CPU maps, if it was made there:
    /// lent to the fed heap's first fill, which keeps a clone for the feed
    /// to write in place instead of queueing copies. Asked with the token
    /// only that fill can make (`crate::heapfeed::FirstFill`): the fed copy
    /// is held by many (`crate::heapfeed::holding`, `copy_holding`), and
    /// none of them gets a writer out of it.
    pub(crate) fn inplace(&self, _: &crate::heapfeed::FirstFill) -> Option<&crate::cardwrite::CardBytes> {
        self.inplace.as_ref()
    }

    /// Whether this is a buffer object's or a taken buffer's copy in card
    /// memory the CPU maps (`LEONIDA_HOSTCOPY_INPLACE`, [`mapped_host_copy`]):
    /// its uploads are written in place ([`upload_in_place`]) and its bytes
    /// are counted alive ([`HOSTCOPY_LIVE`]). Not the fed heap, which keeps
    /// such a mapping too and is written by the feed.
    fn host_copy_in_place(&self) -> bool {
        self.inplace.is_some() && !self.fed
    }

    /// Whether what shaders write stays in the host buffer with nothing to
    /// declare, compare or copy back: the fed heap (its card buffer holds
    /// the card's writes alone).
    pub(crate) fn writes_stay(&self) -> bool {
        self.fed
    }

    /// The readback object this is the copy of (`crate::copyback`).
    pub(crate) fn readback(&self) -> Option<&Arc<crate::copyback::readbacks::Readback>> {
        self.readback.as_ref()
    }

    /// Whether this is the copy of a buffer object of `crate::bufobj`'s
    /// class ([`Shadow::uploaded_copy`]).
    pub(crate) fn uploaded(&self) -> bool {
        self.uploaded.is_some()
    }

    /// Diagnostics (the bind path's repeat check, `crate::draw`): the buffer
    /// object this is the copy of.
    #[cfg(feature = "diagnostics")]
    pub(crate) fn object(&self) -> Option<&Arc<crate::bufobj::Object>> {
        self.uploaded.as_ref()
    }

    /// The copy of the buffer object `object` (`crate::bufobj`): as
    /// [`Shadow::owned_copy`]'s, a buffer in the card's memory of the
    /// object's size on 64 KiB, made zeroed, that no CPU maps; counted
    /// apart from the copies of memory the GPU owns.
    ///
    /// Its range in a shared heap may have been placed before (`reuse`,
    /// `crate::ownedslab::card_copy`): its first upload then sends the
    /// whole buffer ([`first_len`]).
    ///
    /// With `LEONIDA_HOSTCOPY_INPLACE` and a host that allows it, the buffer
    /// is in card memory the CPU maps and the copy keeps its mapping
    /// ([`mapped_host_copy`]): its uploads are written in place.
    fn uploaded_copy(object: Arc<crate::bufobj::Object>, reuse: bool) -> Option<Shadow> {
        Shadow::uploaded_copy_asked(object, reuse, crate::perf_flags::hostcopy_inplace())
    }

    /// [`Shadow::uploaded_copy`] with `inplace`, whether the copy is asked
    /// for in card memory the CPU maps (a test asks without the switch).
    fn uploaded_copy_asked(object: Arc<crate::bufobj::Object>, reuse: bool, inplace: bool) -> Option<Shadow> {
        let (start, len) = (object.start as u64, object.len as u64);
        let size = crate::ownedslab::width(len);
        // Timed and counted once a copy (`crate::stallcost`), wherever it
        // is made.
        let (buffer, slab, card) = crate::stallcost::timed(crate::stallcost::Kind::CopyBuffer, || {
            // In card memory the CPU maps when asked and possible
            // (`LEONIDA_HOSTCOPY_INPLACE`).
            if let Some((buffer, card, placed)) = mapped_host_copy(inplace, size, MappedCopy::Object { reuse, first: len }) {
                crate::stallcost::count(if placed.is_some() {
                    crate::stallcost::Count::Placed
                } else {
                    crate::stallcost::Count::Committed
                });
                return Some((buffer, placed, Some(card)));
            }
            // Cleared by the card where its range was placed before, ahead of
            // its first upload (`crate::copyslab`).
            if let Some(buffer) = crate::copyslab::uploaded_buffer(size) {
                crate::stallcost::count(crate::stallcost::Count::Placed);
                return Some((buffer, None, None));
            }
            // Placed with other copies with `LEONIDA_SHADOW_SLABS`, else
            // committed (`crate::ownedslab::card_copy`).
            match crate::ownedslab::card_copy(size, reuse) {
                Some((buffer, placed)) => {
                    crate::stallcost::count(crate::stallcost::Count::Placed);
                    Some((buffer, Some(placed), None))
                }
                None => {
                    crate::stallcost::count(crate::stallcost::Count::Committed);
                    Some((host()?.uav_buffer(crate::hostmem::Pool::Copies, size)?, None, None))
                }
            }
        })?;
        crate::host::name(&buffer, || format!("buffer object {start:#x}+{len:#x}, uploaded"));
        let lead = slab.as_ref().map_or(0, crate::ownedslab::Placed::lead);
        // SAFETY: a live buffer.
        let gpu = unsafe { buffer.GetGPUVirtualAddress() } + lead;
        let mut shadow = Shadow::new(buffer, std::ptr::null_mut(), gpu, start, len);
        shadow.lead = lead;
        *shadow.watched.get_mut() = NOT_WATCHED;
        shadow.owned = true;
        shadow.uploaded = Some(object);
        if slab.is_some() {
            crate::ownedslab::holds(len, true);
        }
        shadow.slab = slab;
        shadow.inplace = card;
        UPLOADED_LIVE[0].fetch_add(1, Ordering::Relaxed);
        UPLOADED_LIVE[1].fetch_add(size, Ordering::Relaxed);
        Some(shadow)
    }

    /// `[address, address + len)` cut to the buffer, as offsets in the copy.
    fn inside(&self, address: usize, len: usize) -> (usize, usize) {
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let from = address.clamp(start, end);
        (from - start, (address + len).clamp(from, end) - start)
    }

    /// Shaders of `list` may write `[address, address + len)` of the copy
    /// (unordered access): after the list's submission has run, the range
    /// is copied back into title memory, where the title reads it; until
    /// then no refresh copies title memory over it. Call after the
    /// [`Shadow::refresh`] that gives the shaders the title's data.
    ///
    /// shortcut: what shaders wrote is found by keeping the range's bytes
    /// before the submission (a copy per declared range and submission);
    /// a GPU-side dirty mask would save that if big ranges make it slow.
    #[track_caller]
    pub(crate) fn gpu_writes(self: &Arc<Self>, list: &HostList, address: u64, len: u64) {
        let _zone = leonida_tracy::zone_fine!("mirror: shader writes declared");
        self.place.wrote();
        // The fed heap: what shaders write stays in its card buffer, and
        // nothing comes back (the title's CPU reads none of it). The list
        // holds it, as any copy it uses.
        if self.fed {
            list.hold_copy(self);
            return;
        }
        let len = len.min(self.left(address));
        // A buffer object's copy: shaders writing it is a fault of the
        // class's rule. The object leaves the class (mirrored from its next
        // lookup); what these shaders write stays in this copy.
        if let Some(object) = &self.uploaded {
            object.leave(crate::bufobj::Leave::ShaderWrites);
            list.hold_copy(self);
            return;
        }
        // Memory the GPU owns: what shaders write stays in the copy; of a
        // readback object it is copied back behind the submission.
        if self.owned {
            if self.pieces {
                crate::pieces::gpu_written(address, len);
            }
            list.hold_copy(self);
            if crate::poolheap::watch::on() && !self.window {
                crate::poolheap::watch::used(list.id(), self.start as usize, true);
            }
            if self.readback.is_some() {
                list.note_readback(self, address as usize, len as usize);
            }
            #[cfg(feature = "diagnostics")]
            crate::regions::unbacked(address as usize, len as usize);
            return;
        }
        list.defer_gpu_write(self, address as usize, len as usize);
    }

    /// At submission: a card copy of a flight writes `[address, address +
    /// len)` of this copy from another copy's bytes (`crate::host`'s
    /// refreshes done on the card, its `Closed` ranges). As [`Shadow::writing`]
    /// for refreshes (they leave the range alone until the flight lands)
    /// and for the flights' counts, but with no snapshot: nothing of such a
    /// range is put back into title memory, and the title's bytes are not
    /// put in beside it either ([`Shadow::merge_under_writes`]: the card
    /// copy would write over them).
    ///
    /// Five runs: these ranges were declared with `writing`, and in
    /// windows mapped in the card's memory ([`WINDOW_MAPPED_MOST`]) its
    /// snapshot read them over the bus, write-combined:
    /// under 1 MB a frame took the snapshots from 2.3 ms (a run that had no
    /// such ranges) to 26-120 ms, 62% of the submitting thread (a run's
    /// profile: `copy_jobs` in `take_snapshots`, the loads of the copy).
    pub(crate) fn closing(&self, address: usize, len: usize) {
        if self.owned {
            return;
        }
        let range = (address, address + len);
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        self.flights.lock().unwrap_or_else(|e| e.into_inner()).declare(range, PREPARED.load(Ordering::Relaxed));
        if pending.contains(&range) {
            return;
        }
        pending.push(range);
        pending.closed.insert(range);
    }

    /// At submission, after the range's refresh: a submitted list's shaders
    /// write this range. Its bytes are kept to tell later what the GPU wrote:
    /// one snapshot per copy and submission, each byte taken once, when the
    /// first range holding it is declared (the world declares overlapping
    /// views of its 174 MB heap dozens of times, from different offsets: a
    /// snapshot grown to cover each was copied whole every time), in reused
    /// memory (fresh snapshots cost ~2.3 million page faults per world
    /// frame).
    pub(crate) fn writing(&self, address: usize, len: usize) {
        if self.owned {
            return;
        }
        if self.mapped {
            MAPPED[3].fetch_add(1, Ordering::Relaxed);
        }
        let range = (address, address + len);
        let mut pending = locked(&self.pending, 2);
        #[cfg(feature = "diagnostics")]
        {
            SNAP_STATS[0].fetch_add(1, Ordering::Relaxed);
            SNAP_STATS[1].fetch_add(pending.len() as u64, Ordering::Relaxed);
        }
        // Counted for this submission (once), whether or not an earlier one
        // still holds the range (the copy-back runs on its own thread).
        {
            let mut flights = locked(&self.flights, 3);
            #[cfg(feature = "diagnostics")]
            SNAP_STATS[11].fetch_add(flights.0.len() as u64, Ordering::Relaxed);
            flights.declare(range, PREPARED.load(Ordering::Relaxed));
        }
        // Dispatches declare the same ranges thousands of times. A range
        // declared closed only (`closing`) has no snapshot yet: it gets one
        // now, as a range shaders write.
        if pending.contains(&range) {
            if !pending.closed(&range) || self.card.is_some() {
                return;
            }
            pending.closed.remove(&range);
        }
        // In the card's memory: no snapshot. What shaders wrote is found on
        // the card (`Host::card_before` reads the declared ranges from the
        // lists).
        if self.card.is_some() {
            pending.push(range);
            return;
        }
        // The parts no declared range holds yet: their bytes are taken now,
        // just after the range's refresh (a part declared earlier has not
        // been refreshed since, and keeps the bytes taken then).
        let mut parts = vec![self.inside(address, len)];
        for &(a, e) in pending.iter() {
            // (Most declared ranges lie elsewhere in the copy. A closed
            // range has no bytes in the snapshot.)
            if e <= address || a >= address + len || (a, e) == range || pending.closed(&(a, e)) {
                continue;
            }
            let (a, e) = self.inside(a, e - a);
            let mut rest = Vec::with_capacity(parts.len() + 1);
            for (from, to) in parts {
                if e <= from || a >= to {
                    rest.push((from, to));
                    continue;
                }
                if from < a {
                    rest.push((from, a));
                }
                if e < to {
                    rest.push((e, to));
                }
            }
            parts = rest;
        }
        pending.push(range);
        let taken: usize = parts.iter().map(|&(from, to)| to.saturating_sub(from)).sum();
        BACK_CLASS[usize::from(!self.window)].fetch_add(taken as u64, Ordering::Relaxed);
        if self.mapped {
            mapped_read(0, taken);
        }
        let total = self.len as usize;
        let mut before = locked(&self.before, 4);
        #[cfg(feature = "diagnostics")]
        let made = std::time::Instant::now();
        let snapshot = before.get_or_insert_with(|| {
            #[cfg(feature = "diagnostics")]
            SNAP_STATS[6].fetch_add(1, Ordering::Relaxed);
            pooled(total)
        });
        #[cfg(feature = "diagnostics")]
        SNAP_STATS[7].fetch_add(made.elapsed().as_micros() as u64, Ordering::Relaxed);
        let at = snapshot.as_mut_ptr() as usize;
        // Noted, and taken with the submission's other snapshots when its
        // refreshes are done (`take_snapshots`): the range is declared from
        // here on, so nothing changes its bytes before then. The snapshot's
        // memory stays where it is until the range is done with
        // (`copy_back_done`).
        #[cfg(feature = "diagnostics")]
        SNAP_STATS[10].fetch_add(taken as u64, Ordering::Relaxed);
        let mut snaps = SNAPS.lock().unwrap_or_else(|e| e.into_inner());
        let data = self.data as usize;
        snaps.extend(parts.into_iter().filter(|&(from, to)| from < to).map(|(from, to)| (data + from, at + from, to - from)));
    }

    /// After the submission ran: copies the bytes its shaders wrote back
    /// into title memory (unmapped pages left alone), and only those: the
    /// title's threads write the same buffers while the GPU runs (its
    /// command memory shares the big GPU heap with what shaders write), and
    /// putting back the copy's older bytes there broke the title's own
    /// records (a fence list read as -1, title+0x4e9b54a). So not the
    /// title's bytes either, as they were read a moment before: only the
    /// runs of bytes the GPU changed are stored ([`merge_piece`],
    /// [`store_runs`]). Returns the bytes
    /// written. The range must lie in ranges declared with
    /// [`Shadow::writing`] and not yet done: `Host::execute` passes the
    /// union of a submission's ranges, each byte once, then calls
    /// [`Shadow::copy_back_done`]. `found` is the pieces of the range that
    /// differ from the snapshot, found beforehand ([`find_all`]).
    pub(crate) fn copy_back_with(&self, address: usize, len: usize, found: Vec<(usize, usize)>) -> usize {
        let _zone = leonida_tracy::zone!("what shaders wrote: copy back");
        // (Memory the GPU owns has no declared ranges to put back.)
        if self.owned {
            return 0;
        }
        let snapshot = self.before.lock().unwrap_or_else(|e| e.into_inner());
        let mut written = 0;
        let (from, to) = self.inside(address, len);
        let start = self.start as usize;
        self.compared(from, to);
        if let Some(before) = &*snapshot
            && from < to
        {
            // SAFETY: `writing` set the snapshot's bytes of every declared
            // range, at the copy's offsets.
            let before = unsafe { std::slice::from_raw_parts(before.as_ptr().add(from), to - from) };
            // By 64 KiB piece: title memory read only where the GPU wrote.
            let differing = found;
            #[cfg(feature = "diagnostics")]
            let syncing = {
                use crate::copystat::{C, add};
                add(C::BackDiffer, differing.len() as u64);
                std::time::Instant::now()
            };
            // The pieces' guards opened together.
            self.opening(differing.iter().copied());
            // Sized to each stretch read (`back_piece`): a zeroed 64 KiB per
            // range, most of whose ranges differ nowhere, was most of the
            // work for small ranges.
            let (mut title, mut runs) = (Vec::new(), Vec::new());
            for (at, n) in differing {
                // SAFETY: inside the mapping; only the submitting thread
                // writes it.
                let host = unsafe { std::slice::from_raw_parts_mut(self.data.add(at), n) };
                let old = &before[at - from..at - from + n];
                let mut merging = None;
                let read = |first: usize, title: &mut [u8], card: &[u8]| {
                    merging = Merging::read(start + at + first, title, card);
                    merging.is_some()
                };
                if back_piece(host, old, &mut title, &mut runs, read).is_none() {
                    continue;
                }
                // Only the runs the GPU changed ([`merge_piece`]).
                written += merging.map_or(0, |merging| merging.store(&title, &runs));
            }
            // Our write shows as a title write at the copy's next refresh,
            // which copies those pages once more (some dozens of MB a
            // frame). Asking about the whole range here, to note them
            // current, cost more: 19-31 askings a frame over 110-174 MB of
            // view memory, each a walk of its guards.
            #[cfg(feature = "diagnostics")]
            crate::copystat::add(crate::copystat::C::BackSyncUs, syncing.elapsed().as_micros() as u64);
        }
        written
    }

    /// Offsets `[from, to)` of the copy are compared with the snapshot: for
    /// the frame line's counts.
    fn compared(&self, from: usize, to: usize) {
        #[cfg(feature = "diagnostics")]
        crate::copystat::add(crate::copystat::C::BackCompared, (to - from) as u64);
        let (bytes, ranges) = if self.window { (2, 5) } else { (3, 6) };
        BACK_CLASS[bytes].fetch_add((to - from) as u64, Ordering::Relaxed);
        BACK_CLASS[ranges].fetch_add(1, Ordering::Relaxed);
        if !self.window && self.len >= 1 << 20 {
            BACK_CLASS[4].fetch_add((to - from) as u64, Ordering::Relaxed);
        }
    }

    /// The relay: the declared range `[address, address + len)` of a copy
    /// in the PC's memory is about to be looked through
    /// (`crate::shadow::find_all`) by the thread that settles: counted as
    /// [`Shadow::copy_back_with`] counts it.
    pub(crate) fn relay_compared(&self, address: usize, len: usize) {
        let (from, to) = self.inside(address, len);
        self.compared(from, to);
    }

    /// The relay, for a copy in the PC's memory: offsets `[at, at + n)`
    /// are a 64 KiB piece of a declared range that differed from the
    /// snapshot when it was looked through. What the card wrote there
    /// since the snapshot was last brought up goes into title memory, those
    /// bytes only ([`merge_piece`]), and the stretch from the first to the
    /// last of them into the snapshot, so that the next flight's merge
    /// finds only what the card writes from now on.
    /// The copy is read once and never written: a later flight's shaders
    /// may be writing it at this moment. Under the snapshot's lock, which
    /// [`Shadow::merge_under_writes`] holds while it reads title memory
    /// and puts the title's bytes into the copy and the snapshot: the two
    /// never see each other half done. `now` and `title` are scratch
    /// memory. Returns the bytes written to title memory.
    pub(crate) fn relay_merge(&self, at: usize, n: usize, now: &mut Vec<u8>, title: &mut Vec<u8>) -> usize {
        let start = self.start as usize;
        if self.card.is_some() || self.owned || n == 0 || at + n > self.len as usize {
            return 0;
        }
        let mut snapshot = self.before.lock().unwrap_or_else(|e| e.into_inner());
        let Some(before) = snapshot.as_mut() else {
            let (id, start) = (self.id, self.start as usize);
            race(4, || format!("copy {id}: merge of {:#x}+{n:#x} found no snapshot", start + at));
            return 0;
        };
        if self.mapped {
            mapped_read(3, n);
        }
        now.clear();
        now.reserve(n);
        // SAFETY: inside the copy's mapping (checked above), read into
        // room just reserved; the card may write the mapping meanwhile, and
        // each byte read is one it held at some moment.
        unsafe {
            std::ptr::copy_nonoverlapping(self.data.add(at), now.as_mut_ptr(), n);
            now.set_len(n);
        }
        // SAFETY: the snapshot's allocation holds the copy's length
        // (`writing`), and these offsets are in a range declared and not
        // done with, whose bytes it holds; nothing else touches them
        // without the lock held here.
        let held = unsafe { std::slice::from_raw_parts_mut(before.as_mut_ptr().add(at), n) };
        let Some(first) = first_difference(now, held) else {
            return 0;
        };
        let last = last_difference(now, held).unwrap_or(first);
        let (at, n) = (at + first, last + 1 - first);
        let (now, held) = (&now[first..=last], &mut held[first..=last]);
        title.clear();
        title.resize(n, 0);
        // Title memory not there: looked at again when the next flight
        // that declared the range lands (the snapshot stays as it is).
        let Some(merging) = Merging::read(start + at, title, now) else {
            let id = self.id;
            race(5, || format!("copy {id}: merge of {:#x}+{n:#x} left, title memory not there", start + at));
            return 0;
        };
        let mut runs = Vec::new();
        merge_piece(now, held, title, 0, &mut runs);
        held.copy_from_slice(now);
        merging.store(title, &runs)
    }

    /// After [`Shadow::copy_back_with`] of a submission's ranges: every submitted
    /// step that declared one of `ranges` (`(address, end)`, as declared) is
    /// done with it (one submission runs at a time), and the snapshot with
    /// the last range.
    ///
    /// Several submissions may hold a range: `ranges` are
    /// those of one of them (each once), and a range is done with when the
    /// last submission that declared it is ([`Flights`]).
    pub(crate) fn copy_back_done(&self, ranges: &[(usize, usize)]) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let free = self.flights.lock().unwrap_or_else(|e| e.into_inner()).done(ranges);
        if !free.is_empty() {
            if free.len() <= 8 {
                pending.retain(|r| !free.contains(r));
            } else {
                let free: crate::host::FastSet<(usize, usize)> = free.into_iter().collect();
                pending.retain(|r| !free.contains(r));
            }
        }
        if !pending.is_empty() || self.card.is_some() {
            return;
        }
        let mut before = self.before.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(bytes) = before.take() {
            drop(before);
            // Parts noted for the snapshot and not yet taken: none, if
            // nothing declared is released early (the lock order is
            // `pending`, `before`, `SNAPS`, as in `writing`).
            {
                let (lo, hi) = (bytes.as_ptr() as usize, bytes.as_ptr() as usize + bytes.capacity());
                let snaps = SNAPS.lock().unwrap_or_else(|e| e.into_inner());
                let noted = snaps.iter().filter(|&&(_, to, _)| to >= lo && to < hi).count();
                if noted > 0 {
                    let (id, start) = (self.id, self.start);
                    race(2, || format!("copy {id} at {start:#x}: snapshot given back with {noted} parts noted, {} ranges released now", ranges.len()));
                }
            }
            give_back(bytes);
        }
    }

    /// Whether `range` (address, end) is among the ranges shaders may be
    /// writing ([`Shadow::writing`], [`Shadow::closing`]) not yet done.
    #[cfg(feature = "diagnostics")]
    pub(crate) fn holds(&self, range: (usize, usize)) -> bool {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).contains(&range)
    }

    /// Whether shaders of a submission not yet copied back may be writing
    /// the copy.
    pub(crate) fn writes_pending(&self) -> bool {
        !self.pending.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
    }

    /// Whether [`Shadow::update`] of `[address, address + len)` would leave
    /// title bytes behind, and why: a range shaders may be writing holds a
    /// page the title wrote since the copy last took it. The answer comes
    /// from the write-watch journal alone, as the submission's one asking
    /// left it (`crate::watch::asked`); where the journal cannot say it is
    /// yes. A page the copy never took whole counts as written if the title
    /// ever wrote it. Why: 0 the memory
    /// is not write-watched, 1 the submission's asking did not cover the
    /// range (view memory that is guarded and not write-watched), 2 the
    /// journal has a page there that the title wrote since the copy took
    /// it (whole 64 KiB pages: the title may have written other bytes of
    /// the page than the declared ones).
    pub(crate) fn stale_why(&self, address: usize, len: usize) -> Option<usize> {
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (from, to) = (address.max(start), (address + len).min(end));
        if from >= to {
            return None;
        }
        let busy: Vec<(usize, usize)> = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|&&(a, e)| a < to && e > from)
            .map(|&(a, e)| (a.max(from), e.min(to)))
            .collect();
        if busy.is_empty() {
            return None;
        }
        if self.watched.load(Ordering::Relaxed) == NOT_WATCHED {
            return Some(0);
        }
        busy.into_iter().find_map(|(a, e)| match crate::watch::asked(a, e) {
            Some((_, written)) => (!self.stale_pages(a, e, &written).0.is_empty()).then_some(2),
            None => Some(1),
        })
    }

    /// A list for the write watch's answers to a refresh of this copy
    /// ([`AskingList`]): [`Shadow::asking_list`] if no other thread holds
    /// it, else a new one, as with `LEONIDA_WATCH_LIST_REUSE=0`.
    fn lend_asking_list(&self) -> AskingList<'_> {
        self.lend(&self.asking_list)
    }

    fn lend<'a>(&self, list: &'a Mutex<Vec<(usize, u64)>>) -> AskingList<'a> {
        if crate::perf_flags::watch_list_reuse()
            && let Ok(list) = list.try_lock()
        {
            return AskingList::Kept(list);
        }
        AskingList::Own(Vec::new())
    }

    /// Of the pages `written` (`crate::watch`) of `[from, to)` (inside the
    /// buffer), those the title wrote since the copy took them, or the copy
    /// never took whole; with the taken buffers there. A taken buffer given
    /// back counts from here on ([`Shadow::takes_noted`]), as at a refresh:
    /// where shaders are writing, no refresh finds it.
    fn stale_pages(&self, from: usize, to: usize, written: &[(usize, u64)]) -> (Vec<usize>, Vec<(usize, usize)>) {
        let base = self.start as usize / PAGE;
        let mut copied = self.copied.lock().unwrap_or_else(|e| e.into_inner());
        let takes = self.takes_noted(from, to, &mut copied);
        let pages = written
            .iter()
            .filter(|&&(page, write)| page >= base && copied.get(page - base).is_none_or(|&at| at == 0 || write > at))
            .map(|&(page, _)| page)
            .collect();
        (pages, takes)
    }

    /// Where [`Shadow::stale_why`] says yes: puts the bytes the
    /// title changed into the copy, in the ranges shaders may be writing,
    /// and only those bytes, so that what the shaders write beside them
    /// stays (`crate::host::late`). For each page of such a range
    /// that the title wrote since the copy last took it, title memory as
    /// it is now is compared with what the copy held when the range was
    /// given to the shaders: the copy's CPU side for a copy in the card's
    /// memory (the changed runs go up before the next submission, each a
    /// copy of its own bytes, `runs_left` of them at most), the snapshot
    /// for the others (the changed bytes go into the copy and into the
    /// snapshot, so the compare after the card ran takes them for the
    /// title's and not the shaders').
    ///
    /// Whether the caller must still settle the flights: the journal
    /// cannot say what was written, a snapshot is missing, or `runs_left`
    /// ran out. Pages done before that stay done.
    pub(crate) fn merge_under_writes(&self, address: usize, len: usize, runs_left: &mut usize) -> bool {
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (from, to) = (address.max(start), (address + len).min(end));
        // Memory the GPU owns: the title's bytes are never put in.
        if from >= to || self.owned {
            return false;
        }
        // Not the closed ranges ([`Shadow::closing`]): a card copy of a
        // flight writes them over whatever is put in now, and the step
        // that reads them is itself done on the card behind it.
        let busy: Vec<(usize, usize)> = {
            let pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            pending
                .iter()
                .filter(|&&(a, e)| a < to && e > from && !pending.closed(&(a, e)))
                .map(|&(a, e)| (a.max(from), e.min(to)))
                .collect()
        };
        if busy.is_empty() {
            return false;
        }
        if self.watched.load(Ordering::Relaxed) == NOT_WATCHED {
            MERGE_SETTLES[0].fetch_add(1, Ordering::Relaxed);
            return true;
        }
        let base = start / PAGE;
        let mut title = vec![0u8; PAGE];
        let mut written = self.lend_asking_list();
        for (a, e) in busy {
            // As the refresh itself asks (`update_free`): the journal if
            // the submission's asking covered the range, else the kernel,
            // else the guards. The journal alone said nothing for copies
            // of view memory, which is guarded and not write-watched, and
            // those were all of one run's cases: the flights were settled
            // 4-5 times a frame for "0 pages looked at".
            let Some(now) = crate::watch::writes_into(a, e, None, &mut written) else {
                MERGE_SETTLES[1].fetch_add(1, Ordering::Relaxed);
                return true;
            };
            let (stale, takes) = self.stale_pages(a, e, &written);
            'pages: for page in stale {
                let (lo, hi) = ((page * PAGE).max(a), ((page + 1) * PAGE).min(e));
                if lo >= hi {
                    continue;
                }
                // Around the taken buffers, as a refresh copies: a declared
                // range can hold some no shader writes (a root view's runs
                // to the window's end), whose bytes are not title memory's.
                // The page may be noted all the same: `stale_pages` noted
                // the buffers left out of it.
                for (lo, hi) in outside(lo, hi, takes.clone()) {
                    let n = hi - lo;
                    let title = &mut title[..n];
                    // The lock of the copy's reference (the snapshot, or the
                    // CPU's side of a copy in the card's memory), from before
                    // title memory is read until the title's bytes are in: with
                    // the copy-back on its own thread (the module's notes) that thread
                    // puts what the card wrote into title memory and into the
                    // reference under the same lock, and a page read before
                    // such a merge and compared after it would take the card's
                    // bytes for the title's.
                    let mut before = self.before.lock().unwrap_or_else(|e| e.into_inner());
                    // A page that is not there is left as it is, and looked at
                    // again next time.
                    if !crate::host::read_into(lo as *const u8, title) {
                        continue 'pages;
                    }
                    MERGED[0].fetch_add(1, Ordering::Relaxed);
                    let at = lo - start;
                    if self.card.is_some() {
                        // SAFETY: inside the mapping of the copy's CPU side,
                        // which only the submitting thread writes.
                        let held = unsafe { std::slice::from_raw_parts_mut(self.data.add(at), n) };
                        let runs = changed_runs(title, held);
                        if runs.len() > *runs_left {
                            MERGE_SETTLES[3].fetch_add(1, Ordering::Relaxed);
                            return true;
                        }
                        *runs_left -= runs.len();
                        for (r, m) in runs {
                            held[r..r + m].copy_from_slice(&title[r..r + m]);
                            self.card_changed(at + r, at + r + m);
                            MERGED[1].fetch_add(1, Ordering::Relaxed);
                            MERGED[2].fetch_add(m as u64, Ordering::Relaxed);
                        }
                    } else {
                        let Some(snapshot) = before.as_mut() else {
                            MERGE_SETTLES[2].fetch_add(1, Ordering::Relaxed);
                            return true;
                        };
                        // SAFETY: the snapshot's allocation holds the copy's
                        // bytes at the copy's offsets (`writing`), and these
                        // are in a declared range.
                        let held = unsafe { std::slice::from_raw_parts_mut(snapshot.as_mut_ptr().add(at), n) };
                        for (r, m) in changed_runs(title, held) {
                            // SAFETY: inside the copy's mapping. The card may be
                            // writing the copy beside these bytes; they are
                            // written here and nothing around them.
                            unsafe { std::ptr::copy_nonoverlapping(title.as_ptr().add(r), self.data.add(at + r), m) };
                            held[r..r + m].copy_from_slice(&title[r..r + m]);
                            MERGED[1].fetch_add(1, Ordering::Relaxed);
                            MERGED[2].fetch_add(m as u64, Ordering::Relaxed);
                        }
                    }
                    drop(before);
                }
                // Taken, if the range holds all of the page that is in the
                // copy; else the rest of it is the refresh's, which notes
                // only whole pages, and the page is looked at again.
                if (page * PAGE).max(start) >= a && ((page + 1) * PAGE).min(end) <= e {
                    let mut copied = self.copied.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(at) = copied.get_mut(page - base) {
                        *at = now;
                    }
                }
            }
        }
        false
    }

    /// At submission: copies what changed of `[address, address + len)`
    /// since it was last copied (all of it if the memory is not
    /// write-watched). Returns the bytes copied.
    pub(crate) fn update(&self, address: usize, len: usize) -> usize {
        let _zone = leonida_tracy::zone_fine!("mirror: bring a range up to date");
        // Memory the GPU owns: the copy holds its bytes.
        if self.owned {
            return 0;
        }
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (from, to) = (address.max(start), (address + len).min(end));
        if from >= to {
            return 0;
        }
        let mut busy: Vec<(usize, usize)> = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .copied()
            .filter(|&(a, e)| a < to && e > from)
            .collect();
        // Diagnostics: the bytes left alone under shader writes
        // (`crate::askwhy`).
        #[cfg(feature = "diagnostics")]
        if !busy.is_empty() && crate::askwhy::on() {
            let left: usize = outside(from, to, busy.clone()).iter().map(|r| r.1 - r.0).sum();
            crate::askwhy::busy(to - from - left);
        }
        // Diagnostics: the write-combined heap's bytes asked about, by
        // class (`crate::wcheap`).
        #[cfg(feature = "diagnostics")]
        if crate::regions::meets_wc_heap(from, to - from) {
            crate::wcheap::refresh(&self.held, &outside(from, to, busy.clone()));
        }
        // Final ranges there (`crate::finals`): taken once per generation,
        // never asked about; the rest as below.
        if crate::finals::touches(from, to) {
            if let Some(bytes) = self.update_final(&outside(from, to, busy.clone())) {
                return bytes;
            }
        }
        if !busy.is_empty() {
            // Around ranges shaders are writing: the gaps, each as below
            // (in the world most submissions have such ranges; copying the
            // gaps whole cost ~1 s per frame).
            busy.sort_unstable();
            let mut gaps = Vec::new();
            let mut at = from;
            for (a, e) in busy {
                if a > at {
                    gaps.push((at, a));
                }
                at = at.max(e);
            }
            if at < to {
                gaps.push((at, to));
            }
            #[cfg(feature = "diagnostics")]
            {
                GAPS[0].fetch_add(1, Ordering::Relaxed);
                GAPS[1].fetch_add(gaps.len() as u64, Ordering::Relaxed);
            }
            return gaps.into_iter().map(|(a, e)| self.update_free(a, e)).sum();
        }
        self.update_free(from, to)
    }

    /// [`Shadow::update`] of `gaps` (in order, apart; where no shader
    /// writes) when final ranges lie there (`crate::finals::refresh`):
    /// their parts the copy does not hold at their generation are copied,
    /// the others left alone with nothing asked, and the rest of each gap
    /// is brought up to date as
    /// [`Shadow::update_free`] does ([`Shadow::update_pieces`]). `None`
    /// (nothing done) if no final range meets a gap.
    fn update_final(&self, gaps: &[(usize, usize)]) -> Option<usize> {
        let mut any = false;
        let mut bytes = 0;
        // The parts outside final ranges, each with its gap.
        let mut pieces: Vec<(usize, usize, (usize, usize))> = Vec::new();
        for &(from, to) in gaps {
            let once = |a: usize, b: usize| {
                #[cfg(feature = "diagnostics")]
                crate::regions::why(a, b, crate::regions::Why::Final);
                self.copy(a, b)
            };
            match crate::finals::refresh(&self.held, from, to, crate::finals::Path::Refresh, once) {
                Some((plain, copied)) => {
                    any = true;
                    bytes += copied;
                    pieces.extend(plain.into_iter().map(|(a, b)| (a, b, (from, to))));
                }
                None => pieces.push((from, to, (from, to))),
            }
        }
        if !any {
            return None;
        }
        #[cfg(feature = "diagnostics")]
        if crate::askwhy::on() {
            let all: usize = gaps.iter().map(|g| g.1 - g.0).sum();
            let plain: usize = pieces.iter().map(|p| p.1 - p.0).sum();
            crate::askwhy::finals(all - plain);
        }
        Some(bytes + self.update_pieces(&pieces))
    }

    /// Brings `pieces` (in order, apart; each with the gap of
    /// [`Shadow::update`] it lies in) up to date as [`Shadow::update_free`]
    /// does, where the rest of their gaps is final ranges just brought up
    /// to date. The pieces of a gap whose pages meet are one asking of the
    /// write watch or the guards; a final range that covers a whole page
    /// between two pieces splits them, and its pages are not asked about. A
    /// page is noted copied if its gap holds all of it that is in the copy:
    /// the bytes of it outside the pieces are final and in the copy.
    fn update_pieces(&self, pieces: &[(usize, usize, (usize, usize))]) -> usize {
        let mut bytes = 0;
        let mut i = 0;
        while i < pieces.len() {
            let span = pieces[i].2;
            let mut k = i + 1;
            while k < pieces.len() && pieces[k].2 == span && pieces[k].0 / PAGE <= (pieces[k - 1].1 - 1) / PAGE + 1 {
                k += 1;
            }
            let group: Vec<(usize, usize)> = pieces[i..k].iter().map(|&(a, b, _)| (a, b)).collect();
            i = k;
            let (first, last) = (group[0].0, group[group.len() - 1].1);
            if self.watched.load(Ordering::Relaxed) != NOT_WATCHED {
                #[cfg(feature = "diagnostics")]
                let asking = std::time::Instant::now();
                let mut written = self.lend_asking_list();
                if let Some(now) = crate::watch::writes_into(first, last, None, &mut written) {
                    self.watched.store(1, Ordering::Relaxed);
                    #[cfg(feature = "diagnostics")]
                    {
                        crate::watch::observe(first, last);
                        let us = asking.elapsed().as_micros() as u64;
                        crate::regions::asked(first, us);
                        crate::askwhy::asked(first, last, us);
                    }
                    let copied = self.copy_stale_pieces(&group, span, now, &written);
                    #[cfg(feature = "diagnostics")]
                    {
                        use crate::copystat::{C, add};
                        let asked: usize = group.iter().map(|r| r.1 - r.0).sum();
                        add(C::Checked, asked as u64);
                        add(C::Unchanged, asked.saturating_sub(copied) as u64);
                    }
                    bytes += copied;
                    continue;
                }
                self.watched.store(NOT_WATCHED, Ordering::Relaxed);
            }
            // Not watched (or nothing asked): copied whole.
            bytes += group.iter().map(|&(a, b)| self.update_free(a, b)).sum::<usize>();
        }
        bytes
    }

    /// With `LEONIDA_DIRTY_4K`, the 4 KiB pieces of the pages of `written` in
    /// `[from, to)` (`crate::watch::subpages`), where one of them is stale and was
    /// copied before: only then are they of use.
    fn pieces_of(&self, from: usize, to: usize, copied: &[u64], written: &[(usize, u64)]) -> Vec<(usize, u64, u64, u16)> {
        let base = self.start as usize / PAGE;
        let again = |&(page, write): &(usize, u64)| {
            page.checked_sub(base).and_then(|n| copied.get(n)).is_some_and(|&at| at != 0 && write > at)
        };
        if crate::watch::dirty4k() && written.iter().any(again) { crate::watch::subpages(from, to) } else { Vec::new() }
    }

    /// [`Shadow::copy_stale`] of the pieces of one asking (in order, apart,
    /// in the gap `span`): which pages are stale is decided for all of
    /// them before any page is noted, so a page two pieces share is copied
    /// in both; a page is noted copied at `now` if `span` holds all of it
    /// that is in the copy.
    fn copy_stale_pieces(&self, pieces: &[(usize, usize)], span: (usize, usize), now: u64, written: &[(usize, u64)]) -> usize {
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (first, last) = (pieces[0].0, pieces[pieces.len() - 1].1);
        let mut copied = self.copied.lock().unwrap_or_else(|e| e.into_inner());
        let takes = self.takes_noted((first / PAGE * PAGE).max(start), last.next_multiple_of(PAGE).min(end), &mut copied);
        let subs = self.pieces_of(first, last, &copied, written);
        let (runs, _why) = plan_stale_piece_spans(start, self.len as usize, &mut copied, pieces, span, now, written, &subs);
        #[cfg(feature = "diagnostics")]
        said_why(&_why);
        runs.into_iter().map(|(a, b)| self.copy_around(a, b, &takes)).sum()
    }

    /// [`Shadow::update`] of `[from, to)` (inside the buffer) where no
    /// shader writes.
    fn update_free(&self, from: usize, to: usize) -> usize {
        if self.watched.load(Ordering::Relaxed) != NOT_WATCHED {
            #[cfg(feature = "diagnostics")]
            let asking = std::time::Instant::now();
            let mut written = self.lend_asking_list();
            let mut marks = cold_skip::on().then(|| self.lend(&self.marks_list));
            if let Some(now) = crate::watch::writes_into(from, to, marks.as_deref_mut(), &mut written) {
                self.watched.store(1, Ordering::Relaxed);
                #[cfg(feature = "diagnostics")]
                {
                    crate::watch::observe(from, to);
                    let us = asking.elapsed().as_micros() as u64;
                    crate::regions::asked(from, us);
                    crate::askwhy::asked(from, to, us);
                }
                let copied = self.copy_stale(from, to, now, &written, marks.as_deref().map(Vec::as_slice));
                #[cfg(feature = "diagnostics")]
                {
                    use crate::copystat::{C, add};
                    add(C::Checked, (to - from) as u64);
                    add(C::Unchanged, (to - from).saturating_sub(copied) as u64);
                }
                return copied;
            }
            self.watched.store(NOT_WATCHED, Ordering::Relaxed);
        }
        #[cfg(feature = "diagnostics")]
        crate::copystat::add(crate::copystat::C::WholeBytes, (to - from) as u64);
        #[cfg(feature = "diagnostics")]
        crate::askwhy::whole(to - from);
        #[cfg(feature = "diagnostics")]
        let started = std::time::Instant::now();
        #[cfg(feature = "diagnostics")]
        crate::regions::why(from, to, crate::regions::Why::Unwatched);
        self.copy(from, to);
        #[cfg(feature = "diagnostics")]
        crate::copystat::whole(from, to - from, started.elapsed().as_micros() as u64);
        to - from
    }

    /// Copies the pages of `[from, to)` written after their last copy
    /// (`written`: last writes by page, in page order; `now`: this
    /// asking), whole pages within the buffer or the 4 KiB pieces of them that
    /// were written; with `marks`, chunks with no write since are passed over
    /// ([`cold_skip`]). (What is copied is cut to the range: next to it shaders
    /// may be writing the copy.)
    fn copy_stale(&self, from: usize, to: usize, now: u64, written: &[(usize, u64)], marks: Option<&[(usize, u64)]>) -> usize {
        let mut copied = self.copied.lock().unwrap_or_else(|e| e.into_inner());
        let takes = self.takes_noted(from, to, &mut copied);
        let subs = self.pieces_of(from, to, &copied, written);
        let plan = {
            let mut verified = marks.map(|_| self.verified.lock().unwrap_or_else(|e| e.into_inner()));
            let (start, len) = (self.start as usize, self.len as usize);
            plan_stale_spans(start, len, &mut copied, verified.as_deref_mut(), from, to, now, written, &subs, marks)
        };
        #[cfg(feature = "diagnostics")]
        said_why(&plan.why);
        COLD_SKIP[0].fetch_add(plan.walked as u64, Ordering::Relaxed);
        COLD_SKIP[1].fetch_add(plan.passed as u64, Ordering::Relaxed);
        plan.runs.into_iter().map(|(a, b)| self.copy_around(a, b, &takes)).sum()
    }

    /// Copies title memory `[from, to)`, cut to the buffer, into the copy,
    /// but the bytes of taken buffers there (`crate::wcheap`): title memory
    /// there is not what the GPU holds. They are left alone and counted
    /// (`crate::regions::skipped`); an ask that reads them is said where it
    /// is made (`crate::regions::ask_reaches_taken`). A window refreshes
    /// the whole span between its first and last ask, and in one run that
    /// span held 8 taken buffers no ask read: each refresh read them (3.3
    /// MB, a stale-read error each time). Returns the bytes copied.
    fn copy(&self, from: usize, to: usize) -> usize {
        let (from, to) = (from.max(self.start as usize), to.min((self.start + self.len) as usize));
        // Noted here too: a page is also noted copied on the word of final
        // ranges that were copied here ([`Shadow::update_pieces`]).
        let takes = self.takes_noted(from, to, &mut self.copied.lock().unwrap_or_else(|e| e.into_inner()));
        self.copy_around(from, to, &takes)
    }

    /// [`Shadow::copy`] around `takes`, the taken buffers there in address
    /// order (others of them may lie outside `[from, to)`).
    fn copy_around(&self, from: usize, to: usize, takes: &[(usize, usize)]) -> usize {
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        let (from, to) = (from.max(start), to.min(end));
        if from >= to {
            return 0;
        }
        let (mut at, mut copied, mut left) = (from, 0, 0);
        let first = takes.partition_point(|t| t.1 <= from);
        for &(a, b) in takes[first..].iter().take_while(|t| t.0 < to) {
            let (a, b) = (a.max(from), b.min(to));
            if at < a {
                copied += self.copy_title(at, a);
            }
            left += b - a;
            at = b;
        }
        if at < to {
            copied += self.copy_title(at, to);
        }
        if left > 0 {
            crate::regions::skipped(left);
            // Bytes the title gave a buffer of its own: likely read, where
            // a window's lie between its asks.
            if !self.window {
                crate::regions::buffer_over_taken(from, to - from, start, end - start);
            }
        }
        copied
    }

    /// Copies title memory `[from, to)` (inside the buffer, not empty) into
    /// the copy.
    fn copy_title(&self, from: usize, to: usize) -> usize {
        let start = self.start as usize;
        #[cfg(feature = "diagnostics")]
        crate::regions::read(from, to);
        // SAFETY: inside the mapping (`from` and `to` are within the buffer).
        let at = unsafe { self.data.add(from - start) };
        crate::host::copy_mapped(at, from as *const u8, to - from, false);
        self.card_changed(from - start, to - start);
        to - from
    }

    /// The taken buffers (`crate::wcheap`) sharing a byte with title memory
    /// `[from, to)`, in address order, whose bytes [`Shadow::copy`] leaves
    /// alone; none for a copy of memory the GPU owns, which nothing copies
    /// into.
    fn takes_in(&self, from: usize, to: usize) -> Vec<(usize, usize)> {
        if self.owned || from >= to {
            return Vec::new();
        }
        crate::regions::taken_spans(from, to - from)
    }

    /// [`Shadow::takes_in`] of `[from, to)` (inside the buffer) for a
    /// refresh that notes pages there in `copied`: the pages are noted as
    /// any other though the bytes of these buffers are left alone, and the
    /// buffers kept in `around`. The pages of one kept by an earlier
    /// refresh and given back since are noted never copied here, so the
    /// refresh that asks copies all of them. (Never to note the pages while
    /// the buffers are taken would copy what lies beside them again at
    /// every refresh, written or not, and have [`Shadow::stale_why`] say so.)
    fn takes_noted(&self, from: usize, to: usize, copied: &mut [u64]) -> Vec<(usize, usize)> {
        let takes = self.takes_in(from, to);
        let mut around = self.around.lock().unwrap_or_else(|e| e.into_inner());
        if takes.is_empty() && around.is_empty() {
            return takes;
        }
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        around.retain(|span| {
            let outside = span.1 <= from || span.0 >= to;
            if !outside && takes.binary_search(span).is_err() {
                let (first, last) = (span.0.max(start) / PAGE, (span.1.min(end) - 1) / PAGE);
                copied[first - start / PAGE..=last - start / PAGE].fill(0);
                // Written or not, they are to be looked at again.
                self.verified.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
            outside
        });
        around.extend_from_slice(&takes);
        takes
    }

    /// At submission, the ranges of title memory a submission's lists read
    /// through views of the engine's size (`crate::rootsize`), in any
    /// order: each is copied whole ([`Shadow::take_exact`]) but where
    /// shaders of a submission not yet copied back may be writing (those
    /// parts are left as [`Shadow::update`] leaves them), and where final
    /// ranges the copy holds lie (`crate::finals`).
    /// Returns the ranges after joining, the bytes copied and the bytes
    /// left alone under shader writes.
    pub(crate) fn take_exact(&self, ranges: &[(usize, usize)]) -> (usize, usize, usize) {
        if self.owned {
            return (0, 0, 0);
        }
        let ranges = self.cut(ranges);
        let (Some(&(from, _)), Some(&(_, to))) = (ranges.first(), ranges.last()) else {
            return (0, 0, 0);
        };
        let busy = self.busy(from, to);
        let free: Vec<(usize, usize)> = ranges.iter().flat_map(|&(lo, hi)| outside(lo, hi, busy.clone())).collect();
        let mut copied = 0;
        for &(lo, hi) in &free {
            // Final ranges there (`crate::finals`): taken once per
            // generation, then left alone.
            let once = |a: usize, b: usize| {
                crate::regions::why(a, b, crate::regions::Why::Final);
                self.copy(a, b)
            };
            let plain = match crate::finals::refresh(&self.held, lo, hi, crate::finals::Path::BySize, once) {
                Some((plain, bytes)) => {
                    copied += bytes;
                    plain
                }
                None => vec![(lo, hi)],
            };
            for (a, b) in plain {
                crate::regions::why(a, b, crate::regions::Why::BySize);
                copied += self.copy(a, b);
            }
        }
        let asked: usize = ranges.iter().map(|r| r.1 - r.0).sum();
        let free_bytes: usize = free.iter().map(|r| r.1 - r.0).sum();
        (ranges.len(), copied, asked - free_bytes)
    }

    /// `ranges` of title memory cut to the buffer, in order, those that
    /// overlap or touch as one.
    fn cut(&self, ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
        let (start, end) = (self.start as usize, (self.start + self.len) as usize);
        joined(ranges.iter().map(|&(a, b)| (a.max(start), b.min(end))).filter(|r| r.0 < r.1).collect())
    }

    /// The ranges shaders of a submission not yet copied back may be
    /// writing, cut to title memory `[from, to)`: what a refresh leaves
    /// alone, as [`Shadow::update`] does.
    fn busy(&self, from: usize, to: usize) -> Vec<(usize, usize)> {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|&&(a, e)| a < to && e > from)
            .map(|&(a, e)| (a.max(from), e.min(to)))
            .collect()
    }

    /// Whether shaders read and write this copy in the card's own memory
    /// ([`cards`]).
    pub(crate) fn carded(&self) -> bool {
        self.card.is_some()
    }

    /// The CPU side's bytes at offsets `[from, to)` changed: they go to the
    /// card's side before the next submission.
    fn card_changed(&self, from: usize, to: usize) {
        let Some(card) = &self.card else {
            return;
        };
        if from >= to {
            return;
        }
        let mut dirty = card.dirty.lock().unwrap_or_else(|e| e.into_inner());
        match dirty.last_mut() {
            Some(last) if from <= last.1 && to >= last.0 => *last = (last.0.min(from), last.1.max(to)),
            _ => dirty.push((from, to)),
        }
    }

    /// Of a copy in the card's memory: the CPU's side (PC memory), the
    /// card side's bytes from before if made yet, and their size.
    pub(crate) fn card_sides(&self) -> Option<(&ID3D12Resource, Option<ID3D12Resource>, u64)> {
        let card = self.card.as_ref()?;
        let before = card.before.lock().unwrap_or_else(|e| e.into_inner()).clone();
        Some((&card.staging, before, card.size))
    }

    /// Shader writes are declared for a copy in the card's memory: makes
    /// its "before" twin with `make` (bytes to buffer) if it has none.
    /// Whether one was made now: the caller fills it, whole, from the
    /// card's side before the submission's lists run. Without one (no
    /// memory) every piece of a declared range is fetched.
    pub(crate) fn card_make_before(&self, make: impl FnOnce(u64) -> Option<ID3D12Resource>) -> bool {
        let Some(card) = &self.card else {
            return false;
        };
        let mut before = card.before.lock().unwrap_or_else(|e| e.into_inner());
        if before.is_some() {
            return false;
        }
        *before = make(card.size);
        if before.is_some() {
            CARD_BYTES[1].fetch_add(card_hash_bytes(card.size), Ordering::Relaxed);
        }
        before.is_some()
    }

    /// The declared range `[address, end)` as the compare on the card
    /// takes it; `None` if none of it lies in the copy.
    pub(crate) fn card_span(&self, address: usize, end: usize) -> Option<CardSpan> {
        let (from, to) = self.inside(address, end.saturating_sub(address));
        (from < to).then(|| card_span_of(self.start as usize, from, to))
    }

    /// The pieces that hold offsets `[from, to)` of the copy (cut to it),
    /// as the card's hashing takes them.
    pub(crate) fn card_run(&self, from: usize, to: usize) -> CardSpan {
        let to = to.min(self.len as usize);
        card_span_of(self.start as usize, from.min(to.saturating_sub(1)), to)
    }

    /// The offsets of piece `i` of `span` that lie in the span.
    pub(crate) fn card_piece(&self, span: &CardSpan, i: u32) -> (usize, usize) {
        card_piece_of(self.start as usize, self.len as usize, span, i)
    }

    /// Before a copy-back puts `pieces` (offset in the copy, bytes) into
    /// title memory: their guards opened together
    /// (`crate::watch::opening`).
    pub(crate) fn opening(&self, pieces: impl Iterator<Item = (usize, usize)>) {
        let start = self.start as usize;
        crate::watch::opening(pieces.map(|(at, n)| (start + at, n)));
    }

    /// After a submission, for a copy in the card's memory: `gpu` is what
    /// the card's side holds at offset `at` on, in a piece the compare
    /// found differing. The bytes shaders wrote (those that differ from the
    /// CPU's side, which is what the card's side held when they started)
    /// go into title memory, those bytes only, as
    /// [`Shadow::copy_back_with`] puts them; the CPU's side takes the
    /// stretch from the first to the last of them merged (the title's
    /// bytes as read between them) and sends it up before the next
    /// submission. `title` is scratch memory.
    /// Returns the bytes written to title memory.
    pub(crate) fn card_merge(&self, at: usize, gpu: &[u8], title: &mut Vec<u8>) -> usize {
        let start = self.start as usize;
        if self.card.is_none() || at + gpu.len() > self.len as usize {
            return 0;
        }
        // SAFETY: inside the mapping (checked above); only the submitting
        // thread writes it.
        let old = unsafe { std::slice::from_raw_parts_mut(self.data.add(at), gpu.len()) };
        let Some(first) = first_difference(gpu, old) else {
            return 0;
        };
        let last = last_difference(gpu, old).unwrap_or(first);
        let (at, n) = (at + first, last + 1 - first);
        let (gpu, old) = (&gpu[first..=last], &mut old[first..=last]);
        title.clear();
        title.resize(n, 0);
        let mut written = 0;
        if let Some(merging) = Merging::read(start + at, title, gpu) {
            // As in `copy_back_with`: the card's byte where it is not what
            // it was before the submission, else the title's as read; the
            // CPU's side takes that, and only the card's runs are stored.
            let mut runs = Vec::new();
            merge_piece(gpu, old, title, 0, &mut runs);
            old.copy_from_slice(title);
            written = merging.store(title, &runs);
        } else {
            // Title memory is not mapped there: the copy keeps what the
            // card wrote, as before.
            old.copy_from_slice(gpu);
        }
        // The card's side and its "before" take the result.
        self.card_changed(at, at + n);
        written
    }

    /// The relay, for a copy in the card's memory: `gpu` is what the
    /// card's side held at offset `at` on when a fetch sent after send
    /// `fetched_after` (`crate::host`'s order of the queue) ran, in a piece
    /// the compare found differing. The bytes that differ from the CPU's
    /// side are what shaders wrote; they go into title memory, those bytes
    /// only ([`merge_piece`]), and into the CPU's side. Nothing is sent
    /// up afterwards (the card holds these bytes or newer ones: sending
    /// them up could undo a later flight's write), and the title's other
    /// bytes are left to the refresh.
    ///
    /// Left out: bytes of the CPU's side that hold title bytes the card
    /// had not received when the fetch ran, those still to go up and those
    /// that went up with a later send. There the card's side is the older
    /// one, and taking it for a shader's write would put it over what the
    /// title wrote. Under the CPU side's lock (the snapshot's, which such
    /// a copy has no other use for), as [`Shadow::merge_under_writes`].
    /// `title` is scratch memory. Returns the bytes written to title
    /// memory.
    pub(crate) fn card_merge_relay(&self, at: usize, gpu: &[u8], fetched_after: u64, title: &mut Vec<u8>) -> usize {
        let start = self.start as usize;
        let Some(card) = &self.card else {
            return 0;
        };
        if at + gpu.len() > self.len as usize {
            return 0;
        }
        let _side = self.before.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: inside the mapping (checked above). The offsets are in a
        // range declared and not done with, which no refresh writes; what
        // does write it (the title's bytes put in under shader writes)
        // holds the lock held here.
        let held = unsafe { std::slice::from_raw_parts_mut(self.data.add(at), gpu.len()) };
        let Some(first) = first_difference(gpu, held) else {
            return 0;
        };
        let last = last_difference(gpu, held).unwrap_or(first);
        let (at, n) = (at + first, last + 1 - first);
        let (gpu, held) = (&gpu[first..=last], &mut held[first..=last]);
        let skip: Vec<(usize, usize)> = {
            let dirty = card.dirty.lock().unwrap_or_else(|e| e.into_inner());
            let sent = card.sent.lock().unwrap_or_else(|e| e.into_inner());
            dirty
                .iter()
                .copied()
                .chain(sent.iter().filter(|s| s.2 > fetched_after).map(|s| (s.0, s.1)))
                .filter(|&(a, b)| a < at + n && b > at)
                .collect()
        };
        title.clear();
        title.resize(n, 0);
        let merging = Merging::read(start + at, title, gpu);
        let mut runs = Vec::new();
        for (a, b) in outside(at, at + n, skip) {
            let (a, b) = (a - at, b - at);
            // Title memory that is not mapped: the CPU's side keeps what
            // the card wrote, as before; `title` is scratch then.
            merge_piece(&gpu[a..b], &held[a..b], &mut title[a..b], a, &mut runs);
            held[a..b].copy_from_slice(&gpu[a..b]);
        }
        if merging.is_none() && !runs.is_empty() {
            let id = self.id;
            race(5, || format!("copy {id} (card): merge of {:#x}+{n:#x} into its CPU side only, title memory not there", start + at));
        }
        merging.map_or(0, |merging| merging.store(title, &runs))
    }
}

/// Diagnostics. Nothing here changes a copy or counts as a use of it.
#[cfg(feature = "diagnostics")]
impl Shadow {
    /// Where shaders find the copy: "card" (a card side), "mapped" (the
    /// card's memory the CPU maps), "fed" (the graphics heap fed in the
    /// card's memory),
    /// "pcw" and "pcb" (a window, a title buffer's copy, in the PC's
    /// memory).
    pub(crate) fn placement(&self) -> &'static str {
        if self.pieces {
            "pieces"
        } else if self.uploaded.is_some() {
            "uploaded"
        } else if self.fed {
            "fed"
        } else if self.owned {
            "owned"
        } else if self.card.is_some() {
            "card"
        } else if self.mapped {
            "mapped"
        } else if self.window {
            "pcw"
        } else {
            "pcb"
        }
    }
}

struct Entry<S = Arc<Shadow>> {
    end: u64,
    shadow: Option<S>,
    /// A buffer of the write-combined heap the GPU owns (`crate::wcheap`):
    /// its copy is made in the card's memory, never from title memory.
    taken: bool,
    /// Of such a buffer: title memory holds bytes the CPU wrote (initial
    /// data, a write lock closed) that go up to the copy once it is made.
    upload: bool,
    /// A buffer object of `crate::bufobj`, in its class or not: while in
    /// the class its copy is [`Shadow::uploaded_copy`], made at its first
    /// use; once it has left the class, a mirrored copy.
    object: Option<Arc<crate::bufobj::Object>>,
}

/// Title buffers by (start address, resource), with their copy once made.
/// Read by every lookup ([`find`]) of every recording thread; written where
/// an entry is registered, removed or reclassed, or its copy is made or let
/// go.
static BUFFERS: RwLock<BTreeMap<(u64, usize), Entry>> = RwLock::new(BTreeMap::new());

type Buffers = BTreeMap<(u64, usize), Entry>;

fn buffers() -> std::sync::RwLockReadGuard<'static, Buffers> {
    BUFFERS.read().unwrap_or_else(|e| e.into_inner())
}

fn buffers_mut() -> std::sync::RwLockWriteGuard<'static, Buffers> {
    let map = BUFFERS.write().unwrap_or_else(|e| e.into_inner());
    // Under the lock, before anything changes: an answer a thread kept
    // ([`Kept`]) is given no more.
    OPENED.fetch_add(1, Ordering::Release);
    map
}

/// How often the table of title buffers was opened for a change
/// ([`buffers_mut`]).
static OPENED: AtomicU64 = AtomicU64::new(0);

/// An answer of [`lookup`] a thread keeps: while the table is as it was
/// (`opened`), every ask `[address, end)` with `from <= address < until` and
/// `end <= self.end` finds the same buffer, whose copy is `copy`, the fed
/// heap's.
///
/// The answer holds the copy (`copy`, counted on this thread alone): an ask
/// it answers takes a count of the thread's and writes nothing another
/// thread reads ([`Found`]). A copy the table has let go stays with the
/// thread until its next ask no answer meets ([`found`]): at most [`KEPT`]
/// copies, with a thread that asks no more.
///
/// Why the span answers alike ([`holding_from`], [`next_above`]): the buffer that holds an
/// ask is the first, going down from the ask's address among the buffers
/// that start at or below it, that ends at or past the ask's end. From
/// `from` to `until` the buffers that start at or below the address are the
/// same ones in the same order, and those passed over before the holder end
/// at or below `from`, so they hold no ask that begins there.
struct Kept<T = Arc<Shadow>> {
    opened: u64,
    from: u64,
    until: u64,
    end: u64,
    copy: std::rc::Rc<T>,
}

/// A copy [`found`] gives. One a thread's kept answer gives ([`Kept`]) is
/// counted on that thread alone: taking it and letting it go write nothing
/// the other recording threads read, where a count on the copy itself is
/// one line of memory all of them write at every view made and every
/// address looked up. [`Found::shared`] takes the copy's own count, for
/// what outlives the ask or leaves the thread.
pub(crate) enum Found {
    Kept(std::rc::Rc<Arc<Shadow>>),
    Shared(Arc<Shadow>),
}

impl std::ops::Deref for Found {
    type Target = Arc<Shadow>;

    fn deref(&self) -> &Arc<Shadow> {
        match self {
            Found::Kept(copy) => copy,
            Found::Shared(copy) => copy,
        }
    }
}

impl Found {
    /// The copy, counted on itself.
    pub(crate) fn shared(self) -> Arc<Shadow> {
        match self {
            Found::Kept(copy) => Arc::clone(&copy),
            Found::Shared(copy) => copy,
        }
    }
}

/// Answers a thread keeps at a time.
const KEPT: usize = 4;

thread_local! {
    /// The thread's kept answers and the place of the next one.
    static KEPT_ANSWERS: std::cell::RefCell<(Vec<Kept>, usize)> = const { std::cell::RefCell::new((Vec::new(), 0)) };
}

/// Asks for the fed heap answered by a kept answer, and by the table
/// (diagnostics builds).
#[cfg(feature = "diagnostics")]
static KEPT_ASKS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// [`OPENED`] at the last report.
#[cfg(feature = "diagnostics")]
static OPENED_SEEN: AtomicU64 = AtomicU64::new(0);

/// The diagnostics report's line of [`KEPT_ASKS`] and [`LOST`].
#[cfg(feature = "diagnostics")]
pub(crate) fn kept_report(frames: f64) {
    let n = |k: usize| KEPT_ASKS[k].swap(0, Ordering::Relaxed) as f64 / frames;
    let opened = OPENED.load(Ordering::Relaxed);
    tracing::debug!(
        "the fed heap's copy found by address per frame: {:.0} by an answer the thread kept, {:.0} by the table \
         of title buffers; the table opened for a change {:.1} times a frame; copies made and let go, another \
         thread's stored first or the buffer changed, {:.2} a frame",
        n(0),
        n(1),
        opened.abs_diff(OPENED_SEEN.swap(opened, Ordering::Relaxed)) as f64 / frames,
        LOST.swap(0, Ordering::Relaxed) as f64 / frames
    );
}

/// The copy of an answer kept with `LEONIDA_KEPT_ANSWERS` above 4.
enum Copy {
    /// The fed heap's, there for the run: counted on the thread alone.
    Fed(std::rc::Rc<Arc<Shadow>>),
    /// Any other buffer's: a thread that asks no more must not hold it in
    /// the card's memory, so it is only held once it has answered.
    Other(std::sync::Weak<Shadow>),
}

impl Copy {
    fn of(shadow: &Arc<Shadow>) -> Copy {
        if shadow.fed { Copy::Fed(std::rc::Rc::new(shadow.clone())) } else { Copy::Other(Arc::downgrade(shadow)) }
    }
}

thread_local! {
    /// The thread's answers with `LEONIDA_KEPT_ANSWERS` above 4. (Never
    /// dropped: a thread-local with something to drop has the thread's end
    /// call into us. What is left holds no copy but the fed heap's.)
    static ANSWERS: std::cell::RefCell<std::mem::ManuallyDrop<crate::answers::Answers<Copy>>> =
        const { std::cell::RefCell::new(std::mem::ManuallyDrop::new(crate::answers::Answers::new())) };
}

/// The copy an answer of the calling thread's gives for `[address, end)`, if
/// one does ([`ANSWERS`]). The use of it is noted as the table's answer
/// notes one ([`note_small`]).
fn answered(address: u64, end: u64) -> Option<Found> {
    ANSWERS.with_borrow_mut(|answers| {
        answers.catch_up(&crate::descriptor::stage::Told);
        let found = match answers.find(address, end)? {
            Copy::Fed(fed) => return Some(Found::Kept(fed.clone())),
            Copy::Other(copy) => copy.upgrade(),
        };
        match found {
            Some(copy) => {
                if copy.uploaded.is_none() {
                    note_small(&copy);
                }
                Some(Found::Shared(copy))
            }
            // (Let go since, its change told by the time the table is asked.)
            None => {
                answers.forget_last();
                None
            }
        }
    })
}

/// How the asks by address were answered since [`asks_line`] last said:
/// ([`Answered`]).
static ASKS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

/// Who answered an ask, for [`ASKS`].
#[derive(Clone, Copy)]
pub(crate) enum Answered {
    /// What the thread kept.
    Thread,
    /// The table: the fed heap's copy, a buffer object's in its class, any
    /// other buffer's.
    Fed,
    Object,
    Buffer,
    /// No buffer holds it: a window of title memory, or nothing.
    Window,
    /// Its copy was made.
    Made,
    /// A draw state's own memo (`crate::draw` `Memo`), ahead of all these.
    Memo,
    /// The memo had no answer, and one of the above gave it.
    MemoPassed,
}

/// Counts an ask. (On the thread, given to [`ASKS`] by the hundred: a count
/// all recording threads write would cost more than what it counts.)
#[inline]
pub(crate) fn count_ask(by: Answered) {
    thread_local! {
        static COUNTS: std::cell::Cell<[u16; 8]> = const { std::cell::Cell::new([0; 8]) };
    }
    let mut counts = COUNTS.get();
    counts[by as usize] += 1;
    if counts[by as usize] == 128 {
        for (all, n) in ASKS.iter().zip(&mut counts) {
            if *n != 0 {
                all.fetch_add(u64::from(std::mem::take(n)), Ordering::Relaxed);
            }
        }
    }
    COUNTS.set(counts);
}

/// The log's line of [`ASKS`], with how often the table was opened for a
/// change and how many changes were told.
pub(crate) fn asks_line(frames: f64) {
    static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
    let now = [
        OPENED.load(Ordering::Relaxed),
        crate::descriptor::stage::memory_seq(),
        crate::descriptor::stage::seq(),
    ];
    let [opened, memory, told] = [0, 1, 2].map(|i| now[i].abs_diff(LAST[i].swap(now[i], Ordering::Relaxed)) as f64 / frames);
    let n: [f64; 8] = std::array::from_fn(|i| ASKS[i].swap(0, Ordering::Relaxed) as f64 / frames);
    if frames > 0.0 && n.iter().sum::<f64>() > 0.0 {
        let of = |by: Answered| n[by as usize];
        tracing::info!(
            "host copies found by address, per frame over {frames:.0} frames (LEONIDA_KEPT_ANSWERS={}): {:.0} by what the \
             thread kept, {:.0} by the table of title buffers ({:.0} the fed heap's, {:.0} buffer objects', {:.0} other \
             buffers'), {:.1} made, {:.0} windows or none; draws' asks: {:.0} answered by their state's memo, {:.0} passed \
             on; the table opened for a change {opened:.1} times, {memory:.1} changes of memory told of {told:.1}",
            crate::perf_flags::kept_answers(),
            of(Answered::Thread),
            of(Answered::Fed) + of(Answered::Object) + of(Answered::Buffer),
            of(Answered::Fed),
            of(Answered::Object),
            of(Answered::Buffer),
            of(Answered::Made),
            of(Answered::Window),
            of(Answered::Memo),
            of(Answered::MemoPassed),
        );
    }
}

/// `f` of the copy a kept answer of the calling thread gives for `[address,
/// end)`, if one does (`LEONIDA_KEPT_ANSWERS=4`; else [`answered`]).
fn kept<R>(address: u64, end: u64, f: impl FnOnce(&std::rc::Rc<Arc<Shadow>>) -> R) -> Option<R> {
    let opened = OPENED.load(Ordering::Acquire);
    KEPT_ANSWERS.with_borrow(|(kept, _)| {
        kept.iter()
            .find(|k| k.opened == opened && k.from <= address && address < k.until && end <= k.end)
            .map(|k| f(&k.copy))
    })
}

/// The calling thread keeps `answer`, and lets go the answers the table's
/// change has ended, with their copies; with none ended and no place free,
/// in the place of the oldest.
fn keep(answer: Kept) {
    KEPT_ANSWERS.with_borrow_mut(|answers| keep_in(answers, answer));
}

/// [`keep`] in a thread's answers (`kept`, and the place of the oldest).
fn keep_in<T>((kept, next): &mut (Vec<Kept<T>>, usize), answer: Kept<T>) {
    kept.retain(|k| k.opened == answer.opened);
    if kept.len() < KEPT {
        kept.push(answer);
    } else {
        *next %= KEPT;
        kept[*next] = answer;
        *next = (*next + 1) % KEPT;
    }
}

/// How the layer registers a title buffer (`crate::wcheap::registering`).
pub(crate) enum Registered {
    /// Mirrored, as any title memory.
    Mirrored,
    /// A buffer of the write-combined heap the GPU owns (`crate::wcheap`):
    /// with whether it has bytes the CPU wrote (initial data).
    Taken(bool),
    /// A buffer object of `crate::bufobj`.
    Uploaded(Arc<crate::bufobj::Object>),
}

/// A title buffer exists at `start` (`len` bytes). Inside the title's
/// creation of a buffer the write-combined heap gives to the GPU
/// (`crate::wcheap::registering`), it is taken here, before anything can
/// ask for its copy: every other title buffer still registered over its
/// bytes (the buffer that had the address before, kept past its release)
/// is let go first, with its copy ([`over_taken`]), and windows outside
/// buffers already over it are counted
/// (`crate::regions::Refused::WindowBefore`). Inside the creation of a
/// buffer object of `crate::bufobj` this registration is the object's, and
/// other title buffers still registered over its bytes are let go the same
/// way, among the 256 entries below its end.
pub(crate) fn register(resource: usize, start: u64, len: u64) {
    let class = crate::wcheap::registering(start as usize, len as usize);
    insert(resource, start, len, class);
}

/// The buffer object `object` (`crate::bufobj`), which no resource of the
/// API registered inside its creation, at the creation's return: with
/// count x stride, under no resource (key 0).
pub(crate) fn register_object(object: Arc<crate::bufobj::Object>) {
    let (start, len) = (object.start as u64, object.len as u64);
    insert(0, start, len, Registered::Uploaded(object));
}

/// Whether a registered title buffer shares a byte with `[start, start +
/// len)`.
pub(crate) fn meets_registered(start: usize, len: usize) -> bool {
    let (start, end) = (start as u64, (start + len.max(1)) as u64);
    buffers().range(..(end, 0)).rev().take(256).any(|(_, e)| e.end > start)
}

/// The longest title buffer registered since the start that meets memory a
/// buffer can be taken in (`crate::regions::meets_takeable`): a buffer over
/// a taken one starts less than this far below it ([`over_taken`]).
/// Written and read with the table locked for a change.
///
/// That holds because the title's heaps are reserved, and noted
/// (`crate::regions::reserved`), before any buffer in them is registered,
/// and a noted reservation is never forgotten. A buffer registered over
/// memory reserved again later as a heap would not be counted.
static LONGEST_TAKEABLE: AtomicU64 = AtomicU64::new(0);

/// The title buffers other than `resource`'s registered over `[start, end)`,
/// which is being taken: all of them, however many smaller buffers lie
/// between their start and `end` (one that holds hundreds of them would
/// otherwise keep its copy, which reads the GPU's bytes). Looked for among
/// those that start at most `longest` below `start`, the length of the
/// longest that can be over it: one that starts further down ends at or
/// below `start`.
fn over_taken<S>(
    map: &BTreeMap<(u64, usize), Entry<S>>,
    resource: usize,
    start: u64,
    end: u64,
    longest: u64,
) -> Vec<(u64, usize)> {
    map.range((start.saturating_sub(longest), 0)..(end, 0))
        .filter(|(k, e)| e.end > start && k.1 != resource)
        .map(|(k, _)| *k)
        .collect()
}

fn insert(resource: usize, start: u64, len: u64, class: Registered) {
    let end = start + len;
    let take = match class {
        Registered::Taken(data) => Some(data),
        _ => None,
    };
    let uploaded = matches!(class, Registered::Uploaded(_));
    let mut stale: Vec<Arc<Shadow>> = Vec::new();
    // The end of an entry this one replaces under the same key, if longer:
    // its range is told changed too.
    let mut told = end;
    {
        let mut map = buffers_mut();
        // Another buffer registered over a buffer object in its class: its
        // entry is not the object's (counted, must be 0).
        if !uploaded
            && crate::bufobj::any()
            && map
                .range(..(end, 0))
                .rev()
                .take(256)
                .any(|(_, e)| e.end > start && e.object.as_ref().is_some_and(|o| o.in_class()))
        {
            crate::bufobj::registered_over(start as usize, len as usize);
        }
        if crate::regions::meets_takeable(start as usize, len as usize) {
            LONGEST_TAKEABLE.fetch_max(len, Ordering::Relaxed);
        }
        if take.is_some() || uploaded {
            let over: Vec<(u64, usize)> = if take.is_some() {
                // A take lies in memory buffers are taken in, so every
                // buffer over it is counted in the longest; a take anywhere
                // else (none is) is looked for over the whole table.
                let longest = if crate::regions::in_takeable(start as usize, len as usize) {
                    LONGEST_TAKEABLE.load(Ordering::Relaxed)
                } else {
                    u64::MAX
                };
                over_taken(&map, resource, start, end, longest)
            } else {
                map.range(..(end, 0))
                    .rev()
                    .take(256)
                    .filter(|(_, e)| e.end > start)
                    .map(|(k, _)| *k)
                    .collect()
            };
            for key in over {
                let gone = map.remove(&key);
                if let Some(entry) = &gone {
                    crate::descriptor::stage::changed(key.0, entry.end);
                }
                let gone = gone.and_then(|e| e.shadow);
                if take.is_some() {
                    crate::wcheap::stale_entry(gone.is_some());
                }
                stale.extend(gone);
            }
        }
        let (taken, upload, object) = match class {
            Registered::Mirrored => (false, false, None),
            Registered::Taken(data) => (true, data, None),
            Registered::Uploaded(object) => (false, false, Some(object)),
        };
        insert_entry(
            &mut map,
            (start, resource),
            Entry { end, shadow: None, taken, upload, object },
            &mut told,
            &mut stale,
        );
        // The buffer answers for its range from now on (and the one it
        // replaced no more for its own). Told under the lock, as every
        // other change is: no find sees the new map with the old count.
        crate::descriptor::stage::changed(start, told);
    }
    for shadow in stale {
        crate::host::retire(shadow);
    }
    if take.is_some() {
        let windows = {
            let loose = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
            loose.range((start.saturating_sub(WINDOW), 0)..(end, 0)).filter(|(k, _)| k.0 + k.1 > start).count()
        };
        for _ in 0..windows {
            crate::regions::refused(crate::regions::Refused::WindowBefore, start as usize, len as usize);
        }
    }
}

/// The buffer object `object` (`crate::bufobj`) is released, or another
/// creation took its memory: its entries go, however they were registered,
/// with their copies, which the lists and uploads that hold them keep
/// alive.
pub(crate) fn let_go_object(object: &Arc<crate::bufobj::Object>) {
    let start = object.start as u64;
    let gone: Vec<Arc<Shadow>> = {
        let mut map = buffers_mut();
        let keys: Vec<(u64, usize)> = map
            .range((start, 0)..=(start, usize::MAX))
            .filter(|(_, e)| e.object.as_ref().is_some_and(|o| Arc::ptr_eq(o, object)))
            .map(|(k, _)| *k)
            .collect();
        keys.into_iter()
            .filter_map(|k| map.remove(&k))
            .filter_map(|e| {
                crate::descriptor::stage::changed(start, e.end);
                e.shadow
            })
            .collect()
    };
    for shadow in gone {
        crate::host::retire(shadow);
    }
}

/// A write lock on the buffer object `object` (`crate::bufobj`) closed:
/// the whole object goes up from title memory to its copy, ordered before
/// the next submission ([`owned_sends`]); before its first use nothing
/// does (that use reads title memory).
pub(crate) fn object_written(object: &Arc<crate::bufobj::Object>) -> crate::bufobj::Closed {
    let start = object.start as u64;
    let shadow = {
        let map = buffers();
        map.range((start, 0)..=(start, usize::MAX))
            .find(|(_, e)| e.object.as_ref().is_some_and(|o| Arc::ptr_eq(o, object)))
            .and_then(|(_, e)| e.shadow.clone())
            .filter(|s| s.uploaded.is_some())
    };
    match shadow {
        Some(shadow) if crate::perf_flags::bufobj_written_pages() => written_pages_up(&shadow),
        Some(shadow) => {
            owned_upload(&shadow, Upload::Written);
            crate::bufobj::Closed::Sent
        }
        None => crate::bufobj::Closed::BeforeUse,
    }
}

/// Which of a buffer object's pages its copy lacks, for
/// `LEONIDA_BUFOBJ_WRITTEN_PAGES` ([`written_pages_up`]).
#[derive(Default)]
struct Pages {
    /// The asking (`crate::watch::written_spans`) whose later writes the
    /// copy lacks: 0 before the first close, which sends the whole object;
    /// [`NOT_ASKED`] for memory that is not write-watched, whose closes all
    /// do. Locked from the asking until the upload is queued (or written in
    /// place): two closes send their pages in the order they asked.
    since: Mutex<u64>,
    /// An upload did not go up for want of upload memory ([`no_upload`]):
    /// the next close sends the whole object.
    missed: std::sync::atomic::AtomicBool,
    /// The closes in a row that sent the whole object because it was written,
    /// whole or near it ([`Pages::unasked`]).
    whole: std::sync::atomic::AtomicU32,
}

const NOT_ASKED: u64 = u64::MAX;
/// After this many closes in a row that found the object written, the closes
/// send it unasked, but for one in [`ASKED_AGAIN`].
const WRITTEN_WHOLE: u32 = 4;
const ASKED_AGAIN: u32 = 16;

/// What a close sends of an object of `len` bytes: all of it, or spans.
#[derive(Debug, PartialEq, Eq)]
enum Closing {
    Whole,
    Nothing,
    /// The spans, sorted and apart, and their bytes.
    Spans(Vec<(usize, usize)>, u64),
}

impl Pages {
    /// Whether this close sends the whole object with nothing asked: one the
    /// title fills at every close. An asking names each of its pages and takes
    /// them off Windows' list, so that the title's next write of each faults to
    /// be put there again, all to learn that nothing is spared. `since` stays
    /// where it is: the next asking names what was written from there on, no
    /// less than the copy lacks.
    fn unasked(&self) -> bool {
        let row = self.whole.load(Ordering::Relaxed);
        let unasked = row >= WRITTEN_WHOLE && !row.is_multiple_of(ASKED_AGAIN);
        if unasked {
            self.whole.store(row.wrapping_add(1), Ordering::Relaxed);
        }
        unasked
    }

    /// What the close under way sends, `since` this copy's under its lock
    /// and `ask` the asking from it. The spans only while they are under
    /// three quarters of the object: past that one copy of it costs less.
    fn closing(
        &self,
        since: &mut u64,
        len: u64,
        ask: impl FnOnce(u64) -> Option<(u64, Vec<(usize, usize)>)>,
    ) -> Closing {
        if self.missed.swap(false, Ordering::AcqRel) && *since != NOT_ASKED {
            *since = 0;
        }
        if *since == NOT_ASKED || (*since != 0 && self.unasked()) {
            return Closing::Whole;
        }
        let Some((now, spans)) = ask(*since) else {
            *since = NOT_ASKED;
            return Closing::Whole;
        };
        if std::mem::replace(since, now) == 0 {
            return Closing::Whole;
        }
        let bytes: u64 = spans.iter().map(|&(a, b)| (b - a) as u64).sum();
        let whole = bytes * 4 >= len * 3;
        self.whole.store(if whole { self.whole.load(Ordering::Relaxed).wrapping_add(1) } else { 0 }, Ordering::Relaxed);
        if bytes == 0 {
            Closing::Nothing
        } else if whole {
            Closing::Whole
        } else {
            Closing::Spans(spans, bytes)
        }
    }
}

/// Closes by [`written_pages_up`] since the last line: that sent the whole
/// object, nothing, spans; the spans, their bytes, and the bytes of those
/// objects they left out (nothing sent: all).
static PAGES_UP: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// [`PAGES_UP`] a frame, with the logged report.
pub(crate) fn written_pages_line(frames: f64) {
    if frames <= 0.0 || !crate::perf_flags::bufobj_written_pages() {
        return;
    }
    let [whole, nothing, partial, spans, bytes, spared] = PAGES_UP.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    tracing::info!(
        "buffer objects' written pages (LEONIDA_BUFOBJ_WRITTEN_PAGES), per frame over {frames:.0} frames: {whole:.1} closes sent \
         the whole object, {nothing:.1} nothing (no page written), {partial:.1} pages alone: {spans:.1} spans of {:.2} MB; {:.2} MB \
         left out",
        bytes / 1048576.0,
        spared / 1048576.0
    );
}

/// A close of a write lock on the buffer object of the copy `shadow`, with
/// `LEONIDA_BUFOBJ_WRITTEN_PAGES`: the pages written since the last close
/// go up, the rest the copy holds already. The whole object at its first
/// close, where no asking is to compare with; where its memory is not
/// write-watched; and after an upload that did not go up.
///
/// Each upload holds the bytes as they are after its asking, and a write
/// after that asking is the next one's: what the copy lacks is always in
/// the pages the next asking names. What the card reads when is as before:
/// the spans go in one section of [`OWNED_SENDS`] to the same queue, in the
/// order of the closes, ahead of the same submission.
/// Adapted from a GPL-3.0 port (see docs/credits.md).
fn written_pages_up(shadow: &Arc<Shadow>) -> crate::bufobj::Closed {
    let mut since = shadow.pages.since.lock().unwrap_or_else(|e| e.into_inner());
    let what = shadow.pages.closing(&mut since, shadow.len, |since| {
        crate::watch::written_spans(shadow.start as usize, shadow.len as usize, since)
    });
    let count = |i: usize, n: u64| PAGES_UP[i].fetch_add(n, Ordering::Relaxed);
    match what {
        Closing::Whole => {
            count(0, 1);
            owned_upload(shadow, Upload::Written);
            crate::bufobj::Closed::Sent
        }
        Closing::Nothing => {
            count(1, 1);
            count(5, shadow.len);
            crate::bufobj::Closed::Unwritten
        }
        Closing::Spans(spans, bytes) => {
            count(2, 1);
            count(3, spans.len() as u64);
            count(4, bytes);
            count(5, shadow.len - bytes);
            spans_up(shadow, &spans, bytes);
            crate::bufobj::Closed::Sent
        }
    }
}

/// [`owned_upload`] of `spans` of the buffer object's copy `shadow` alone
/// (sorted, apart, relative to its start, `bytes` in all): one piece of
/// upload memory for all of them, or written in place.
fn spans_up(shadow: &Arc<Shadow>, spans: &[(usize, usize)], bytes: u64) {
    let start = shadow.start as usize;
    if let Some(card) = &shadow.inplace {
        let sends = owned_sends_lock(false);
        let up = spans_in_place_or_pushed(&sends, host_copy_writer(), shadow, card, start, spans);
        drop(sends);
        crate::bufobj::counted(crate::bufobj::Sent::Close, bytes);
        // Written at the title's event (here) only: the bus writer's own
        // line counts what was pushed.
        if up != Up::Pushed {
            IN_PLACE[0].fetch_add(1, Ordering::Relaxed);
            IN_PLACE[1].fetch_add(bytes, Ordering::Relaxed);
            if up == Up::Outside {
                IN_PLACE[4].fetch_add(1, Ordering::Relaxed);
            }
        }
        return;
    }
    let mut made: Option<crate::staging::Made> = None;
    loop {
        let mut sends = owned_sends_lock(false);
        match sends.staging.cut_from(bytes, &mut made) {
            Ok(crate::staging::Piece { buffer: upload, offset, data, arena }) => {
                // SAFETY: the upload memory's mapping, `bytes` bytes at least.
                let mut into = unsafe { std::slice::from_raw_parts_mut(data, bytes as usize) };
                let mut offset = offset;
                for &(a, b) in spans {
                    let (dst, rest) = std::mem::take(&mut into).split_at_mut(b - a);
                    into = rest;
                    if !crate::host::read_title((start + a) as *const u8, dst) {
                        dst.fill(0);
                    }
                    let len = dst.len() as u64;
                    sends.sends.push(OwnedSend { copy: shadow.clone(), upload: upload.clone(), offset, at: shadow.lead + a as u64, len, arena });
                    offset += len;
                }
                OWNED_WAITING.store(true, Ordering::Release);
                drop(sends);
                drop(made);
                crate::bufobj::counted(crate::bufobj::Sent::Close, bytes);
                return;
            }
            Err(want) => {
                drop(sends);
                drop(made.take());
                match want.make() {
                    Some(m) => made = Some(m),
                    None => {
                        no_upload(shadow);
                        return;
                    }
                }
            }
        }
    }
}

/// [`spans_in_place`], or, given a `writer`, a job for each span pushed
/// under [`OWNED_SENDS`] (`held`), as [`in_place_or_pushed`] does for a
/// whole copy (a submission's own spans too where it waits for the writer
/// at its sends). From the first span the writer refuses on, the spans are
/// written here, once the writer got past every job pushed before.
fn spans_in_place_or_pushed<D: crate::buswrite::Dest + 'static>(
    held: &Sends,
    writer: Option<&'static crate::buswrite::Writer>,
    dest: &Arc<D>,
    card: &crate::cardwrite::CardBytes,
    start: usize,
    spans: &[(usize, usize)],
) -> Up {
    let mut rest = spans;
    if let Some(writer) = writer {
        if spans.iter().any(|&(_, end)| end > card.len()) {
            writer.wait_for_pushed();
            return if spans_in_place(held, card, start, spans) { Up::Here } else { Up::Outside };
        }
        while let Some((&(from, end), after)) = rest.split_first().filter(|_| !AT_SUBMISSION.get() || writer.waits_at_send()) {
            let dest: Arc<dyn crate::buswrite::Dest> = dest.clone();
            if writer.push(crate::buswrite::Job { dest, at: from, src: start + from, len: end - from }).is_err() {
                break;
            }
            rest = after;
        }
        if rest.is_empty() {
            return Up::Pushed;
        }
        writer.wait_for_pushed();
    }
    if spans_in_place(held, card, start, rest) { Up::Here } else { Up::Outside }
}

/// [`in_place`] of the spans of title memory at `start` alone.
fn spans_in_place(_held: &Sends, card: &crate::cardwrite::CardBytes, start: usize, spans: &[(usize, usize)]) -> bool {
    let mut wrote = true;
    for &(a, b) in spans {
        wrote &= card.write_title(a, start + a, b - a) != crate::cardwrite::Wrote::Outside;
    }
    crate::cardwrite::fence();
    wrote
}

/// The taken buffer at `start` (`crate::wcheap`) closed a write lock: the
/// whole buffer goes up from title memory to its copy, ordered before the
/// next submission ([`owned_sends`]), or when the copy is made if it is not
/// yet. Some(true) if it went up now, Some(false) if it waits for the copy,
/// None if no taken buffer is registered there.
pub(crate) fn taken_written(start: u64) -> Option<bool> {
    // Its copy made, as at most closes: found with the table left as it is.
    let made = buffers()
        .range((start, 0)..=(start, usize::MAX))
        .map(|(_, e)| e)
        .find(|e| e.taken)
        .and_then(|e| e.shadow.clone().filter(|s| s.taken));
    if let Some(shadow) = made {
        owned_upload(&shadow, Upload::Written);
        return Some(true);
    }
    let shadow = {
        let mut map = buffers_mut();
        let entry = map.range_mut((start, 0)..=(start, usize::MAX)).map(|(_, e)| e).find(|e| e.taken)?;
        match &entry.shadow {
            Some(shadow) if shadow.taken => shadow.clone(),
            _ => {
                entry.upload = true;
                return Some(false);
            }
        }
    };
    owned_upload(&shadow, Upload::Written);
    Some(true)
}

/// The readback object at `start` (`crate::copyback`) holds a CPU write
/// found at a lock's close: the whole object goes up from title memory to
/// its copy ahead of the next submission, or when the copy is made if it is
/// not yet. True if it went up now.
pub(crate) fn readback_written(start: u64) -> bool {
    let shadow = {
        let mut map = buffers_mut();
        let Some(entry) = map.range_mut((start, 0)..=(start, usize::MAX)).map(|(_, e)| e).find(|e| e.taken) else {
            return false;
        };
        match &entry.shadow {
            Some(shadow) if shadow.readback.is_some() => shadow.clone(),
            _ => {
                entry.upload = true;
                return false;
            }
        }
    };
    owned_upload(&shadow, Upload::Readback);
    true
}

/// The taken buffer at `start` is released (`crate::wcheap`): out of the
/// table with its copy, which the lists that hold it keep alive. Returns
/// whether one was there.
pub(crate) fn let_go_taken(start: u64) -> bool {
    let gone: Vec<Option<Arc<Shadow>>> = {
        let mut map = buffers_mut();
        let keys: Vec<(u64, usize)> =
            map.range((start, 0)..=(start, usize::MAX)).filter(|(_, e)| e.taken).map(|(k, _)| *k).collect();
        keys.into_iter()
            .filter_map(|k| map.remove(&k))
            .map(|e| {
                crate::descriptor::stage::changed(start, e.end);
                e.shadow
            })
            .collect()
    };
    let any = !gone.is_empty();
    for shadow in gone.into_iter().flatten() {
        crate::host::retire(shadow);
    }
    any
}

/// Why a taken buffer's or a buffer object's bytes go up from title
/// memory.
#[derive(Clone, Copy)]
pub(crate) enum Upload {
    /// Its initial data, or a write lock closed before its copy was made
    /// (a buffer object: its first use).
    First,
    /// A write lock closed.
    Written,
    /// A readback object's CPU write, found at a lock's close
    /// (`crate::copyback`, which counts it).
    Readback,
}

/// An upload of title memory to a copy in the card's memory, waiting for
/// the next submission ([`owned_sends`]): the caller copies `len` bytes
/// from `offset` in `upload` to `at` in `copy` ahead of the submission's
/// lists.
pub(crate) struct OwnedSend {
    pub(crate) copy: Arc<Shadow>,
    pub(crate) upload: ID3D12Resource,
    pub(crate) offset: u64,
    /// 0 but for a buffer object's pages sent alone ([`spans_up`]).
    pub(crate) at: u64,
    pub(crate) len: u64,
    /// The upload arena it was cut from (`crate::staging::Piece`); none for
    /// a buffer of its own, which the caller retires once it is on the queue.
    arena: Option<usize>,
}

impl OwnedSend {
    /// Whether `upload` is a buffer of its own (retired by the caller).
    pub(crate) fn own_buffer(&self) -> bool {
        self.arena.is_none()
    }
}

/// The uploads waiting, and the upload memory they are cut from.
struct Sends {
    sends: Vec<OwnedSend>,
    staging: crate::staging::Staging,
}

static OWNED_SENDS: Mutex<Sends> = Mutex::new(Sends {
    sends: Vec::new(),
    staging: crate::staging::Staging::new("upload memory of buffer objects and taken buffers", crate::bufobj::upload_memory),
});

/// Takes of [`OWNED_SENDS`] that found it held, since they were last taken
/// ([`sends_waits_taken`]): how many, their wait and the longest
/// (nanoseconds); and of them, those at a copy's first use ([`first_sends`]),
/// which hold the buffer table's write lock meanwhile, so that every
/// recording thread's find waits behind them: how many, their wait.
static SENDS_WAITS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// [`OWNED_SENDS`], taken; a take that finds it held is timed
/// ([`SENDS_WAITS`]). `first_use`: the caller holds the buffer table's
/// write lock ([`first_sends`]).
fn owned_sends_lock(first_use: bool) -> std::sync::MutexGuard<'static, Sends> {
    lock_timed(&OWNED_SENDS, &SENDS_WAITS, first_use)
}

/// `lock`, taken: a first try that finds it free reads no clock; one that
/// finds it held is counted into `waits`, in [`SENDS_WAITS`]'s order.
fn lock_timed<T>(lock: &'static Mutex<T>, waits: &[AtomicU64; 5], first_use: bool) -> std::sync::MutexGuard<'static, T> {
    match lock.try_lock() {
        Ok(held) => held,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            let began = std::time::Instant::now();
            let held = lock.lock().unwrap_or_else(|e| e.into_inner());
            let waited = began.elapsed().as_nanos() as u64;
            waits[0].fetch_add(1, Ordering::Relaxed);
            waits[1].fetch_add(waited, Ordering::Relaxed);
            waits[2].fetch_max(waited, Ordering::Relaxed);
            if first_use {
                waits[3].fetch_add(1, Ordering::Relaxed);
                waits[4].fetch_add(waited, Ordering::Relaxed);
            }
            held
        }
    }
}

/// [`SENDS_WAITS`] since they were last taken, set back to zero.
pub(crate) fn sends_waits_taken() -> [u64; 5] {
    SENDS_WAITS.each_ref().map(|c| c.swap(0, Ordering::Relaxed))
}

pub(crate) fn trim_uploads(finished: u64, now: u64) {
    let released = match OWNED_SENDS.try_lock() {
        Ok(mut sends) => sends.staging.trim(finished, now),
        Err(_) => return,
    };
    if !released.is_empty() {
        tracing::debug!(arenas = released.len(), "buffer objects: released idle upload arenas");
    }
}

/// Whether [`OWNED_SENDS`] may hold any, or a copy's first upload written
/// in place may be under way under that lock ([`first_sends`], which
/// queues nothing): asked at every submission, which then takes the lock
/// ([`owned_sends`]) and so goes after the uploads queued and after that
/// write and its fence.
static OWNED_WAITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Uploads of taken buffers' bytes since the start, by [`Upload`]: count
/// and bytes each, then those that found no upload buffer.
pub(crate) static OWNED_UPLOADS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// Since the last time they were taken ([`in_place_taken`]): uploads
/// written in place of buffer objects and their bytes, of taken buffers
/// and their bytes, and uploads that did not fit their mapping (never
/// expected: a mapping is its buffer's length, the copy's or more).
static IN_PLACE: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// [`IN_PLACE`], taken (`crate::copyshare`'s minute line).
pub(crate) fn in_place_taken() -> [u64; 5] {
    IN_PLACE.each_ref().map(|c| c.swap(0, Ordering::Relaxed))
}

/// `len` bytes of title memory at `src` into a copy's mapping `card`, under
/// [`OWNED_SENDS`] (`_held`: a later write holds later bytes, whichever
/// threads write; with the bus writer, [`in_place_or_pushed`] keeps that
/// true), then the store fence, before that lock is let go. A
/// source that cannot be read goes in as zeros, as into upload memory.
/// False if the bytes do not fit the mapping (nothing written). The
/// mapping is written and never read (`crate::cardwrite`).
fn in_place(_held: &Sends, card: &crate::cardwrite::CardBytes, src: usize, len: usize) -> bool {
    let wrote = card.write_title(0, src, len) != crate::cardwrite::Wrote::Outside;
    crate::cardwrite::fence();
    wrote
}

thread_local! {
    /// This thread runs a host submission's open-use uploads
    /// ([`at_submission`]).
    static AT_SUBMISSION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `f` as a host submission's own upload of an object its lists used under
/// an open write lock: written on the submitting thread, which would wait
/// for it before its lists anyway, once the bus writer got past what was
/// pushed before (not pushed to it, [`in_place_or_pushed`]). Where the
/// submission waits for the writer at its sends
/// ([`crate::buswrite::Writer::waits_at_send`]) it is pushed like any other
/// upload, and nothing is waited for here.
pub(crate) fn at_submission<R>(f: impl FnOnce() -> R) -> R {
    at_submission_after(host_copy_writer(), f)
}

/// [`at_submission`] with its writer given. The writer's backlog is waited
/// for here, before `f` takes [`OWNED_SENDS`] or an object's pages: under
/// those locks only the jobs pushed in between are left to wait for, so the
/// title's closes and first uses do not stand behind the whole backlog.
/// Not where the submission waits for the writer at its sends: `f` pushes.
fn at_submission_after<R>(writer: Option<&'static crate::buswrite::Writer>, f: impl FnOnce() -> R) -> R {
    if let Some(writer) = writer
        && !writer.waits_at_send()
    {
        writer.wait_for_pushed();
    }
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            AT_SUBMISSION.set(self.0);
        }
    }
    let _back = Back(AT_SUBMISSION.replace(true));
    f()
}

/// The bus writer that host copies written in place go to
/// (`LEONIDA_HOSTCOPY_INPLACE_ASYNC`, `crate::buswrite`; set, as its value
/// says; unset, on discrete cards over 8.5 GiB: the host's decision,
/// `crate::perf_flags::hostcopy_inplace_async`); none otherwise or in
/// diagnostics builds: they are written at the title's events, as before.
fn host_copy_writer() -> Option<&'static crate::buswrite::Writer> {
    host_copy_writer_if(crate::perf_flags::hostcopy_inplace_async)
}

/// [`host_copy_writer`] with its switch given (`on`), asked only outside
/// diagnostics builds: they never use the writer (their check hashes the
/// bytes at the title's events), so their log does not say it is on.
fn host_copy_writer_if(on: impl FnOnce() -> bool) -> Option<&'static crate::buswrite::Writer> {
    (!cfg!(feature = "diagnostics") && on()).then_some(&crate::buswrite::HOST_COPIES)
}

/// Where an upload in place went ([`in_place_or_pushed`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Up {
    /// Written on this thread, and fenced.
    Here,
    /// Pushed to the bus writer, which writes it later.
    Pushed,
    /// Not written: the bytes do not fit the copy's mapping.
    Outside,
}

/// [`in_place`], or, given a `writer`, a job for its thread pushed under
/// [`OWNED_SENDS`] (`held`), so in the order of the uploads: the writer
/// reads `len` bytes of title memory at `src` when it gets to the job and
/// writes them at the start of `dest`'s mapping, and the next submission's
/// lists go after it (`crate::buswrite::before_lists`). A push the writer
/// refuses is written here once the writer got past every job pushed before
/// (all under this lock): an older job of the same copy, whose bytes the
/// writer may have read already, then never lands over the newer ones.
fn in_place_or_pushed<D: crate::buswrite::Dest + 'static>(
    held: &Sends,
    writer: Option<&'static crate::buswrite::Writer>,
    dest: &Arc<D>,
    card: &crate::cardwrite::CardBytes,
    src: usize,
    len: usize,
) -> Up {
    if let Some(writer) = writer {
        if len > card.len() {
            return Up::Outside;
        }
        // A submission's own upload is written here: it would wait for
        // the job at once. Not where it waits for the writer at its sends.
        if !AT_SUBMISSION.get() || writer.waits_at_send() {
            let dest: Arc<dyn crate::buswrite::Dest> = dest.clone();
            if writer.push(crate::buswrite::Job { dest, at: 0, src, len }).is_ok() {
                return Up::Pushed;
            }
        }
        writer.wait_for_pushed();
    }
    if in_place(held, card, src, len) { Up::Here } else { Up::Outside }
}

/// `len` bytes of title memory at `src` to offset `at` of `card`, through
/// the layer's reader ([`crate::cardwrite::CardBytes::write_title`]):
/// what a bus writer's job does for a copy ([`Shadow`]'s
/// `crate::buswrite::Dest`). False if they do not fit.
fn put_title(card: &crate::cardwrite::CardBytes, at: usize, src: usize, len: usize) -> bool {
    card.write_title(at, src, len) != crate::cardwrite::Wrote::Outside
}

/// A copy's mapping as a bus writer's destination ([`in_place_or_pushed`]):
/// a copy made elsewhere has none, and takes nothing.
impl crate::buswrite::Dest for Shadow {
    fn put(&self, at: usize, src: usize, len: usize) -> bool {
        self.inplace.as_ref().is_some_and(|card| put_title(card, at, src, len))
    }
}

/// [`owned_upload_held`] for a copy in card memory the CPU maps
/// ([`Shadow::host_copy_in_place`]): its bytes go from title memory
/// straight into it under [`OWNED_SENDS`] (`sends`, let go here after the
/// store fence), with the counts an upload has. Nothing is queued: no
/// submission sends anything for it or goes behind the copy queue on its
/// account. Diagnostics builds' check hashes what goes up: taken beside
/// first and written from there (the mapping is never read).
///
/// The mapping is borrowed from the copy, never cloned out of it: a clone
/// would keep the buffer, and its card memory, after the copy is let go.
fn upload_in_place(sends: std::sync::MutexGuard<'static, Sends>, shadow: &Arc<Shadow>, why: Upload) {
    let Some(card) = &shadow.inplace else {
        drop(sends);
        no_upload(shadow);
        return;
    };
    debug_assert!(shadow.readback.is_none(), "a readback object's copy is never made in card memory the CPU maps");
    let (src, len) = (shadow.start as usize, shadow.len as usize);
    let up = match &shadow.uploaded {
        Some(object) => {
            let sent = match why {
                Upload::First => crate::bufobj::Sent::First,
                Upload::Written | Upload::Readback => crate::bufobj::Sent::Close,
            };
            #[cfg(feature = "diagnostics")]
            {
                let mut beside = vec![0u8; len];
                if !crate::host::read_title(src as *const u8, &mut beside) {
                    beside.fill(0);
                }
                crate::bufobj::sent(object, sent, &beside);
                let wrote = card.write(0, &beside);
                crate::cardwrite::fence();
                if wrote { Up::Here } else { Up::Outside }
            }
            #[cfg(not(feature = "diagnostics"))]
            {
                let _ = object;
                crate::bufobj::counted(sent, len as u64);
                in_place_or_pushed(&sends, host_copy_writer(), shadow, card, src, len)
            }
        }
        None => {
            if !matches!(why, Upload::Readback) {
                let i = why as usize * 2;
                OWNED_UPLOADS[i].fetch_add(1, Ordering::Relaxed);
                OWNED_UPLOADS[i + 1].fetch_add(len as u64, Ordering::Relaxed);
            }
            in_place_or_pushed(&sends, host_copy_writer(), shadow, card, src, len)
        }
    };
    // After the fence: the bytes are on the bus before another writer, or
    // a submission that waited for this lock, goes on. Pushed, they are in
    // the writer's order (the push is under this lock), and the next
    // submission waits for them (`crate::buswrite::before_lists`).
    drop(sends);
    // Written at the title's event (here) only: the bus writer's own line
    // counts what was pushed.
    if up != Up::Pushed {
        let i = if shadow.uploaded.is_some() { 0 } else { 2 };
        IN_PLACE[i].fetch_add(1, Ordering::Relaxed);
        IN_PLACE[i + 1].fetch_add(len as u64, Ordering::Relaxed);
        if up == Up::Outside {
            IN_PLACE[4].fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// [`OWNED_SENDS`] taken for a copy's first upload ([`Upload::First`]) by
/// [`lookup`], with the piece of upload memory cut for it: under the table's
/// write lock, before the copy is stored in the table and before that lock
/// is let go. The caller stores the copy, lets the table go and queues the
/// upload ([`owned_upload_held`]). Another thread finds the copy only once
/// the table is let go, so its next submission ([`owned_sends`]) waits for
/// this lock and takes the upload, and a close's upload of the copy
/// ([`object_written`], [`taken_written`], [`readback_written`]) queues
/// behind it, with later bytes. A submission asks first whether any upload
/// waits ([`owned_sends_waiting`]): told so here, before the table is let
/// go.
///
/// The piece is cut here, before anything is stored: `Err` where upload
/// memory must be made first. The caller then stores nothing, lets both
/// locks go, makes it ([`crate::staging::Want::make`]) and tries the store
/// again with it (`made`), so that the copy is never in the table while its
/// first upload is not queued and [`OWNED_SENDS`] is free. What of `made`
/// is not used stays in it, for the caller to drop with no lock held.
///
/// The one place the two locks nest, in this order. Nothing done under
/// [`OWNED_SENDS`] takes the table's lock, waits for a thread that holds
/// it, or makes memory on the host: the cut from upload memory made
/// already, the store of the copy with what goes with it (the buffer
/// object's first use, the readback's note of its copy, the staged views'
/// change: locks of their own, under which nothing else is taken), the
/// read of title memory (it does not wait for a change of the mapping,
/// `crate::safecopy::read`), and the counts' and checks' own locks. Its
/// cost: the table's write lock, which every recording thread's
/// find waits for, is held while this waits for an upload under way on
/// another thread (a cut and a read of title memory), at a copy's first use
/// only; this copy's own bytes are read with the table let go.
///
/// A copy written in place ([`Shadow::host_copy_in_place`]) has no piece
/// cut ([`first_piece`]: never `Err`, no upload memory is wanted) and
/// queues nothing: the caller's [`owned_upload_held`] writes its first
/// bytes straight into its mapping, under this lock, after the table is
/// let go. Submissions are told all the same that an upload waits: the one
/// that finds the copy takes this lock before its lists go and so waits
/// for those bytes, as it would wait to take a queued upload; it then
/// finds nothing to send.
fn first_sends(
    copy: &Shadow,
    made: &mut Option<crate::staging::Made>,
) -> Result<(std::sync::MutexGuard<'static, Sends>, Cut), crate::staging::Want> {
    let mut sends = owned_sends_lock(true);
    // The bytes the first upload sends ([`first_len`]), counted once: the
    // piece is cut for them and `owned_upload_held` sends them.
    let sent = first_len(copy);
    let piece = first_piece(&mut sends, copy.host_copy_in_place(), sent, made)?;
    // Also for a copy written in place, which queues nothing: the
    // submission that finds the copy then takes this lock before its lists
    // go ([`owned_sends`]), and so waits for the copy's first bytes, which
    // are written under it ([`upload_in_place`]).
    OWNED_WAITING.store(true, Ordering::Release);
    Ok((sends, Cut { piece, sent }))
}

/// The piece of upload memory a first upload of `sent` bytes is cut
/// ([`first_sends`]); none, and nothing wanted, for a copy written in place
/// (`in_place`, [`Shadow::host_copy_in_place`]).
fn first_piece(
    sends: &mut Sends,
    in_place: bool,
    sent: u64,
    made: &mut Option<crate::staging::Made>,
) -> Result<Option<crate::staging::Piece>, crate::staging::Want> {
    if in_place {
        return Ok(None);
    }
    sends.staging.cut_from(sent, made).map(Some)
}

/// A piece of upload memory cut for an upload of `sent` bytes: what
/// [`owned_upload_held`] sends, and no more than the piece holds.
struct Cut {
    /// None for a copy written in place ([`Shadow::host_copy_in_place`]):
    /// no upload memory is cut for it.
    piece: Option<crate::staging::Piece>,
    sent: u64,
}

/// The bytes of title memory under the copy `shadow` (a taken buffer's, a
/// buffer object's), now, into upload memory that goes to the copy on the
/// card ahead of the next submission's lists ([`owned_sends`];
/// `Host::small_send`). The piece is cut, the bytes read and the upload
/// queued in one section of [`OWNED_SENDS`]: a later upload holds later
/// bytes, whichever threads make them. Upload memory is made with the lock
/// let go (`crate::staging`): the submitting thread waits for this lock.
///
/// A copy in card memory the CPU maps ([`Shadow::host_copy_in_place`]) is
/// written in place in that section instead ([`upload_in_place`]): no
/// upload memory, nothing queued.
fn owned_upload(shadow: &Arc<Shadow>, why: Upload) {
    if shadow.host_copy_in_place() {
        let sends = owned_sends_lock(false);
        owned_upload_held(sends, Cut { piece: None, sent: shadow.len }, shadow, why);
        return;
    }
    let mut made: Option<crate::staging::Made> = None;
    loop {
        let mut sends = owned_sends_lock(false);
        match sends.staging.cut_from(shadow.len, &mut made) {
            Ok(piece) => {
                owned_upload_held(sends, Cut { piece: Some(piece), sent: shadow.len }, shadow, why);
                // (Made for another length: dropped unlocked.)
                drop(made);
                return;
            }
            Err(want) => {
                drop(sends);
                drop(made.take());
                match want.make() {
                    Some(m) => made = Some(m),
                    None => {
                        no_upload(shadow);
                        return;
                    }
                }
            }
        }
    }
}

/// The bytes the first upload of `shadow` sends ([`Upload::First`]): its
/// length, or for a buffer object's copy whose range was placed before
/// (`crate::ownedslab::Placed::again`) its whole buffer (`crate::ownedslab::width`), the
/// bytes past the object zeroed: views reach them ([`Shadow::room`]), and
/// a committed or fresh range read zeros there.
fn first_len(shadow: &Shadow) -> u64 {
    whole_first_len(shadow.len, shadow.uploaded.as_ref(), shadow.slab.as_ref())
}

/// [`first_len`] of a copy of `len` bytes, of the buffer object `uploaded`
/// or none, in the place `slab` or committed: the copy's own fields, so
/// that the caller has nothing to mix up.
fn whole_first_len<O, H>(len: u64, uploaded: Option<&O>, slab: Option<&crate::ownedslab::Placed<H>>) -> u64 {
    if uploaded.is_some() && slab.is_some_and(|p| p.again()) { crate::ownedslab::width(len) } else { len }
}

/// Whether a copy [`lookup`] made, of the buffer object `uploaded`, in the
/// place `slab` (its range placed before, `crate::ownedslab::Placed::again`),
/// must be made again in a fresh range because no upload memory could be
/// made for its first upload (`no_memory`): its bytes would be another
/// copy's until a close's upload, and those past the object for good. The
/// copy's own fields, as [`whole_first_len`]'s.
fn made_again_fresh<O, H>(uploaded: Option<&O>, slab: Option<&crate::ownedslab::Placed<H>>, no_memory: bool) -> bool {
    uploaded.is_some() && slab.is_some_and(|p| p.again()) && no_memory
}

/// No upload memory could be made for the copy `shadow`'s upload: its bytes
/// did not go up (counted; said once).
fn no_upload(shadow: &Shadow) {
    shadow.pages.missed.store(true, Ordering::Release);
    if shadow.uploaded.is_some() {
        crate::bufobj::no_upload();
    } else if OWNED_UPLOADS[4].fetch_add(1, Ordering::Relaxed) == 0 {
        tracing::warn!(
            start = format_args!("{:#x}", shadow.start),
            len = shadow.len,
            "taken buffer: its bytes could not go up to its copy, no upload buffer"
        );
    }
}

/// [`owned_upload`] with [`OWNED_SENDS`] held already (`sends`) and the
/// piece of upload memory cut in that same section for the bytes it sends
/// (`cut`: `shadow.len`, or [`first_len`] for [`Upload::First`], counted
/// where the piece was cut).
fn owned_upload_held(mut sends: std::sync::MutexGuard<'static, Sends>, cut: Cut, shadow: &Arc<Shadow>, why: Upload) {
    let len = shadow.len;
    let Cut { piece, sent } = cut;
    debug_assert!(sent >= len, "an upload sends the copy's bytes at least");
    // `Host::copy_early` sends the fed heap's and the pieces' copies ahead
    // of these: none of these may go into them (`copy_take`).
    debug_assert!(
        !shadow.fed && !shadow.pieces,
        "an owned upload into the fed heap's or a pieces' copy: the early copy send would reorder it"
    );
    let Some(piece) = piece else {
        // No piece is cut only for a copy written in place. (Its range, if
        // placed before, was zeroed past the object when its buffer was
        // placed, `crate::ownedslab::mapped_copy`: nothing to zero here,
        // and a first upload writes the object's bytes, all of them.)
        upload_in_place(sends, shadow, why);
        return;
    };
    let crate::staging::Piece { buffer: upload, offset, data, arena } = piece;
    // A range placed before: the bytes past the object go up as zeros.
    if sent > len {
        // SAFETY: the upload memory's mapping, `sent` bytes at least.
        unsafe { std::ptr::write_bytes(data.add(len as usize), 0, (sent - len) as usize) };
    }
    // SAFETY: the upload memory's mapping, `len` bytes at least.
    let into = unsafe { std::slice::from_raw_parts_mut(data, len as usize) };
    match &shadow.uploaded {
        Some(object) => {
            let why = match why {
                Upload::First => crate::bufobj::Sent::First,
                Upload::Written | Upload::Readback => crate::bufobj::Sent::Close,
            };
            // Diagnostics builds' check hashes what goes up: read beside,
            // not from the upload memory (write-combined).
            #[cfg(feature = "diagnostics")]
            {
                let mut beside = vec![0u8; len as usize];
                if !crate::host::read_title(shadow.start as *const u8, &mut beside) {
                    beside.fill(0);
                }
                into.copy_from_slice(&beside);
                crate::bufobj::sent(object, why, &beside);
            }
            #[cfg(not(feature = "diagnostics"))]
            {
                if matches!(why, crate::bufobj::Sent::Close)
                    && staged_beside(&sends, &upload, data, shadow.start as usize, len as usize)
                {
                    crate::bufobj::counted(why, len);
                } else {
                    if !crate::host::read_title(shadow.start as *const u8, into) {
                        into.fill(0);
                    }
                    crate::bufobj::sent(object, why, into);
                }
            }
        }
        None => {
            // A readback object: what goes up is what the layer left on the
            // card, hashed beside (the upload memory is write-combined).
            if let Some(rb) = &shadow.readback {
                let mut beside = vec![0u8; len as usize];
                if !crate::host::read_title(shadow.start as *const u8, &mut beside) {
                    beside.fill(0);
                }
                into.copy_from_slice(&beside);
                crate::copyback::readbacks::sent_up(rb, &beside);
            } else if matches!(why, Upload::Written)
                && staged_beside(&sends, &upload, data, shadow.start as usize, len as usize)
            {
                // (Staged by the writer beside.)
            } else if !crate::host::read_title(shadow.start as *const u8, into) {
                // A page not readable reads as zeros.
                into.fill(0);
            }
            if !matches!(why, Upload::Readback) {
                let i = why as usize * 2;
                OWNED_UPLOADS[i].fetch_add(1, Ordering::Relaxed);
                OWNED_UPLOADS[i + 1].fetch_add(len, Ordering::Relaxed);
            }
        }
    }
    sends.sends.push(OwnedSend { copy: shadow.clone(), upload, offset, at: shadow.lead, len: sent, arena });
    OWNED_WAITING.store(true, Ordering::Release);
}

/// The least bytes of a close staged beside the closing thread: less costs
/// about what handing it over does.
const BESIDE_LEAST: usize = 256 << 10;

/// Upload memory as a writer's destination (`crate::buswrite::STAGED`): its
/// buffer, held, keeps it mapped.
struct Staged {
    data: *mut u8,
    len: usize,
    _upload: ID3D12Resource,
}
// SAFETY: a mapped upload buffer, free-threaded; the piece is written by the
// one job it was cut for.
unsafe impl Send for Staged {}
// SAFETY: as above.
unsafe impl Sync for Staged {}

impl crate::buswrite::Dest for Staged {
    fn put(&self, at: usize, src: usize, len: usize) -> bool {
        if at.checked_add(len).is_none_or(|end| end > self.len) {
            return false;
        }
        // SAFETY: inside the piece, which nothing else writes or reads until
        // the submission that waits for this job has it.
        let into = unsafe { std::slice::from_raw_parts_mut(self.data.add(at), len) };
        if !crate::host::read_title(src as *const u8, into) {
            into.fill(0);
        }
        true
    }
}

/// `len` bytes of title memory at `src` handed to the writer beside for upload
/// memory at `data`, a piece of `upload` (`LEONIDA_CLOSES_BESIDE`); false: the
/// caller stages them. The thread that closes a lock goes on; the submission
/// that takes the copy out of `held` waits for the writer first
/// ([`owned_sends`]). The bytes are read a little after the close, so at least
/// as recent, as the console's GPU reads them where its list runs. A
/// submission's own upload would be waited for at once: not handed over.
fn staged_beside(held: &Sends, upload: &ID3D12Resource, data: *mut u8, src: usize, len: usize) -> bool {
    len >= BESIDE_LEAST && crate::perf_flags::closes_beside() && staged_by_writer(held, upload, data, src, len)
}

fn staged_by_writer(_held: &Sends, upload: &ID3D12Resource, data: *mut u8, src: usize, len: usize) -> bool {
    if AT_SUBMISSION.get() {
        return false;
    }
    let dest = Arc::new(Staged { data, len, _upload: upload.clone() });
    crate::buswrite::STAGED.push(crate::buswrite::Job { dest, at: 0, src, len }).is_ok()
}

/// The bytes handed to the writer beside are in the upload memory once a
/// submission has taken the copies waiting; a submission's own upload is not
/// handed over.
#[test]
fn a_close_staged_beside_is_there_before_its_copy_is_sent() {
    let Some(host) = crate::host::host() else { return };
    let title: Vec<u8> = (0..3 << 20).map(|i: u32| (i.wrapping_mul(0x9E37_79B9) >> 24) as u8).collect();
    for from in [0usize, 13, 4096] {
        let len = title.len() - from;
        let (upload, data) = host.upload_buffer(crate::hostmem::Pool::Upload, len as u64).expect("upload memory");
        let src = title.as_ptr() as usize + from;
        at_submission_after(None, || {
            assert!(!staged_by_writer(&owned_sends_lock(false), &upload, data, src, len), "a submission stages its own")
        });
        assert!(staged_by_writer(&owned_sends_lock(false), &upload, data, src, len));
        let _ = owned_sends(0);
        // SAFETY: the upload memory's mapping, which the writer is done with.
        assert!(unsafe { std::slice::from_raw_parts(data, len) } == &title[from..]);
    }
}

/// Whether uploads of taken buffers or buffer objects wait for a
/// submission ([`owned_sends`]).
pub(crate) fn owned_sends_waiting() -> bool {
    OWNED_WAITING.load(Ordering::Acquire)
}

/// The uploads waiting, in the order they were made, taken by submission
/// `number`: the caller copies each ahead of the submission's lists and
/// retires the upload buffers of their own once they are on the queue. The
/// arenas they were cut from are used again once that submission has
/// finished.
pub(crate) fn owned_sends(number: u64) -> Vec<OwnedSend> {
    let mut s = owned_sends_lock(false);
    OWNED_WAITING.store(false, Ordering::Release);
    let sends = std::mem::take(&mut s.sends);
    for send in &sends {
        s.staging.taken(send.arena, number);
    }
    drop(s);
    // The bytes handed to the writer beside ([`staged_beside`]), each before its
    // copy came into the list just taken: there before the card copies them.
    crate::buswrite::STAGED.wait_for_pushed();
    sends
}

fn insert_entry<S>(
    map: &mut BTreeMap<(u64, usize), Entry<S>>,
    key: (u64, usize),
    entry: Entry<S>,
    told: &mut u64,
    stale: &mut Vec<S>,
) {
    if let Some(old) = map.insert(key, entry) {
        *told = (*told).max(old.end);
        stale.extend(old.shadow);
    }
}

fn unregister_from<'a, S: 'a>(
    lock: impl FnOnce() -> std::sync::RwLockWriteGuard<'a, BTreeMap<(u64, usize), Entry<S>>>,
    resource: usize,
    start: u64,
    on_change: impl FnOnce(u64, u64),
    retire: impl FnOnce(S),
) {
    let gone = {
        let mut map = lock();
        // Another buffer or a window answers for its range from now on (told
        // under the lock).
        map.remove(&(start, resource)).and_then(|entry| {
            on_change(start, entry.end);
            entry.shadow
        })
    };
    if let Some(shadow) = gone {
        retire(shadow);
    }
}

/// The title released it; lists that still hold its copy keep it alive, and
/// any copy still stored in the table is retired outside `BUFFERS.write()`.
pub(crate) fn unregister(resource: usize, start: u64) {
    unregister_from(
        buffers_mut,
        resource,
        start,
        crate::descriptor::stage::changed,
        crate::host::retire,
    );
}

/// The title buffer holding `address`, as (start, length), without making
/// its copy (diagnostics: which buffer a dropped program's root view names).
#[cfg(feature = "diagnostics")]
pub(crate) fn extent(address: u64) -> Option<(u64, u64)> {
    buffers()
        .range(..=(address, usize::MAX))
        .rev()
        .take(64)
        .find(|(_, e)| e.end > address)
        .map(|(k, e)| (k.0, e.end - k.0))
}

/// The copy of the innermost title buffer holding `[address, address +
/// len)`, made on first use. A `len` of 0 or 1 is an ask without a length
/// (a root view: the caller reads on to the copy's end).
#[track_caller]
pub(crate) fn find(address: u64, len: u64) -> Option<Arc<Shadow>> {
    found(address, len).map(Found::shared)
}

/// [`find`], with the copy as the calling thread has it ([`Found`]): for an
/// ask that uses the copy and lets it go.
#[track_caller]
pub(crate) fn found(address: u64, len: u64) -> Option<Found> {
    found_reading(address, len, None)
}

/// The copy an answer the calling thread keeps gives an ask ([`Kept`]), if
/// one does: what [`found`] looks at before the table, with no lock and no
/// count another thread writes. Not for a piece's address
/// (`crate::pieces::holds`).
pub(crate) fn found_kept(address: u64, len: u64) -> Option<Found> {
    let end = address.checked_add(len.max(1))?;
    let found = if crate::perf_flags::kept_as_before() {
        kept(address, end, std::rc::Rc::clone).map(Found::Kept)
    } else {
        answered(address, end)
    };
    if found.is_some() {
        count_ask(Answered::Thread);
    }
    found
}

/// [`found`] for an ask made by the whole buffer `[address, address + len)`
/// of a view that reads `reads` (address, bytes) of it alone: the copy
/// found is the same, but an ask through a window outside buffers is said
/// to reach a taken buffer only where `reads` does ([`ask_reach`]), not
/// where the buffer's whole extent does.
#[track_caller]
pub(crate) fn found_reading(address: u64, len: u64, reads: Option<(u64, u64)>) -> Option<Found> {
    let end = address.checked_add(len.max(1))?;
    // A piece's address (`crate::pieces`): its buffer's host copy object.
    if crate::pieces::holds(address, len) {
        return crate::pieces::answer(address).map(Found::Shared);
    }
    // An address of the streaming allocator's arena reaching the card with
    // no piece: answered as any title memory, and counted with its asker.
    #[cfg(feature = "diagnostics")]
    if crate::pager::in_arena(address as usize, 1) {
        crate::pieces::arena_asked(address, std::panic::Location::caller());
    }
    // Asked about by the thread before, and nothing told since that meets
    // it: the same copy, with no lock taken.
    if let Some(copy) = found_kept(address, len) {
        #[cfg(feature = "diagnostics")]
        KEPT_ASKS[0].fetch_add(1, Ordering::Relaxed);
        return Some(copy);
    }
    if !crate::perf_flags::kept_as_before() {
        return lookup(address, len, end, reads).map(Found::Shared);
    }
    // Not answered: the answers the table's change has ended go, with
    // their copies, whatever this ask finds.
    let opened = OPENED.load(Ordering::Acquire);
    KEPT_ANSWERS.with_borrow_mut(|(kept, _)| {
        if kept.iter().any(|k| k.opened != opened) {
            kept.retain(|k| k.opened == opened);
        }
    });
    lookup(address, len, end, reads).map(Found::Shared)
}

/// The first 64 KiB of the address space: never mapped on Windows (nor
/// under Wine), and no title memory on the console.
///
/// An ask for title memory there outside any buffer gets no copy, nor an
/// ask outside buffers whose window would begin there (`loose`): the caller
/// then does what it does for memory with no copy (a view is left null, a
/// vertex buffer unbound, an indexed draw dropped), and a root constant
/// buffer or shader resource view there is bound to a buffer of zeros
/// (`crate::draw`, [`zeros`]): what a null view reads. Such an ask would
/// otherwise make the 4 MiB window at 0, whose bytes are whatever the host
/// has from 0x10000 on (on Wine a thread's stack, read through its guard
/// page).
///
/// One run: the window at 0 refreshed 0.4-3.1 times a frame, each time all
/// 4 MiB from 0 (1.6-13 MB a frame, 1-45 ms): only a root shader
/// resource view brings a copy up to date from its address to the copy's
/// end (`crate::draw`'s `root_view`), so that is a root view at address 0.
/// The asks the diagnostics named were at 0 (lengths 0, 1, 32, 80, 96 and
/// 480), at 2 (480) and at 7 (48).
const NULL_PAGE: u64 = 0x1_0000;

/// Asks for a copy of memory in the first 64 KiB outside any buffer since
/// the start.
pub(crate) static NULL_ASKS: AtomicU64 = AtomicU64::new(0);

/// Whether `address` lies in the first 64 KiB, where nothing is mapped.
pub(crate) fn in_null_page(address: u64) -> bool {
    address < NULL_PAGE
}

/// A committed buffer of `bytes` zeros in `pool`, named `name`, that
/// nothing writes: the buffer and its GPU address.
fn zero_buffer(bytes: u64, pool: crate::hostmem::Pool, name: &'static str) -> Option<(ID3D12Resource, u64)> {
    // A committed resource starts zeroed.
    let (buffer, _) = host()?.shared_buffer(pool, bytes)?;
    crate::host::name(&buffer, || name.into());
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    Some((buffer, gpu))
}

/// What `cell` holds, made by `make` at the first call that can. A make
/// that fails (memory short) is not kept for good: it is tried again, but
/// not in the frame `frame` it failed in, which `failed` notes (plus one:
/// 0 is none), so a frame's draws do not each try it. Two calls racing may
/// both make; one value is kept.
fn made_once<'a, T>(
    cell: &'a std::sync::OnceLock<T>,
    failed: &AtomicU64,
    frame: u64,
    make: impl FnOnce() -> Option<T>,
) -> Option<&'a T> {
    if let Some(made) = cell.get() {
        return Some(made);
    }
    let mark = frame.saturating_add(1);
    if failed.load(Ordering::Relaxed) == mark {
        return None;
    }
    match make() {
        Some(made) => Some(cell.get_or_init(|| made)),
        None => {
            failed.store(mark, Ordering::Relaxed);
            None
        }
    }
}

/// A buffer of zeros of 64 KiB that nothing writes: what a root view at a
/// null address reads ([`NULL_PAGE`]), and as much as a constant buffer
/// view can read. Its GPU address, or `None` if it could not be made
/// (tried again in a later frame, [`made_once`]).
pub(crate) fn zeros() -> Option<u64> {
    static ZEROS: std::sync::OnceLock<(ID3D12Resource, u64)> = std::sync::OnceLock::new();
    static FAILED: AtomicU64 = AtomicU64::new(0);
    made_once(&ZEROS, &FAILED, crate::frame::current(), || {
        zero_buffer(NULL_PAGE, crate::hostmem::Pool::Copies, "zeros for views at a null address")
    })
    .map(|z| z.1)
}

/// The bytes of the stride and shift tables a shader indexes by view heap
/// slot (`leonida_shader::emit::SLOT_STRIDES`, `SLOT_SHIFTS`): a dword for
/// every slot it can name. A root view has no bounds, so a buffer standing
/// for one must be as long.
const HEAP_TABLE_BYTES: u64 = leonida_shader::emit::SLOT_STRIDES_COUNT as u64 * 4;

/// A buffer of [`HEAP_TABLE_BYTES`] zeros that nothing writes: the tables
/// of a view heap a shader picks buffers from when the title set none, so
/// every slot reads no buffer. Its GPU address, or `None` if it could not
/// be made (tried again in a later frame, [`made_once`]).
pub(crate) fn heap_table_zeros() -> Option<u64> {
    static ZEROS: std::sync::OnceLock<(ID3D12Resource, u64)> = std::sync::OnceLock::new();
    static FAILED: AtomicU64 = AtomicU64::new(0);
    made_once(&ZEROS, &FAILED, crate::frame::current(), || {
        zero_buffer(HEAP_TABLE_BYTES, crate::hostmem::Pool::Bind, "zeros for the tables of a view heap not set")
    })
    .map(|z| z.1)
}

/// Diagnostics: asks in the first 64 KiB outside any buffer, by where in
/// our code they were made (`std::panic::Location` of the caller of
/// `find`; s1's backtraces had no symbols): the first of each
/// place said with its address and length, then every power of two.
#[cfg(feature = "diagnostics")]
fn say_null_ask(address: u64, len: u64, at: &'static std::panic::Location<'static>) {
    static SAID: Mutex<Vec<(&'static std::panic::Location<'static>, u64)>> = Mutex::new(Vec::new());
    let times = {
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        match said.iter_mut().find(|s| s.0 == at) {
            Some(s) => {
                s.1 += 1;
                s.1
            }
            None => {
                said.push((at, 1));
                1
            }
        }
    };
    if !times.is_power_of_two() {
        return;
    }
    tracing::warn!(
        address = format_args!("{address:#x}"),
        len,
        times,
        asked_at = %at,
        "host copy: of title memory asked for in the first 64 KiB, or outside buffers where its window would begin there, \
         none is made"
    );
}

/// The innermost title buffer holding `[address, end)`: as [`lookup`]
/// finds it, among the 64 that start at or below `address`.
fn holding(map: &Buffers, address: u64, end: u64) -> Option<(u64, usize)> {
    map.range(..=(address, usize::MAX)).rev().take(64).find(|(_, e)| e.end >= end).map(|(k, _)| *k)
}

/// The outermost registered title buffer of the graphics heap that holds
/// the buffer `key`, as `[start, end)`: the heap's own title buffer (the
/// title's resource over its transient pool, frame heaps and pools), inside
/// which every other buffer of the heap lies. `None` if `key` is not in the
/// graphics heap.
fn heap_buffer(map: &Buffers, key: (u64, usize)) -> Option<(u64, u64)> {
    let end = map.get(&key)?.end;
    if !crate::regions::in_graphics_heap(key.0 as usize, end as usize) {
        return None;
    }
    map.range(..=(key.0, usize::MAX))
        .filter(|(k, e)| e.end >= end && crate::regions::in_graphics_heap(k.0 as usize, e.end as usize))
        .map(|(k, e)| (k.0, e.end))
        .min_by_key(|&(start, end)| (start, std::cmp::Reverse(end)))
}

/// [`holding`], with the start of the span of addresses whose asks ending at
/// or below the holder's end find the same holder while the table is as it is
/// ([`Kept`]): the start of the first buffer at or below `address`, or the
/// furthest end of the buffers passed over if that is higher. It ends at
/// [`next_above`], asked only for an answer that is kept (a search of the
/// table of its own).
fn holding_from<S>(map: &BTreeMap<(u64, usize), Entry<S>>, address: u64, end: u64) -> Option<((u64, usize), u64)> {
    let mut from = None;
    let mut passed = 0;
    for (k, e) in map.range(..=(address, usize::MAX)).rev().take(64) {
        let from = *from.get_or_insert(k.0);
        if e.end >= end {
            return Some((*k, from.max(passed)));
        }
        passed = passed.max(e.end);
    }
    None
}

/// For the benchmark of the lists' memo (`crate::descriptor::host`): a table
/// of `n` title buffers of 16 KiB, asked as [`lookup`] asks it for a copy that
/// is made; with `span`, as every ask was before the end of a kept answer's
/// span was left to the asks that keep one.
#[cfg(test)]
pub(crate) fn table_asked(n: u64) -> impl Fn(u64, u64, bool) -> Option<Arc<u64>> + Sync {
    let entry = |i: u64| Entry { end: (i + 1) << 14, shadow: Some(Arc::new(i)), taken: false, upload: false, object: None };
    let table: RwLock<BTreeMap<(u64, usize), Entry<Arc<u64>>>> = RwLock::new((0..n).map(|i| ((i << 14, 1), entry(i))).collect());
    move |address, len, span| {
        let map = table.read().unwrap_or_else(|e| e.into_inner());
        let (key, from) = holding_from(&map, address, address + len)?;
        if span {
            std::hint::black_box((from, next_above(&map, address)));
        }
        map[&key].shadow.clone()
    }
}

/// The start of the next buffer above `address` (`u64::MAX`: none).
fn next_above<S>(map: &BTreeMap<(u64, usize), Entry<S>>, address: u64) -> u64 {
    map.range((std::ops::Bound::Excluded((address, usize::MAX)), std::ops::Bound::Unbounded))
        .next()
        .map_or(u64::MAX, |(k, _)| k.0)
}

/// The bytes from `base` a buffer view described as `[base, base + width)`
/// is found by, the view's elements ending at `read_end`: `width`, or the
/// size of the buffer registered at `base` where the description pads it.
///
/// The title describes the placed views of its vertex and index buffers
/// with the buffer's count x stride rounded up to 16 B
/// (`desc_create_buffer_srv_r16_q` 0x1415E6C70, `desc_create_buffer_srv_raw_q`
/// 0x144EC5A70; `gbuf_create_resource` 0x14006DC20 sizes their API resource
/// so too), while their memory is count x stride, allocated on 16 B, and
/// such a buffer with no API resource is registered with count x stride
/// (`crate::bufobj`). The view's elements end inside count x stride; the 4
/// to 12 bytes past it are the allocation's alignment. Found by the padded
/// width, no registered buffer held the view and the lookup made a window
/// outside buffers over it. So when
/// no registered buffer holds `[base, base + width)`, `width` is the
/// longest buffer at `base` rounded up to 16 B and the view's elements end
/// inside that buffer, the view is that buffer's.
pub(crate) fn view_extent(base: u64, width: u64, read_end: u64) -> u64 {
    if width == 0 || !width.is_multiple_of(16) {
        return width;
    }
    let Some(end) = base.checked_add(width) else { return width };
    // (A kept answer: a registered buffer holds it.)
    if found_kept(base, width).is_some() {
        return width;
    }
    let map = buffers();
    if holding(&map, base, end).is_some() {
        return width;
    }
    let Some((_, entry)) = map.range((base, 0)..=(base, usize::MAX)).max_by_key(|(_, e)| e.end) else {
        return width;
    };
    let len = entry.end - base;
    let padded = len.next_multiple_of(16) == width;
    let inside = read_end <= entry.end;
    #[cfg(feature = "diagnostics")]
    {
        // Another buffer registered in the bytes the cut leaves out: they
        // would not be the allocation's alignment (must be 0).
        let tail_held = map.range((entry.end, 0)..(end, 0)).next().is_some();
        let chain = entry.object.as_ref().map(|o| o.chain());
        drop(map);
        padded::seen(base, len, width, padded, inside, tail_held, chain);
    }
    if padded && inside { len } else { width }
}

/// Diagnostics of [`view_extent`] and of the windows outside buffers in the
/// two heaps.
#[cfg(feature = "diagnostics")]
mod padded {
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use crate::writers::DEPTH;

    /// Views found by their buffer cut to its size, by the bytes cut
    /// (1 to 15); left to the padded width: not the buffer rounded up to
    /// 16 B, the view's elements past the buffer's end; cut with another
    /// buffer registered in the bytes left out; windows outside buffers
    /// made for asks in the two heaps.
    const CUT: usize = 0;
    const NOT_PADDED: usize = 16;
    const READ_PAST: usize = 17;
    const TAIL_HELD: usize = 18;
    const WINDOWS: usize = 19;
    const N: usize = 20;
    static COUNTS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
    /// The counts at the last report.
    static LAST: Mutex<[u64; N]> = Mutex::new([0; N]);

    /// Per creation chain of the buffer cut to (none: a buffer of the
    /// API's): views cut, distinct buffers, the most bytes cut.
    #[derive(Default)]
    struct Site {
        views: u64,
        buffers: u64,
        most: u64,
    }
    type Sites = HashMap<[u64; DEPTH], Site>;
    static SITES: Mutex<Option<Sites>> = Mutex::new(None);
    /// The buffers (start, bytes) cut to so far, at most [`BUFFERS_MOST`].
    static CUT_TO: Mutex<Option<HashSet<(u64, u64)>>> = Mutex::new(None);
    const BUFFERS_MOST: usize = 1 << 16;

    pub(super) fn seen(
        base: u64,
        len: u64,
        width: u64,
        padded: bool,
        inside: bool,
        tail_held: bool,
        chain: Option<[u64; DEPTH]>,
    ) {
        let add = |i: usize| COUNTS[i].fetch_add(1, Relaxed);
        if !padded {
            add(NOT_PADDED);
            return;
        }
        if !inside {
            add(READ_PAST);
            return;
        }
        let cut = width - len;
        add(CUT + cut as usize);
        if tail_held {
            add(TAIL_HELD);
        }
        let new = {
            let mut set = CUT_TO.lock().unwrap_or_else(|e| e.into_inner());
            let set = set.get_or_insert_with(HashSet::new);
            set.len() < BUFFERS_MOST && set.insert((base, len))
        };
        let mut sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
        let site = sites.get_or_insert_with(HashMap::new).entry(chain.unwrap_or([0; DEPTH])).or_default();
        site.views += 1;
        site.buffers += u64::from(new);
        site.most = site.most.max(cut);
    }

    /// A window outside buffers was made for an ask in the two heaps.
    pub(super) fn window_made() {
        COUNTS[WINDOWS].fetch_add(1, Relaxed);
    }

    pub(super) fn report(frames: f64) {
        let now: [u64; N] = std::array::from_fn(|i| COUNTS[i].load(Relaxed));
        let last = std::mem::replace(&mut *LAST.lock().unwrap_or_else(|e| e.into_inner()), now);
        let per = |i: usize| (now[i] - last[i]) as f64 / frames.max(1.0);
        let cut_now: u64 = now[CUT..CUT + 16].iter().sum();
        let cut_last: u64 = last[CUT..CUT + 16].iter().sum();
        let by_bytes: Vec<String> =
            (1..16).filter(|&b| now[CUT + b] > 0).map(|b| format!("{b} B {}", now[CUT + b])).collect();
        let sites: Vec<String> = {
            let sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
            let mut rows: Vec<(&[u64; DEPTH], &Site)> = sites.iter().flatten().collect();
            rows.sort_by_key(|r| std::cmp::Reverse(r.1.views));
            rows.iter()
                .take(12)
                .map(|(chain, s)| {
                    let by = if chain.iter().all(|&f| f == 0) {
                        "a buffer of the API's".to_owned()
                    } else {
                        crate::writers::chain_text(chain)
                    };
                    format!("{} views, {} buffers, up to {} B cut: {by}", s.views, s.buffers, s.most)
                })
                .collect()
        };
        let (alive, alive_bytes) = super::windows_in_heaps();
        tracing::debug!(
            "  buffer views whose description pads their buffer (the width rounded up to 16 B past it), per frame: \
             found by the buffer cut to its size {:.1} ({cut_now} since the start; by the bytes cut: {}); left to the \
             padded width: not the buffer's size rounded up to 16 B {:.1} ({} since the start), elements past the \
             buffer's end {:.1} ({} since the start); cut with another buffer registered in the bytes left out (must \
             be 0) {} since the start; by the creation of the buffer cut to, since the start: {}. Windows outside \
             buffers for asks in the two heaps: made {:.2} a frame ({} since the start), alive {alive} ({:.1} MB)",
            (cut_now - cut_last) as f64 / frames.max(1.0),
            if by_bytes.is_empty() { "none".to_owned() } else { by_bytes.join(", ") },
            per(NOT_PADDED),
            now[NOT_PADDED],
            per(READ_PAST),
            now[READ_PAST],
            now[TAIL_HELD],
            if sites.is_empty() { "none".to_owned() } else { sites.join("; ") },
            per(WINDOWS),
            now[WINDOWS],
            alive_bytes as f64 / 1e6,
        );
    }
}

/// Diagnostics: the frame line of [`view_extent`] and of the windows
/// outside buffers in the two heaps.
#[cfg(feature = "diagnostics")]
pub(crate) fn padded_report(frames: f64) {
    padded::report(frames);
}

/// Diagnostics: the windows outside buffers alive whose lowest ask lies in
/// the two heaps, and their bytes.
#[cfg(feature = "diagnostics")]
fn windows_in_heaps() -> (u64, u64) {
    let loose = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
    loose
        .values()
        .filter(|s| crate::bufobj::counts_miss(s.asked[0].load(Ordering::Relaxed) as usize))
        .fold((0, 0), |(n, bytes), s| (n + 1, bytes + s.len))
}

/// Small copies asked for this frame, by placement ([`SMALL`]).
fn note_small(shadow: &Shadow) {
    if !shadow.owned && !shadow.mapped && shadow.len.next_multiple_of(1 << 16) < CARD_LEAST {
        // Read first: most asks find it noted (a store each time made
        // every binding thread write the copy's line).
        let frame = crate::frame::current();
        if shadow.seen.load(Ordering::Relaxed) != frame && shadow.seen.swap(frame, Ordering::Relaxed) != frame {
            SMALL[if shadow.card.is_some() { 1 } else { 2 }].fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// How [`lookup`] makes a title buffer's copy: decided under the table's
/// read lock, made with no lock held.
enum Plan {
    /// A buffer object in its class (`crate::bufobj`): its copy
    /// ([`Shadow::uploaded_copy`]), to which title memory's bytes go up
    /// ahead of the next submission.
    Uploaded(Arc<crate::bufobj::Object>),
    /// Memory the GPU owns (`crate::regions::owned`): a copy in the card's
    /// memory and nothing else ([`Shadow::owned_copy`]).
    Owned,
    /// The title's graphics heap while it is fed (`crate::heapfeed`): the
    /// fed heap's copy, which the heap's title buffer `[.0, .1)` is made
    /// and filled as if it is not yet ([`fed_for`]).
    Fed(u64, u64),
    /// Any other title memory: a copy of its own ([`mirrored`]).
    Mirrored,
}

/// What [`lookup`] read of a table entry when it decided its [`Plan`]:
/// the copy made is stored only in an entry that is still so.
struct Seen {
    end: u64,
    taken: bool,
    object: Option<Arc<crate::bufobj::Object>>,
    in_class: bool,
}

impl Seen {
    fn of(entry: &Entry) -> Seen {
        Seen {
            end: entry.end,
            taken: entry.taken,
            object: entry.object.clone(),
            in_class: entry.object.as_ref().is_some_and(|o| o.in_class()),
        }
    }

    fn holds(&self, entry: &Entry) -> bool {
        entry.end == self.end
            && entry.taken == self.taken
            && match (&entry.object, &self.object) {
                (None, None) => true,
                (Some(now), Some(then)) => Arc::ptr_eq(now, then) && now.in_class() == self.in_class,
                _ => false,
            }
    }
}

/// Copies [`lookup`] made and let go because another thread stored one
/// first, or the entry changed meanwhile (diagnostics builds, for
/// [`kept_report`]).
#[cfg(feature = "diagnostics")]
static LOST: AtomicU64 = AtomicU64::new(0);

/// What [`found`] answers to an ask that writes nothing another thread
/// reads, asked on a thread of the heap buffer views pass
/// ([`found_unwritten`], `crate::viewpass`): the copy, and what the ask
/// does besides on its own thread, done on the pass's thread in the ask's
/// place ([`Asked::done`]).
pub(crate) struct Asked {
    copy: Option<Arc<Shadow>>,
    /// The ask as [`found`] makes it past a piece's answer: `None` for a
    /// piece's (nothing else done).
    then: Option<AskedThen>,
}

/// [`Asked`]'s ask past a piece's answer.
struct AskedThen {
    address: u64,
    end: u64,
    /// The fed heap's answer the asking thread keeps ([`keep`]): the
    /// table's count, the asks it answers from and until, its end.
    keep: Option<(u64, u64, u64, u64)>,
    /// The copy is noted as asked for this frame ([`note_small`]).
    small: bool,
}

impl Asked {
    /// The copy found.
    pub(crate) fn copy(&self) -> Option<&Arc<Shadow>> {
        self.copy.as_ref()
    }

    /// On the thread the pass runs on, what [`found`] would have done
    /// there besides answering: an answer the thread keeps answers it,
    /// else the answers a change of the table ended go, the fed heap's
    /// answer is kept and the copy noted. The copy.
    pub(crate) fn done(self) -> Option<Arc<Shadow>> {
        if !crate::perf_flags::kept_as_before() {
            // (The pass's thread answers no ask of its own here: nothing it
            // kept is asked for, and what the look found is not kept, nearly
            // every slot's copy being another.)
            if let (Some(then), Some(copy)) = (&self.then, &self.copy)
                && then.small
            {
                note_small(copy);
            }
            return self.copy;
        }
        if let Some(then) = self.then
            && kept(then.address, then.end, |_| ()).is_none()
        {
            let opened = OPENED.load(Ordering::Acquire);
            KEPT_ANSWERS.with_borrow_mut(|answers| asked_in(answers, opened, then.keep, self.copy.as_ref()));
            if then.small
                && let Some(copy) = &self.copy
            {
                note_small(copy);
            }
        }
        self.copy
    }
}

/// What [`Asked::done`] does to the thread's answers (`answers`, the
/// table's count `opened` now): those a change of the table ended go, and
/// the fed heap's answer the ask found (`keep`: the table's count when it
/// was found, the asks it answers from and until, its end) is kept if the
/// table is as it was then. An answer found before a change of the table
/// is no answer any more: kept, it would let go the answers that still
/// are ([`keep_in`]) and answer nothing ([`kept`]).
fn asked_in<T: Clone>(
    answers: &mut (Vec<Kept<T>>, usize),
    opened: u64,
    keep: Option<(u64, u64, u64, u64)>,
    copy: Option<&T>,
) {
    if answers.0.iter().any(|k| k.opened != opened) {
        answers.0.retain(|k| k.opened == opened);
    }
    if let (Some((then, from, until, end)), Some(copy)) = (keep, copy)
        && then == opened
    {
        keep_in(answers, Kept { opened, from, until, end, copy: std::rc::Rc::new(copy.clone()) });
    }
}

/// [`found`] on a thread that must write nothing: its answer where the ask
/// makes no copy, no window and no count (the copy made, read under the
/// table's read lock, which recording threads share), with what it does
/// besides on the asking thread left to [`Asked::done`]; `None` where it
/// would write, for [`found`] to ask on the pass's own thread.
pub(crate) fn found_unwritten(address: u64, len: u64) -> Option<Asked> {
    let end = address.checked_add(len.max(1))?;
    if crate::pieces::holds(address, len) {
        return Some(Asked { copy: crate::pieces::answer(address), then: None });
    }
    // The arena's asks with no piece are counted (diagnostics builds).
    #[cfg(feature = "diagnostics")]
    if crate::pager::in_arena(address as usize, 1) {
        return None;
    }
    // Not answered from this thread's kept answers: whether the pass's
    // thread has one is asked there, in the ask's place
    // ([`Asked::done`]); the table gives the same copy while it is as it
    // was.
    let map = buffers();
    // No buffer holds it: a window (`missed`).
    let (key, from) = holding_from(&map, address, end)?;
    let entry = &map[&key];
    // No copy yet: made at this ask.
    let shadow = entry.shadow.as_ref()?;
    let keep = (entry.object.is_none() && shadow.fed && crate::perf_flags::kept_as_before())
        .then(|| (OPENED.load(Ordering::Acquire), from, next_above(&map, address), entry.end));
    let small = match &entry.object {
        Some(object) if object.in_class() => false,
        // Its uploaded copy is replaced at this ask.
        Some(_) if shadow.uploaded.is_some() => return None,
        _ => true,
    };
    Some(Asked { copy: Some(shadow.clone()), then: Some(AskedThen { address, end, keep, small }) })
}

/// [`found`] by the table of title buffers.
///
/// The table's lock protects the table; the host's calls that make a copy
/// are made with no lock of the table held, since every recording thread's
/// find waits for its write lock. So an ask that finds no copy decides what
/// to make under the read lock ([`Plan`], [`Seen`]), makes it with no lock
/// held, and stores it under the write lock with the entry looked up again:
/// if the buffer that holds the ask, its end or its class changed
/// meanwhile, it starts over; if another thread stored a usable copy
/// first, that one is the answer. A copy made and not stored is dropped
/// with the table let go; no submission named it, so it is not retired.
/// What its making counted (the host's account of its memory, the copies
/// alive, the bytes of copies in the card's memory, the small copies) its
/// drop takes back (`impl Drop for Shadow`).
#[track_caller]
fn lookup(address: u64, len: u64, end: u64, reads: Option<(u64, u64)>) -> Option<Arc<Shadow>> {
    // Upload memory made for a copy's first upload ([`first_sends`]),
    // carried to the next try. Declared before the table's guards: what is
    // left of it is dropped after they are let go.
    let mut upload: Option<crate::staging::Made> = None;
    'ask: loop {
        // Most asks find the buffer's copy made and its class as it was:
        // under the read lock, which all recording threads share. Else what
        // to make is decided there.
        let (key, seen, plan) = {
            let map = buffers();
            let Some((key, from)) = holding_from(&map, address, end) else {
                count_ask(Answered::Window);
                return missed(map, address, end, len, reads);
            };
            let entry = &map[&key];
            if let Some(shadow) = &entry.shadow {
                // The fed heap, which is no buffer object's: its copy stands
                // until the table is opened, and the thread keeps the answer
                // (under the read lock: the count is the table's as read).
                let as_before = crate::perf_flags::kept_as_before();
                if entry.object.is_none() && shadow.fed {
                    #[cfg(feature = "diagnostics")]
                    KEPT_ASKS[1].fetch_add(1, Ordering::Relaxed);
                    if as_before {
                        keep(Kept {
                            opened: OPENED.load(Ordering::Acquire),
                            from,
                            until: next_above(&map, address),
                            end: entry.end,
                            copy: std::rc::Rc::new(shadow.clone()),
                        });
                    }
                }
                let in_class = entry.object.as_ref().is_some_and(|object| object.in_class());
                // With `LEONIDA_KEPT_ANSWERS` above 4, any buffer's: what ends
                // it is told, a buffer object's leaving of its class too
                // (`crate::bufobj` `Object::leave`); but for a copy to be
                // replaced below. (The thread went through the changes before
                // it asked here, [`answered`]: one told since ends this
                // answer the next time.)
                if !as_before && (in_class || shadow.uploaded.is_none()) {
                    let answer = crate::answers::Answer {
                        from,
                        until: next_above(&map, address),
                        end: entry.end,
                        copy: Copy::of(shadow),
                    };
                    ANSWERS.with_borrow_mut(|answers| answers.keep(answer, crate::perf_flags::kept_answers()));
                }
                count_ask(match &entry.object {
                    None if shadow.fed => Answered::Fed,
                    Some(_) if in_class => Answered::Object,
                    _ => Answered::Buffer,
                });
                match &entry.object {
                    // A buffer object in its class: its copy as made.
                    Some(_) if in_class => return Some(shadow.clone()),
                    // One that left its class: once its uploaded copy is
                    // replaced (below), the mirrored copy.
                    Some(_) if shadow.uploaded.is_some() => {}
                    _ => {
                        note_small(shadow);
                        return Some(shadow.clone());
                    }
                }
            }
            let bytes = entry.end - key.0;
            let plan = match &entry.object {
                // A buffer object in its class: its copy is made at its first
                // use, and title memory's bytes go up to it ahead of the next
                // submission. Once it has left the class: its copy goes (the
                // lists and views holding it keep it) and another is made as
                // for any title buffer.
                Some(object) if object.in_class() => Plan::Uploaded(object.clone()),
                _ if crate::regions::owned(key.0 as usize, bytes as usize) => Plan::Owned,
                // The title's graphics heap, whatever the size: fed in the
                // card's memory, another title buffer inside it sharing its
                // copy. While the card buffer is not yet made, the heap's own
                // title buffer is what is fed, whichever buffer of the heap is
                // asked for first ([`heap_buffer`]).
                _ if crate::regions::in_graphics_heap(key.0 as usize, (key.0 + bytes) as usize)
                    && crate::heapfeed::feeding(key.0, bytes) =>
                {
                    let heap = if crate::heapfeed::on() && !crate::heapfeed::made() { heap_buffer(&map, key) } else { None };
                    let (from, to) = heap.unwrap_or((key.0, key.0 + bytes));
                    Plan::Fed(from, to)
                }
                _ => Plan::Mirrored,
            };
            (key, Seen::of(entry), plan)
        };
        let bytes = seen.end - key.0;
        // Made with no lock held.
        let mut copy = match plan {
            Plan::Uploaded(object) => Arc::new(Shadow::uploaded_copy(object, true)?),
            Plan::Owned => Arc::new(Shadow::owned_copy(key.0, bytes, false)?),
            Plan::Fed(from, to) => match fed_for(key.0, bytes, from, to) {
                Some(fed) => fed,
                None => Arc::new(mirrored(key.0, bytes, false)?),
            },
            Plan::Mirrored => Arc::new(mirrored(key.0, bytes, false)?),
        };
        // Whether no upload memory could be made for its first upload: it
        // is stored without one.
        let mut no_memory = false;
        // Stored under the write lock, the entry found again.
        loop {
            let mut map = buffers_mut();
            let entry = match holding(&map, address, end) {
                Some(k) if k == key => map.get_mut(&key).filter(|e| seen.holds(e)),
                _ => None,
            };
            let Some(entry) = entry else {
                drop(map);
                lost(copy);
                continue 'ask;
            };
            // An uploaded copy of a buffer object that left its class is
            // replaced; any other copy another thread stored is the answer.
            let stale = !seen.in_class && entry.shadow.as_ref().is_some_and(|s| s.uploaded.is_some());
            if !stale && let Some(shadow) = &entry.shadow {
                let shadow = shadow.clone();
                drop(map);
                lost(copy);
                note_small(&shadow);
                return Some(shadow);
            }
            // A taken buffer whose title memory holds bytes the CPU wrote
            // (read here: a close may have said so since the plan) and a
            // buffer object: their bytes go up once, ahead of the next
            // submission, queued before another thread can find the copy
            // ([`first_sends`]).
            let first = copy.uploaded.is_some() || (entry.taken && entry.upload && copy.taken);
            let sends = if first && !no_memory {
                match first_sends(&copy, &mut upload) {
                    Ok(sends) => Some(sends),
                    Err(want) => {
                        // Nothing stored: both locks let go while it is made.
                        drop(map);
                        drop(upload.take());
                        match want.make() {
                            Some(made) => upload = Some(made),
                            None => no_memory = true,
                        }
                        // A buffer object's copy in a range placed before
                        // is never stored without its whole first upload:
                        // made again in a fresh range (zeroed) or committed.
                        if made_again_fresh(copy.uploaded.as_ref(), copy.slab.as_ref(), no_memory)
                            && let Some(object) = copy.uploaded.clone()
                        {
                            let fresh = Arc::new(Shadow::uploaded_copy(object, false)?);
                            lost(std::mem::replace(&mut copy, fresh));
                        }
                        continue;
                    }
                }
            } else {
                None
            };
            if let Some(object) = &copy.uploaded {
                object.first_use();
            }
            if let Some(rb) = &copy.readback {
                rb.copy_made(&copy);
            }
            if first && copy.uploaded.is_none() {
                entry.upload = false;
            }
            let old = if stale { entry.shadow.take() } else { None };
            if old.is_some() {
                crate::descriptor::stage::changed(key.0, entry.end);
            }
            entry.shadow = Some(copy.clone());
            drop(map);
            match sends {
                Some((sends, cut)) => owned_upload_held(sends, cut, &copy, Upload::First),
                None if first => no_upload(&copy),
                None => {}
            }
            if let Some(old) = old {
                crate::host::retire(old);
            }
            if copy.card.is_some() {
                CARDED.lock().unwrap_or_else(|e| e.into_inner()).push(Arc::downgrade(&copy));
            }
            crate::cardmem::placeline::note(&copy);
            note_small(&copy);
            count_ask(Answered::Made);
            return Some(copy);
        }
    }
}

/// A copy [`lookup`] made and did not store, let go with no lock of the
/// table held (counted, diagnostics builds). The fed heap's copy is not
/// lost: the feed holds it.
fn lost(copy: Arc<Shadow>) {
    #[cfg(feature = "diagnostics")]
    if !copy.fed {
        LOST.fetch_add(1, Ordering::Relaxed);
    }
    drop(copy);
}

/// The fed heap's copy for the title buffer `[start, start + len)` of the
/// graphics heap, made and filled if it is not yet (`crate::heapfeed`
/// [`fill`](crate::heapfeed::fill)) as the copy of the heap's title buffer
/// `[from, to)`. `None` where the heap is not fed, or the card buffer is
/// made and does not hold the buffer: the buffer then has a copy of its own.
///
/// Made with no lock of the table held, under a lock of its own: it is made
/// once a run, and two threads would each make a card buffer of the heap's
/// size and the upload memory of its first fill.
fn fed_for(start: u64, len: u64, from: u64, to: u64) -> Option<Arc<Shadow>> {
    static MAKING: Mutex<()> = Mutex::new(());
    let making = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    if !crate::heapfeed::feeding(start, len) {
        return None;
    }
    if let Some(fed) = crate::heapfeed::holding(start, len) {
        return Some(fed);
    }
    if crate::heapfeed::made() {
        crate::heapfeed::beside(start, len);
        return None;
    }
    let fed = Shadow::fed_copy(from, to - from, crate::perf_flags::fed_inplace()).map(Arc::new);
    if let Some(fed) = &fed
        && crate::heapfeed::fill(fed)
    {
        return Some(fed.clone());
    }
    let filled = crate::heapfeed::holding(start, len);
    if filled.is_none() {
        crate::heapfeed::refused(start, len, "its card buffer, or upload memory for its first fill, could not be made");
    }
    // What was made and not filled goes with the lock let go.
    drop(making);
    drop(fed);
    filled
}

/// A mirrored copy of the title buffer `[start, start + len)`: a buffer in
/// the PC's memory of its size on 64 KiB (views ending in the buffer's last
/// 256 bytes fit; shaders write some buffers, so not upload memory), and,
/// for a big one with `cards`, a buffer in the card's memory that shaders
/// see, the one in the PC's memory then the CPU's side ([`card_for`]).
/// `card_only`: none is made where the card has no room for it.
fn mirrored(start: u64, len: u64, card_only: bool) -> Option<Shadow> {
    let size = len.next_multiple_of(1 << 16);
    let mut spilled = false;
    let on_card = if card_only { Some(card_for(size, &mut spilled)?) } else { None };
    let Some((buffer, data, slab)) = shared_copy_buffer(size) else {
        if on_card.is_some() {
            CARD_BYTES[0].fetch_sub(size, Ordering::Relaxed);
        }
        return None;
    };
    crate::host::name(&buffer, || format!("title buffer {start:#x}+{len:#x}"));
    let (buffer, card) = match on_card.or_else(|| card_for(size, &mut spilled)) {
        Some(on_card) => {
            crate::host::name(&on_card, || format!("title buffer {start:#x}+{len:#x} on the card"));
            tracing::debug!(start = format_args!("{start:#x}"), len, "host copy: a buffer's is in the card's memory");
            let card = Card {
                staging: buffer,
                before: Mutex::default(),
                dirty: Mutex::default(),
                sent: Mutex::default(),
                size,
            };
            (on_card, Some(card))
        }
        None => (buffer, None),
    };
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    if len >= 16 << 20 {
        tracing::debug!(start = format_args!("{start:#x}"), len, "host copy: a large buffer's made");
    } else {
        tracing::trace!(start = format_args!("{start:#x}"), len, "host copy: a buffer's made");
    }
    let mut shadow = Shadow::new(buffer, data, gpu, start, len);
    // A small one in the PC's memory alone: counted alive until its drop.
    if card.is_none() && size < CARD_LEAST {
        SMALL[0].fetch_add(1, Ordering::Relaxed);
    }
    shadow.card = card;
    shadow.slab = slab;
    if spilled {
        shadow.place.spilled();
    }
    Some(shadow)
}

/// A buffer of `size` bytes in the PC's memory the CPU maps, for a host
/// copy: placed with other copies with `LEONIDA_SHADOW_SLABS`
/// (`crate::ownedslab::shared_copy`), else committed
/// (`Host::shared_buffer`); the same memory, zeroed either way. Timed and
/// counted (`crate::stallcost`).
fn shared_copy_buffer(size: u64) -> Option<(ID3D12Resource, *mut u8, Option<crate::ownedslab::Placed>)> {
    crate::stallcost::timed(crate::stallcost::Kind::CopyBuffer, || match crate::ownedslab::shared_copy(size) {
        Some((buffer, data, placed)) => {
            crate::stallcost::count(crate::stallcost::Count::Placed);
            Some((buffer, data, Some(placed)))
        }
        None => {
            crate::stallcost::count(crate::stallcost::Count::Committed);
            let (buffer, data) = host()?.shared_buffer(crate::hostmem::Pool::Copies, size)?;
            Some((buffer, data, None))
        }
    })
}

/// An ask that no registered title buffer holds (`map`, the table as the
/// lookup read it, is let go first): no copy in the first 64 KiB, else the
/// window outside buffers ([`loose`]).
#[track_caller]
fn missed<M: std::ops::Deref<Target = Buffers>>(
    map: M,
    address: u64,
    end: u64,
    len: u64,
    reads: Option<(u64, u64)>,
) -> Option<Arc<Shadow>> {
    // The miss count (`crate::bufobj`): an ask in the two heaps that
    // finds no registered object, and whether it begins inside a
    // registered buffer and ends beyond it.
    #[cfg(feature = "diagnostics")]
    let crossing = crate::bufobj::counts_miss(address as usize).then(|| {
        map.range(..=(address, usize::MAX)).rev().take(64).any(|(k, e)| k.0 <= address && e.end > address)
    });
    drop(map);
    // An ask in the first 64 KiB, which nothing maps (one run: a window
    // at 0 refreshed 2.2 times a frame, 15 ms, reaching a thread's
    // stack at 0x10000; a refresh of 0x0+0x20).
    if address < NULL_PAGE {
        #[cfg(feature = "diagnostics")]
        say_null_ask(address, len, std::panic::Location::caller());
        NULL_ASKS.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    #[cfg(feature = "diagnostics")]
    if let Some(crossing) = crossing {
        use crate::bufobj::Miss;
        let what = if crossing { Miss::Crossing } else { Miss::Unknown };
        crate::bufobj::missed(address as usize, (end - address) as usize, std::panic::Location::caller(), what);
    }
    loose(address, end, len <= 1, reads)
}

/// Titles also use memory outside any buffer object as GPU memory (
/// the title's interface vertices, from its own allocator). Such memory
/// gets copies of the aligned windows it touches.
/// A window nothing names any more is let go ([`let_go_idle`]).
/// shortcut: a window is 4 MiB however little of it is read (the memory
/// line says how much was ever asked for, and how much was ever copied):
/// 803 windows held 3.3 GB in one run's gameplay, and all that was ever
/// asked for in them lay within 1.6 GB; of one run's 3,236 MB of windows,
/// 1,988 MB were ever copied, and 513 of its 782 windows (2,052 MB) were
/// asked for without a length, a root view that reads from its address to
/// the window's end. Cut on a 256 KiB grid, windows of draws that
/// bound different ranges of the same memory each copied their range: 350
/// MB copied per frame against 120 MB, 7,087 write-watch askings against
/// 2,600, and 5,263 windows (4.5 GB) let go in two minutes against 393 in
/// a whole run.
const WINDOW: u64 = 4 << 20;

/// The window (start, bytes) of title memory for an ask of `[address,
/// end)` on a grid of `grid` bytes.
fn window_of(address: u64, end: u64, grid: u64) -> (u64, u64) {
    let start = address & !(grid - 1);
    (start, end.next_multiple_of(grid) - start)
}

/// For the memory line: the bytes of title memory the windows alive lie
/// over (each byte once), beside the windows' own bytes in
/// [`memory`]: the difference is memory that is in more than one window,
/// which is copied once for each.
#[cfg(feature = "diagnostics")]
pub(crate) fn window_cover() -> u64 {
    let loose = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
    cover(loose.keys().copied())
}

/// The bytes `windows` (start, bytes; in order of start) lie over, each
/// byte once.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
fn cover(windows: impl Iterator<Item = (u64, u64)>) -> u64 {
    let (mut covered, mut reached) = (0, 0);
    for (start, bytes) in windows {
        let end = start + bytes;
        if end > reached {
            covered += end - start.max(reached);
            reached = end;
        }
    }
    covered
}

/// Copies of title memory outside buffers, by (start, length).
static LOOSE: Mutex<BTreeMap<(u64, u64), Arc<Shadow>>> = Mutex::new(BTreeMap::new());

/// The title memory an ask through a window reads, as (address, bytes):
/// its own range `[address, end)`, or, for an ask without a length (a root
/// view, which reads on to its copy's end), from its address to the
/// window's end.
fn window_reach(address: u64, end: u64, window_end: u64, unsized_ask: bool) -> (u64, u64) {
    let until = if unsized_ask { window_end } else { end };
    (address, until.max(address.saturating_add(1)) - address)
}

/// [`window_reach`], or, for an ask made by the whole buffer of a view that
/// reads `reads` (address, bytes) of it alone, that range: the view reads
/// nothing else through the window.
fn ask_reach(address: u64, end: u64, window_end: u64, unsized_ask: bool, reads: Option<(u64, u64)>) -> (u64, u64) {
    reads.unwrap_or_else(|| window_reach(address, end, window_end, unsized_ask))
}

/// Says an ask through the window `[start, start + len)` as an error where
/// its reach ([`ask_reach`]) meets a taken buffer; whether it did. The
/// error names the reach itself (`at`, `bytes`): for a view that reads part
/// of its buffer, `address` is the buffer's start, and the buffers the
/// error lists would be looked for from there, not where the view reads.
fn say_reach_taken(
    address: u64,
    end: u64,
    start: u64,
    len: u64,
    unsized_ask: bool,
    reads: Option<(u64, u64)>,
    asker: &'static std::panic::Location<'static>,
) -> bool {
    let (at, bytes) = ask_reach(address, end, start + len, unsized_ask, reads);
    let meets = crate::regions::touches_taken(at as usize, bytes as usize);
    if meets {
        crate::regions::ask_reaches_taken(at as usize, bytes as usize, start as usize, len as usize, asker);
    }
    meets
}

#[track_caller]
fn loose(address: u64, end: u64, unsized_ask: bool, reads: Option<(u64, u64)>) -> Option<Arc<Shadow>> {
    let mut map = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
    let (start, len) = window_of(address, end, WINDOW);
    // A window that would begin in the first 64 KiB, for an ask above it
    // ([`NULL_PAGE`]): none either. One run refused every ask below
    // 0x10000 and still had the window at 0 (1.3 refreshes a frame, 5.6 MB,
    // 4.6 ms): an ask at 0x10000 or a little above, outside every buffer,
    // makes the 4 MiB window from 0 all the same. Such asks come from the
    // directory of title memory by address (`crate::memory`), which makes
    // a copy for a 64 KiB page a shader reached by a raw address (the
    // structure builder's stages reached page 0x10000) and asks for the page's start
    // without a length; on Wine 0x10000 holds a thread's stack ("a copy of
    // title memory spans a guard page ... copy=0x0+0x400000 region=0x11000").
    if start < NULL_PAGE {
        drop(map);
        #[cfg(feature = "diagnostics")]
        say_null_ask(address, end - address, std::panic::Location::caller());
        NULL_ASKS.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    // Under the lock, with the handing out: see `let_go_idle`.
    let note = |shadow: &Shadow| {
        crate::host::note_used(&shadow.used);
        shadow.asked[0].fetch_min(address, Ordering::Relaxed);
        shadow.asked[1].fetch_max(end, Ordering::Relaxed);
        if unsized_ask {
            shadow.unsized_asks.fetch_add(1, Ordering::Relaxed);
        }
    };
    if let Some(shadow) = map.get(&(start, len)) {
        // Every ask is checked here as when a window is made: a buffer
        // taken since the window was made may lie in its reach (an ask
        // without a length reads on to the window's end; a sized ask may
        // start below the buffer and run into it).
        say_reach_taken(address, end, start, len, unsized_ask, reads, std::panic::Location::caller());
        note(shadow);
        return Some(shadow.clone());
    }
    // Memory the GPU owns: a window of its own in the card's memory, kept
    // for the run. Outside buffers there it shows bytes no buffer's copy
    // shares (said once: no such ask is expected, the title's pool holds
    // buffer and texture objects only).
    if crate::regions::owned(start as usize, len as usize) {
        crate::regions::refused(crate::regions::Refused::Window, address as usize, (end - address) as usize);
        let shadow = Arc::new(Shadow::owned_copy(start, len, true)?);
        note(&shadow);
        map.insert((start, len), shadow.clone());
        crate::descriptor::stage::changed(start, start + len);
        return Some(shadow);
    }
    // Partly over a taken buffer (`crate::wcheap`): mirrored as any window,
    // around that buffer (`Shadow::copy` leaves its bytes alone; counted).
    // That is wrong only for an ask that reads them: an ask inside a buffer
    // gets the buffer's copy (`lookup`), and a view through the window
    // reads its own range alone, so only an ask whose reach meets the taken
    // buffer is said as an error.
    if crate::regions::touches_taken(start as usize, len as usize) {
        crate::regions::window_over_taken(
            address as usize,
            (end - address) as usize,
            start as usize,
            len as usize,
            std::panic::Location::caller(),
        );
        say_reach_taken(address, end, start, len, unsized_ask, reads, std::panic::Location::caller());
    }
    let shadow = Arc::new(window_mirror(start, len, false)?);
    #[cfg(feature = "diagnostics")]
    if crate::bufobj::counts_miss(address as usize) {
        padded::window_made();
    }
    note(&shadow);
    map.insert((start, len), shadow.clone());
    crate::descriptor::stage::changed(start, start + len);
    drop(map);
    crate::cardmem::placeline::note(&shadow);
    Some(shadow)
}

/// A mirrored copy of the window `[start, start + len)`. `card_only`: none
/// is made where the card has no room for it.
fn window_mirror(start: u64, len: u64, card_only: bool) -> Option<Shadow> {
    // Mapped in the card's memory, with room (`WINDOW_MAPPED_MOST`).
    let mut spilled = false;
    let mapped = window_mapped_for(len, &mut spilled);
    let is_mapped = mapped.is_some();
    let (buffer, data, slab) = match mapped {
        Some((buffer, data)) => (buffer, data, None),
        None if card_only => return None,
        None => shared_copy_buffer(len)?,
    };
    crate::host::name(&buffer, || format!("title memory {start:#x}+{len:#x}"));
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    tracing::trace!(
        start = format_args!("{start:#x}"),
        len,
        "host copy: of loose memory, made"
    );
    let mut shadow = Shadow::new(buffer, data, gpu, start, len);
    shadow.window = true;
    shadow.mapped = is_mapped;
    shadow.slab = slab;
    if spilled {
        shadow.place.spilled();
    }
    Some(shadow)
}

/// The copy `copy`, made in the PC's memory, is made again in the card's
/// (`bytes` there) and takes its place, if it was read by frame `frame`
/// (`crate::cardmem::placeline`): whether it did. The new one is made before
/// the table's entry changes. What asks for the memory from now on gets it
/// and brings it up to date as any new copy; lists recorded keep the copy
/// they bound. Called under the submission's lock.
pub(crate) fn place_move(copy: &Arc<Shadow>, bytes: u64, frame: u64) -> bool {
    let (start, len) = copy.span();
    let replacement = if copy.window {
        if MAPPED[0].load(Ordering::Relaxed) + bytes > WINDOW_MAPPED_MOST {
            return false;
        }
        window_mirror(start, len, true)
    } else {
        if CARD_BYTES[0].load(Ordering::Relaxed) + bytes > CARD_MOST {
            return false;
        }
        mirrored(start, len, true)
    };
    let Some(replacement) = replacement.map(Arc::new) else { return false };
    let old = if copy.window {
        let mut map = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = map.get_mut(&(start, len)).filter(|s| Arc::ptr_eq(s, copy)) else { return false };
        if !copy.place.recent(frame) {
            return false;
        }
        let old = std::mem::replace(entry, replacement);
        crate::descriptor::stage::changed(start, start + len);
        old
    } else {
        let mut map = buffers_mut();
        let Some(entry) = map
            .range_mut((start, 0)..=(start, usize::MAX))
            .map(|(_, entry)| entry)
            .find(|entry| entry.shadow.as_ref().is_some_and(|shadow| Arc::ptr_eq(shadow, copy)))
        else {
            return false;
        };
        if !copy.place.recent(frame) {
            return false;
        }
        let Some(old) = entry.shadow.replace(replacement.clone()) else { return false };
        crate::descriptor::stage::changed(start, entry.end);
        drop(map);
        CARDED.lock().unwrap_or_else(|e| e.into_inner()).push(Arc::downgrade(&replacement));
        old
    };
    old.place.promoted();
    crate::host::retire_release(len as usize, old);
    true
}

/// For device-removed reports: the copy of title memory whose host range
/// starts closest below host GPU address `va`, and where `va` is in it.
///
/// Neither table is waited for: the thread that reports the removal may be
/// the one that holds it, or another may hold it while it waits on the
/// removed device, and a report that waits never ends. A busy table is
/// said instead of its copies.
pub(crate) fn near(va: u64) -> String {
    let mut all: Vec<(u64, u64, u64)> = match unpoisoned(BUFFERS.try_read()) {
        Some(buffers) => buffers
            .values()
            .filter_map(|e| e.shadow.as_deref().map(|s| (s.gpu, s.start, s.len)))
            .collect(),
        None => return "; title memory copies unavailable (their table is busy)".into(),
    };
    match unpoisoned(LOOSE.try_lock()) {
        Some(loose) => all.extend(loose.values().map(|s| (s.gpu, s.start, s.len))),
        None => return "; title memory copies unavailable (the loose ones' table is busy)".into(),
    }
    let below = all.iter().filter(|c| c.0 <= va).max();
    let above = all.iter().filter(|c| c.0 > va).min();
    let mut text = match below {
        Some(&(gpu, start, len)) => format!(
            "; the nearest title memory copy below it: {start:#x}+{len:#x} at host {gpu:#x}, offset {:#x}",
            va - gpu
        ),
        None => "; no title memory copy below it".into(),
    };
    if let Some(&(gpu, start, len)) = above {
        text.push_str(&format!(
            "; the nearest above: {start:#x}+{len:#x} at host {gpu:#x} ({} copies in all)",
            all.len()
        ));
    }
    text
}

/// A guard taken without waiting: `None` when another holds the lock, the
/// guard itself when a thread panicked while holding it.
fn unpoisoned<G>(taken: std::sync::TryLockResult<G>) -> Option<G> {
    match taken {
        Ok(guard) => Some(guard),
        Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A view of part of a buffer outside the buffer objects asks for the
    /// whole buffer: a taken buffer in the buffer's extent but outside the
    /// range the view reads is not read through the window; one in the
    /// range is.
    #[test]
    fn a_view_reaches_a_taken_buffer_only_in_the_range_it_reads() {
        use std::sync::atomic::Ordering::Relaxed;
        let (base, width) = (0x6666_0000_0000u64, 0x10_0000u64);
        let taken = base + 0x8_0000;
        assert!(crate::regions::take(taken as usize, 0x1000));
        let here = std::panic::Location::caller();
        let said = |reads| {
            let before = crate::regions::WINDOW_READS_TAKEN.load(Relaxed);
            let meets = say_reach_taken(base, base + width, base, width, false, reads, here);
            (meets, crate::regions::WINDOW_READS_TAKEN.load(Relaxed) - before)
        };
        let last = || crate::regions::LAST_WINDOW_READ.with(|last| last.get());
        // The whole extent met the taken buffer: the old, wrong answer.
        assert_eq!(said(None), (true, 1));
        assert_eq!(last(), (base as usize, width as usize));
        // A view below the taken buffer reads none of it.
        assert_eq!(said(Some((base, 0x1000))), (false, 0));
        // A view over it does, and the error names the range it reads, not
        // the buffer's start, where the buffers it lists are looked for.
        assert_eq!(said(Some((taken + 0x800, 0x100))), (true, 1));
        assert_eq!(last(), ((taken + 0x800) as usize, 0x100));
        assert!(crate::regions::untake(taken as usize));
    }

    /// Title memory of the tests' own, on whole pages.
    fn title_pages(bytes: usize) -> &'static mut [u8] {
        let layout = std::alloc::Layout::from_size_align(bytes.next_multiple_of(PAGE), PAGE).unwrap();
        // SAFETY: a fresh zeroed allocation, never given back.
        unsafe { std::slice::from_raw_parts_mut(std::alloc::alloc_zeroed(layout), bytes) }
    }

    /// One merge of `card` over title memory at `start`, whose reference is zeros, as the four merges do it.
    fn merged(around: bool, start: usize, card: &[u8]) -> (usize, Vec<u8>) {
        let (mut title, mut runs) = (vec![0; card.len()], Vec::new());
        let merging = Merging::read_as(around, start, &mut title, card).expect("title memory is there");
        merge_piece(card, &vec![0; card.len()], &mut title, 0, &mut runs);
        (merging.store(&title, &runs), title)
    }

    /// What shaders wrote goes back around the buffers the GPU owns: not a byte of theirs is read or written, a run
    /// over two of them is cut, and the bytes between and beside go back. Without the switch all of it is stored.
    #[test]
    fn a_merge_leaves_the_buffers_the_gpu_owns_alone() {
        let memory = title_pages(4 * PAGE);
        memory.fill(7);
        let start = memory.as_ptr() as usize + 0x220;
        let taken = [(start + 3, 2), (start + 12, 2), (start + 0x700, 0x80)];
        assert!(taken.iter().all(|&(at, n)| crate::regions::take(at, n)));
        let in_taken = |i: usize| taken.iter().any(|&(at, n)| (at..at + n).contains(&(start + i)));
        let mut card = vec![0; 0x1000];
        card[..16].fill(0x5a);
        card[0x740] = 0xb4;
        card[0x900] = 0xa3;
        let around = crate::regions::MERGED_AROUND[1].load(Ordering::Relaxed);
        let (stored, title) = merged(true, start, &card);
        assert_eq!(stored, 13);
        assert!(crate::regions::MERGED_AROUND[1].load(Ordering::Relaxed) >= around + 0x84);
        for i in 0..card.len() {
            let there = memory[0x220 + i];
            assert_eq!(there, if card[i] != 0 && !in_taken(i) { card[i] } else { 7 }, "{i:#x}");
            // The copy takes the merged stretch: the title's bytes, and in the buffers its own.
            assert_eq!(title[i], if in_taken(i) { card[i] } else { there }, "{i:#x}");
        }
        // As before, a run that differs somewhere is stored whole, over them.
        assert_eq!(merged(false, start, &card).0, 17);
        assert!(taken.iter().all(|&(at, _)| crate::regions::untake(at)));
        assert_eq!(memory[0x220 + 0x740], 0xb4);
    }

    /// The parts stored are those a look at each byte gives, whatever the runs and the buffers.
    #[test]
    fn runs_are_cut_at_every_taken_buffer() {
        let memory = title_pages(PAGE);
        let start = memory.as_ptr() as usize;
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |most: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % most) as usize
        };
        for _ in 0..400 {
            let len = 1 + next(300);
            let mut card = vec![0u8; len];
            for _ in 0..next(6) {
                let (at, n) = (next(len as u64), 1 + next(60));
                card[at..(at + n).min(len)].fill(1 + next(255) as u8);
            }
            let mut taken = Vec::new();
            for _ in 0..next(5) {
                let (at, n) = (start + next(len as u64), 1 + next(40));
                if crate::regions::take(at, n) {
                    taken.push((at, n));
                }
            }
            memory.fill(0);
            let (stored, _) = merged(true, start, &card);
            let want: Vec<u8> = (0..len)
                .map(|i| if taken.iter().any(|&(at, n)| (at..at + n).contains(&(start + i))) { 0 } else { card[i] })
                .collect();
            assert!(taken.iter().all(|&(at, _)| crate::regions::untake(at)));
            assert!(memory[..len] == want, "{taken:x?}");
            assert_eq!(stored, want.iter().filter(|&&b| b != 0).count());
        }
    }

    /// A buffer the title makes over a stretch being merged is the GPU's only once the merge's bytes are in; the next
    /// merge leaves it alone.
    #[test]
    fn no_buffer_is_taken_between_a_merges_reading_and_its_storing() {
        let memory = title_pages(PAGE);
        let (start, card) = (memory.as_ptr() as usize, vec![9; 64]);
        let mut title = vec![0; card.len()];
        let merging = Merging::read_as(true, start, &mut title, &card).unwrap();
        let (said, told) = std::sync::mpsc::channel();
        let taker = std::thread::spawn(move || {
            said.send(false).unwrap();
            assert!(crate::regions::take(start + 16, 16));
            said.send(true).unwrap();
        });
        assert_eq!(told.recv(), Ok(false));
        assert!(told.recv_timeout(std::time::Duration::from_millis(50)).is_err(), "it waits");
        assert!(!crate::regions::touches_taken(start, 64));
        let mut runs = Vec::new();
        merge_piece(&card, &[0; 64], &mut title, 0, &mut runs);
        assert_eq!(merging.store(&title, &runs), 64);
        taker.join().unwrap();
        assert!(memory[..64] == card[..]);
        // The title fills its buffer.
        memory[16..32].fill(3);
        assert_eq!(merged(true, start, &[5; 64]).0, 48);
        assert!(memory[16..32] == [3; 16] && memory[..16] == [5; 16] && memory[32..64] == [5; 32]);
        assert!(crate::regions::untake(start + 16));
    }

    /// Measured: a merge of 64 KiB with a changed run at each end, over no buffer the GPU owns and over 40 of them.
    #[test]
    #[ignore = "a measure"]
    fn measure_a_merge() {
        let memory = title_pages(1 << 16);
        let start = memory.as_ptr() as usize;
        let mut card = vec![0; 1 << 16];
        for taken in [0, 40] {
            let at = |i: usize| start + 0x200 + i * 0x600;
            assert!((0..taken).all(|i| crate::regions::take(at(i), 0x500)));
            for around in [false, true, false, true] {
                let began = std::time::Instant::now();
                for n in 0..2000u32 {
                    card[..4].copy_from_slice(&(n | 1 << 31).to_le_bytes());
                    card[0xfffc..].copy_from_slice(&(n | 1 << 31).to_le_bytes());
                    std::hint::black_box(merged(around, start, &card));
                }
                println!("{taken} buffers, around them {around}: {:?} a merge", began.elapsed() / 2000);
            }
            assert!((0..taken).all(|i| crate::regions::untake(at(i))));
        }
    }

    /// Every merge of a copy reads and stores title memory by [`Merging`].
    #[test]
    fn every_merge_goes_around_the_buffers_the_gpu_owns() {
        let source = include_str!("shadow.rs").replace("\r\n", "\n");
        for name in ["copy_back_with", "relay_merge", "card_merge", "card_merge_relay"] {
            let from = source.find(&format!("\n    pub(crate) fn {name}(")).expect(name);
            let body = &source[from..from + source[from..].find("\n    }\n").expect("its end")];
            assert_eq!((body.matches("Merging::read(").count(), body.matches("merging.store(").count()), (1, 1), "{name}");
            assert!(!body.contains("read_into(") && !body.contains("store_runs("), "{name}");
        }
    }

    /// The kept asking list is lent while free and given back with its room
    /// (a big range's room past [`ASKING_LIST_KEPT`] returned); held, the
    /// borrower gets a list of its own that leaves the kept one alone.
    #[test]
    fn an_asking_list_is_kept_with_bounded_room() {
        let kept: Mutex<Vec<(usize, u64)>> = Mutex::default();
        let lend = || match kept.try_lock() {
            Ok(list) => AskingList::Kept(list),
            Err(_) => AskingList::Own(Vec::new()),
        };
        {
            let mut list = lend();
            assert!(matches!(list, AskingList::Kept(_)));
            list.extend((0..10).map(|p| (p, 1)));
            let mut other = lend();
            assert!(matches!(other, AskingList::Own(_)), "held: a list of its own");
            other.push((99, 2));
        }
        let room = kept.lock().unwrap().capacity();
        assert!(room >= 10 && room <= ASKING_LIST_KEPT, "small room kept");
        assert_eq!(*kept.lock().unwrap(), (0..10).map(|p| (p, 1)).collect::<Vec<_>>(), "the other list left it alone");
        {
            let mut list = lend();
            list.clear();
            list.extend((0..4 * ASKING_LIST_KEPT).map(|p| (p, 3)));
        }
        let list = kept.lock().unwrap();
        assert!(list.capacity() <= ASKING_LIST_KEPT && list.is_empty(), "big room given back");
    }

    /// A failed make is tried again, but only from the next frame; a made
    /// value is kept and never made again.
    #[test]
    fn a_buffer_of_zeros_that_failed_is_made_again_in_a_later_frame() {
        let cell = std::sync::OnceLock::new();
        let failed = AtomicU64::new(0);
        let mut makes = 0;
        let mut ask = |frame: u64, gives: Option<u8>| {
            made_once(&cell, &failed, frame, || {
                makes += 1;
                gives
            })
            .copied()
        };
        assert_eq!(ask(0, None), None);
        assert_eq!(ask(0, Some(3)), None, "not again in the frame it failed in");
        assert_eq!(ask(1, None), None);
        assert_eq!(ask(4, Some(3)), Some(3));
        assert_eq!(ask(4, Some(8)), Some(3));
        assert_eq!(ask(9, None), Some(3));
        assert_eq!(makes, 3);
    }

    /// A shader reads the dword of any slot it can name in a heap table
    /// through a root view, which has no bounds: the zeros standing for one
    /// hold them all, more than the 64 KiB buffer of zeros does.
    #[test]
    fn the_zeros_for_a_heap_table_cover_every_slot() {
        assert_eq!(HEAP_TABLE_BYTES, u64::from(leonida_shader::emit::SLOT_STRIDES_COUNT) * 4);
        assert!(HEAP_TABLE_BYTES > NULL_PAGE);
    }

    #[test]
    fn a_removal_report_does_not_wait_for_a_busy_table() {
        // As the thread whose failed call reports the removal while it holds
        // the table: the lookup must come back, not wait for itself.
        {
            let _held = BUFFERS.write().unwrap_or_else(|e| e.into_inner());
            assert!(near(0x1000).contains("unavailable"));
        }
        {
            let _held = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
            assert!(near(0x1000).contains("unavailable"));
        }
    }

    #[test]
    fn a_poisoned_lock_is_still_read_and_a_held_one_is_not() {
        let lock = std::sync::Mutex::new(7);
        let _ = std::thread::scope(|s| {
            s.spawn(|| {
                let _g = lock.lock().unwrap();
                panic!("poisons the lock");
            })
            .join()
        });
        assert!(lock.is_poisoned());
        assert_eq!(unpoisoned(lock.try_lock()).map(|g| *g), Some(7));
        let held = lock.lock().unwrap_or_else(|e| e.into_inner());
        assert!(unpoisoned(lock.try_lock()).is_none());
        drop(held);
    }

    #[test]
    fn snapshot_pool_caps_at_kept_and_rejects_oversized_single_buffers() {
        let _drain = std::mem::take(&mut *POOL.lock().unwrap_or_else(|e| e.into_inner()));
        // Single buffer > 64 MiB must be refused, not kept.
        give_back(Vec::with_capacity(SNAPSHOT_POOL_KEPT + 4096));
        assert!(POOL.lock().unwrap_or_else(|e| e.into_inner()).is_empty());

        // Returning 3 * 30 MiB = 90 MiB keeps total <= 64 MiB (at most 2 buffers = 60 MiB).
        for _ in 0..3 {
            give_back(Vec::with_capacity(30 << 20));
        }
        {
            let pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
            let total: usize = pool.iter().map(Vec::capacity).sum();
            assert!(total <= SNAPSHOT_POOL_KEPT, "total {total} exceeded {SNAPSHOT_POOL_KEPT}");
            assert_eq!(pool.len(), 2);
        }

        // Reuse pops a matching buffer.
        let reused = pooled(20 << 20);
        assert!(reused.capacity() >= (20 << 20));
        assert_eq!(POOL.lock().unwrap_or_else(|e| e.into_inner()).len(), 1);
        drop(reused);
        let _drain = std::mem::take(&mut *POOL.lock().unwrap_or_else(|e| e.into_inner()));
    }

    /// The memory line's count of windows: each copy once, and apart those
    /// the sweep cannot let go, by what keeps them.
    #[test]
    fn windows_are_counted_once_and_by_what_keeps_them() {
        const MIB: u64 = 1 << 20;
        // Copy, bytes, holders of the `Arc`, references on the host buffer.
        let windows = [
            // Held by the table alone, shown by no slot: the sweep's to take.
            (0x1000, 4 * MIB, 1, 1),
            // A list, a pass or a numbering holds it too.
            (0x2000, 4 * MIB, 2, 1),
            // A view slot shows its buffer.
            (0x3000, 8 * MIB, 1, 2),
            // Both.
            (0x4000, 4 * MIB, 3, 5),
            // The first again, under another key.
            (0x1000, 4 * MIB, 1, 1),
        ];
        assert_eq!(windows_held(windows.into_iter()), [4, 20 * MIB, 2, 8 * MIB, 2, 12 * MIB]);
        assert_eq!(windows_held(std::iter::empty()), [0; 6]);
    }

    /// A window's place and size follow from the ask alone, so the same
    /// memory asked for again finds the same window and the table gains no
    /// entry: it grows only with the memory the title's asks reach.
    #[test]
    fn asks_in_one_window_share_its_key() {
        let first = window_of(0x4000_1000, 0x4000_1001, WINDOW);
        assert_eq!(first, (0x4000_0000, WINDOW));
        assert_eq!(window_of(0x403f_ff00, 0x4040_0000, WINDOW), first);
        // An ask that crosses the window's end takes the next one too,
        // under a key of its own.
        assert_eq!(window_of(0x403f_ff00, 0x4040_0001, WINDOW), (0x4000_0000, 2 * WINDOW));
    }

    #[test]
    fn changed_runs_matches_scalar_across_edge_cases_and_fuzz() {
        // Empty, short, and exact-boundary lengths.
        for len in [0usize, 1, 7, 8, 15, 31, 32, 33, 63, 64, 65, 95, 96, 128, 257] {
            let a = vec![0x5Au8; len];
            let b = vec![0x5Au8; len];
            assert_eq!(changed_runs(&a, &b), changed_runs_scalar(&a, &b));

            let c = vec![0xA5u8; len];
            assert_eq!(changed_runs(&a, &c), changed_runs_scalar(&a, &c));
        }

        // Single-byte diff at every offset 0..72 and unaligned sub-slice offsets 0..32.
        let base = vec![0x11u8; 104];
        for start in 0..32 {
            let a = &base[start..start + 72];
            for pos in 0..72 {
                let mut b = a.to_vec();
                b[pos] ^= 0xFF;
                assert_eq!(changed_runs(a, &b), changed_runs_scalar(a, &b));
                assert_eq!(changed_runs(a, &b), vec![(pos, 1)]);
            }
        }

        // Unequal slice lengths: must stop at min(now.len(), was.len()).
        let short = vec![1u8; 40];
        let long = vec![2u8; 96];
        assert_eq!(changed_runs(&short, &long), changed_runs_scalar(&short, &long));
        assert_eq!(changed_runs(&long, &short), changed_runs_scalar(&long, &short));

        // Deterministic fuzz across 4 KiB buffers with sparse, dense, and alternating runs.
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for case in 0..64 {
            let len = 4096 - (case % 33);
            let mut a = vec![0u8; len];
            for byte in &mut a {
                *byte = (next() & 0xFF) as u8;
            }
            let mut b = a.clone();
            match case % 4 {
                0 => {
                    // Sparse 1..64 byte runs.
                    for _ in 0..12 {
                        let off = (next() as usize) % len;
                        let run = 1 + ((next() as usize) % 64).min(len - off);
                        for j in off..off + run {
                            b[j] ^= 1;
                        }
                    }
                }
                1 => {
                    // Alternating equal/diff every few bytes (float-like pattern).
                    for j in (0..len).step_by(4) {
                        b[j] ^= 0x0F;
                        if j + 1 < len {
                            b[j + 1] ^= 0xF0;
                        }
                    }
                }
                2 => {
                    // Long contiguous diff crossing multiple 32-byte boundaries.
                    let off = 17 + (case % 31);
                    let end = (len - 19).max(off);
                    for j in off..end {
                        b[j] = b[j].wrapping_add(1);
                    }
                }
                _ => {
                    // Identical buffer (hot unchanged-page fast path).
                }
            }
            assert_eq!(changed_runs(&a, &b), changed_runs_scalar(&a, &b));
        }
    }

    #[test]
    fn whole_due_admits_frame_zero_and_rejects_stale_or_duplicate_frames() {
        let whole_at = AtomicU64::new(0);
        let frames = [0u64, 0, 11, 10, 11, 12];
        let admitted: Vec<bool> = frames.iter().map(|&f| advance_whole_stamp(&whole_at, f)).collect();
        assert_eq!(admitted, vec![true, false, true, false, false, true]);
        assert_eq!(whole_at.load(Ordering::Relaxed), 13);

        assert!(advance_whole_stamp(&whole_at, u64::MAX - 2));
        assert_eq!(whole_at.load(Ordering::Relaxed), u64::MAX - 1);
        assert!(advance_whole_stamp(&whole_at, u64::MAX - 1));
        assert_eq!(whole_at.load(Ordering::Relaxed), u64::MAX);
        assert!(!advance_whole_stamp(&whole_at, u64::MAX));
        assert!(!advance_whole_stamp(&whole_at, 0));

        let whole_at = AtomicU64::new(0);
        assert!(advance_whole_stamp(&whole_at, u64::MAX));
        assert!(!advance_whole_stamp(&whole_at, u64::MAX - 1));
        assert!(!advance_whole_stamp(&whole_at, u64::MAX));
    }

    /// With the switch asked and a host that has GPU_UPLOAD heaps (not
    /// under Wine), the fed heap's copy holds its bytes in card memory the
    /// CPU maps, of the buffer's size, and still has no CPU pointer of the
    /// old kind; without the switch it is as before.
    #[test]
    #[ignore = "GPU: needs a D3D12 device; run only when no game is running"]
    fn the_fed_heaps_copy_is_mapped_only_when_asked_and_possible() {
        let _one = crate::cardwrite::tests::one_device_test();
        let host = host().expect("a D3D12 device");
        let possible =
            host.card_mapped_kind() == Some(crate::cardwrite::MappedKind::GpuUpload) && !crate::host::on_wine();
        println!("card memory the CPU maps: {:?}; in place possible: {possible}", host.card_mapped_kind());
        // An address of no meaning: the copy's memory is never touched here.
        let (start, len) = (0x40_0000_0000u64, (3u64 << 20) + 100);
        let made = || tallied(&crate::heapfeed::INPLACE.words(), "made");
        let before = made();
        let alive = HOSTCOPY_LIVE.bytes();
        let plain = Shadow::fed_copy(start, len, false).expect("the fed copy");
        assert!(plain.inplace.is_none());
        assert_eq!(made(), before, "not asked: nothing is counted");
        let asked = Shadow::fed_copy(start, len, true).expect("the fed copy, in place asked");
        assert_eq!(asked.inplace.is_some(), possible, "{}", crate::heapfeed::INPLACE.words());
        assert_eq!(made() - before, u64::from(possible), "what was made is counted: {}", crate::heapfeed::INPLACE.words());
        if let Some(card) = &asked.inplace {
            assert_eq!(card.len() as u64, len.next_multiple_of(1 << 16));
        }
        for copy in [&plain, &asked] {
            assert!(copy.fed() && copy.has_grids() && copy.data.is_null());
            assert!(!copy.host_copy_in_place(), "the fed heap's copy is no host copy counted under the host copies' cap");
        }
        // The fed heap's mapping is not among the host copies' bytes alive:
        // letting the copy go gives none of them back (a count below zero
        // would refuse every host copy from then on, as past the cap).
        assert_eq!(HOSTCOPY_LIVE.bytes(), alive, "making the fed copies counts no host copy's bytes");
        drop((plain, asked));
        assert_eq!(HOSTCOPY_LIVE.bytes(), alive, "the fed copies' drop gives no host copy's bytes back");
        crate::cardwrite::tests::no_debug_layer_error("the fed copies", &host.device);
    }

    /// What `Shadow::owned_copy` asks before it makes a copy in card memory
    /// the CPU maps: a taken buffer, and no readback object.
    #[test]
    fn only_a_taken_buffer_that_is_no_readback_object_is_made_mapped() {
        assert!(taken_in_place(true, false));
        assert!(!taken_in_place(true, true), "a readback object's uploads go on the graphics queue: as before");
        assert!(!taken_in_place(false, false), "other memory the GPU owns, a window: nothing uploads to it");
        assert!(!taken_in_place(false, true));
    }

    /// The cap of host copies alive in card memory the CPU maps is 1 GiB, as
    /// the switch's row and its text say (docs/environment-variables.md,
    /// `crate::perf_flags::hostcopy_inplace`): 1 GiB is counted, one byte
    /// more is not.
    #[test]
    fn at_most_one_gib_of_host_copies_is_alive_in_card_memory_the_cpu_maps() {
        assert_eq!(HOSTCOPY_INPLACE_MOST, 1 << 30);
        let live = crate::cardwrite::Live::new();
        assert!(live.reserve(1 << 30, HOSTCOPY_INPLACE_MOST) && !live.reserve(1, HOSTCOPY_INPLACE_MOST));
    }

    /// Without the switch no host copy is made in card memory the CPU maps
    /// and nothing is counted (no host is asked for either).
    #[test]
    fn no_host_copy_is_made_mapped_when_not_asked() {
        let before = (HOSTCOPY_LIVE.bytes(), HOSTCOPY_INPLACE.words());
        assert!(mapped_host_copy(false, 64 << 10, MappedCopy::Taken).is_none());
        assert!(mapped_host_copy(false, 64 << 10, MappedCopy::Object { reuse: true, first: 0 }).is_none());
        assert!(mapped_host_copy(false, 2 << 20, MappedCopy::Object { reuse: false, first: 0 }).is_none());
        assert_eq!((HOSTCOPY_LIVE.bytes(), HOSTCOPY_INPLACE.words()), before, "nothing counted");
    }

    /// What is counted around the making of a host copy in card memory the
    /// CPU maps, the host's answers and the makers being the test's own: a
    /// copy made is counted, with its bytes alive; one the host does not
    /// make (no heap, no buffer, no mapping) gives back the bytes the cap
    /// counted and is counted "refused by the host"; so does one the card
    /// has no room for; one past the cap counts no byte; and where the
    /// host has no such memory, or under Wine, neither the cap, the room
    /// nor the makers are asked.
    #[test]
    fn a_host_copy_not_made_mapped_gives_its_bytes_back_and_is_counted_by_reason() {
        use crate::cardwrite::{Live, MappedKind, Tally};
        let (live, tally) = (Live::new(), Tally::new());
        let gpu = Some(MappedKind::GpuUpload);
        let size = 64u64 << 10;
        let count = |what: &str| tallied(&tally.words(), what);
        assert_eq!(counted_mapped(&live, &tally, size, 1 << 20, gpu, false, || true, || Some(7)), Some(7));
        assert_eq!((live.bytes(), count("made")), (size, 1), "made: counted, its bytes alive");
        // The host makes nothing: the bytes the cap counted are given back.
        let made: Option<u8> = counted_mapped(&live, &tally, size, 1 << 20, gpu, false, || true, || None);
        assert_eq!(made, None);
        assert_eq!(live.bytes(), size, "refused by the host: what the cap counted is given back");
        assert_eq!((count("refused by the host"), count("made")), (1, 1), "{}", tally.words());
        // No room on the card: the makers are not asked, the bytes are given back.
        let made: Option<u8> = counted_mapped(&live, &tally, size, 1 << 20, gpu, false, || false, || unreachable!());
        assert_eq!((made, live.bytes(), count("no room on the card")), (None, size, 1), "{}", tally.words());
        // One byte past the cap: nothing counted alive, neither the room nor the makers asked.
        let made: Option<u8> =
            counted_mapped(&live, &tally, size, 2 * size - 1, gpu, false, || unreachable!(), || unreachable!());
        assert_eq!((made, live.bytes(), count("past the cap")), (None, size, 1), "{}", tally.words());
        // At the cap itself: made.
        assert_eq!(counted_mapped(&live, &tally, size, 2 * size, gpu, false, || true, || Some(8)), Some(8));
        assert_eq!((live.bytes(), count("made")), (2 * size, 2));
        // No such memory, the NVAPI route, Wine: nothing asked, nothing alive.
        for (kind, wine, what) in [
            (None, false, "no card memory the CPU maps"),
            (Some(MappedKind::Cvv), false, "the NVAPI route only"),
            (gpu, true, "under Wine"),
        ] {
            let made: Option<u8> = counted_mapped(&live, &tally, size, u64::MAX, kind, wine, || unreachable!(), || unreachable!());
            assert_eq!((made, live.bytes(), count(what)), (None, 2 * size, 1), "{}", tally.words());
        }
        assert_eq!(count("made"), 2, "{}", tally.words());
    }

    /// With the switch asked and a host that has GPU_UPLOAD heaps: a taken
    /// buffer's copy and a buffer object's are made in card memory the CPU
    /// maps, small ones in one shared heap and large ones committed; the
    /// card reads what is written through their mappings; the bytes alive
    /// are counted, given back by a refusal after the cap and by the copy's
    /// drop. Without the switch nothing is made here.
    #[test]
    #[ignore = "GPU: needs a D3D12 device; run only when no game is running"]
    fn host_copies_are_made_mapped_only_when_asked_and_possible() {
        let _one = crate::cardwrite::tests::one_device_test();
        let host = host().expect("a D3D12 device");
        match host.adapter_ids() {
            Some((vendor, device)) => println!("host: adapter vendor {vendor:#06x}, device {device:#06x}"),
            None => println!("host: no adapter description"),
        }
        let possible =
            host.card_mapped_kind() == Some(crate::cardwrite::MappedKind::GpuUpload) && !crate::host::on_wine();
        println!("card memory the CPU maps: {:?}; in place possible: {possible}", host.card_mapped_kind());
        assert!(mapped_host_copy(false, 64 << 10, MappedCopy::Taken).is_none());
        let before = HOSTCOPY_LIVE.bytes();
        let made_before = tallied(&HOSTCOPY_INPLACE.words(), "made");
        let mut made_here = 0;
        for (size, kind) in [
            (64u64 << 10, MappedCopy::Taken),
            (64 << 10, MappedCopy::Object { reuse: false, first: 0 }),
            (64 << 10, MappedCopy::Object { reuse: true, first: 0 }),
            (2 << 20, MappedCopy::Taken),
            (2 << 20, MappedCopy::Object { reuse: false, first: 0 }),
        ] {
            let alive = HOSTCOPY_LIVE.bytes();
            let card_buffers = || [4, 5].map(|i| crate::host::MADE[i].load(Ordering::Relaxed));
            let [count, bytes] = card_buffers();
            let made = mapped_host_copy(true, size, kind);
            assert_eq!(made.is_some(), possible, "{size} bytes: {}", HOSTCOPY_INPLACE.words());
            let Some((buffer, card, placed)) = made else { continue };
            made_here += 1;
            // A buffer of its own is counted among the card buffers made, as
            // it is outside card memory the CPU maps (the memory line); one
            // placed in a shared heap is not, there as here.
            let own = if placed.is_some() { [count, bytes] } else { [count + 1, bytes + size] };
            assert_eq!(card_buffers(), own, "{size} bytes, placed {}: the card buffers made", placed.is_some());
            assert_eq!(HOSTCOPY_LIVE.bytes(), alive + size, "its bytes are counted alive");
            assert_eq!(card.len() as u64, size);
            assert_eq!(placed.is_some(), size <= 1 << 20 && crate::perf_flags::shadow_slabs(), "small copies share a heap");
            let bytes: Vec<u8> = (0..size as usize).map(|i| (i * 13 + 5) as u8).collect();
            assert!(card.write(0, &bytes));
            crate::cardwrite::fence();
            // SAFETY: live objects of the host's device; the list is waited for.
            let held = unsafe { crate::cardwrite::tests::card_holds(&host.device, &buffer, 0, size) };
            assert!(held == bytes, "{size} bytes: the card did not read what was written through the mapping");
            println!("{size} bytes, placed {}: the card read what was written through the mapping", placed.is_some());
            HOSTCOPY_LIVE.release(size);
        }
        assert_eq!(HOSTCOPY_LIVE.bytes(), before, "what the test made is given back");
        assert_eq!(tallied(&HOSTCOPY_INPLACE.words(), "made"), made_before + made_here, "{}", HOSTCOPY_INPLACE.words());
        if possible {
            // One byte past the cap: refused, nothing counted alive.
            let size = 128u64 << 10;
            let words = HOSTCOPY_INPLACE.words();
            assert!(mapped_host_copy_capped(true, size, MappedCopy::Taken, HOSTCOPY_LIVE.bytes() + size - 1).is_none());
            let after = HOSTCOPY_INPLACE.words();
            assert_eq!(tallied(&after, "past the cap"), tallied(&words, "past the cap") + 1, "{after}");
            assert_eq!(HOSTCOPY_LIVE.bytes(), before, "past the cap: nothing counted");
            // More than any card holds, the cap out of the way: the cap
            // counted the bytes, the room refused them, they are given back.
            assert!(mapped_host_copy_capped(true, 1 << 44, MappedCopy::Object { reuse: false, first: 0 }, u64::MAX).is_none());
            let last = HOSTCOPY_INPLACE.words();
            assert_eq!(tallied(&last, "no room on the card"), tallied(&after, "no room on the card") + 1, "{last}");
            assert_eq!(HOSTCOPY_LIVE.bytes(), before, "no room: what the cap counted is given back");
            assert_eq!(tallied(&last, "made"), made_before + made_here, "{last}");
            // A copy holding such a mapping gives its bytes back when it goes.
            let len = (64u64 << 10) - 100;
            let (buffer, card, _) = mapped_host_copy(true, 64 << 10, MappedCopy::Taken).expect("a mapped copy");
            assert_eq!(HOSTCOPY_LIVE.bytes(), before + (64 << 10));
            // SAFETY: a live buffer.
            let gpu = unsafe { buffer.GetGPUVirtualAddress() };
            // An address of no meaning: the copy's memory is never touched here.
            let mut shadow = Shadow::new(buffer, std::ptr::null_mut(), gpu, 0x40_0000_0000, len);
            shadow.owned = true;
            OWNED_LIVE[0].fetch_add(1, Ordering::Relaxed);
            OWNED_LIVE[1].fetch_add(64 << 10, Ordering::Relaxed);
            shadow.inplace = Some(card);
            drop(shadow);
            assert_eq!(HOSTCOPY_LIVE.bytes(), before, "the copy's drop gives its bytes back");
        } else {
            // This host's own reason, counted: the path the 3090 never takes.
            let words = HOSTCOPY_INPLACE.words();
            println!("not possible here: {words}");
            assert_eq!(tallied(&words, "made"), made_before);
        }
        println!("host copies in card memory the CPU maps: {}", HOSTCOPY_INPLACE.words());
        crate::cardwrite::tests::no_debug_layer_error("mapped host copies", &host.device);
    }

    /// On a device with GPU_UPLOAD heaps, with ranges placed again
    /// (`LEONIDA_SHADOW_SLAB_REUSE`): the range of a buffer object's copy
    /// in the mapped set's heaps comes back only when the host destroys the
    /// copy's buffer (not when the copy lets go of its place); the copy
    /// placed there next, after its first use, shows the card its object's
    /// bytes and zeros past them, none of the bytes the copy before left.
    #[test]
    #[ignore = "GPU: needs a D3D12 device; run only when no game is running"]
    fn a_mapped_range_placed_again_waits_for_its_buffer_and_shows_none_of_the_copy_before() {
        let _one = crate::cardwrite::tests::one_device_test();
        let host = host().expect("a D3D12 device");
        match host.adapter_ids() {
            Some((vendor, device)) => println!("host: adapter vendor {vendor:#06x}, device {device:#06x}"),
            None => println!("host: no adapter description"),
        }
        let possible =
            host.card_mapped_kind() == Some(crate::cardwrite::MappedKind::GpuUpload) && !crate::host::on_wine();
        println!("card memory the CPU maps: {:?}; in place possible: {possible}", host.card_mapped_kind());
        if !possible || !crate::perf_flags::shadow_slabs() || !crate::perf_flags::shadow_slab_reuse() {
            println!("skipped: no card memory the CPU maps here, or no shared heaps, or no range placed again");
            return;
        }
        let size = 1u64 << 20;
        // No zero among the object's bytes.
        let title: Vec<u8> = (0..size as u32 - 300).map(|i| (i * 7 + 3) as u8 | 1).collect();
        let (start, len) = (title.as_ptr() as u64, title.len() as u64);
        let object = || crate::bufobj::Object::new(start as usize, len as usize, 0, 0, crate::bufobj::Heap::WcHeap, false, false);
        let make = |reuse: bool| {
            let copy = Shadow::uploaded_copy_asked(object(), reuse, true).expect("a buffer object's copy, in place asked");
            assert!(copy.host_copy_in_place() && copy.slab.is_some(), "1 MiB: placed in the mapped set's heaps");
            Arc::new(copy)
        };
        let holds = |copy: &Shadow, from: u64, len: u64| {
            // SAFETY: live objects of the host's device; the list is waited for.
            unsafe { crate::cardwrite::tests::card_holds(&host.device, &copy.buffer, copy.lead + from, len) }
        };
        fn place(copy: &Shadow) -> &crate::ownedslab::Placed {
            copy.slab.as_ref().expect("placed")
        }
        let alive = HOSTCOPY_LIVE.bytes();
        let _ = owned_sends(0);
        // Seventeen copies of 1 MiB in fresh ranges: three in a row of them share one 16 MiB heap. The one in
        // the middle is let go: with a copy alive on each side, its range comes back alone, joined to no other.
        let mut copies: Vec<Arc<Shadow>> = (0..17).map(|_| make(false)).collect();
        assert!(copies.iter().all(|c| !place(c).again()), "asked without `reuse`: fresh ranges only");
        let at = (1..16)
            .find(|&i| {
                let [a, b, c] = [i - 1, i, i + 1].map(|k| place(&copies[k]));
                a.same_heap(b) && b.same_heap(c) && a.offset() + size == b.offset() && b.offset() + size == c.offset()
            })
            .expect("three neighbours in one heap");
        let before = Arc::try_unwrap(copies.remove(at)).ok().expect("held here alone");
        let neighbour = copies[at].clone();
        // The copy before leaves no zero in its whole buffer.
        let left = vec![0xEEu8; size as usize];
        assert!(before.inplace.as_ref().expect("its mapping").write(0, &left));
        crate::cardwrite::fence();
        assert!(holds(&before, 0, size) == left);
        let offset = place(&before).offset();
        let buffer = before.buffer.clone();
        let [placed, _] = crate::ownedslab::mapped_counts();
        drop(before);
        assert_eq!(HOSTCOPY_LIVE.bytes(), alive + 16 * size, "the copy's bytes are no longer alive");
        assert_eq!(
            crate::ownedslab::mapped_counts()[0],
            placed,
            "its range waits for its buffer, which a holder (here; in the game a list or a view slot) still has"
        );
        drop(buffer);
        assert_eq!(
            crate::ownedslab::mapped_counts()[0],
            placed - size,
            "the range came back when the host destroyed the buffer (no submission is running: retired at once)"
        );
        // Copies that may take a range placed before, until one takes that range.
        let again = (0..40)
            .find_map(|_| {
                let copy = make(true);
                let there = place(&copy).again() && place(&copy).same_heap(place(&neighbour)) && place(&copy).offset() == offset;
                if !there {
                    copies.push(copy);
                    return None;
                }
                Some(copy)
            })
            .expect("the range let go is placed again");
        // Its first use, as `lookup` makes it: with the bus writer (as its switch and the card decide, never in diagnostics
        // builds) its job, and the card is read only after the wait a submission makes before its lists.
        let writer = host_copy_writer().is_some();
        let _ = bus_jobs();
        let (sends, cut) = first_sends(&again, &mut None).ok().expect("no upload memory is wanted");
        owned_upload_held(sends, cut, &again, Upload::First);
        assert!(owned_sends(0).is_empty(), "nothing for a submission to send");
        // The wait a submission makes for the bus writer: before its lists, or, where it
        // waits at its sends (`LEONIDA_BUSWRITE_WAIT_AT_SEND`, `LEONIDA_BUSWRITE_GPU_WAIT`), for its mark.
        if let Some(mark) = crate::buswrite::before_lists() {
            let began = std::time::Instant::now();
            crate::buswrite::HOST_COPIES.wait_for(mark.value);
            println!("waited {:?} for the bus writer's mark {} (at the sends)", began.elapsed(), mark.value);
        }
        let pushed = if writer { (1, len, 0, 0) } else { (0, 0, 0, 0) };
        assert_eq!(bus_jobs(), pushed, "with the bus writer, the first use is its job, landed whole (bus writer: {writer})");
        assert!(holds(&again, 0, len) == title, "the card did not read the first use's bytes");
        let past = holds(&again, len, size - len);
        assert!(past.iter().all(|&b| b == 0), "past the object: {} bytes of the copy before", past.iter().filter(|&&b| b != 0).count());
        println!("a range placed again (bus writer: {writer}): it waited for its buffer; the card read the object's bytes and zeros past them");
        drop((again, neighbour, copies));
        assert_eq!(live_bytes_once(alive), alive, "every copy's bytes are given back");
        let _ = in_place_taken();
        crate::cardwrite::tests::no_debug_layer_error("a mapped range placed again", &host.device);
    }

    /// A copy asked for in card memory the CPU maps and refused there is
    /// made by its maker as before, and fed as before: past the cap, a
    /// buffer object's copy and a taken buffer's exist, hold no mapping,
    /// count nothing alive, and a close queues a send for a submission.
    /// Where it is possible, the taken buffer's maker, asked with room
    /// under the cap, makes its copy mapped and a close writes it in place.
    #[test]
    #[ignore = "GPU: needs a D3D12 device; run only when no game is running"]
    fn a_host_copy_refused_in_card_memory_the_cpu_maps_is_made_and_fed_as_before() {
        let _one = crate::cardwrite::tests::one_device_test();
        let host = host().expect("a D3D12 device");
        match host.adapter_ids() {
            Some((vendor, device)) => println!("host: adapter vendor {vendor:#06x}, device {device:#06x}"),
            None => println!("host: no adapter description"),
        }
        let possible =
            host.card_mapped_kind() == Some(crate::cardwrite::MappedKind::GpuUpload) && !crate::host::on_wine();
        println!("card memory the CPU maps: {:?}; in place possible: {possible}", host.card_mapped_kind());
        let title: Vec<u8> = (0..70_000u32).map(|i| (i * 11 + 1) as u8).collect();
        let (start, len) = (title.as_ptr() as u64, title.len() as u64);
        let object = || crate::bufobj::Object::new(start as usize, len as usize, 0, 0, crate::bufobj::Heap::WcHeap, false, false);
        let holds = |copy: &Shadow, from: u64, len: u64| {
            // SAFETY: live objects of the host's device; the list is waited for.
            unsafe { crate::cardwrite::tests::card_holds(&host.device, &copy.buffer, copy.lead + from, len) }
        };
        let refusals = || {
            let words = HOSTCOPY_INPLACE.words();
            let all: u64 = ["no card memory the CPU maps", "the NVAPI route only", "under Wine", "past the cap", "no room on the card", "refused by the host"]
                .iter()
                .map(|what| tallied(&words, what))
                .sum();
            (all, tallied(&words, "past the cap"), tallied(&words, "made"))
        };
        // A close of `copy` queues one send of its bytes for a submission, and writes nothing in place (nor
        // pushes a job to the bus writer).
        let fed_as_before = |copy: &Arc<Shadow>, what: &str| {
            let _ = owned_sends(0);
            let _ = in_place_taken();
            let _ = bus_jobs();
            owned_upload(copy, Upload::Written);
            assert!(owned_sends_waiting(), "{what}: a submission is told an upload waits");
            let sends = owned_sends(0);
            assert_eq!(sends.len(), 1, "{what}: a close queues a send, as before");
            assert!(Arc::ptr_eq(&sends[0].copy, copy) && sends[0].len == len, "{what}: of this copy's bytes");
            assert_eq!((in_place_taken(), bus_jobs()), ([0; 5], (0, 0, 0, 0)), "{what}: nothing written in place");
        };
        let alive = HOSTCOPY_LIVE.bytes();
        // The cap is reached: what is left under it is counted alive for the time of each making.
        let left = HOSTCOPY_INPLACE_MOST - alive;
        let at_the_cap = |make: &dyn Fn() -> Option<Shadow>| {
            assert!(HOSTCOPY_LIVE.reserve(left, HOSTCOPY_INPLACE_MOST));
            let copy = make();
            HOSTCOPY_LIVE.release(left);
            copy
        };
        // A buffer object's copy.
        let before = refusals();
        let copy = at_the_cap(&|| Shadow::uploaded_copy_asked(object(), true, true));
        let copy = Arc::new(copy.expect("refused in card memory the CPU maps: the buffer object's copy is made as before"));
        let after = refusals();
        assert!(!copy.host_copy_in_place() && copy.inplace.is_none() && copy.uploaded() && copy.data.is_null());
        assert_eq!((after.0, after.2), (before.0 + 1, before.2), "one refusal counted, nothing made: {}", HOSTCOPY_INPLACE.words());
        if possible {
            assert_eq!(after.1, before.1 + 1, "past the cap: {}", HOSTCOPY_INPLACE.words());
        }
        assert_eq!(HOSTCOPY_LIVE.bytes(), alive, "nothing counted alive");
        fed_as_before(&copy, "a buffer object's copy");
        drop(copy);
        assert_eq!(HOSTCOPY_LIVE.bytes(), alive, "its drop gives nothing back: nothing was counted");
        // A taken buffer's copy, by its maker: the test's bytes are a taken buffer for the time of the test.
        assert!(crate::regions::take(start as usize, len as usize));
        let plain = Shadow::owned_copy_asked(start, len, false, false).expect("a taken buffer's copy");
        assert!(plain.taken && plain.inplace.is_none(), "not asked: as before");
        drop(plain);
        let before = refusals();
        let copy = at_the_cap(&|| Shadow::owned_copy_asked(start, len, false, true));
        let copy = Arc::new(copy.expect("refused in card memory the CPU maps: the taken buffer's copy is made as before"));
        let after = refusals();
        assert!(copy.taken && !copy.host_copy_in_place() && copy.inplace.is_none());
        assert_eq!((after.0, after.2), (before.0 + 1, before.2), "one refusal counted, nothing made: {}", HOSTCOPY_INPLACE.words());
        if possible {
            assert_eq!(after.1, before.1 + 1, "past the cap: {}", HOSTCOPY_INPLACE.words());
        }
        assert_eq!(HOSTCOPY_LIVE.bytes(), alive, "nothing counted alive");
        fed_as_before(&copy, "a taken buffer's copy");
        drop(copy);
        // With room under the cap, the same maker makes it mapped where that is possible.
        let before = refusals();
        let copy = Arc::new(Shadow::owned_copy_asked(start, len, false, true).expect("a taken buffer's copy, in place asked"));
        assert_eq!(copy.host_copy_in_place(), possible, "{}", HOSTCOPY_INPLACE.words());
        if possible {
            assert!(copy.taken && copy.readback.is_none() && copy.data.is_null());
            assert_eq!(refusals().2, before.2 + 1, "made: {}", HOSTCOPY_INPLACE.words());
            assert_eq!(HOSTCOPY_LIVE.bytes(), alive + len.next_multiple_of(1 << 16));
            // With the bus writer (as its switch and the card decide, never in diagnostics builds) the close is its job,
            // and the card is read only after the wait a submission makes before its lists.
            let writer = host_copy_writer().is_some();
            let _ = in_place_taken();
            let _ = bus_jobs();
            owned_upload(&copy, Upload::Written);
            assert!(!owned_sends_waiting() && owned_sends(0).is_empty(), "a close in place leaves nothing waiting");
            // The wait a submission makes for the bus writer: before its lists, or, where it
            // waits at its sends (`LEONIDA_BUSWRITE_WAIT_AT_SEND`, `LEONIDA_BUSWRITE_GPU_WAIT`), for its mark.
            if let Some(mark) = crate::buswrite::before_lists() {
                let began = std::time::Instant::now();
                crate::buswrite::HOST_COPIES.wait_for(mark.value);
                println!("waited {:?} for the bus writer's mark {} (at the sends)", began.elapsed(), mark.value);
            }
            if writer {
                assert_eq!((in_place_taken(), bus_jobs()), ([0; 5], (1, len, 0, 0)), "the bus writer's job, landed whole");
            } else {
                assert_eq!((in_place_taken(), bus_jobs()), ([0, 0, 1, len, 0], (0, 0, 0, 0)), "written at the event");
            }
            assert!(holds(&copy, 0, len) == title, "the card did not read the close's bytes");
            println!("a taken buffer's copy by its maker (bus writer: {writer}): mapped, a close written in place, the card read it");
        }
        drop(copy);
        assert!(crate::regions::untake(start as usize));
        assert_eq!(live_bytes_once(alive), alive, "every copy's bytes are given back");
        println!("refused past the cap: a buffer object's copy and a taken buffer's were made and fed as before");
        println!("host copies in card memory the CPU maps: {}", HOSTCOPY_INPLACE.words());
        crate::cardwrite::tests::no_debug_layer_error("host copies refused", &host.device);
    }

    fn test_sends() -> Sends {
        Sends {
            sends: Vec::new(),
            staging: crate::staging::Staging::new("upload memory of a test", crate::bufobj::upload_memory),
        }
    }

    /// A copy in card memory the CPU maps gets title memory's bytes in
    /// place, under the sends' lock, with a store fence; nothing is added
    /// to the sends waiting for a submission; a source that cannot be read
    /// goes in as zeros, as into upload memory.
    #[test]
    fn an_upload_in_place_writes_the_copy_and_queues_no_send() {
        let sends = test_sends();
        let title: Vec<u8> = (0..5000u32).map(|i| (i * 11 + 1) as u8).collect();
        let mut memory = vec![0xAAu8; 65536];
        // SAFETY: the test's own bytes, written by this thread only.
        let card = unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), memory.len()) }.expect("a mapping");
        let before = crate::cardwrite::FENCES.get();
        assert!(in_place(&sends, &card, title.as_ptr() as usize, title.len()));
        assert_eq!(crate::cardwrite::FENCES.get(), before + 1, "the store fence, before the lock is let go");
        assert_eq!(&memory[..5000], &title[..]);
        assert!(memory[5000..].iter().all(|&b| b == 0xAA));
        // (Nothing is queued: `in_place` borrows the sends and cannot add
        // to them. That no submission finds a send is the device test's,
        // `an_upload_in_place_reaches_the_card_and_queues_no_send`.)
        assert!(in_place(&sends, &card, 16, 64), "the null page: zeros, as into upload memory");
        assert_eq!(&memory[..64], &[0; 64]);
        assert_eq!(&memory[64..5000], &title[64..]);
        assert!(!in_place(&sends, &card, title.as_ptr() as usize, 65537), "longer than the copy: nothing written");
        assert_eq!(&memory[..64], &[0; 64]);
        assert!(memory[5000..].iter().all(|&b| b == 0xAA));
        assert_eq!(crate::cardwrite::FENCES.get(), before + 3, "a fence each time, whatever was written");
    }

    /// The first close sends the whole object, the next ones what was
    /// written since, and after an upload that did not go up the whole
    /// object again; memory that is not write-watched always goes up whole.
    #[test]
    fn a_close_sends_what_was_written_since_the_last() {
        let pages = Pages::default();
        let mut since = 0;
        let ask = |now: u64, spans: &[(usize, usize)]| {
            let spans = spans.to_vec();
            move |_: u64| Some((now, spans))
        };
        assert_eq!(pages.closing(&mut since, 65536, ask(7, &[])), Closing::Whole, "nothing to compare with");
        assert_eq!(since, 7);
        assert_eq!(pages.closing(&mut since, 65536, ask(8, &[])), Closing::Nothing);
        let two = [(0, 4096), (8192, 12288)];
        assert_eq!(pages.closing(&mut since, 65536, ask(9, &two)), Closing::Spans(two.to_vec(), 8192));
        assert_eq!(pages.closing(&mut since, 65536, ask(10, &[(0, 49152)])), Closing::Whole, "three quarters of it");
        assert_eq!(since, 10);
        pages.missed.store(true, Ordering::Release);
        let asked = std::cell::Cell::new(1);
        let closing = pages.closing(&mut since, 65536, |from| {
            asked.set(from);
            Some((11, Vec::new()))
        });
        assert_eq!((closing, asked.get(), since), (Closing::Whole, 0, 11), "its pages are not known to be up");
        assert_eq!(pages.closing(&mut since, 65536, ask(12, &[])), Closing::Nothing, "and then they are");
        assert_eq!(pages.closing(&mut since, 65536, |_| None), Closing::Whole);
        assert_eq!(since, NOT_ASKED);
        pages.missed.store(true, Ordering::Release);
        assert_eq!(pages.closing(&mut since, 65536, |_| unreachable!("not asked again")), Closing::Whole);
    }

    /// An object found written whole at four closes in a row goes up whole
    /// unasked, and is asked again at one close in sixteen, from the asking
    /// before: what was written since is still named. One found less written
    /// is asked at every close again.
    #[test]
    fn an_object_filled_at_every_close_is_seldom_asked() {
        let pages = Pages::default();
        let (mut since, mut now) = (0u64, 0u64);
        let asked = std::cell::Cell::new(0u64);
        let mut close = |spans: &[(usize, usize)]| {
            asked.set(0);
            now += 1;
            let closing = pages.closing(&mut since, 65536, |from| {
                asked.set(from.max(1));
                Some((now, spans.to_vec()))
            });
            (closing, asked.get())
        };
        assert_eq!(close(&[]), (Closing::Whole, 1), "the first close");
        for n in 1..=4 {
            assert_eq!(close(&[(0, 65536)]), (Closing::Whole, n), "asked from the close before");
        }
        for _ in 5..=16 {
            assert_eq!(close(&[(0, 65536)]), (Closing::Whole, 0), "not asked");
        }
        // Then asked again, from the fifth close's asking.
        assert_eq!(close(&[(0, 4096)]), (Closing::Spans(vec![(0, 4096)], 4096), 5));
        for n in 18..=22 {
            assert_eq!(close(&[]), (Closing::Nothing, n), "asked at every close again");
        }
    }

    /// Spans written in place take title memory's bytes where they lie and
    /// leave the rest of the copy, with one store fence for them all.
    #[test]
    fn spans_in_place_leave_the_rest() {
        let sends = test_sends();
        let title: Vec<u8> = (0..20_000u32).map(|i| (i * 7 + 3) as u8).collect();
        let mut memory = vec![0xAAu8; 20_000];
        // SAFETY: the test's own bytes, written by this thread only.
        let card = unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), memory.len()) }.expect("a mapping");
        let before = crate::cardwrite::FENCES.get();
        assert!(spans_in_place(&sends, &card, title.as_ptr() as usize, &[(0, 100), (4096, 8192), (19_999, 20_000)]));
        assert_eq!(crate::cardwrite::FENCES.get(), before + 1);
        for (i, &b) in memory.iter().enumerate() {
            let sent = i < 100 || (4096..8192).contains(&i) || i == 19_999;
            assert_eq!(b, if sent { title[i] } else { 0xAA }, "byte {i}");
        }
        assert!(!spans_in_place(&sends, &card, title.as_ptr() as usize, &[(0, 1), (20_000, 20_001)]), "past the copy");
    }

    /// A test's copy for the bus writer: the test's own memory behind a
    /// mapping, written as a copy's is ([`put_title`]).
    struct TestCopy(crate::cardwrite::CardBytes);

    impl crate::buswrite::Dest for TestCopy {
        fn put(&self, at: usize, src: usize, len: usize) -> bool {
            put_title(&self.0, at, src, len)
        }
    }

    fn test_copy(len: usize) -> (Arc<TestCopy>, &'static [u8]) {
        let memory: &'static mut [u8] = Box::leak(vec![0xAAu8; len].into_boxed_slice());
        // SAFETY: the test's own bytes, alive for the run, written through
        // the mapping alone.
        let card = unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), len) }.expect("a mapping");
        (Arc::new(TestCopy(card)), memory)
    }

    /// With a bus writer, a copy's upload in place is a job: written by the
    /// writer's thread (no store fence on this one), title memory read when
    /// the writer gets to it, and on the copy once the writer got there.
    #[test]
    fn an_upload_in_place_goes_to_the_bus_writer_when_there_is_one() {
        let sends = test_sends();
        let writer: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(1 << 20)));
        let title: Vec<u8> = (0..5000u32).map(|i| (i * 7 + 3) as u8).collect();
        let (copy, memory) = test_copy(65536);
        let before = crate::cardwrite::FENCES.get();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), &copy, &copy.0, title.as_ptr() as usize, title.len()), Up::Pushed);
        assert_eq!(writer.pushed(), 1, "pushed");
        writer.wait_for(1);
        assert_eq!(crate::cardwrite::FENCES.get(), before, "nothing written, nor fenced, on this thread");
        assert_eq!(&memory[..5000], &title[..]);
        assert!(memory[5000..].iter().all(|&b| b == 0xAA));
    }

    /// Where the writer refuses (its limit), and with no writer, the bytes
    /// are written here, as before: fenced on this thread.
    #[test]
    fn an_upload_the_bus_writer_refuses_is_written_here() {
        let sends = test_sends();
        let full: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(0)));
        let title: Vec<u8> = (0..3000u32).map(|i| (i * 5 + 1) as u8).collect();
        let (copy, memory) = test_copy(4096);
        let before = crate::cardwrite::FENCES.get();
        assert_eq!(in_place_or_pushed(&sends, Some(full), &copy, &copy.0, title.as_ptr() as usize, title.len()), Up::Here);
        assert_eq!((full.pushed(), full.taken().refused), (0, 1), "refused");
        assert_eq!(crate::cardwrite::FENCES.get(), before + 1, "written and fenced here");
        assert_eq!(&memory[..3000], &title[..]);
        let (other, written) = test_copy(4096);
        assert_eq!(in_place_or_pushed(&sends, None, &other, &other.0, title.as_ptr() as usize, title.len()), Up::Here);
        assert_eq!(crate::cardwrite::FENCES.get(), before + 2, "no writer: here");
        assert_eq!(&written[..3000], &title[..]);
    }

    /// A test's copy whose job reads the title's bytes, then waits for the
    /// test before it writes them: a writer preempted between its read and
    /// its stores.
    struct HeldCopy {
        card: crate::cardwrite::CardBytes,
        read: (Mutex<bool>, std::sync::Condvar),
        go: (Mutex<bool>, std::sync::Condvar),
    }

    impl crate::buswrite::Dest for HeldCopy {
        fn put(&self, at: usize, src: usize, len: usize) -> bool {
            let mut bytes = vec![0u8; len];
            // SAFETY: the test's own source, alive for the run.
            bytes.copy_from_slice(unsafe { std::slice::from_raw_parts(src as *const u8, len) });
            *self.read.0.lock().unwrap() = true;
            self.read.1.notify_all();
            let mut go = self.go.0.lock().unwrap();
            while !*go {
                go = self.go.1.wait(go).unwrap();
            }
            drop(go);
            self.card.write(at, &bytes)
        }
    }

    impl HeldCopy {
        /// A held copy of `len` bytes of zeros, and its memory, alive for the
        /// run.
        fn leaked(len: usize) -> (&'static Arc<HeldCopy>, &'static [u8]) {
            let memory: &'static mut [u8] = Box::leak(vec![0u8; len].into_boxed_slice());
            // SAFETY: the test's own bytes, alive for the run, written through the mapping alone.
            let card = unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), len) }.expect("a mapping");
            let copy = Box::leak(Box::new(Arc::new(HeldCopy {
                card,
                read: (Mutex::new(false), std::sync::Condvar::new()),
                go: (Mutex::new(false), std::sync::Condvar::new()),
            })));
            (copy, memory)
        }

        /// Back once a job read its bytes.
        fn wait_read(&self) {
            let mut read = self.read.0.lock().unwrap();
            while !*read {
                read = self.read.1.wait(read).unwrap();
            }
        }

        /// The jobs held between their read and their stores go on.
        fn go(&self) {
            *self.go.0.lock().unwrap() = true;
            self.go.1.notify_all();
        }
    }

    /// Back once `writer` refused a push and a wait was asked of it, with
    /// the pushes it refused: the upload a test spawned got past its push
    /// and waits for the job held, which may be let go now. Let go earlier
    /// (that thread started late, on a loaded machine), the job would land
    /// with nothing waiting behind it and the push would be taken. The
    /// counts are summed, as `taken` sets them back to zero; a test that
    /// counts refusals later (the spans one) adds what is returned here.
    fn refused_and_waiting(writer: &crate::buswrite::Writer) -> u64 {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let (mut refused, mut asked) = (0, 0);
        loop {
            let c = writer.taken();
            (refused, asked) = (refused + c.refused, asked + c.asked);
            if refused > 0 && asked > 0 {
                return refused;
            }
            let late = std::time::Instant::now() >= deadline;
            assert!(
                !late,
                "after 5 s, refused {refused} and waits asked {asked} (both wanted): {}",
                writer.state()
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// A push the writer refuses is written here only once the writer got
    /// past every job pushed before it: an older job of the same copy, read
    /// before the title wrote the copy again, never lands over the newer
    /// bytes.
    #[test]
    fn a_refused_upload_is_written_here_only_after_the_writer_got_past_the_older_ones() {
        let writer: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(16)));
        let memory: &'static mut [u8] = Box::leak(vec![0u8; 16].into_boxed_slice());
        // SAFETY: the test's own bytes, alive for the run, written through the mapping alone.
        let card = unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), 16) }.expect("a mapping");
        let copy: &'static Arc<HeldCopy> = Box::leak(Box::new(Arc::new(HeldCopy {
            card,
            read: (Mutex::new(false), std::sync::Condvar::new()),
            go: (Mutex::new(false), std::sync::Condvar::new()),
        })));
        let title: &'static mut [u8] = Box::leak(vec![1u8; 16].into_boxed_slice());
        let src = title.as_ptr() as usize;
        let sends = test_sends();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16), Up::Pushed);
        let mut read = copy.read.0.lock().unwrap();
        while !*read {
            read = copy.read.1.wait(read).unwrap();
        }
        drop(read);
        // The title writes the copy again and closes it; the writer is full.
        // SAFETY: the writer read its job's bytes already and reads no more.
        unsafe { std::ptr::write_bytes(title.as_ptr() as *mut u8, 2, 16) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let sends = test_sends();
            tx.send(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16)).unwrap();
        });
        assert_eq!(refused_and_waiting(writer), 1, "refused once");
        assert!(rx.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "refused, it waits for the older job first");
        *copy.go.0.lock().unwrap() = true;
        copy.go.1.notify_all();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).expect("written once the writer got past it"), Up::Here);
        assert!(memory.iter().all(|&b| b == 2), "the newer bytes last: {memory:?}");
    }

    /// A submission's own upload (an object its lists used under an open
    /// write lock) is written on the submitting thread, not pushed, once the
    /// writer got past an older job of the same copy (held here between its
    /// read and its stores).
    #[test]
    fn an_upload_at_a_submission_is_written_here_after_the_writer() {
        let writer: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(1 << 20)));
        let memory: &'static mut [u8] = Box::leak(vec![0u8; 16].into_boxed_slice());
        // SAFETY: the test's own bytes, alive for the run, written through the mapping alone.
        let card = unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), 16) }.expect("a mapping");
        let copy: &'static Arc<HeldCopy> = Box::leak(Box::new(Arc::new(HeldCopy {
            card,
            read: (Mutex::new(false), std::sync::Condvar::new()),
            go: (Mutex::new(false), std::sync::Condvar::new()),
        })));
        let title: &'static mut [u8] = Box::leak(vec![1u8; 16].into_boxed_slice());
        let src = title.as_ptr() as usize;
        let sends = test_sends();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16), Up::Pushed, "a close: pushed");
        let mut read = copy.read.0.lock().unwrap();
        while !*read {
            read = copy.read.1.wait(read).unwrap();
        }
        drop(read);
        // SAFETY: the writer read its job's bytes already and reads no more.
        unsafe { std::ptr::write_bytes(title.as_ptr() as *mut u8, 2, 16) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let sends = test_sends();
            tx.send(at_submission(|| in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16))).unwrap();
        });
        assert!(rx.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "it waits for the older job first");
        *copy.go.0.lock().unwrap() = true;
        copy.go.1.notify_all();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).expect("written"), Up::Here);
        assert_eq!(writer.pushed(), 1, "the submission's upload was not pushed");
        writer.wait_for_pushed();
        assert!(memory.iter().all(|&b| b == 2), "the newer bytes last, the older job landed: {memory:?}");
        assert!(!AT_SUBMISSION.get(), "the mark is this thread's and was never set here");
    }

    /// The mark of a submission's own uploads lasts for the call alone, and
    /// nests.
    #[test]
    fn the_submission_mark_lasts_for_the_call_alone() {
        assert!(!AT_SUBMISSION.get());
        at_submission(|| {
            assert!(AT_SUBMISSION.get());
            at_submission(|| assert!(AT_SUBMISSION.get()));
            assert!(AT_SUBMISSION.get(), "still set after a nested call");
        });
        assert!(!AT_SUBMISSION.get());
    }

    /// The submission's own uploads wait for the host copies' writer, the one
    /// their closes push to, before they take anything.
    #[test]
    fn a_submissions_own_upload_waits_for_the_host_copies_writer() {
        let source = include_str!("shadow.rs").replace("\r\n", "\n");
        let from = source.find("\npub(crate) fn at_submission<R>(").expect("the function");
        let body = &source[from..from + source[from..].find("\n}\n").expect("its end")];
        assert!(body.contains("at_submission_after(host_copy_writer(), f)"), "{body}");
    }

    /// A submission's own upload waits for the writer before it takes
    /// anything ([`OWNED_SENDS`] among them): it begins only once the jobs
    /// pushed before have landed, so the title's closes do not stand behind
    /// the writer's backlog on that lock.
    #[test]
    fn a_submissions_own_upload_begins_once_the_writer_got_past_what_was_pushed() {
        let writer: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(1 << 20)));
        let (copy, _) = HeldCopy::leaked(16);
        let title: &'static [u8] = Box::leak(vec![1u8; 16].into_boxed_slice());
        let src = title.as_ptr() as usize;
        let sends = test_sends();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16), Up::Pushed, "a close: pushed");
        drop(sends);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(at_submission_after(Some(writer), || writer.done())).unwrap());
        assert!(rx.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "not begun: the writer holds a job");
        copy.go();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).expect("begun"), 1, "begun once the job landed");
    }

    /// An upload longer than its copy's mapping is neither pushed nor
    /// written, with a writer as without one.
    #[test]
    fn an_upload_too_long_for_its_copy_is_neither_pushed_nor_written() {
        let sends = test_sends();
        let writer: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(1 << 20)));
        let title = vec![7u8; 4097];
        let (copy, memory) = test_copy(4096);
        assert_eq!(in_place_or_pushed(&sends, Some(writer), &copy, &copy.0, title.as_ptr() as usize, title.len()), Up::Outside);
        assert_eq!(writer.pushed(), 0, "not pushed");
        assert!(memory.iter().all(|&b| b == 0xAA), "nothing written");
    }

    /// A job for a copy writes title memory as an upload in place does: the
    /// bytes at the offset, zeros for a source that cannot be read, nothing
    /// for bytes past the mapping.
    #[test]
    fn a_bus_writer_job_writes_a_copy_as_an_upload_in_place_does() {
        let title: Vec<u8> = (0..100u32).map(|i| (i + 1) as u8).collect();
        let (copy, memory) = test_copy(256);
        assert!(put_title(&copy.0, 8, title.as_ptr() as usize, 100));
        assert_eq!(&memory[8..108], &title[..]);
        assert!(memory[..8].iter().chain(&memory[108..]).all(|&b| b == 0xAA));
        assert!(put_title(&copy.0, 0, 16, 4), "the null page: zeros");
        assert_eq!(&memory[..4], &[0; 4]);
        assert!(!put_title(&copy.0, 200, title.as_ptr() as usize, 100), "past the mapping: nothing");
        assert!(memory[200..].iter().all(|&b| b == 0xAA));
    }

    /// Host copies go to the bus writer as its switch decides: the host's
    /// decision once made (on a PC with a card, some of the lib's tests make
    /// the host), before it as on a card not known (off unless the variable
    /// turns it on), never in diagnostics builds; the two places that write
    /// a copy's upload in place go through the choice. The writer is read
    /// against one snapshot of the decision, the same before and after the
    /// ask: a host made meanwhile by another test cannot fall between them.
    /// (Run with the variable unset, with `LEONIDA_HOSTCOPY_INPLACE_ASYNC=0`
    /// and with `=1`: the writer follows it.)
    #[test]
    fn host_copies_go_to_the_bus_writer_as_its_switch_and_the_card_decide() {
        let (writer, decided) = loop {
            let decided = crate::perf_flags::hostcopy_inplace_async_decided();
            let writer = host_copy_writer().is_some();
            if crate::perf_flags::hostcopy_inplace_async_decided() == decided {
                break (writer, decided);
            }
        };
        let raw = std::env::var_os("LEONIDA_HOSTCOPY_INPLACE_ASYNC");
        let on = decided.unwrap_or_else(|| crate::perf_flags::writer_choice(raw.as_deref(), || None).on);
        assert_eq!(writer, on && !cfg!(feature = "diagnostics"), "as decided ({decided:?}), never in diagnostics builds");
        let source = include_str!("shadow.rs").replace("\r\n", "\n");
        let from = source.find("\nfn upload_in_place(").expect("the function");
        let body = &source[from..from + source[from..].find("\n}\n").expect("its end")];
        assert_eq!(body.matches("in_place_or_pushed(&sends, host_copy_writer(), shadow, card, src, len)").count(), 2, "{body}");
        assert!(!body.contains("in_place(&sends"), "no write that skips the choice:\n{body}");
        let from = source.find("\nfn host_copy_writer(").expect("the choice");
        let body = &source[from..from + source[from..].find("\n}\n").expect("its end")];
        assert!(body.contains("host_copy_writer_if(crate::perf_flags::hostcopy_inplace_async)"), "the switch decides:\n{body}");
    }

    /// The switch decides: turned off, no bus writer; on, the host copies'
    /// writer, but in diagnostics builds, which never ask the switch (so
    /// their log does not say the writer is on).
    #[test]
    fn the_switch_turned_off_gives_no_bus_writer_and_diagnostics_builds_never_ask_it() {
        assert!(host_copy_writer_if(|| false).is_none(), "turned off: no writer");
        let asked = std::cell::Cell::new(false);
        let writer = host_copy_writer_if(|| {
            asked.set(true);
            true
        });
        if cfg!(feature = "diagnostics") {
            assert!(writer.is_none(), "diagnostics builds: no writer");
            assert!(!asked.get(), "diagnostics builds: the switch is not asked");
        } else {
            assert!(writer.is_some_and(|w| std::ptr::eq(w, &crate::buswrite::HOST_COPIES)), "on: the host copies' writer");
        }
    }

    /// With a bus writer, a close's written spans are a job each: on the
    /// copy where they lie once the writer got there, nothing written or
    /// fenced on this thread, the rest of the copy left alone.
    #[test]
    fn spans_go_to_the_bus_writer_when_there_is_one() {
        let sends = test_sends();
        let writer: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(1 << 20)));
        let title: Vec<u8> = (0..20_000u32).map(|i| (i * 5 + 1) as u8).collect();
        let (copy, memory) = test_copy(20_000);
        let before = crate::cardwrite::FENCES.get();
        let spans = [(0, 100), (4096, 8192)];
        assert_eq!(spans_in_place_or_pushed(&sends, Some(writer), &copy, &copy.0, title.as_ptr() as usize, &spans), Up::Pushed);
        assert_eq!(writer.pushed(), 2, "a job each");
        writer.wait_for(2);
        assert_eq!(crate::cardwrite::FENCES.get(), before, "nothing written or fenced here");
        for (i, &b) in memory.iter().enumerate() {
            let sent = i < 100 || (4096..8192).contains(&i);
            assert_eq!(b, if sent { title[i] } else { 0xAA }, "byte {i}");
        }
    }

    /// From the span the writer refuses on, the spans are written here, only
    /// once the writer got past the ones pushed (here held between their
    /// read and their stores): all land, the pushed ones first.
    #[test]
    fn spans_the_bus_writer_refuses_are_written_here_after_it() {
        let writer: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(100)));
        let memory: &'static mut [u8] = Box::leak(vec![0xAAu8; 20_000].into_boxed_slice());
        // SAFETY: the test's own bytes, alive for the run, written through the mapping alone.
        let card = unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), 20_000) }.expect("a mapping");
        let copy: &'static Arc<HeldCopy> = Box::leak(Box::new(Arc::new(HeldCopy {
            card,
            read: (Mutex::new(false), std::sync::Condvar::new()),
            go: (Mutex::new(false), std::sync::Condvar::new()),
        })));
        let title: &'static [u8] = Box::leak((0..20_000u32).map(|i| (i * 3 + 7) as u8).collect::<Vec<u8>>().into_boxed_slice());
        let src = title.as_ptr() as usize;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let sends = test_sends();
            let spans = [(0, 100), (4096, 8192), (10_000, 10_010)];
            tx.send(spans_in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, &spans)).unwrap();
        });
        let refused = refused_and_waiting(writer);
        assert!(rx.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "refused, it waits for the pushed span first");
        assert_eq!(writer.pushed(), 1, "the first span only");
        *copy.go.0.lock().unwrap() = true;
        copy.go.1.notify_all();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).expect("written once the writer got past it"), Up::Here);
        assert_eq!(refused + writer.taken().refused, 1, "refused once");
        for (i, &b) in memory.iter().enumerate() {
            let sent = i < 100 || (4096..8192).contains(&i) || (10_000..10_010).contains(&i);
            assert_eq!(b, if sent { title[i] } else { 0xAA }, "byte {i}");
        }
    }

    /// Spans of which one ends past the copy's mapping are not pushed: what
    /// lies inside it is written here, only once the writer got past an
    /// older job of the same copy (held between its read and its stores),
    /// so that job never lands over the newer bytes.
    #[test]
    fn spans_past_the_mapping_are_written_here_after_the_writer() {
        let writer: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(1 << 20)));
        let (copy, memory) = HeldCopy::leaked(16);
        let title: &'static mut [u8] = Box::leak(vec![1u8; 32].into_boxed_slice());
        let src = title.as_ptr() as usize;
        let sends = test_sends();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16), Up::Pushed, "a close: pushed");
        copy.wait_read();
        // SAFETY: the writer read its job's bytes already and reads no more.
        unsafe { std::ptr::write_bytes(title.as_ptr() as *mut u8, 2, 32) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let sends = test_sends();
            tx.send(spans_in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, &[(0, 8), (8, 32)])).unwrap();
        });
        assert!(rx.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "it waits for the older job first");
        copy.go();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).expect("written"), Up::Outside);
        assert_eq!(writer.pushed(), 1, "no span pushed");
        writer.wait_for_pushed();
        assert_eq!(memory[..8], [2; 8], "the newer bytes last inside the mapping, the older job landed");
    }

    /// A submission's own written spans are not pushed either: written here,
    /// once the writer got past an older job of the same copy (held between
    /// its read and its stores).
    #[test]
    fn spans_at_a_submission_are_written_here_after_the_writer() {
        let writer: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(1 << 20)));
        let (copy, memory) = HeldCopy::leaked(16);
        let title: &'static mut [u8] = Box::leak(vec![1u8; 16].into_boxed_slice());
        let src = title.as_ptr() as usize;
        let sends = test_sends();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16), Up::Pushed, "a close: pushed");
        copy.wait_read();
        // SAFETY: the writer read its job's bytes already and reads no more.
        unsafe { std::ptr::write_bytes(title.as_ptr() as *mut u8, 2, 16) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let sends = test_sends();
            tx.send(at_submission(|| spans_in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, &[(0, 4), (8, 16)])))
                .unwrap();
        });
        assert!(rx.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "it waits for the older job first");
        copy.go();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).expect("written"), Up::Here);
        assert_eq!(writer.pushed(), 1, "the submission's spans were not pushed");
        writer.wait_for_pushed();
        assert_eq!(memory[..4], [2; 4], "a span, the newer bytes last, the older job landed");
        assert_eq!(memory[4..8], [1; 4], "between the spans, the older job's bytes");
        assert_eq!(memory[8..], [2; 8], "the other span, the newer bytes last");
    }

    /// A writer whose submissions wait for it where their lists are sent
    /// (`LEONIDA_BUSWRITE_WAIT_AT_SEND`), for a test's whole run.
    fn a_writer_waited_at_the_sends(most: usize) -> &'static crate::buswrite::Writer {
        let writer: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(most)));
        writer.wait_at_send();
        writer
    }

    /// Where submissions wait for the writer at their sends, a submission's
    /// own upload is pushed behind an older job of the same copy (held
    /// between its read and its stores) and nothing is waited for here; both
    /// land in the order pushed, the newer bytes last.
    #[test]
    fn waiting_at_the_sends_a_submissions_own_upload_is_pushed_and_nothing_is_waited() {
        let writer = a_writer_waited_at_the_sends(1 << 20);
        let (copy, memory) = HeldCopy::leaked(16);
        let title: &'static mut [u8] = Box::leak(vec![1u8; 16].into_boxed_slice());
        let src = title.as_ptr() as usize;
        let sends = test_sends();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16), Up::Pushed, "a close: pushed");
        drop(sends);
        copy.wait_read();
        // SAFETY: the writer read its job's bytes already; the next job reads them once let go.
        unsafe { std::ptr::write_bytes(title.as_ptr() as *mut u8, 2, 16) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let sends = test_sends();
            tx.send(at_submission(|| in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16))).unwrap();
        });
        let up = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("back while the writer is held: nothing waited");
        assert_eq!((up, writer.pushed()), (Up::Pushed, 2), "the submission's upload was pushed");
        copy.go();
        writer.wait_for(2);
        assert!(memory.iter().all(|&b| b == 2), "the newer bytes last: {memory:?}");
    }

    /// Likewise a submission's own written spans: a job each, nothing waited
    /// for here.
    #[test]
    fn waiting_at_the_sends_a_submissions_own_spans_are_pushed() {
        let writer = a_writer_waited_at_the_sends(1 << 20);
        let (copy, memory) = HeldCopy::leaked(16);
        let title: &'static mut [u8] = Box::leak(vec![1u8; 16].into_boxed_slice());
        let src = title.as_ptr() as usize;
        let sends = test_sends();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16), Up::Pushed, "a close: pushed");
        drop(sends);
        copy.wait_read();
        // SAFETY: the writer read its job's bytes already; the next jobs read them once let go.
        unsafe { std::ptr::write_bytes(title.as_ptr() as *mut u8, 2, 16) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let sends = test_sends();
            tx.send(at_submission(|| spans_in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, &[(0, 4), (8, 16)])))
                .unwrap();
        });
        let up = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("back while the writer is held: nothing waited");
        assert_eq!((up, writer.pushed()), (Up::Pushed, 3), "a job each span");
        copy.go();
        writer.wait_for(3);
        assert_eq!((&memory[..4], &memory[4..8], &memory[8..]), (&[2u8; 4][..], &[1u8; 4][..], &[2u8; 8][..]));
    }

    /// Where submissions wait at their sends, a submission's own uploads do
    /// not wait for the writer's backlog before they begin.
    #[test]
    fn waiting_at_the_sends_a_submissions_own_upload_begins_at_once() {
        let writer = a_writer_waited_at_the_sends(1 << 20);
        let (copy, _) = HeldCopy::leaked(16);
        let title: &'static [u8] = Box::leak(vec![1u8; 16].into_boxed_slice());
        let sends = test_sends();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, title.as_ptr() as usize, 16), Up::Pushed);
        drop(sends);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(at_submission_after(Some(writer), || writer.done())).unwrap());
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).expect("begun while the writer is held"), 0);
        copy.go();
        writer.wait_for(1);
    }

    /// A fence that takes every signal (the queues waiting on it are not
    /// the tests' concern here).
    struct AnyFence;

    impl crate::buswrite::Signaller for AnyFence {
        fn signal(&self, _: u64) -> Result<(), String> {
            Ok(())
        }

        fn gone(&self, _: &str) {}
    }

    /// With GPU waits for the writer (`LEONIDA_BUSWRITE_GPU_WAIT`) a
    /// submission's own upload is pushed too, and nothing is waited for
    /// here: the queues wait for the writer's fence.
    #[test]
    fn with_gpu_waits_a_submissions_own_upload_is_pushed_and_nothing_is_waited() {
        let writer: &'static crate::buswrite::Writer = Box::leak(Box::new(crate::buswrite::Writer::new(1 << 20)));
        assert!(writer.gpu_fence(Box::new(AnyFence), crate::buswrite::WATCH));
        let (copy, memory) = HeldCopy::leaked(16);
        let title: &'static mut [u8] = Box::leak(vec![1u8; 16].into_boxed_slice());
        let src = title.as_ptr() as usize;
        let sends = test_sends();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16), Up::Pushed, "a close: pushed");
        drop(sends);
        copy.wait_read();
        // SAFETY: the writer read its job's bytes already; the next job reads them once let go.
        unsafe { std::ptr::write_bytes(title.as_ptr() as *mut u8, 2, 16) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let sends = test_sends();
            tx.send(at_submission(|| in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16))).unwrap();
        });
        let up = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("back while the writer is held: nothing waited");
        assert_eq!((up, writer.pushed()), (Up::Pushed, 2));
        copy.go();
        writer.wait_for(2);
        assert!(memory.iter().all(|&b| b == 2), "the newer bytes last: {memory:?}");
    }

    /// Guard: a push the writer refuses is still written here once the
    /// writer got past the older jobs, where submissions wait at their sends
    /// too (a write on this thread follows, so the wait stays on the CPU).
    #[test]
    fn waiting_at_the_sends_a_refused_upload_still_waits_here() {
        let writer = a_writer_waited_at_the_sends(16);
        let (copy, memory) = HeldCopy::leaked(16);
        let title: &'static mut [u8] = Box::leak(vec![1u8; 16].into_boxed_slice());
        let src = title.as_ptr() as usize;
        let sends = test_sends();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16), Up::Pushed);
        drop(sends);
        copy.wait_read();
        // SAFETY: the writer read its job's bytes already and reads no more.
        unsafe { std::ptr::write_bytes(title.as_ptr() as *mut u8, 2, 16) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let sends = test_sends();
            tx.send(at_submission(|| in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16))).unwrap();
        });
        assert_eq!(refused_and_waiting(writer), 1, "refused once");
        assert!(rx.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "refused, it waits for the older job first");
        copy.go();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).expect("written"), Up::Here);
        assert!(memory.iter().all(|&b| b == 2), "the newer bytes last: {memory:?}");
    }

    /// Guard: spans past the mapping are written here after the writer, where
    /// submissions wait at their sends too.
    #[test]
    fn waiting_at_the_sends_spans_past_the_mapping_still_wait_here() {
        let writer = a_writer_waited_at_the_sends(1 << 20);
        let (copy, memory) = HeldCopy::leaked(16);
        let title: &'static mut [u8] = Box::leak(vec![1u8; 32].into_boxed_slice());
        let src = title.as_ptr() as usize;
        let sends = test_sends();
        assert_eq!(in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, 16), Up::Pushed);
        drop(sends);
        copy.wait_read();
        // SAFETY: the writer read its job's bytes already and reads no more.
        unsafe { std::ptr::write_bytes(title.as_ptr() as *mut u8, 2, 32) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let sends = test_sends();
            tx.send(at_submission(|| spans_in_place_or_pushed(&sends, Some(writer), copy, &copy.card, src, &[(0, 8), (8, 32)]))).unwrap();
        });
        assert!(rx.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "it waits for the older job first");
        copy.go();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).expect("written"), Up::Outside);
        assert_eq!(writer.pushed(), 1, "no span pushed");
        assert_eq!(memory[..8], [2; 8]);
    }

    /// The written spans of a copy in place go through the choice of the bus
    /// writer, as whole uploads do.
    #[test]
    fn spans_in_place_go_through_the_bus_writer_choice() {
        let source = include_str!("shadow.rs").replace("\r\n", "\n");
        let from = source.find("\nfn spans_up(").expect("the function");
        let body = &source[from..from + source[from..].find("\n}\n").expect("its end")];
        assert!(body.contains("spans_in_place_or_pushed(&sends, host_copy_writer(), shadow, card, start, spans)"), "{body}");
        assert!(!body.contains("spans_in_place(&sends"), "no write that skips the choice:\n{body}");
    }

    /// A host copy written in place (a taken buffer's, a buffer object's:
    /// the bus writer writes it after the title's event) is never a copy in
    /// the card's own memory (`Shadow::carded`), the only kind the relay's
    /// fetch and the card's compares read: a copy's card side is made and
    /// set in `mirrored` alone, the maker of title buffers' copies, which
    /// writes nothing in place (`crate::buswrite::before_lists`).
    #[test]
    fn host_copies_in_place_are_never_copies_in_the_cards_memory() {
        let source = include_str!("shadow.rs").replace("\r\n", "\n");
        // (Split, so that these lines do not count themselves.)
        let (made, set) = (concat!("Card", " {"), concat!(".card", " = "));
        assert_eq!((source.matches(made).count(), source.matches(set).count()), (2, 1), "the struct, one card side made, one set");
        let from = source.find("\nfn mirrored(").expect("the maker of title buffers' copies");
        let body = &source[from..from + source[from..].find("\n}\n").expect("its end")];
        assert_eq!((body.matches(made).count(), body.matches(set).count()), (1, 1), "made and set there:\n{body}");
        assert!(!body.contains("inplace"), "a title buffer's copy is never written in place:\n{body}");
    }

    /// The first upload of a copy written in place cuts no upload memory
    /// and wants none made; another copy's is cut as before (here: wanted,
    /// the test's upload memory has none).
    #[test]
    fn a_first_upload_in_place_cuts_no_upload_memory() {
        let mut sends = test_sends();
        assert!(matches!(first_piece(&mut sends, true, 5000, &mut None), Ok(None)));
        assert!(matches!(first_piece(&mut sends, true, 64 << 20, &mut None), Ok(None)), "whatever its size");
        assert!(first_piece(&mut sends, false, 5000, &mut None).is_err(), "upload memory is wanted for any other copy");
    }

    /// A take of a lock that finds it held is timed (how many, how long, the
    /// longest, and apart those made at a copy's first use); a take that
    /// finds it free counts nothing.
    #[test]
    fn a_take_that_finds_the_lock_held_is_timed() {
        static LOCK: Mutex<()> = Mutex::new(());
        let waits: &'static [AtomicU64; 5] = Box::leak(Box::new([const { AtomicU64::new(0) }; 5]));
        drop(lock_timed(&LOCK, waits, true));
        assert_eq!(waits.each_ref().map(|c| c.load(Ordering::Relaxed)), [0; 5], "found free: nothing counted");
        // The first use's wait the longer, so that the longest is neither the
        // last wait nor their sum.
        for (hold, first_use) in [(std::time::Duration::from_millis(80), true), (std::time::Duration::from_millis(20), false)] {
            let held = LOCK.lock().unwrap();
            let (go, gone) = std::sync::mpsc::channel();
            let taker = std::thread::spawn(move || {
                go.send(()).unwrap();
                drop(lock_timed(&LOCK, waits, first_use));
            });
            gone.recv().unwrap();
            std::thread::sleep(hold);
            drop(held);
            taker.join().unwrap();
        }
        let [n, ns, longest, first, first_ns] = waits.each_ref().map(|c| c.load(Ordering::Relaxed));
        assert_eq!((n, first), (2, 1), "two takes waited, one at a first use");
        assert_eq!(longest, first_ns, "the longest is the first use's: {waits:?}");
        assert!(first_ns < ns, "the total holds both: {waits:?}");
        assert!(first_ns >= 40_000_000, "the first use waited most of its 80 ms: {first_ns}");
    }

    /// Every take of the copies' lock outside the tests is timed, and the one
    /// at a copy's first use, under the buffer table's write lock, says so.
    #[test]
    fn every_take_of_the_copies_lock_is_timed() {
        let source = include_str!("shadow.rs").replace("\r\n", "\n");
        let code = &source[..source.find("\n#[cfg(test)]\nmod tests {").expect("the tests")];
        assert_eq!(code.matches("OWNED_SENDS.lock()").count(), 0, "no take that is not timed");
        assert_eq!(code.matches("owned_sends_lock(true)").count(), 1, "one first use");
        let from = code.find("\nfn first_sends(").expect("the function");
        let body = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        assert!(body.contains("let mut sends = owned_sends_lock(true);"), "{body}");
    }

    /// A first upload tells submissions that one waits also when it is
    /// written in place: the submission that finds the copy then takes the
    /// sends' lock before its lists go, and so waits for the copy's first
    /// bytes, as it waits for a queued upload.
    #[test]
    fn a_first_upload_in_place_still_makes_submissions_wait_for_it() {
        let source = include_str!("shadow.rs").replace("\r\n", "\n");
        let from = source.find("\nfn first_sends(").expect("the function");
        let body = &source[from..from + source[from..].find("\n}\n").expect("its end")];
        let locked = body.find("let mut sends = owned_sends_lock(true);").expect("the sends' lock is taken");
        let piece = body
            .find("let piece = first_piece(&mut sends, copy.host_copy_in_place(), sent, made)?;")
            .expect("the piece, or none for a copy written in place");
        // At the function's own depth: under no condition.
        let waiting = body.find("\n    OWNED_WAITING.store(true, Ordering::Release);\n").expect("submissions are told, whatever the copy");
        assert!(locked < piece && piece < waiting, "{body}");
        let between = body[piece..waiting].lines().filter(|l| !l.trim_start().starts_with("//"));
        assert!(!between.into_iter().any(|l| l.contains("return")), "no way out between them:\n{body}");
        assert!(body[waiting..].contains("Ok((sends, Cut { piece, sent }))"), "the lock goes on held:\n{body}");
    }

    /// On a device with GPU_UPLOAD heaps: a buffer object's copy made with
    /// the switch asked, and a taken buffer's, get title memory's bytes in
    /// place at a first use and at a close; the card reads them with no
    /// submission taking an upload; the counts are an upload's; what is
    /// past the object reads zeros.
    #[test]
    #[ignore = "GPU: needs a D3D12 device; run only when no game is running"]
    fn an_upload_in_place_reaches_the_card_and_queues_no_send() {
        let _one = crate::cardwrite::tests::one_device_test();
        let host = host().expect("a D3D12 device");
        match host.adapter_ids() {
            Some((vendor, device)) => println!("host: adapter vendor {vendor:#06x}, device {device:#06x}"),
            None => println!("host: no adapter description"),
        }
        let possible =
            host.card_mapped_kind() == Some(crate::cardwrite::MappedKind::GpuUpload) && !crate::host::on_wine();
        println!("card memory the CPU maps: {:?}; in place possible: {possible}", host.card_mapped_kind());
        let mut title: Vec<u8> = (0..70_000u32).map(|i| (i * 11 + 1) as u8).collect();
        let (start, len, size) = (title.as_ptr() as u64, title.len() as u64, 128u64 << 10);
        let object = || crate::bufobj::Object::new(start as usize, len as usize, 0, 0, crate::bufobj::Heap::WcHeap, false, false);
        let alive = HOSTCOPY_LIVE.bytes();
        // Not asked: as before, whatever the host has.
        let plain = Shadow::uploaded_copy_asked(object(), true, false).expect("a buffer object's copy");
        assert!(!plain.host_copy_in_place() && plain.inplace.is_none());
        assert_eq!(HOSTCOPY_LIVE.bytes(), alive);
        drop(plain);
        let copy = Arc::new(Shadow::uploaded_copy_asked(object(), true, true).expect("a buffer object's copy, in place asked"));
        assert_eq!(copy.host_copy_in_place(), possible, "{}", HOSTCOPY_INPLACE.words());
        if !possible {
            println!("skipped: no card memory the CPU maps here, the copy was made as before and nothing was written in place");
            return;
        }
        assert!(copy.data.is_null() && copy.uploaded());
        assert_eq!(HOSTCOPY_LIVE.bytes(), alive + size);
        // A taken buffer's copy, put together by hand (the maker's own is
        // in `a_host_copy_refused_in_card_memory_the_cpu_maps_is_made_and_fed_as_before`).
        let by_hand = || {
            let (buffer, card, placed) = mapped_host_copy(true, size, MappedCopy::Taken).expect("a taken buffer's copy");
            // SAFETY: a live buffer.
            let gpu = unsafe { buffer.GetGPUVirtualAddress() };
            let mut taken = Shadow::new(buffer, std::ptr::null_mut(), gpu, start, len);
            taken.owned = true;
            taken.taken = true;
            taken.slab = placed;
            taken.inplace = Some(card);
            OWNED_LIVE[0].fetch_add(1, Ordering::Relaxed);
            OWNED_LIVE[1].fetch_add(size, Ordering::Relaxed);
            TAKEN_LIVE[0].fetch_add(1, Ordering::Relaxed);
            TAKEN_LIVE[1].fetch_add(size, Ordering::Relaxed);
            Arc::new(taken)
        };
        let one_heap = |object: &Shadow, taken: &Shadow| match (&object.slab, &taken.slab) {
            (Some(object), Some(taken)) => object.same_heap(taken),
            _ => false,
        };
        let (mut copy, mut taken) = (copy, by_hand());
        // The two kinds, made by two creation calls, alive in one heap of
        // the mapped set at the same time: what the uploads below, and the
        // card's reads, are then made on. Two copies made one after the
        // other share a heap unless the first took a heap's last range: a
        // second pair then does.
        if crate::perf_flags::shadow_slabs() {
            assert!(copy.slab.is_some() && taken.slab.is_some(), "128 KiB: both placed in the mapped set's heaps");
            if !one_heap(&copy, &taken) {
                copy = Arc::new(Shadow::uploaded_copy_asked(object(), true, true).expect("a buffer object's copy, in place asked"));
                taken = by_hand();
            }
            assert!(one_heap(&copy, &taken), "a buffer object's copy and a taken buffer's, alive in one heap");
            println!("a buffer object's copy (placed by the legacy call) and a taken buffer's (placed with no initial layout) are alive in one GPU_UPLOAD heap");
        } else {
            println!("no shared heaps (LEONIDA_SHADOW_SLABS=0): both copies are committed, the two kinds share no heap here");
        }
        assert_eq!(HOSTCOPY_LIVE.bytes(), alive + 2 * size);
        assert!(taken.host_copy_in_place());
        let holds = |copy: &Shadow, from: u64, len: u64| {
            // SAFETY: live objects of the host's device; the list is waited for.
            unsafe { crate::cardwrite::tests::card_holds(&host.device, &copy.buffer, copy.lead + from, len) }
        };
        // With the bus writer (as its switch and the card decide, never in diagnostics
        // builds) the uploads below are its jobs: its thread writes them and
        // runs their fence, and the card is read only after the wait a
        // submission makes before its lists.
        let writer = host_copy_writer().is_some();
        // Here the host's making asked the switch with its card: the writer
        // is as the switch decides on this card (unset: on for a discrete
        // card over 8.5 GiB, so on an RTX 3090).
        let raw = std::env::var_os("LEONIDA_HOSTCOPY_INPLACE_ASYNC");
        let card = crate::cardmem::host_card();
        let chosen = crate::perf_flags::writer_choice(raw.as_deref(), || card);
        println!("bus writer: {writer} ({:?}, card {card:?})", chosen.why);
        assert_eq!(writer, chosen.on && !cfg!(feature = "diagnostics"), "the bus writer as the switch decides on this host's card");
        let _ = in_place_taken();
        let _ = bus_jobs();
        let _ = owned_sends(0);
        // The buffer object's first use, as `lookup` makes it.
        let fences = crate::cardwrite::FENCES.get();
        let counted = crate::bufobj::uploads_counted();
        let (sends, cut) = first_sends(&copy, &mut None).ok().expect("no upload memory is wanted");
        assert!(cut.piece.is_none(), "no upload memory cut");
        assert!(owned_sends_waiting(), "a submission that finds the copy waits for the sends' lock");
        owned_upload_held(sends, cut, &copy, Upload::First);
        // (Also in a diagnostics build, where the bytes are taken beside first.)
        // The count is this thread's: the writer's fence is on its own thread.
        assert_eq!(crate::cardwrite::FENCES.get(), fences + u64::from(!writer), "the store fence ran once, here, or none here with the writer");
        assert!(owned_sends(0).is_empty(), "nothing for a submission to send");
        // The wait a submission makes for the bus writer: before its lists, or, where it
        // waits at its sends (`LEONIDA_BUSWRITE_WAIT_AT_SEND`, `LEONIDA_BUSWRITE_GPU_WAIT`), for its mark.
        if let Some(mark) = crate::buswrite::before_lists() {
            let began = std::time::Instant::now();
            crate::buswrite::HOST_COPIES.wait_for(mark.value);
            println!("waited {:?} for the bus writer's mark {} (at the sends)", began.elapsed(), mark.value);
        }
        assert!(holds(&copy, 0, len) == title, "the card did not read the first use's bytes");
        assert!(holds(&copy, len, size - len).iter().all(|&b| b == 0), "past the object: zeros");
        if writer {
            assert_eq!((in_place_taken(), bus_jobs()), ([0; 5], (1, len, 0, 0)), "the bus writer's job, landed whole");
        } else {
            assert_eq!((in_place_taken(), bus_jobs()), ([1, len, 0, 0, 0], (0, 0, 0, 0)), "written at the event");
        }
        let [first_uses, first_bytes, closes, close_bytes] = counted;
        assert_eq!(
            crate::bufobj::uploads_counted(),
            [first_uses + 1, first_bytes + len, closes, close_bytes],
            "counted as a buffer object's first use, as an upload's"
        );
        // A write lock's close on each, with other bytes in title memory.
        for byte in title.iter_mut() {
            *byte = byte.wrapping_mul(3).wrapping_add(7);
        }
        let closes = OWNED_UPLOADS[Upload::Written as usize * 2].load(Ordering::Relaxed);
        let fences = crate::cardwrite::FENCES.get();
        let counted = crate::bufobj::uploads_counted();
        owned_upload(&copy, Upload::Written);
        owned_upload(&taken, Upload::Written);
        assert_eq!(crate::cardwrite::FENCES.get(), fences + if writer { 0 } else { 2 }, "a store fence a close, here, or none here with the writer");
        let [first_uses, first_bytes, object_closes, close_bytes] = counted;
        assert_eq!(
            crate::bufobj::uploads_counted(),
            [first_uses, first_bytes, object_closes + 1, close_bytes + len],
            "the buffer object's close is counted as a close, the taken buffer's is not a buffer object's"
        );
        assert!(!owned_sends_waiting() && owned_sends(0).is_empty(), "a close in place leaves nothing waiting");
        // The wait a submission makes for the bus writer: before its lists, or, where it
        // waits at its sends (`LEONIDA_BUSWRITE_WAIT_AT_SEND`, `LEONIDA_BUSWRITE_GPU_WAIT`), for its mark.
        if let Some(mark) = crate::buswrite::before_lists() {
            let began = std::time::Instant::now();
            crate::buswrite::HOST_COPIES.wait_for(mark.value);
            println!("waited {:?} for the bus writer's mark {} (at the sends)", began.elapsed(), mark.value);
        }
        assert!(holds(&copy, 0, len) == title, "the card did not read the close's bytes (a buffer object)");
        assert!(holds(&taken, 0, len) == title, "the card did not read the close's bytes (a taken buffer)");
        assert!(holds(&taken, len, size - len).iter().all(|&b| b == 0), "past the taken buffer: zeros");
        if writer {
            assert_eq!((in_place_taken(), bus_jobs()), ([0; 5], (2, 2 * len, 0, 0)), "a job of the bus writer a close, landed whole");
        } else {
            assert_eq!((in_place_taken(), bus_jobs()), ([1, len, 1, len, 0], (0, 0, 0, 0)), "written at the events");
        }
        assert_eq!(OWNED_UPLOADS[Upload::Written as usize * 2].load(Ordering::Relaxed), closes + 1, "counted as a taken buffer's upload");
        drop((copy, taken));
        assert_eq!(live_bytes_once(alive), alive, "both copies' bytes are given back");
        println!("uploads in place (bus writer: {writer}): the card read a first use's and two closes' bytes; nothing was queued for a submission");
        crate::cardwrite::tests::no_debug_layer_error("uploads in place", &host.device);
    }

    /// The count before ` what` in a tally's words (`crate::cardwrite::Tally::words`).
    fn tallied(words: &str, what: &str) -> u64 {
        let at = words.find(&format!(" {what}")).expect("the words name it");
        words[..at].rsplit(|c: char| !c.is_ascii_digit()).next().expect("a count").parse().expect("a number")
    }

    /// The host copies' bus writer's jobs pushed and their bytes, pushes
    /// refused and jobs failed since they were last taken
    /// (`crate::buswrite::HOST_COPIES`). A job's failure is counted before
    /// the wait for it returns.
    fn bus_jobs() -> (u64, u64, u64, u64) {
        let c = crate::buswrite::HOST_COPIES.taken();
        (c.jobs, c.bytes, c.refused, c.failed)
    }

    /// [`HOSTCOPY_LIVE`] once it reads `want`, or what it reads after 5 s: a
    /// copy the bus writer wrote may be let go on the writer's thread, after
    /// the wait for its bytes returned (the job holds it until then,
    /// `crate::buswrite::Writer::wait_for`).
    fn live_bytes_once(want: u64) -> u64 {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let now = HOSTCOPY_LIVE.bytes();
            if now == want || std::time::Instant::now() >= deadline {
                return now;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// What `LEONIDA_FED_INPLACE` falls back on. A heap past the caller's
    /// cap, or one the card has no room for, is not made in card memory the
    /// CPU maps, and the refusal is counted by its reason; one at the cap
    /// is made and counted. A fed copy asked in place and refused is made
    /// as before, to be fed by copies.
    #[test]
    #[ignore = "GPU: needs a D3D12 device; run only when no game is running"]
    fn a_fed_heap_refused_in_card_memory_the_cpu_maps_is_counted_and_made_as_before() {
        let _one = crate::cardwrite::tests::one_device_test();
        use crate::cardwrite::Tally;
        use crate::hostmem::Pool;
        let host = host().expect("a D3D12 device");
        let possible =
            host.card_mapped_kind() == Some(crate::cardwrite::MappedKind::GpuUpload) && !crate::host::on_wine();
        println!("card memory the CPU maps: {:?}; in place possible: {possible}", host.card_mapped_kind());
        let size = 3u64 << 20;
        let reasons =
            ["no card memory the CPU maps", "the NVAPI route only", "under Wine", "past the cap", "no room on the card", "refused by the host"];
        let refusals = |words: &str| reasons.map(|why| tallied(words, why));
        if possible {
            // One byte past the cap.
            let tally = Tally::new();
            assert!(host.uav_buffer_in_mapped_heap(Pool::FedHeap, size, LEAD, LEAD + size - 1, &tally).is_none());
            assert_eq!((tallied(&tally.words(), "made"), refusals(&tally.words())), (0, [0, 0, 0, 1, 0, 0]), "{}", tally.words());
            // At the cap itself.
            let tally = Tally::new();
            let made = host.uav_buffer_in_mapped_heap(Pool::FedHeap, size, LEAD, LEAD + size, &tally);
            assert!(made.is_some(), "{}", tally.words());
            assert!(tally.words().starts_with("1 made (3 MiB); "), "{}", tally.words());
            assert_eq!(refusals(&tally.words()), [0; 6], "{}", tally.words());
            drop(made);
            // More than any card holds: the room is refused before the host is asked.
            let tally = Tally::new();
            assert!(host.uav_buffer_in_mapped_heap(Pool::FedHeap, 1 << 44, LEAD, u64::MAX, &tally).is_none());
            assert_eq!((tallied(&tally.words(), "made"), refusals(&tally.words())), (0, [0, 0, 0, 0, 1, 0]), "{}", tally.words());
        } else {
            // This host's own reason, counted once: the path the 3090 never takes.
            let tally = Tally::new();
            assert!(host.uav_buffer_in_mapped_heap(Pool::FedHeap, size, LEAD, u64::MAX, &tally).is_none());
            assert_eq!(tallied(&tally.words(), "made"), 0, "{}", tally.words());
            assert_eq!(refusals(&tally.words()).iter().sum::<u64>(), 1, "{}", tally.words());
        }
        // The fed copy itself, asked in place with its cap at nothing: made as before.
        let before = crate::heapfeed::INPLACE.words();
        // An address of no meaning: the copy's memory is never touched here.
        let (start, len) = (0x40_0000_0000u64, (3u64 << 20) + 100);
        let copy = Shadow::fed_copy_capped(start, len, true, 0).expect("the fed copy, made as before");
        assert!(copy.inplace.is_none(), "past its cap: not in card memory the CPU maps");
        assert!(copy.fed() && copy.has_grids() && copy.data.is_null());
        let after = crate::heapfeed::INPLACE.words();
        assert_eq!(tallied(&after, "made"), tallied(&before, "made"), "{after}");
        assert_eq!(refusals(&after).iter().sum::<u64>(), refusals(&before).iter().sum::<u64>() + 1, "one refusal counted: {after}");
        if possible {
            assert_eq!(tallied(&after, "past the cap"), tallied(&before, "past the cap") + 1, "{after}");
        }
        println!("the fed heap's tally after a refusal: {after}");
        crate::cardwrite::tests::no_debug_layer_error("the refusals and the fallback", &host.device);
    }
}

#[cfg(test)]
mod window_reach_tests {
    use super::window_reach;
    use crate::regions::{take, touches_taken, untake};

    /// Whether an ask through a window would be said as reading a taken
    /// buffer, as `loose` decides it.
    fn reaches_taken(address: u64, end: u64, window_end: u64, unsized_ask: bool) -> bool {
        let (at, bytes) = window_reach(address, end, window_end, unsized_ask);
        touches_taken(at as usize, bytes as usize)
    }

    #[test]
    fn a_sized_ask_reads_its_own_range() {
        assert_eq!(window_reach(0x1000, 0x1800, 0x40_0000, false), (0x1000, 0x800));
    }

    #[test]
    fn an_unsized_ask_reads_to_the_window_end() {
        assert_eq!(window_reach(0x1000, 0x1001, 0x40_0000, true), (0x1000, 0x40_0000 - 0x1000));
    }

    #[test]
    fn an_empty_ask_still_reads_a_byte() {
        assert_eq!(window_reach(0x1000, 0x1000, 0x40_0000, false), (0x1000, 1));
    }

    /// The first case a play run said as an error: a 2 KiB view through a
    /// 4 MiB window that holds a taken buffer 6.9 KB below it. Placed far
    /// from other tests' addresses.
    #[test]
    fn a_view_beside_a_taken_buffer_does_not_reach_it() {
        const BASE: u64 = 0x7e00_0000_0000;
        let (window, window_end) = (BASE + 0x15cc0_0000, BASE + 0x15cc0_0000 + 0x40_0000);
        let taken = BASE + 0x15cc2_b980;
        assert!(take(taken as usize, 0x158));
        // The window as a whole meets the taken buffer.
        assert!(touches_taken(window as usize, (window_end - window) as usize));
        // The view does not: it reads 0x15cc2d5d0+2048.
        let view = BASE + 0x15cc2_d5d0;
        assert!(!reaches_taken(view, view + 2048, window_end, false));
        // A view over the taken buffer's end does.
        assert!(reaches_taken(taken + 0x100, taken + 0x200, window_end, false));
        // An unsized ask below the buffer reads on into it; one above does not.
        assert!(reaches_taken(taken - 0x40, taken - 0x3f, window_end, true));
        assert!(!reaches_taken(view, view + 1, window_end, true));
        assert!(untake(taken as usize));
    }

    /// A sized ask through a window made before a buffer in it was taken,
    /// starting below the buffer and running into it, reaches it: a
    /// reused window checks it as a new one does.
    #[test]
    fn a_sized_ask_into_a_buffer_taken_later_reaches_it() {
        const BASE: u64 = 0x7e00_0100_0000;
        let window_end = BASE + 0x40_0000;
        let ask = BASE + 0x1000;
        assert!(!reaches_taken(ask, ask + 0x200, window_end, false));
        let taken = ask + 0x100;
        assert!(take(taken as usize, 0x100));
        assert!(reaches_taken(ask, ask + 0x200, window_end, false));
        // One that ends below the buffer does not.
        assert!(!reaches_taken(ask, ask + 0x100, window_end, false));
        assert!(untake(taken as usize));
    }
}

#[cfg(test)]
mod grid_start_tests {
    use super::{LEAD, grid_start};

    const LINE: u64 = 1 << 16;

    /// The view's first byte lies a whole number of elements into the
    /// buffer from `from`, and inside the copy.
    fn on_grid(offset: u64, element: u64, from: u64) -> bool {
        let at = LEAD + offset;
        from != LEAD && from % LINE == 0 && from <= at && (at - from) % element == 0
    }

    /// The two views two play runs left null: 12-byte elements in the
    /// copy's first line, 8 and 4 bytes past an element.
    #[test]
    fn first_line_views_get_a_buffer_from_below_the_copy() {
        for offset in [30_032, 8_656] {
            let from = grid_start(offset, 12, LEAD).expect("a line below the copy");
            assert!(from < LEAD, "offset {offset}: from {from:#x}");
            assert!(on_grid(offset, 12, from), "offset {offset}");
        }
    }

    /// Without the lines below, as before, they had none.
    #[test]
    fn without_a_lead_first_line_views_have_none() {
        assert_eq!(grid_start(30_032, 12, 0), None);
        assert_eq!(grid_start(8_656, 12, 0), None);
    }

    /// Views past the first lines keep the buffer above the copy's start
    /// they had before (one line up for 4 past an element, two for 8).
    #[test]
    fn later_views_keep_their_line_above() {
        let four_past = 3 * LINE + 4 * 12 + 4 - (3 * LINE) % 12;
        let from = grid_start(four_past, 12, LEAD).unwrap();
        assert!(from > LEAD && on_grid(four_past, 12, from));
        assert_eq!(grid_start(four_past, 12, 0).map(|f| f + LEAD), Some(from));
    }

    /// Every dword of the copy's first lines is reached for 12-byte elements.
    #[test]
    fn every_dword_in_the_first_lines_is_reached() {
        for offset in (0..2 * LINE).step_by(4) {
            if offset % 12 == 0 {
                continue;
            }
            let from = grid_start(offset, 12, LEAD).unwrap_or_else(|| panic!("offset {offset}"));
            assert!(on_grid(offset, 12, from), "offset {offset}");
        }
    }

    #[test]
    fn no_element_no_grid() {
        assert_eq!(grid_start(100, 0, LEAD), None);
    }
}

#[cfg(test)]
mod retire_tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, RwLock};

    use super::{Entry, insert_entry, made_again_fresh, unregister_from, whole_first_len};

    struct TrackDrop(Arc<AtomicBool>);

    impl Drop for TrackDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    fn test_entry(end: u64, shadow: Option<TrackDrop>) -> Entry<TrackDrop> {
        Entry { end, shadow, taken: false, upload: false, object: None }
    }

    #[test]
    fn unregister_retires_shadow_after_releasing_buffers_lock() {
        let dropped = Arc::new(AtomicBool::new(false));
        let table = RwLock::new(BTreeMap::from([(
            (0x1000, 0x2000),
            test_entry(0x1400, Some(TrackDrop(Arc::clone(&dropped)))),
        )]));

        let mut changed_range = None;
        let mut retired = None;
        unregister_from(
            || table.write().unwrap(),
            0x2000,
            0x1000,
            |start, end| {
                assert!(
                    table.try_read().is_err(),
                    "stage::changed must still run while BUFFERS write lock is held"
                );
                assert!(!dropped.load(Ordering::SeqCst), "shadow must not drop under BUFFERS write lock");
                changed_range = Some((start, end));
            },
            |shadow| {
                assert!(
                    table.try_write().is_ok(),
                    "BUFFERS write lock must be released before retiring shadow"
                );
                assert!(!dropped.load(Ordering::SeqCst), "shadow must reach retire alive");
                retired = Some(shadow);
            },
        );

        assert_eq!(changed_range, Some((0x1000, 0x1400)));
        assert!(retired.is_some());
        assert!(table.read().unwrap().is_empty());
        assert!(!dropped.load(Ordering::SeqCst));
        drop(retired);
        assert!(dropped.load(Ordering::SeqCst));
    }

    /// A copy's fields as `lookup` and `first_len` pass them: the buffer
    /// object, or none, and the place in a heap, or none (committed).
    type Fields = (Option<&'static ()>, Option<crate::ownedslab::Placed<u32>>);

    fn object() -> Option<&'static ()> {
        Some(&())
    }

    fn placed(again: bool) -> Option<crate::ownedslab::Placed<u32>> {
        Some(crate::ownedslab::placed_for_tests(again))
    }

    #[test]
    fn a_buffer_objects_copy_placed_again_sends_its_whole_range_first() {
        let len = |(o, p): &Fields, len| whole_first_len(len, *o, p.as_ref());
        // A fresh range, committed, or not a buffer object's copy: its bytes.
        assert_eq!(len(&(object(), placed(false)), 100), 100);
        assert_eq!(len(&(object(), None), 100), 100);
        assert_eq!(len(&(None, placed(true)), 100), 100);
        // A range placed before: the whole buffer, tail zeroed (on 64 KiB, or on less where the card is small).
        let again = (object(), placed(true));
        for bytes in [100, 1 << 16, (1 << 16) + 1] {
            let whole = len(&again, bytes);
            assert_eq!(whole, crate::ownedslab::width(bytes));
            assert!((bytes..=bytes.next_multiple_of(1 << 16)).contains(&whole) && whole.is_multiple_of(1 << 12), "{bytes}: {whole}");
        }
    }

    /// A buffer object's copy in a range placed before is made again fresh
    /// when its first upload has no memory; any other copy is stored as
    /// before. With the copy's own fields, as `lookup` passes them.
    #[test]
    fn a_copy_placed_again_with_no_first_upload_is_made_again_fresh() {
        let fresh = |(o, p): &Fields, no_memory| made_again_fresh(*o, p.as_ref(), no_memory);
        assert!(fresh(&(object(), placed(true)), true));
        assert!(!fresh(&(object(), placed(true)), false));
        assert!(!fresh(&(object(), placed(false)), true));
        assert!(!fresh(&(object(), None), true));
        assert!(!fresh(&(None, placed(true)), true));
    }

    #[test]
    fn insert_entry_collects_replaced_shadow_for_retirement() {
        let dropped = Arc::new(AtomicBool::new(false));
        let mut map = BTreeMap::from([(
            (0x4000, 0x5000),
            test_entry(0x4800, Some(TrackDrop(Arc::clone(&dropped)))),
        )]);
        let mut told = 0x4400;
        let mut stale = Vec::new();

        insert_entry(&mut map, (0x4000, 0x5000), test_entry(0x4400, None), &mut told, &mut stale);

        assert_eq!(told, 0x4800);
        assert_eq!(stale.len(), 1);
        assert!(!dropped.load(Ordering::SeqCst), "replaced shadow must not drop inline under BUFFERS.write()");
        drop(stale);
        assert!(dropped.load(Ordering::SeqCst));
    }
}

#[cfg(test)]
mod take_tests {
    use std::collections::BTreeMap;

    use super::{Entry, Registered, buffers, holding, insert, over_taken, unregister};

    /// [`over_taken`] finds the buffers that share a byte with the take,
    /// down to the longest one starting as far below as it can, past
    /// hundreds of smaller ones; not one that ends at the take's start or
    /// starts at its end, nor the taking resource's own.
    #[test]
    fn over_taken_finds_every_buffer_over_the_take_and_no_other() {
        const START: u64 = 0x10_0000;
        const END: u64 = START + 0x100;
        const LONGEST: u64 = 0x8000;
        let entry = |end| Entry::<()> {
            end,
            shadow: None,
            taken: false,
            upload: false,
            object: None,
        };
        let mut map = BTreeMap::from([
            ((START - LONGEST + 1, 1), entry(START + 1)),
            ((START - 0x100, 2), entry(START)),
            ((START + 0x80, 3), entry(START + 0x90)),
            ((START - 0x10, 4), entry(END)),
            ((END, 5), entry(END + 0x10)),
        ]);
        for i in 0..300 {
            let at = START - 0x7000 + i * 0x10;
            map.insert((at, 0x100 + i as usize), entry(at + 0x10));
        }
        assert_eq!(
            over_taken(&map, 4, START, END, LONGEST),
            [(START - LONGEST + 1, 1), (START + 0x80, 3)]
        );
    }

    /// A take lets go every other title buffer registered over it, however
    /// many smaller buffers lie between that buffer's start and the take: the
    /// old 512 KiB buffer with 300 smaller ones registered inside it, below
    /// the taken one, goes, and an ask from its start over the taken buffer
    /// finds no copy reading the GPU's bytes.
    #[test]
    fn a_take_lets_go_a_buffer_over_it_past_many_smaller_ones() {
        const BASE: u64 = 0x7000_2000_0000;
        const BIG: (usize, u64) = (0x7a_0001, 512 << 10);
        const SMALL: u64 = 0x400;
        const SMALLS: u64 = 300;
        const TAKEN: (usize, u64) = (0x7a_0002, 0x400);
        crate::regions::reserved(BASE as usize, 1 << 20, 0x2000_3000, 0x283, 0x2404, false);

        insert(BIG.0, BASE, BIG.1, Registered::Mirrored);
        let small = |i: u64| (0x7a_1000 + i as usize, BASE + 0x1000 + i * SMALL);
        for i in 0..SMALLS {
            let (resource, start) = small(i);
            insert(resource, start, SMALL, Registered::Mirrored);
        }
        let taken = BASE + 0x1000 + SMALLS * SMALL;
        let takeable = crate::regions::in_takeable(taken as usize, TAKEN.1 as usize);
        insert(TAKEN.0, taken, TAKEN.1, Registered::Taken(false));

        let (kept, held) = {
            let map = buffers();
            (
                map.contains_key(&(BASE, BIG.0)),
                holding(&map, BASE + 0x100, taken + TAKEN.1),
            )
        };
        unregister(TAKEN.0, taken);
        for i in 0..SMALLS {
            let (resource, start) = small(i);
            unregister(resource, start);
        }
        unregister(BIG.0, BASE);
        assert!(takeable, "the take is not in memory buffers are taken in");
        assert_eq!(
            held, None,
            "an ask over the taken buffer finds the buffer registered over it"
        );
        assert!(!kept, "the buffer over the take is still registered");
    }

    /// A buffer that starts outside memory buffers are taken in and reaches
    /// into it counts in the longest: a take there lets it go, however far
    /// below the take it starts.
    #[test]
    fn a_take_lets_go_a_buffer_reaching_into_its_heap_from_outside() {
        const BASE: u64 = 0x7000_3000_0000;
        const OVER: (usize, u64) = (0x7b_0001, 8 << 20);
        const TAKEN: (usize, u64) = (0x7b_0002, 0x400);
        crate::regions::reserved(BASE as usize, 1 << 20, 0x2000_3000, 0x283, 0x2404, false);

        let over = BASE - (6 << 20);
        insert(OVER.0, over, OVER.1, Registered::Mirrored);
        let taken = BASE + 0x1000;
        let takeable = crate::regions::in_takeable(taken as usize, TAKEN.1 as usize);
        insert(TAKEN.0, taken, TAKEN.1, Registered::Taken(false));

        let kept = buffers().contains_key(&(over, OVER.0));
        unregister(TAKEN.0, taken);
        unregister(OVER.0, over);
        assert!(takeable, "the take is not in memory buffers are taken in");
        assert!(
            !kept,
            "the buffer reaching into the heap is still registered over the take"
        );
    }

    /// A take outside memory buffers are taken in (none is made there) looks
    /// over the whole table: a buffer over it starting far below goes.
    #[test]
    fn a_take_outside_its_heaps_looks_over_the_whole_table() {
        const BASE: u64 = 0x7000_4000_0000;
        const OVER: (usize, u64) = (0x7c_0001, 16 << 20);
        const TAKEN: (usize, u64) = (0x7c_0002, 0x400);

        insert(OVER.0, BASE, OVER.1, Registered::Mirrored);
        let taken = BASE + (12 << 20);
        let takeable = crate::regions::in_takeable(taken as usize, TAKEN.1 as usize);
        insert(TAKEN.0, taken, TAKEN.1, Registered::Taken(false));

        let kept = buffers().contains_key(&(BASE, OVER.0));
        unregister(TAKEN.0, taken);
        unregister(OVER.0, BASE);
        assert!(!takeable, "the take is in memory buffers are taken in");
        assert!(!kept, "the buffer over the take is still registered");
    }
}

/// The refreshes of a copy of title memory with taken buffers in it
/// (`crate::wcheap`), as a window outside buffers has them.
#[cfg(test)]
mod around_takes_tests {
    use std::ffi::c_void;

    use windows::core::Interface;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
    };

    use super::*;
    use crate::regions::{take, untake};

    const PAGES: usize = 4;
    const LEN: usize = PAGES * PAGE;
    /// What title memory holds, and what the copy held before.
    const TITLE: u8 = 0xAA;
    const OLD: u8 = 0x11;
    /// `VirtualAlloc`: the system notes which pages are written.
    const MEM_WRITE_WATCH: u32 = 0x20_0000;
    /// The askings these tests make up are numbered from here on, far behind the
    /// journal's. The journal is the process's, and knows pages by their address:
    /// it still has what another test's memory was found to be at an address the
    /// system has given again since, and under one of its own numbers a refresh
    /// believes it, and copies only the pieces that were written then.
    const MADE_UP: u64 = 1 << 40;

    /// A host buffer nothing calls: its drop alone, the third method.
    type Methods = [unsafe extern "system" fn(*mut c_void) -> u32; 3];
    static METHODS: Methods = [nothing; 3];
    static OBJECT: &Methods = &METHODS;

    unsafe extern "system" fn nothing(_: *mut c_void) -> u32 {
        1
    }

    /// Title memory of [`PAGES`] whole pages and a window's copy of it, in
    /// a buffer of the test's.
    struct Window {
        title: *mut u8,
        held: Box<[u8]>,
        copy: Shadow,
    }

    impl Window {
        fn new() -> Window {
            // SAFETY: new memory, write-watched as the title's is.
            let title = unsafe {
                VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE)
            };
            let title = title.cast::<u8>();
            assert!(!title.is_null());
            // SAFETY: the memory just made, of that many bytes.
            unsafe { title.write_bytes(TITLE, LEN) };
            let mut held = vec![OLD; LEN].into_boxed_slice();
            // SAFETY: an object whose only method called is its release.
            let buffer = unsafe { ID3D12Resource::from_raw((&raw const OBJECT).cast_mut().cast()) };
            let mut copy = Shadow::new(buffer, held.as_mut_ptr(), 0, title as u64, LEN as u64);
            copy.window = true;
            Window { title, held, copy }
        }

        fn at(&self, offset: usize) -> usize {
            self.title as usize + offset
        }

        /// A refresh of the whole copy as asking `now`, the pages `written`
        /// (each with the asking that found it so) written by the title:
        /// the bytes it copied. The numbers count from [`MADE_UP`].
        fn refresh(&self, now: u64, written: &[(usize, u64)]) -> usize {
            let now = MADE_UP + now;
            let written: Vec<(usize, u64)> =
                written.iter().map(|&(p, w)| (self.at(0) / PAGE + p, MADE_UP + w)).collect();
            let mut marks: Vec<(usize, u64)> = Vec::new();
            for &(page, w) in &written {
                match marks.last_mut().filter(|m| m.0 == page / cold_skip::CHUNK_PAGES) {
                    Some(mark) => mark.1 = mark.1.max(w),
                    None => marks.push((page / cold_skip::CHUNK_PAGES, w)),
                }
            }
            self.copy.copy_stale(self.at(0), self.at(LEN), now, &written, Some(&marks))
        }

        /// The refresh of a submission, of the whole copy.
        fn update(&self) {
            self.copy.update(self.at(0), LEN);
        }

        /// A submission's shaders write `[from, to)` of the copy from here
        /// on, as [`Shadow::writing`] declares it.
        fn declare(&self, from: usize, to: usize) {
            self.copy.pending.lock().unwrap().push((self.at(from), self.at(to)));
            *self.copy.before.lock().unwrap() = Some(self.held());
        }

        /// What a submission behind that one does about it: whether the
        /// flights must be settled.
        fn merge(&self) -> bool {
            self.copy.merge_under_writes(self.at(0), LEN, &mut 512)
        }

        fn held(&self) -> Vec<u8> {
            // SAFETY: the copy's memory, which no other thread writes.
            (0..LEN).map(|at| unsafe { self.held.as_ptr().add(at).read_volatile() }).collect()
        }

        /// The stretches of the copy that hold what it held before.
        fn old(&self) -> Vec<(usize, usize)> {
            let mut out: Vec<(usize, usize)> = Vec::new();
            for (at, byte) in self.held().into_iter().enumerate() {
                match byte {
                    TITLE => {}
                    OLD => match out.last_mut() {
                        Some(last) if last.1 == at => last.1 = at + 1,
                        _ => out.push((at, at + 1)),
                    },
                    other => panic!("{other:#x} at {at:#x}"),
                }
            }
            out
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            // SAFETY: made in `new`.
            unsafe { VirtualFree(self.title.cast(), 0, MEM_RELEASE) };
        }
    }

    /// A refresh of a range that taken buffers lie in copies around them:
    /// several in a page, over the edge of two, at the range's end.
    #[test]
    fn a_refresh_leaves_the_bytes_of_taken_buffers_alone() {
        let w = Window::new();
        let takes = [
            (0x100, 0x258),
            (0x300, 0x310),
            (PAGE + 0x8000, 2 * PAGE + 0x10),
            (LEN - 0x40, LEN),
        ];
        for (a, b) in takes {
            assert!(take(w.at(a), b - a));
        }
        let copied = w.refresh(1, &[]);
        for (a, _) in takes {
            assert!(untake(w.at(a)));
        }
        assert_eq!(w.old(), takes);
        assert_eq!(copied, LEN - takes.iter().map(|t| t.1 - t.0).sum::<usize>());
    }

    /// The same through the pieces of a refresh beside final ranges.
    #[test]
    fn a_refresh_in_pieces_leaves_the_bytes_of_taken_buffers_alone() {
        let w = Window::new();
        let (a, b) = (0x8000, PAGE + 0x8000);
        assert!(take(w.at(a), b - a));
        let pieces = [(w.at(0), w.at(0x9000)), (w.at(0xa000), w.at(LEN))];
        let copied = w.copy.copy_stale_pieces(&pieces, (w.at(0), w.at(LEN)), 1, &[]);
        assert!(untake(w.at(a)));
        assert_eq!(w.old(), [(a, b)]);
        assert_eq!(copied, LEN - (b - a));
        // Given back: its pages are copied whole though nothing wrote them.
        assert_eq!(w.copy.copy_stale_pieces(&[(w.at(0), w.at(LEN))], (w.at(0), w.at(LEN)), 2, &[]), 2 * PAGE);
        assert_eq!(w.old(), []);
    }

    /// A taken buffer given back: the next refresh copies its pages, though
    /// the title wrote none of them since the last one; the other pages are
    /// not copied again.
    #[test]
    fn a_buffer_given_back_is_copied_by_the_next_refresh() {
        let w = Window::new();
        let (a, b) = (PAGE + 0x100, PAGE + 0x400);
        assert!(take(w.at(a), b - a));
        w.refresh(1, &[]);
        assert_eq!(w.old(), [(a, b)]);
        assert!(untake(w.at(a)));
        assert_eq!(w.refresh(2, &[]), PAGE);
        assert_eq!(w.old(), []);
        assert_eq!(w.refresh(3, &[]), 0);
    }

    /// The same when another buffer has been taken over a part of it
    /// meanwhile: what is taken no more is copied.
    #[test]
    fn what_a_smaller_take_leaves_is_copied() {
        let w = Window::new();
        let (a, b) = (PAGE - 0x100, PAGE + 0x400);
        assert!(take(w.at(a), b - a));
        w.refresh(1, &[]);
        assert!(untake(w.at(a)));
        assert!(take(w.at(a), 0x80));
        assert_eq!(w.refresh(2, &[]), 2 * PAGE - 0x80);
        assert!(untake(w.at(a)));
        assert_eq!(w.old(), [(a, a + 0x80)]);
        w.refresh(3, &[]);
        assert_eq!(w.old(), []);
    }

    /// The pages around a taken buffer are copied again only when the title
    /// writes them, as any page: a taken buffer costs a refresh nothing.
    #[test]
    fn the_pages_around_a_taken_buffer_are_copied_once() {
        let w = Window::new();
        let (a, b) = (PAGE + 0x100, PAGE + 0x400);
        assert!(take(w.at(a), b - a));
        w.refresh(1, &[]);
        assert_eq!(w.refresh(2, &[]), 0);
        // Written since the first refresh.
        assert_eq!(w.refresh(3, &[(1, 3)]), PAGE - (b - a));
        assert_eq!(w.refresh(4, &[(1, 3)]), 0);
        assert!(untake(w.at(a)));
        assert_eq!(w.old(), [(a, b)]);
    }

    /// A refresh of a part of a taken buffer's pages goes around it, and
    /// the first one after it is given back has all its pages copied: its
    /// own now, the others when they are asked for.
    #[test]
    fn a_refresh_of_some_of_a_taken_buffers_pages() {
        let w = Window::new();
        let (a, b) = (PAGE / 2, 3 * PAGE + PAGE / 2);
        let part = |now| w.copy.copy_stale(w.at(PAGE + 0x100), w.at(2 * PAGE + 0x200), MADE_UP + now, &[], Some(&[]));
        assert!(take(w.at(a), b - a));
        assert_eq!(part(1), 0);
        assert_eq!(w.refresh(2, &[]), LEN - (b - a));
        assert_eq!(part(3), 0);
        assert!(untake(w.at(a)));
        assert_eq!(part(4), PAGE + 0x100);
        assert_eq!(w.old(), [(a, PAGE + 0x100), (2 * PAGE + 0x200, b)]);
        assert_eq!(w.refresh(5, &[]), LEN);
        assert_eq!(w.old(), []);
    }

    /// Where shaders write, no refresh finds a buffer given back: what puts
    /// the title's bytes in beside their writes does, and says so.
    #[test]
    fn a_buffer_given_back_under_shader_writes_is_copied() {
        let w = Window::new();
        let (a, b) = (PAGE + 0x100, PAGE + 0x400);
        assert!(take(w.at(a), b - a));
        w.update();
        assert_eq!(w.old(), [(a, b)]);
        w.declare(0, LEN);
        let why = || {
            crate::watch::ask_ahead(&[(w.at(0), w.at(PAGE)), (w.at(PAGE), w.at(LEN))]);
            let why = w.copy.stale_why(w.at(0), LEN);
            crate::watch::ask_ahead_done();
            why
        };
        assert_eq!(why(), None);
        assert!(!w.merge());
        assert_eq!(w.old(), [(a, b)]);

        assert!(untake(w.at(a)));
        assert_eq!(why(), Some(2));
        assert!(!w.merge());
        assert_eq!(w.old(), []);
        assert_eq!(why(), None);
    }

    /// The same with nothing asked in between.
    #[test]
    fn what_goes_in_beside_shader_writes_finds_a_buffer_given_back() {
        let w = Window::new();
        let (a, b) = (PAGE + 0x100, PAGE + 0x400);
        assert!(take(w.at(a), b - a));
        w.update();
        w.declare(PAGE, 2 * PAGE);
        assert!(untake(w.at(a)));
        assert!(!w.merge());
        assert_eq!(w.old(), []);
    }

    /// What goes in beside shader writes goes around a taken buffer in the
    /// declared range, the page noted or not.
    #[test]
    fn what_goes_in_beside_shader_writes_goes_around_a_taken_buffer() {
        for part in [0, 0x80] {
            let w = Window::new();
            let (a, b) = (PAGE + 0x100, PAGE + 0x400);
            assert!(take(w.at(a), b - a));
            w.update();
            w.declare(PAGE + part, 2 * PAGE);
            // The title writes beside the buffer.
            // SAFETY: the title memory of the test.
            unsafe { w.title.add(PAGE + 0x8000).write_volatile(OLD) };
            assert!(!w.merge());
            assert_eq!(w.old(), [(a, b), (PAGE + 0x8000, PAGE + 0x8001)]);
            assert!(untake(w.at(a)));
            assert!(!w.merge());
            assert_eq!(w.old(), [(PAGE + 0x8000, PAGE + 0x8001)]);
        }
    }

    /// A final range over a taken buffer, taken once per generation: the
    /// buffer given back within that generation is copied all the same, by
    /// a refresh and by a view's own range.
    #[test]
    fn a_buffer_given_back_in_a_final_range_is_copied() {
        use crate::finals;
        for exact in [false, true] {
            let w = Window::new();
            let (a, b) = (PAGE + 0x100, PAGE + 0x400);
            let all = [(w.at(0), w.at(LEN))];
            finals::make(finals::Class::Streamed, w.at(0), w.at(LEN), w.at(0), "a test");
            let refresh = || if exact { w.copy.take_exact(&all).1 } else { w.copy.update(w.at(0), LEN) };
            assert!(take(w.at(a), b - a));
            let around = refresh();
            let left = w.old();
            assert!(untake(w.at(a)));
            let whole = refresh();
            let once = refresh();
            finals::end(w.at(0), w.at(LEN), finals::Ended::Written);
            assert_eq!((around, left), (LEN - (b - a), vec![(a, b)]), "{exact}");
            assert_eq!((whole, w.old()), (LEN, vec![]), "{exact}");
            assert_eq!(once, 0, "{exact}");
        }
    }

    /// One byte written: its 4 KiB are copied, once; the rest of the page is not.
    #[test]
    fn a_refresh_copies_the_pieces_the_title_wrote() {
        let w = Window::new();
        assert_eq!(w.copy.update(w.at(0), LEN), LEN);
        // (`new` wrote all of it, which this asking may find.)
        w.update();
        assert_eq!(w.copy.update(w.at(0), LEN), 0);
        // SAFETY: the title memory of the test.
        let write = |at: usize| unsafe { w.title.add(at).write_volatile(OLD) };
        write(PAGE + 3 * 4096 + 5);
        write(PAGE + 9 * 4096);
        write(3 * PAGE + 4095);
        assert_eq!(w.copy.update(w.at(0), LEN), 3 * 4096);
        assert_eq!(w.old(), [PAGE + 3 * 4096 + 5, PAGE + 9 * 4096, 3 * PAGE + 4095].map(|at| (at, at + 1)));
        assert_eq!(w.copy.update(w.at(0), LEN), 0);
        // A range that holds a part of the page takes its part, and the page is not done with.
        write(PAGE + 100);
        write(PAGE + 0xA000);
        assert_eq!(w.copy.update(w.at(PAGE), 0x8000), 4096);
        assert_eq!(w.copy.update(w.at(PAGE + 0x8000), 0x8000), 4096);
        assert_eq!(w.copy.update(w.at(0), LEN), 2 * 4096);
        // Another copy in its place, as one put on the card (`place_move`): it takes all of it once, whatever
        // the first had, then the pieces written, as the first does.
        let mut held = vec![TITLE; LEN].into_boxed_slice();
        // SAFETY: an object whose only method called is its release.
        let buffer = unsafe { ID3D12Resource::from_raw((&raw const OBJECT).cast_mut().cast()) };
        let moved = Shadow::new(buffer, held.as_mut_ptr(), 0, w.at(0) as u64, LEN as u64);
        write(2 * PAGE + 77);
        assert_eq!(moved.update(w.at(0), LEN), LEN);
        assert_eq!(moved.update(w.at(0), LEN), 0);
        write(3 * PAGE + 5 * 4096);
        assert_eq!(moved.update(w.at(0), LEN), 4096);
        assert_eq!(w.copy.update(w.at(0), LEN), 2 * 4096);
    }

    /// Copies of the same memory that begin and end anywhere, refreshed over ranges and at times drawn
    /// at random between the title's writes, with a third asking that takes answers off the kernel: what
    /// a refresh was asked for is what title memory holds, every time.
    #[test]
    fn whoever_asks_and_whenever_a_refreshed_range_holds_the_title_s_bytes() {
        const ALL: usize = 90 * PAGE;
        // SAFETY: new memory, write-watched as the title's is.
        let title = unsafe { VirtualAlloc(std::ptr::null(), ALL, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) };
        let base = title as usize;
        assert_ne!(base, 0);
        // The byte at `at` of title memory, and `n` bytes of a copy's.
        // SAFETY (here and below): this thread's memory, inside it.
        let bytes = |from: usize, n: usize| unsafe { std::slice::from_raw_parts(from as *const u8, n) };
        let made = |(from, to): (usize, usize)| {
            let mut held = vec![OLD; to - from].into_boxed_slice();
            // SAFETY: an object whose only method called is its release.
            let buffer = unsafe { ID3D12Resource::from_raw((&raw const OBJECT).cast_mut().cast()) };
            let copy = Shadow::new(buffer, held.as_mut_ptr(), 0, (base + from) as u64, (to - from) as u64);
            (from, to, held.as_ptr() as usize, copy, held)
        };
        let mut copies = [(0, ALL), (0x1234, 70 * PAGE + 0x777), (31 * PAGE + 0x8000, ALL - 1)].map(made);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let (mut asked, mut copied, mut since) = (0usize, 0usize, 1);
        for step in 0..12_000u32 {
            // Now and then a copy is made anew in the place of one, as `place_move` does.
            if step % 1_500 == 1_499 {
                let n = below(3);
                copies[n] = made((copies[n].0, copies[n].1));
            }
            match below(10) {
                0..=4 => {
                    // Mostly around a few places, as a title writes.
                    let at = if below(3) > 0 { below(4) * 23 * PAGE + below(3 * PAGE) } else { below(ALL) };
                    let most = 1 << (1 + below(14));
                    let n = (1 + below(most)).min(ALL - at);
                    // SAFETY: as above.
                    unsafe { ((base + at) as *mut u8).write_bytes(step as u8 ^ 0x5a, n) };
                }
                5 => {
                    let at = below(ALL - 1);
                    if let Some((now, _)) = crate::watch::written_spans(base + at, 1 + below(ALL - at - 1), since) {
                        since = now;
                    }
                }
                _ => {
                    let (from, to, held, copy, _) = &copies[below(3)];
                    let at = below(to - from);
                    let n = if below(4) == 0 { to - from - at } else { 1 + below((to - from - at).min(3 * PAGE)) };
                    asked += n;
                    copied += copy.update(base + from + at, n);
                    assert!(bytes(held + at, n) == bytes(base + from + at, n), "step {step}: {at:#x}+{n:#x} of the copy at {from:#x}");
                }
            }
        }
        assert!(copied * 4 < asked, "{copied} of {asked} bytes copied");
        for (from, to, held, copy, _) in &copies {
            copy.update(base + from, to - from);
            assert!(bytes(*held, to - from) == bytes(base + from, to - from));
        }
        drop(copies);
        // SAFETY: the memory made above.
        unsafe { VirtualFree(title, 0, MEM_RELEASE) };
    }

    /// What the journal has of an address is not taken for an answer to an asking made up here,
    /// were it numbered alike: the page is copied whole.
    #[test]
    fn a_number_made_up_is_none_of_the_journals() {
        let w = Window::new();
        w.update();
        // SAFETY: the title memory of the test.
        unsafe { w.title.add(3 * 4096).write_volatile(OLD) };
        w.update();
        let known = crate::watch::subpages(w.at(0), w.at(PAGE));
        let [(_, number, _, pieces)] = known[..] else { panic!("{known:?}") };
        assert_eq!(pieces, 1 << 3);
        w.copy.copied.lock().unwrap()[0] = number - 1;
        assert_eq!(w.refresh(number, &[(0, number)]), PAGE);
    }

    /// Buffers taken and given back on another thread while refreshes run:
    /// once all are given back, one refresh more and the copy holds what
    /// the title wrote.
    #[test]
    fn takes_come_and_go_while_refreshes_run() {
        let w = Window::new();
        let takes = [(0x100, 0x400), (PAGE - 0x40, 2 * PAGE + 0x40), (3 * PAGE, LEN)]
            .map(|(a, b)| (w.at(a), b - a));
        for round in 1..=200u64 {
            // SAFETY: the title memory of the test, read by no one now.
            unsafe { w.title.write_bytes(round as u8, LEN) };
            let written: Vec<(usize, u64)> = (0..PAGES).map(|p| (p, 2 * round)).collect();
            let ready = std::sync::Barrier::new(2);
            std::thread::scope(|s| {
                s.spawn(|| {
                    ready.wait();
                    for i in 0..8 {
                        let (at, len) = takes[(round as usize + i) % takes.len()];
                        assert!(take(at, len));
                        std::thread::yield_now();
                        assert!(untake(at));
                    }
                });
                ready.wait();
                for _ in 0..4 {
                    w.refresh(2 * round, &written);
                }
            });
            w.refresh(2 * round + 1, &written);
            assert_eq!(w.held().iter().position(|&byte| byte != round as u8), None, "round {round}");
        }
    }
}

/// How long copies of windows in the card's memory are kept ([`let_go_idle`])
/// on a small card with its margin (`crate::cardmem`).
#[cfg(test)]
mod vram_tight_tests {
    use super::vram_tight;
    use crate::cardmem::Figures;

    const MB: u64 = 1 << 20;

    /// An 8 GB card's figures with 512 MB of margin: a system budget of
    /// 7,300 MB, planned 6,788, and `used` in use.
    fn small_card(used: u64) -> Figures {
        Figures {
            budget: 6788 * MB,
            unplanned: 7300 * MB,
            system: 7300 * MB,
            margin: 512 * MB,
            used,
        }
    }

    #[test]
    fn a_small_cards_margin_does_not_shorten_how_long_window_copies_are_kept() {
        // The target of 7,300 MB is 6,844 MB with 456 MB of reserve: tight
        // from 6,387.5 MB in use. The planned 6,788 MB would make it tight
        // from 5,939.5 MB.
        assert!(!vram_tight(&small_card(6000 * MB)));
        assert!(!vram_tight(&small_card(6387 * MB)));
        assert!(vram_tight(&small_card(6388 * MB)));
    }

    #[test]
    fn the_card_is_tight_from_the_use_where_use_and_reserve_reach_the_target() {
        // Exactly 6,387.5 MB: the use and the reserve make the target.
        assert!(vram_tight(&small_card(6387 * MB + MB / 2)));
        assert!(!vram_tight(&small_card(6387 * MB + MB / 2 - 1)));
    }
}

#[cfg(test)]
mod asked_tests {
    use super::{KEPT, Kept, asked_in};

    /// The table itself: an ask answered by what the thread kept gets the
    /// copy the table gives, as buffers come over the memory asked for, go
    /// and come again, on this thread or another; and what is kept holds no
    /// copy alive.
    #[test]
    #[ignore = "requires D3D12"]
    fn an_answer_kept_goes_with_the_buffers_registered() {
        use super::{find, found, found_kept, register, unregister};
        use std::sync::Arc;
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        const BYTES: u64 = 0x4_0000;
        // SAFETY: memory of the test's own, never freed.
        let base = unsafe { VirtualAlloc(std::ptr::null(), BYTES as usize, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
        assert_ne!(base, 0);
        let (outer, inner) = (0x7300_0001, 0x7300_0002);
        let same = |a: &Arc<super::Shadow>, b: &Arc<super::Shadow>| Arc::ptr_eq(a, b);
        register(outer, base, BYTES);
        let whole = find(base + 0x1100, 0x40).expect("a copy of the whole buffer");
        // (Made at the first ask, kept at the second.)
        assert!(same(&find(base + 0x1100, 0x40).expect("a copy"), &whole));
        if crate::perf_flags::kept_as_before() {
            println!("LEONIDA_KEPT_ANSWERS=4: nothing of this buffer is kept");
        } else {
            assert!(same(&found_kept(base + 0x3000, 0x10).expect("the answer kept is of the whole buffer"), &whole));
        }
        // A buffer over part of it: that part is the new one's, the rest is not.
        register(inner, base + 0x1000, 0x1000);
        let part = found(base + 0x1100, 0x40).expect("a copy of the part").shared();
        assert!(!same(&part, &whole));
        assert!(same(&found(base + 0x1100, 0x40).expect("a copy"), &part));
        assert!(same(&found(base + 0x3000, 0x10).expect("a copy"), &whole));
        // An ask that runs past the part is the whole buffer's.
        assert!(same(&found(base + 0x1fc0, 0x80).expect("a copy"), &whole));
        // The part goes, said on another thread.
        std::thread::scope(|s| s.spawn(|| unregister(inner, base + 0x1000)).join().expect("no panic"));
        assert!(same(&found(base + 0x1100, 0x40).expect("a copy"), &whole));
        // The buffer goes: its copy is held by this test alone, not by the
        // answers, and none of them gives it again.
        found(base + 0x1100, 0x40);
        unregister(outer, base);
        drop(part);
        assert_eq!(Arc::strong_count(&whole), 1, "held by the test alone");
        assert!(found_kept(base + 0x1100, 0x40).is_none() && found_kept(base + 0x3000, 0x10).is_none());
        register(outer, base, BYTES);
        assert!(!same(&find(base + 0x1100, 0x40).expect("a copy"), &whole), "another copy, made anew");
        unregister(outer, base);
    }

    /// What an ask costs as the title's threads make it: 12 buffers in turn,
    /// four of them asked for by every thread, among 20,000; alone, and while
    /// another thread registers and releases buffers elsewhere as the title's
    /// streaming does. (Run with `LEONIDA_KEPT_ANSWERS=4` for the asks as
    /// they were.)
    /// `cargo test --release -p leonida-gpu --lib bench_asks_by_address -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench; requires D3D12; run alone"]
    fn bench_asks_by_address() {
        use super::{found, register, unregister};
        use std::sync::atomic::{AtomicBool, Ordering};
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        const BUFFERS: u64 = 20_000;
        const BYTES: u64 = 0x1_0000;
        // SAFETY: address space of the test's own, never freed.
        let base = unsafe { VirtualAlloc(std::ptr::null(), (BUFFERS * BYTES) as usize, MEM_RESERVE, PAGE_READWRITE) } as u64;
        assert_ne!(base, 0);
        (0..BUFFERS).for_each(|i| register(0x7400_0000 + i as usize, base + i * BYTES, BYTES));
        let buffer = |thread: usize, k: u64| (if k < 4 { k * 1009 } else { (thread as u64 + 1) * 2003 + k * 211 }) % BUFFERS;
        for thread in 0..8 {
            for k in 0..12 {
                let at = base + buffer(thread, k) * BYTES;
                // SAFETY: inside the reservation above.
                assert!(!unsafe { VirtualAlloc(at as *const _, BYTES as usize, MEM_COMMIT, PAGE_READWRITE) }.is_null());
                assert!(found(at, 64).is_some());
            }
        }
        for streams in [false, true] {
            let stop = AtomicBool::new(false);
            std::thread::scope(|s| {
                if streams {
                    s.spawn(|| {
                        // Some hundreds of changes a frame's time.
                        while !stop.load(Ordering::Relaxed) {
                            for i in 0..8 {
                                let (resource, at) = (0x7500_0000 + i, base + (BUFFERS + i as u64) * BYTES);
                                register(resource, at, BYTES);
                                unregister(resource, at);
                            }
                            std::thread::sleep(std::time::Duration::from_millis(1));
                        }
                    });
                }
                for threads in [1, 4, 8] {
                    let ns = crate::benchtool::best_ns(threads, 60_000, 12, |thread, i| {
                        let at = base + buffer(thread, i as u64 % 12) * BYTES + (i as u64 % 64) * 256;
                        std::hint::black_box(found(at, 128).is_some());
                    });
                    println!(
                        "a copy found by address, {} answers kept{}, {threads} threads: {ns:.0} ns",
                        crate::perf_flags::kept_answers(),
                        if streams { ", with changes elsewhere" } else { "" }
                    );
                }
                stop.store(true, Ordering::Relaxed);
            });
        }
        (0..BUFFERS).for_each(|i| unregister(0x7400_0000 + i as usize, base + i * BYTES));
    }

    fn answer(opened: u64, from: u64, copy: u32) -> Kept<u32> {
        Kept { opened, from, until: from + 16, end: from + 16, copy: std::rc::Rc::new(copy) }
    }

    fn held(answers: &(Vec<Kept<u32>>, usize)) -> Vec<(u64, u64, u32)> {
        answers.0.iter().map(|k| (k.opened, k.from, *k.copy)).collect()
    }

    /// An answer found before the table changed is not kept, and the
    /// answers that still stand stay.
    #[test]
    fn an_answer_from_before_a_change_is_not_kept() {
        let mut answers = (vec![answer(5, 0, 1), answer(5, 100, 2)], 0);
        asked_in(&mut answers, 5, Some((4, 200, 216, 216)), Some(&3));
        assert_eq!(held(&answers), [(5, 0, 1), (5, 100, 2)]);
    }

    /// One found with the table as it is now is kept beside them; those a
    /// change ended go.
    #[test]
    fn an_answer_of_the_table_as_it_is_is_kept() {
        let mut answers = (vec![answer(4, 0, 1), answer(5, 100, 2)], 0);
        asked_in(&mut answers, 5, Some((5, 200, 216, 216)), Some(&3));
        assert_eq!(held(&answers), [(5, 100, 2), (5, 200, 3)]);
        // No fed heap's answer, or no copy: nothing kept.
        asked_in(&mut answers, 5, None, Some(&4));
        asked_in(&mut answers, 5, Some((5, 300, 316, 316)), None);
        assert_eq!(answers.0.len(), 2);
        assert!(answers.0.len() <= KEPT);
    }
}
