//! Buffers whose card memory follows their use: ray tracing's structure memory and positions'
//! pool (`crate::rt`) and the buffers of streamed geometry's pieces (`crate::pieces`), named by
//! addresses that must not change but used in a part of their size.
//!
//! A [`Sparse`] is a D3D12 reserved buffer (`CreateReservedResource`): its address range is its
//! whole size, and card memory is mapped into it chunk by chunk, a chunk a whole number of
//! 64 KiB tiles (`ID3D12CommandQueue::UpdateTileMappings`, whose ranges count "in tiles (not
//! bytes)"; a reserved resource may "have tiles from multiple heaps"). The memory of a chunk is
//! a piece of a heap of `crate::heaps` (kind `Card`, [`crate::heaps::Tiles`]), counted in the
//! memory account (`crate::hostmem`, the pool of the buffer's [`Class`]) while the chunk holds
//! it and back in the heaps when it does not. A buffer's layout is row-major, reserved or not, so its bytes
//! are where a whole buffer's are.
//!
//! Reserved resources need tiled resources tier 1 (`D3D12_FEATURE_D3D12_OPTIONS`); below it
//! they "cannot be used, not even for buffers". There, or where the creation fails,
//! [`Sparse::new`] makes nothing and the caller makes the buffer whole.
//!
//! "Mappings start off all NULL when a resource is initially created", and on tier 1 "GPU
//! reads or writes to NULL mappings are undefined": nothing may touch a chunk that is not
//! mapped. So what uses bytes of a buffer holds a [`Span`] of them ([`Sparse::span`]): each
//! chunk it touches counts one more user, and a chunk with no memory takes its piece then, at
//! the call, so that a want of heap memory is known where the work can still be refused. The
//! span's drop counts the users down. A chunk is unmapped (no memory), taken (its piece, the
//! mapping not yet on a queue) or mapped. A taken chunk whose users go to none gives its piece
//! back at once: nothing on a queue maps it. A mapped chunk with no user for [`IDLE_US`] is
//! unmapped: a structure freed and another built in its place a frame later costs no queue
//! operation. (Not one of ray tracing's on AMD cards: [`ray_tracing_stays_mapped`].)
//!
//! Acceleration structures (the ray-tracing specification, "Acceleration structure memory
//! restrictions"): "if a tile is ever mapped into an ASB and a non-ASB simultaneously ... this
//! is an error", so a piece is in one buffer at a time: it goes back to the heaps only after
//! its mapping to NULL has run ([`send`]), and a buffer that ends maps its chunks to NULL
//! before its pieces go. "Mapping a tile into or out of an acceleration structure invalidates
//! that tile's contents": a chunk is mapped before the first build into it, and unmapped only
//! with no user, so with no structure that lies in it.
//!
//! The queue operations ([`send`], from `Host::submit` beside the layer's other sends, ahead of
//! the submission's lists and under the submission lock): every taken chunk is mapped, on the
//! graphics queue, the send marked so that every compute submission from here on goes behind
//! it; every chunk to be unmapped is mapped to NULL there, behind every compute flight in the
//! air, and its piece goes back once the submission has finished (`crate::host::retire`). All
//! of a buffer's mappings go to the one queue, so they run in the order they were decided. A
//! span taken while a list is recorded has its chunks mapped at the start of the next
//! submission, whichever it is, ahead of that submission's lists; the list is submitted then or
//! later, behind the mapping in the graphics queue's order or by the compute queue's wait for
//! the sends.
//!
//! The pieces' buffers ([`Class::Geometry`]) are written from the copy queue (a piece's bytes
//! going up, `Host::pieces_send`), which nothing above orders against the graphics queue. So
//! every send that maps a chunk of theirs is followed by a signal of a fence of its own on the
//! graphics queue (`Host::geometry_tiles_sent`), and the copy queue waits for it before the
//! copies of that submission or any later one (`Host::copies_behind_tiles`): a copy into a
//! piece runs with the piece's chunks mapped. An unmapping needs no such wait: a chunk is
//! unmapped only when no piece holds it, and one a piece takes after that is mapped anew, behind
//! the unmapping on the same queue. A copy queued for a piece released since
//! may run with its chunk unmapped, and is dropped there: such a buffer is reserved only from
//! tier 2, where "writes to NULL mappings are discarded" and reads of them give zeros (a read
//! rounded up past a piece's end may reach a chunk with no memory).
//!
//! Lock order: [`SPARSE`] is taken under any of `crate::rt`'s locks (a span dropped with a
//! structure's record, a range of the positions' pool, what a top level holds or what a heap
//! slot shows, under the lock of what held it) and under `crate::pieces`' state (a piece's
//! span taken and dropped), never before one; under it only the heaps'
//! lock is taken (a chunk's piece taken or given back), and under that the list of what was
//! made (`crate::made`, a new heap). The submission lock is held around
//! [`send`] and never taken under [`SPARSE`]; nothing is retired under it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::Interface;

/// D3D12's tile.
const TILE: u64 = D3D12_TILED_RESOURCE_TILE_SIZE_IN_BYTES as u64;

/// How long a mapped chunk stands with no user before it is unmapped, in microseconds.
const IDLE_US: u64 = 2_000_000;
/// The same with the card over its budget (`LEONIDA_SPARSE_FAST_IDLE`).
const PRESSURE_IDLE_US: u64 = 500_000;

/// How long a chunk stands idle now: [`IDLE_US`], or [`PRESSURE_IDLE_US`]
/// with the switch `on` while the card is over its budget, asked only where
/// the `oldest` idle chunk (its start) would go by it.
fn idle_timeout(on: bool, now: u64, oldest: Option<u64>, over_budget: impl FnOnce() -> bool) -> u64 {
    let due = |at: u64| now.saturating_sub(at) >= PRESSURE_IDLE_US;
    if on && oldest.is_some_and(due) && over_budget() { PRESSURE_IDLE_US } else { IDLE_US }
}

/// Chunks unmapped before [`IDLE_US`] since the start.
static EARLY: AtomicU64 = AtomicU64::new(0);

/// For `crate::cardsave`: the chunks unmapped early since the start.
pub(crate) fn early() -> u64 {
    EARLY.load(Ordering::Relaxed)
}

/// For the line of the card's memory (`crate::cardsave::account`): the bytes of the chunks
/// with memory, of the positions' pool and of the title's structure memory.
pub(crate) fn ray_tracing_held() -> [u64; 2] {
    [Class::Positions, Class::Structures].map(|class| HELD[class as usize].load(Ordering::Relaxed))
}

/// What a buffer is for, for the counts.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    /// The positions' pool.
    Positions = 0,
    /// The title's structure memory.
    Structures = 1,
    /// The buffers of streamed geometry's pieces.
    Geometry = 2,
}

/// How many [`Class`]es there are.
const CLASSES: usize = 3;

impl Class {
    /// The pool of the memory account its chunks' memory is counted in.
    fn pool(self) -> crate::hostmem::Pool {
        match self {
            Class::Positions | Class::Structures => crate::hostmem::Pool::RayTracing,
            Class::Geometry => crate::hostmem::Pool::Geometry,
        }
    }

    /// The least tiled resources tier a buffer of it is reserved at: where nothing touches a
    /// chunk that is not mapped, the first; where a read or a late write may (module comment,
    /// the pieces' buffers), the second.
    fn tier(self) -> i32 {
        match self {
            Class::Positions | Class::Structures => D3D12_TILED_RESOURCES_TIER_1.0,
            Class::Geometry => D3D12_TILED_RESOURCES_TIER_2.0,
        }
    }
}

/// A reserved buffer, mapped where it is used. Its memory is let go when the last holder drops
/// it: the owner and every [`Span`] of it.
pub(crate) struct Sparse {
    id: u64,
    resource: ID3D12Resource,
    width: u64,
    /// A chunk's bytes: whole tiles.
    chunk: u64,
    class: Class,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Sparse {}
// SAFETY: as above.
unsafe impl Sync for Sparse {}

/// Chunks `first` to `last` of a [`Sparse`] in use: mapped from the next submission on, and not
/// unmapped while the span is held.
pub(crate) struct Span {
    sparse: Arc<Sparse>,
    first: u32,
    last: u32,
}

/// A chunk with memory: its users, its piece, whether its mapping was sent, and since when it
/// has had no user (the time its last user went, in [`crate::host::now_us`]'s microseconds).
struct Chunk {
    users: u32,
    tiles: crate::heaps::Tiles,
    mapped: bool,
    idle_at: Option<u64>,
}

/// A buffer alive, by its id: its chunks with memory, by index. `dead`: its owner and spans are
/// gone; its mapped chunks are mapped to NULL at the next [`send`], then it goes.
struct Entry {
    resource: ID3D12Resource,
    chunk: u64,
    width: u64,
    class: Class,
    chunks: BTreeMap<u32, Chunk>,
    dead: bool,
}

/// The buffers alive and the work for the next [`send`]: chunks taken (to be mapped), chunks
/// whose last user went (by that time, oldest first; one used again since is passed over), and
/// buffers ended with chunks mapped, each with the last submission started and the frame when it ended
/// ([`stays_mapped`]).
struct Registry {
    buffers: BTreeMap<u64, Entry>,
    next: u64,
    to_map: BTreeSet<(u64, u32)>,
    idle: VecDeque<(u64, u64, u32)>,
    dead: Vec<(u64, u64, u64)>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Registry {}

static SPARSE: Mutex<Registry> =
    Mutex::new(Registry { buffers: BTreeMap::new(), next: 0, to_map: BTreeSet::new(), idle: VecDeque::new(), dead: Vec::new() });

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    SPARSE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether [`send`] has work: set under [`SPARSE`]'s lock, read without it.
static PENDING: AtomicBool = AtomicBool::new(false);

/// The device's tiled resources tier, asked once (-1: not yet).
static TIER: AtomicI32 = AtomicI32::new(-1);

/// Per [`Class`]: reserved buffers alive, their bytes, bytes of chunks with memory, chunks
/// mapped; buffers made whole in place of reserved ones and spans refused for want of heap
/// memory, since the start; chunks mapped and unmapped since the last report.
static BUFFERS: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static RESERVED: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static HELD: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static MAPPED: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static WHOLE: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static REFUSED: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static MAPS: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static UNMAPS: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];

/// The device's tiled resources tier (0 where it is not known).
fn tier(device: &ID3D12Device) -> i32 {
    let known = TIER.load(Ordering::Relaxed);
    if known >= 0 {
        return known;
    }
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    // SAFETY: a plain query into a struct of its size.
    let asked = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS, (&raw mut options).cast(), size_of_val(&options) as u32)
    };
    let mut tier = if asked.is_ok() { options.TiledResourcesTier.0 } else { 0 };
    // `LEONIDA_RT_WHOLE`: the buffers are made whole whatever the device has, for a frame
    // capture: a replay builds the structures again in buffers it maps itself, and one of a
    // capture with reserved buffers stopped the card in a structure build (NVIDIA Nsight
    // Graphics 2026.4 under Proton; whether the mappings are why is not shown).
    // `LEONIDA_WINE_NO_SPARSE` (on by default under Wine; `=0` turns it off): no reserved
    // buffers. A session on an RTX 5070 Ti (driver 620.73, Proton + vkd3d) ended with the
    // whole PC down, the kernel saying `intermapRegisterDmaMapping: Failed to insert new
    // mapping node` and `gpu_vaspace.c:1846/4155` asserts: the GPU virtual address space
    // map/unmap paths that vkd3d's sparse binding (UpdateTileMappings -> vkQueueBindSparse)
    // drives at every chunk map/unmap. Whole buffers take no such path.
    let no_sparse = match std::env::var("LEONIDA_WINE_NO_SPARSE") {
        Ok(v) => v != "0",
        Err(_) => crate::host::on_wine(),
    };
    if tier >= D3D12_TILED_RESOURCES_TIER_1.0 && no_sparse {
        tracing::warn!(
            tier,
            "LEONIDA_WINE_NO_SPARSE: no reserved buffers (NVIDIA GPU VA mapping crash under Wine); ray tracing's \
             structure memory, positions' pool and streamed geometry's buffers are made whole (LEONIDA_WINE_NO_SPARSE=0 to undo)"
        );
        tier = 0;
        TIER.store(tier, Ordering::Relaxed);
        return tier;
    }
    if tier >= D3D12_TILED_RESOURCES_TIER_1.0 && !only_structures_asked() && leonida_core::switch::on(RT_WHOLE) {
        tracing::info!(
            tier,
            "LEONIDA_RT_WHOLE: ray tracing's structure memory and positions' pool are made whole although the host \
             device has tiled resources"
        );
        tier = 0;
        TIER.store(tier, Ordering::Relaxed);
        return tier;
    }
    TIER.store(tier, Ordering::Relaxed);
    if tier < D3D12_TILED_RESOURCES_TIER_1.0 {
        tracing::warn!(
            tier,
            "no tiled resources on the host device: ray tracing's structure memory and positions' pool and the buffers of \
             streamed geometry are made whole"
        );
    } else {
        tracing::info!(
            tier,
            "tiled resources on the host device: ray tracing's structure memory and positions' pool are reserved buffers, \
             mapped where they are used; the buffers of streamed geometry too from tier 2"
        );
    }
    tier
}

/// The switch that makes these buffers whole: all of them (`1`), or the title's structure memory alone
/// ([`STRUCTURES`], [`structures_whole`]).
const RT_WHOLE: &str = "LEONIDA_RT_WHOLE";
const STRUCTURES: &str = "structures";

/// Whether `LEONIDA_RT_WHOLE` asks for the structure memory alone.
fn only_structures_asked() -> bool {
    std::env::var(RT_WHOLE).is_ok_and(|v| asks_structures(&v))
}

fn asks_structures(value: &str) -> bool {
    value.trim().eq_ignore_ascii_case(STRUCTURES)
}

/// The least memory of its own an AMD card has for its structure memory to be made whole by default: a card of 16 GB.
const WHOLE_FROM: u64 = 14 << 30;

/// Whether the title's structure memory is made whole while the other classes stay reserved:
/// `LEONIDA_RT_WHOLE=structures` on any card; unset, on an AMD card on Windows (`radeon`) with `memory` bytes of its
/// own from [`WHOLE_FROM`] on.
///
/// On an RX 7600 under Windows 10 another port lost the card (`0x887A0006`) at the world's first frames in 70 to 75 %
/// of its starts into a house with this memory reserved, and kept it in 6 of 6 with it whole, where the positions'
/// pool or the geometry whole changed nothing; no chunk had been unmapped by then. A later build of that port lost it
/// again with every buffer whole: it makes the loss rarer, it does not end it. What it costs, measured here: the title
/// asks for 516 MB of it and builds in 100 to 149 MB, so about 0.4 GB more of the card's memory. An 8 to 12 GB card
/// would take that from its textures, so there it is only done when asked. It also saves the 5 to 15 mappings a frame
/// this memory otherwise takes. The structures are the same.
// Adapted: see docs/credits.md.
fn structures_whole_for(asked: Option<&str>, radeon: bool, memory: u64) -> bool {
    match asked.map(str::trim).filter(|v| !v.is_empty()) {
        Some(asked) => asks_structures(asked),
        None => radeon && memory >= WHOLE_FROM,
    }
}

/// [`structures_whole_for`] on this run and card, said once where it is so.
fn structures_whole(host: &crate::host::Host) -> bool {
    static WHOLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WHOLE.get_or_init(|| {
        let asked = std::env::var(RT_WHOLE).ok();
        let whole = structures_whole_for(asked.as_deref(), crate::radeon::on_windows().is_some(), host.adapter_memory());
        if whole {
            tracing::info!(
                "ray tracing's structure memory is made whole, not mapped where it is used (LEONIDA_RT_WHOLE=structures; \
                 by default on an AMD card of 16 GB or more, LEONIDA_RT_WHOLE=0: reserved)"
            );
        }
        whole
    })
}

/// A buffer of `class` was made whole where a reserved one was asked for (counted).
pub(crate) fn whole(class: Class) {
    WHOLE[class as usize].fetch_add(1, Ordering::Relaxed);
}

/// Round a non-empty byte width up to whole chunks without overflowing.
fn round_up_to_chunk(size: u64, chunk: u64) -> Option<u64> {
    if chunk == 0 {
        return None;
    }
    let size = size.max(1);
    let remainder = size % chunk;
    if remainder == 0 {
        Some(size)
    } else {
        size.checked_add(chunk - remainder)
    }
}

/// The inclusive chunk range touched by a byte span, clamped to the buffer.
fn span_chunks(width: u64, chunk: u64, at: u64, len: u64) -> Option<(u32, u32)> {
    if chunk == 0 || at >= width {
        return None;
    }
    // A zero-length use still holds the byte at `at`. Saturation makes an
    // oversized range cover the remaining buffer instead of wrapping back
    // to an earlier chunk.
    let end = at.saturating_add(len.max(1)).min(width);
    Some(((at / chunk) as u32, ((end - 1) / chunk) as u32))
}

impl Sparse {
    /// A reserved buffer of `size` bytes (on `chunk`, whole tiles) starting in `state`, with
    /// unordered access, nothing mapped. `None` below the tiled resources tier its class needs
    /// ([`Class::tier`]) or where it cannot be made (said once): the caller makes the buffer
    /// whole.
    pub(crate) fn new(size: u64, chunk: u64, state: D3D12_RESOURCE_STATES, class: Class) -> Option<Arc<Sparse>> {
        let host = crate::host::host()?;
        if tier(&host.device) < class.tier() || chunk == 0 || !chunk.is_multiple_of(TILE) {
            return None;
        }
        if class == Class::Structures && structures_whole(host) {
            return None;
        }
        let width = round_up_to_chunk(size, chunk)?;
        if width / chunk > u64::from(u32::MAX) {
            return None;
        }
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: width,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a buffer.
        let r = unsafe { host.device.CreateReservedResource(&desc, state, None, &mut made) };
        let Some(resource) = r.as_ref().ok().and(made) else {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                tracing::warn!(error = ?r.err(), size, "a reserved buffer could not be made: made whole instead (said once)");
            });
            return None;
        };
        let id = {
            let mut r = registry();
            let id = r.next;
            r.next += 1;
            r.buffers.insert(
                id,
                Entry { resource: resource.clone(), chunk, width, class, chunks: BTreeMap::new(), dead: false },
            );
            id
        };
        BUFFERS[class as usize].fetch_add(1, Ordering::Relaxed);
        RESERVED[class as usize].fetch_add(width, Ordering::Relaxed);
        Some(Arc::new(Sparse { id, resource, width, chunk, class }))
    }

    /// The buffer (its width the size asked for, on its chunk).
    pub(crate) fn resource(&self) -> &ID3D12Resource {
        &self.resource
    }

    /// A span of the `len` bytes at `at` (from its start): every chunk they touch counts a user
    /// more, and one with no memory takes a piece of a heap now. `None` (counted, said once)
    /// where a piece cannot be had: nothing is taken. `None` too for bytes past its end (not
    /// reached: its users' ranges lie in it).
    pub(crate) fn span(self: &Arc<Self>, at: u64, len: u64) -> Option<Span> {
        let (first, last) = span_chunks(self.width, self.chunk, at, len)?;
        let host = crate::host::host()?;
        let mut r = registry();
        let Registry { buffers, to_map, .. } = &mut *r;
        let entry = buffers.get_mut(&self.id)?;
        for c in first..=last {
            if let Some(k) = entry.chunks.get_mut(&c) {
                k.users += 1;
                k.idle_at = None;
                continue;
            }
            match crate::heaps::tiles(&host.device, crate::heaps::Kind::Card, self.class.pool(), self.chunk) {
                Some(tiles) => {
                    entry.chunks.insert(c, Chunk { users: 1, tiles, mapped: false, idle_at: None });
                    to_map.insert((self.id, c));
                    HELD[self.class as usize].fetch_add(self.chunk, Ordering::Relaxed);
                }
                None => {
                    if c > first {
                        release(&mut r, self.id, first, c - 1);
                    }
                    REFUSED[self.class as usize].fetch_add(1, Ordering::Relaxed);
                    static SAID: std::sync::Once = std::sync::Once::new();
                    SAID.call_once(|| {
                        tracing::warn!(
                            bytes = self.chunk,
                            "no heap memory for a chunk of a reserved buffer: what would use it is refused (said once, \
                             counted)"
                        );
                    });
                    return None;
                }
            }
        }
        if !r.to_map.is_empty() {
            PENDING.store(true, Ordering::Release);
        }
        Some(Span { sparse: self.clone(), first, last })
    }
}

impl Drop for Sparse {
    /// Its chunks that are not mapped give their pieces back now; those mapped are mapped to
    /// NULL at the next [`send`], and the buffer goes then. (No span of it is left: each holds
    /// it.)
    fn drop(&mut self) {
        let ended = {
            let mut r = registry();
            let Some(entry) = r.buffers.get_mut(&self.id) else { return };
            let before = entry.chunks.len() as u64;
            entry.chunks.retain(|_, k| k.mapped);
            let freed = before - entry.chunks.len() as u64;
            HELD[self.class as usize].fetch_sub(freed * self.chunk, Ordering::Relaxed);
            if entry.chunks.is_empty() {
                RESERVED[self.class as usize].fetch_sub(self.width, Ordering::Relaxed);
                BUFFERS[self.class as usize].fetch_sub(1, Ordering::Relaxed);
                r.buffers.remove(&self.id).map(|e| e.resource)
            } else {
                entry.dead = true;
                r.dead.push((self.id, crate::host::started(), crate::frame::current()));
                PENDING.store(true, Ordering::Release);
                None
            }
        };
        // (a submission running now may have used it)
        if let Some(resource) = ended {
            crate::host::retire(resource);
        }
    }
}

impl Span {
    /// Its chunks: the buffer's id, the first and the last.
    pub(crate) fn chunks(&self) -> (u64, u32, u32) {
        (self.sparse.id, self.first, self.last)
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        release(&mut registry(), self.sparse.id, self.first, self.last);
    }
}

/// Chunks `first` to `last` of buffer `id` count a user less (under [`SPARSE`]'s lock). One
/// left with none gives its piece back if it is not mapped (nothing on a queue maps it), else
/// stands idle from now.
fn release(r: &mut Registry, id: u64, first: u32, last: u32) {
    let Registry { buffers, to_map, idle, .. } = r;
    let Some(entry) = buffers.get_mut(&id) else { return };
    let now = crate::host::now_us();
    for c in first..=last {
        let Some(k) = entry.chunks.get_mut(&c) else { continue };
        k.users = k.users.saturating_sub(1);
        if k.users > 0 {
            continue;
        }
        if k.mapped {
            k.idle_at = Some(now);
            idle.push_back((now, id, c));
            PENDING.store(true, Ordering::Release);
        } else {
            entry.chunks.remove(&c);
            to_map.remove(&(id, c));
            HELD[entry.class as usize].fetch_sub(entry.chunk, Ordering::Relaxed);
        }
    }
}

/// A mapping to send: tiles of `resource` from `tile`, `tiles` of them, to a heap's tiles from
/// the second of `heap`, or to NULL.
struct Op {
    resource: ID3D12Resource,
    tile: u32,
    tiles: u32,
    heap: Option<(ID3D12Heap, u32)>,
}

/// The variable of [`ray_tracing_stays_mapped`].
const RT_STAYS_MAPPED: &str = "LEONIDA_RT_STAYS_MAPPED";

/// The frames an ended ray-tracing buffer keeps its chunks past the submissions started before its end.
const ENDED_FRAMES: u64 = 4;

/// `LEONIDA_RT_STAYS_MAPPED`, on by default on an AMD card on Windows: no idle chunk of a ray-tracing buffer that lives
/// (its structures, their positions) is mapped to NULL, and those of one that ended only once the submissions started
/// before its end have finished, and [`ENDED_FRAMES`] more. The structures, and so the picture, are the same.
///
/// Another port saw an RX 9060 XT lose the card (`0x887A0006`) in the rays of 3592426e3e9142d8 in 3 of 4 runs of the same
/// teleports, and in none with this; players on the RX 6000 to 9000 name the same program, ours too. It held 971 MB for
/// ray tracing there, 934 without. Not tried on an AMD card here.
// Adapted: see docs/credits.md.
fn ray_tracing_stays_mapped() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = stays_mapped_for(std::env::var(RT_STAYS_MAPPED).ok().as_deref(), crate::radeon::on_windows().is_some());
        if on {
            tracing::info!(
                "ray tracing: idle memory of the structures alive stays theirs, that of ended ones waits for their submissions \
                 and {ENDED_FRAMES} frames ({RT_STAYS_MAPPED}; 0 turns it off)"
            );
        }
        on
    })
}

/// [`ray_tracing_stays_mapped`] for the variable's value `asked` and the card's default.
fn stays_mapped_for(asked: Option<&str>, by_default: bool) -> bool {
    match asked.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "on" | "true" | "yes") => true,
        Some("0" | "off" | "false" | "no") => false,
        _ => by_default,
    }
}

/// Whether the chunks of a buffer of `class` stay mapped while it lives, with [`ray_tracing_stays_mapped`] `on`.
fn stays_mapped(on: bool, class: Class) -> bool {
    on && class != Class::Geometry
}

/// Whether the chunks of a buffer that ended after the submission `ended.0` was started, in the frame `ended.1`, may go.
fn may_end(ended: (u64, u64), finished: u64, frame: u64) -> bool {
    finished >= ended.0 && frame >= ended.1.saturating_add(ENDED_FRAMES)
}

/// The buffers' queue operations, ahead of the lists of the submission being prepared
/// (`Host::submit`, under the submission lock): every taken chunk mapped; every chunk idle for
/// [`idle_timeout`], and every mapped chunk of a buffer that ended, mapped to NULL, its piece going
/// back once this submission has finished (and an ended buffer with it).
pub(crate) fn send(host: &crate::host::Host) {
    if !PENDING.load(Ordering::Acquire) {
        return;
    }
    let now = crate::host::now_us();
    let fast = crate::perf_flags::sparse_fast_idle();
    // (the card's figures take locks of their own: not under the registry's)
    let oldest = if fast { registry().idle.front().map(|f| f.0) } else { None };
    let idle_us =
        idle_timeout(fast, now, oldest, || crate::cardmem::figures().is_some_and(|f| f.over_budget()));
    let keeps = ray_tracing_stays_mapped();
    let (finished, frame) = (crate::host::finished(), crate::frame::current());
    let (mut maps, mut unmaps) = (Vec::new(), Vec::new());
    // Whether a chunk of the pieces' buffers is among those mapped (module comment).
    let mut geometry = false;
    let mut back: Vec<crate::heaps::Tiles> = Vec::new();
    let mut ended: Vec<ID3D12Resource> = Vec::new();
    {
        let mut r = registry();
        let Registry { buffers, to_map, idle, dead, .. } = &mut *r;
        for (id, c) in std::mem::take(to_map) {
            let Some(e) = buffers.get_mut(&id) else { continue };
            let Some(k) = e.chunks.get_mut(&c) else { continue };
            if k.mapped {
                continue;
            }
            k.mapped = true;
            geometry |= e.class == Class::Geometry;
            let tiles = (e.chunk / TILE) as u32;
            maps.push(Op {
                resource: e.resource.clone(),
                tile: c * tiles,
                tiles,
                heap: Some((k.tiles.heap().clone(), (k.tiles.at() / TILE) as u32)),
            });
            MAPPED[e.class as usize].fetch_add(1, Ordering::Relaxed);
            MAPS[e.class as usize].fetch_add(1, Ordering::Relaxed);
        }
        while let Some(&(at, id, c)) = idle.front() {
            if at + idle_us > now {
                break;
            }
            idle.pop_front();
            let Some(e) = buffers.get_mut(&id).filter(|e| !e.dead) else { continue };
            if !e.chunks.get(&c).is_some_and(|k| k.mapped && k.users == 0 && k.idle_at == Some(at)) {
                continue;
            }
            // (It goes with its buffer.)
            if stays_mapped(keeps, e.class) {
                continue;
            }
            let Some(k) = e.chunks.remove(&c) else { continue };
            let tiles = (e.chunk / TILE) as u32;
            unmaps.push(Op { resource: e.resource.clone(), tile: c * tiles, tiles, heap: None });
            back.push(k.tiles);
            EARLY.fetch_add(u64::from(at + IDLE_US > now), Ordering::Relaxed);
            let class = e.class as usize;
            MAPPED[class].fetch_sub(1, Ordering::Relaxed);
            UNMAPS[class].fetch_add(1, Ordering::Relaxed);
            HELD[class].fetch_sub(e.chunk, Ordering::Relaxed);
        }
        for (id, after, at_frame) in std::mem::take(dead) {
            if buffers.get(&id).is_some_and(|e| stays_mapped(keeps, e.class)) && !may_end((after, at_frame), finished, frame) {
                dead.push((id, after, at_frame));
                continue;
            }
            let Some(e) = buffers.remove(&id) else { continue };
            let (tiles, class) = ((e.chunk / TILE) as u32, e.class as usize);
            for (c, k) in e.chunks {
                unmaps.push(Op { resource: e.resource.clone(), tile: c * tiles, tiles, heap: None });
                back.push(k.tiles);
                MAPPED[class].fetch_sub(1, Ordering::Relaxed);
                UNMAPS[class].fetch_add(1, Ordering::Relaxed);
                HELD[class].fetch_sub(e.chunk, Ordering::Relaxed);
            }
            RESERVED[class].fetch_sub(e.width, Ordering::Relaxed);
            BUFFERS[class].fetch_sub(1, Ordering::Relaxed);
            ended.push(e.resource);
        }
        PENDING.store(!to_map.is_empty() || !idle.is_empty() || !dead.is_empty(), Ordering::Release);
    }
    // Sorted and grouped before the graphics queue's lock is taken.
    if !unmaps.is_empty() {
        let mappings = prepare(&mut unmaps);
        host.tiles_send(true, |queue| update(queue, &mappings));
    }
    if !maps.is_empty() {
        let mappings = prepare(&mut maps);
        host.tiles_send(false, |queue| update(queue, &mappings));
    }
    if geometry {
        host.geometry_tiles_sent();
    }
    // The buffers before their pieces: no buffer left maps a piece given back.
    if !back.is_empty() || !ended.is_empty() {
        crate::host::retire((ended, back));
    }
}

/// The arrays of one `UpdateTileMappings`: `group`, ops of one buffer and heap.
struct Mapping<'a> {
    group: &'a [Op],
    coords: Vec<D3D12_TILED_RESOURCE_COORDINATE>,
    sizes: Vec<D3D12_TILE_REGION_SIZE>,
    flags: Vec<D3D12_TILE_RANGE_FLAGS>,
    offsets: Vec<u32>,
    counts: Vec<u32>,
}

/// `ops` grouped by buffer and heap (to NULL: a buffer), each group's arrays
/// made: the CPU work of [`update`], done before the graphics queue's lock.
fn prepare(ops: &mut [Op]) -> Vec<Mapping<'_>> {
    let key = |o: &Op| (o.resource.as_raw() as usize, o.heap.as_ref().map_or(0, |h| h.0.as_raw() as usize));
    ops.sort_by_key(key);
    let mut mappings = Vec::new();
    for group in ops.chunk_by(|a, b| key(a) == key(b)) {
        let coords: Vec<D3D12_TILED_RESOURCE_COORDINATE> =
            group.iter().map(|o| D3D12_TILED_RESOURCE_COORDINATE { X: o.tile, Y: 0, Z: 0, Subresource: 0 }).collect();
        let sizes: Vec<D3D12_TILE_REGION_SIZE> =
            group.iter().map(|o| D3D12_TILE_REGION_SIZE { NumTiles: o.tiles, UseBox: false.into(), ..Default::default() }).collect();
        let flags: Vec<D3D12_TILE_RANGE_FLAGS> = group
            .iter()
            .map(|o| if o.heap.is_some() { D3D12_TILE_RANGE_FLAG_NONE } else { D3D12_TILE_RANGE_FLAG_NULL })
            .collect();
        let offsets: Vec<u32> = group.iter().map(|o| o.heap.as_ref().map_or(0, |h| h.1)).collect();
        let counts: Vec<u32> = group.iter().map(|o| o.tiles).collect();
        mappings.push(Mapping { group, coords, sizes, flags, offsets, counts });
    }
    mappings
}

/// `mappings` on `queue`: one `UpdateTileMappings` each.
fn update(queue: &ID3D12CommandQueue, mappings: &[Mapping<'_>]) {
    for m in mappings {
        let n = m.group.len() as u32;
        // SAFETY: our queue, a live reserved buffer and heap; arrays of `n` each; the regions lie
        // in the buffer and the heap ranges in the heap (pieces of it).
        unsafe {
            queue.UpdateTileMappings(
                &m.group[0].resource,
                n,
                Some(m.coords.as_ptr()),
                Some(m.sizes.as_ptr()),
                m.group[0].heap.as_ref().map(|h| &h.0),
                n,
                Some(m.flags.as_ptr()),
                Some(m.offsets.as_ptr()),
                Some(m.counts.as_ptr()),
                D3D12_TILE_MAPPING_FLAG_NONE,
            );
        }
    }
}

/// A class's counts for the ray-tracing report.
#[cfg(feature = "diagnostics")]
pub(crate) struct Counts {
    /// The device's tiled resources tier (0: none, or not asked yet).
    pub(crate) tier: i32,
    /// Reserved buffers alive, their bytes, bytes with memory (chunks taken or mapped), chunks
    /// mapped.
    pub(crate) buffers: u64,
    pub(crate) reserved: u64,
    pub(crate) held: u64,
    pub(crate) mapped: u64,
    /// Since the start: buffers made whole in place of reserved ones, spans refused for want
    /// of heap memory.
    pub(crate) whole: u64,
    pub(crate) refused: u64,
    /// Since the last report: chunks mapped, unmapped.
    pub(crate) maps: u64,
    pub(crate) unmaps: u64,
}

/// [`Counts`] of `class` (the report takes those since the last).
#[cfg(feature = "diagnostics")]
pub(crate) fn counts(class: Class) -> Counts {
    let i = class as usize;
    let get = |a: &[AtomicU64; CLASSES]| a[i].load(Ordering::Relaxed);
    Counts {
        tier: TIER.load(Ordering::Relaxed).max(0),
        buffers: get(&BUFFERS),
        reserved: get(&RESERVED),
        held: get(&HELD),
        mapped: get(&MAPPED),
        whole: get(&WHOLE),
        refused: get(&REFUSED),
        maps: MAPS[i].swap(0, Ordering::Relaxed),
        unmaps: UNMAPS[i].swap(0, Ordering::Relaxed),
    }
}

#[cfg(test)]
mod span_tests {
    use super::{round_up_to_chunk, span_chunks};

    #[test]
    fn rounds_nonempty_width_without_overflow() {
        assert_eq!(round_up_to_chunk(0, 4), Some(4));
        assert_eq!(round_up_to_chunk(4, 4), Some(4));
        assert_eq!(round_up_to_chunk(5, 4), Some(8));
        assert_eq!(round_up_to_chunk(u64::MAX, 4), None);
        assert_eq!(round_up_to_chunk(1, 0), None);
    }

    #[test]
    fn span_uses_one_byte_for_zero_length_and_clamps_to_width() {
        assert_eq!(span_chunks(16, 4, 3, 0), Some((0, 0)));
        assert_eq!(span_chunks(16, 4, 3, 2), Some((0, 1)));
        assert_eq!(span_chunks(16, 4, 12, 100), Some((3, 3)));
        assert_eq!(span_chunks(16, 4, 16, 1), None);
    }

    #[test]
    fn overflowing_span_end_saturates_at_buffer_end() {
        assert_eq!(span_chunks(16, 4, 15, u64::MAX), Some((3, 3)));
        assert_eq!(span_chunks(16, 4, 8, u64::MAX), Some((2, 3)));
    }
}

#[cfg(test)]
mod whole_tests {
    use super::{WHOLE_FROM, structures_whole_for as whole};

    const GB16: u64 = 16_368 << 20;
    const GB12: u64 = 12_272 << 20;

    #[test]
    fn a_radeon_of_16_gb_or_more_has_its_structure_memory_whole_and_no_other_card() {
        assert!(whole(None, true, GB16));
        assert!(!whole(None, true, GB12) && !whole(None, true, 8_176 << 20) && !whole(None, true, 0));
        assert!(!whole(None, false, GB16), "an NVIDIA or Intel card, or Wine: reserved, as before");
        assert!(!whole(None, false, 24 << 30));
        assert!(whole(None, true, WHOLE_FROM) && !whole(None, true, WHOLE_FROM - 1));
    }

    #[test]
    fn the_switch_goes_before_the_card() {
        assert!(whole(Some("structures"), false, 0) && whole(Some(" Structures "), true, 0));
        // Off; and on, which makes every class whole by the tier (`tier`), as it did.
        for value in ["0", "off", "1", "on"] {
            assert!(!whole(Some(value), true, GB16), "{value}");
        }
        assert!(whole(Some(""), true, GB16), "empty is unset");
    }
}

#[cfg(test)]
mod idle_tests {
    use super::{IDLE_US, PRESSURE_IDLE_US, idle_timeout};

    #[test]
    fn the_idle_time_shortens_only_with_the_switch_and_over_the_budget() {
        let at = 100;
        let of = |on, age, over| idle_timeout(on, at + age, Some(at), || over);
        assert_eq!(idle_timeout(false, at + IDLE_US, Some(at), || unreachable!()), IDLE_US);
        assert_eq!(idle_timeout(true, at, None, || unreachable!()), IDLE_US);
        assert_eq!(idle_timeout(true, at + PRESSURE_IDLE_US - 1, Some(at), || unreachable!()), IDLE_US);
        assert_eq!(of(true, PRESSURE_IDLE_US, false), IDLE_US);
        assert_eq!(of(true, PRESSURE_IDLE_US, true), PRESSURE_IDLE_US);
        assert_eq!(of(true, IDLE_US, false), IDLE_US);
    }
}

#[cfg(test)]
mod stays_mapped_tests {
    use super::{Class, ENDED_FRAMES, may_end, stays_mapped, stays_mapped_for};

    #[test]
    fn ray_tracing_keeps_its_memory_on_amd_cards_unless_told_otherwise() {
        for unset in [None, Some(""), Some("auto")] {
            assert_eq!([true, false].map(|radeon| stays_mapped_for(unset, radeon)), [true, false], "{unset:?}");
        }
        assert!(!stays_mapped_for(Some(" OFF "), true) && !stays_mapped_for(Some("0"), true) && stays_mapped_for(Some("1"), false));
        assert_eq!([Class::Positions, Class::Structures, Class::Geometry].map(|c| stays_mapped(true, c)), [true, true, false]);
        assert!(!stays_mapped(false, Class::Structures));
    }

    #[test]
    fn an_ended_buffers_memory_waits_for_its_submissions_and_some_frames() {
        assert!(!may_end((10, 100), 9, 100 + ENDED_FRAMES), "a submission started before its end runs");
        assert!(!may_end((10, 100), 10, 99 + ENDED_FRAMES));
        assert!(may_end((10, 100), 10, 100 + ENDED_FRAMES));
        assert!(!may_end((0, u64::MAX), 1, 1));
    }
}
