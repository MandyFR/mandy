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
//! back at once: nothing on a queue maps it. A mapped chunk with no user for [`IDLE_US`] (a
//! quarter of a second while the card's use is past its target, [`idle_us`]) is unmapped: a structure freed and another built in its place a frame later costs no queue
//! operation.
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
/// The same while the card's use is past its target (`crate::cardmem`), by default
/// (`LEONIDA_PIECE_IDLE_TIGHT_MS`): an empty chunk's memory is what the card lacks then, and a
/// quarter of a second still spares the chunks a structure freed and built again a frame later,
/// or a piece released and made again. Under the target the time stays [`IDLE_US`].
const IDLE_TIGHT_MS_DEFAULT: u64 = 250;
/// The bounds `LEONIDA_PIECE_IDLE_TIGHT_MS` is held in (0 aside: off).
const IDLE_TIGHT_MS_LEAST: u64 = 50;

/// The idle time under pressure from `LEONIDA_PIECE_IDLE_TIGHT_MS`'s value, in microseconds:
/// unset, empty or not a number, the default; `0` or `off`, none (the time stays [`IDLE_US`]);
/// else held between [`IDLE_TIGHT_MS_LEAST`] and [`IDLE_US`].
fn idle_tight_us_of(value: Option<&str>) -> Option<u64> {
    let said = value.map(str::trim).filter(|v| !v.is_empty());
    let ms = match said {
        None => IDLE_TIGHT_MS_DEFAULT,
        Some(v) if v == "0" || v.eq_ignore_ascii_case("off") => return None,
        Some(v) => v.parse::<u64>().unwrap_or(IDLE_TIGHT_MS_DEFAULT),
    };
    Some((ms * 1000).clamp(IDLE_TIGHT_MS_LEAST * 1000, IDLE_US))
}

/// `LEONIDA_PIECE_IDLE_TIGHT_MS`, read once ([`idle_tight_us_of`]).
fn idle_tight_us() -> Option<u64> {
    static US: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *US.get_or_init(|| {
        let raw = std::env::var("LEONIDA_PIECE_IDLE_TIGHT_MS").ok();
        let us = idle_tight_us_of(raw.as_deref());
        tracing::info!(
            tight_ms = us.map_or(0, |us| us / 1000),
            idle_ms = IDLE_US / 1000,
            source = crate::perf_flags::source(raw.as_deref().is_some_and(|v| !v.trim().is_empty())),
            "reserved buffers: a chunk with no user is unmapped after idle_ms, after tight_ms while the card's use is \
             past its target (0: never sooner) (LEONIDA_PIECE_IDLE_TIGHT_MS)"
        );
        us
    })
}

/// How long a chunk with no user stands mapped, by whether the card's use is past its target
/// (`tight`) and the time under pressure (`None`: none, [`IDLE_US`] always).
fn idle_us(tight: bool, tight_us: Option<u64>) -> u64 {
    match tight_us {
        Some(us) if tight => us,
        _ => IDLE_US,
    }
}

/// The chunks of `idle` (each: when its last user went, its buffer, its index; oldest first)
/// that are due at `now` after `idle_for`, taken off it: each one `still` says is still mapped
/// with no user and idle since that time. One used again since (a user more, or idle from a
/// later time) is passed over: its entry is stale, and a later one stands for it if it is idle
/// again. Stops at the first entry not due yet (the rest are later).
fn due(
    idle: &mut VecDeque<(u64, u64, u32)>,
    now: u64,
    idle_for: u64,
    mut still: impl FnMut(u64, u32, u64) -> bool,
) -> Vec<(u64, u64, u32)> {
    let mut out = Vec::new();
    while let Some(&(at, id, c)) = idle.front() {
        if at.saturating_add(idle_for) > now {
            break;
        }
        idle.pop_front();
        if still(id, c, at) {
            out.push((at, id, c));
        }
    }
    out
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
    /// The bytes asked for ([`USED`]).
    bytes: u64,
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
/// buffers ended with chunks mapped.
struct Registry {
    buffers: BTreeMap<u64, Entry>,
    next: u64,
    to_map: BTreeSet<(u64, u32)>,
    idle: VecDeque<(u64, u64, u32)>,
    dead: Vec<u64>,
    /// Chunks unmapped for idleness less than [`REMAP_SOON_US`] ago, with that time: one
    /// taken again meanwhile is counted ([`REMAPS_SOON`]).
    unmapped: BTreeMap<(u64, u32), u64>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Registry {}

static SPARSE: Mutex<Registry> =
    Mutex::new(Registry {
        buffers: BTreeMap::new(),
        next: 0,
        to_map: BTreeSet::new(),
        idle: VecDeque::new(),
        dead: Vec::new(),
        unmapped: BTreeMap::new(),
    });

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
/// Per [`Class`]: the bytes the live spans asked for (what the chunks' users use of them).
static USED: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
/// Per [`Class`], since the start: the bytes of chunks unmapped for idleness (given back to the
/// heaps), and of them those unmapped sooner for the card's pressure ([`idle_us`]).
static GIVEN: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static GIVEN_TIGHT: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
/// Since the last INFO line ([`summary`]): `UpdateTileMappings` calls and the ranges they
/// carried, and the ranges merged into a neighbour ([`merge`]).
static CALLS: AtomicU64 = AtomicU64::new(0);
static RANGES: AtomicU64 = AtomicU64::new(0);
static MERGED: AtomicU64 = AtomicU64::new(0);
/// A chunk mapped again less than this after it was unmapped for idleness goes back and forth
/// (the idle time too short for its use, under pressure): counted, [`REMAPS_SOON`].
const REMAP_SOON_US: u64 = 1_000_000;
/// Since the last INFO line ([`summary`]): chunks mapped again within [`REMAP_SOON_US`] of
/// their unmapping.
static REMAPS_SOON: AtomicU64 = AtomicU64::new(0);

/// Whether a chunk taken at `now`, unmapped for idleness at `unmapped` (`None`: not lately),
/// is mapped again soon after ([`REMAP_SOON_US`]).
fn remapped_soon(unmapped: Option<u64>, now: u64) -> bool {
    unmapped.is_some_and(|at| now.saturating_sub(at) < REMAP_SOON_US)
}

/// Per [`Class`]: chunks mapped and unmapped since the last INFO line ([`summary`]).
static MAPS_SAID: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];
static UNMAPS_SAID: [AtomicU64; CLASSES] = [const { AtomicU64::new(0) }; CLASSES];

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
    if tier >= D3D12_TILED_RESOURCES_TIER_1.0 && leonida_core::switch::on("LEONIDA_RT_WHOLE") {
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

    /// The first of `ranges` (bytes at, length) whose every chunk has memory now (taken or
    /// mapped, used or idle): a span of it maps nothing new, and an idle chunk it lies on is
    /// kept. One look under the lock for all of them (`crate::pieces` `held_fit`).
    pub(crate) fn first_held(&self, ranges: &[(u64, u64)]) -> Option<usize> {
        let r = registry();
        let entry = r.buffers.get(&self.id)?;
        ranges.iter().position(|&(at, len)| {
            span_chunks(self.width, self.chunk, at, len)
                .is_some_and(|(first, last)| (first..=last).all(|c| entry.chunks.contains_key(&c)))
        })
    }

    /// A span of the `len` bytes at `at` (from its start): every chunk they touch counts a user
    /// more, and one with no memory takes a piece of a heap now. `None` (counted, said once)
    /// where a piece cannot be had: nothing is taken. `None` too for bytes past its end (not
    /// reached: its users' ranges lie in it).
    pub(crate) fn span(self: &Arc<Self>, at: u64, len: u64) -> Option<Span> {
        let (first, last) = span_chunks(self.width, self.chunk, at, len)?;
        let host = crate::host::host()?;
        let mut r = registry();
        let Registry { buffers, to_map, unmapped, .. } = &mut *r;
        let entry = buffers.get_mut(&self.id)?;
        for c in first..=last {
            if let Some(k) = entry.chunks.get_mut(&c) {
                k.users += 1;
                k.idle_at = None;
                continue;
            }
            match crate::heaps::tiles(&host.device, crate::heaps::Kind::Card, self.class.pool(), self.chunk) {
                Some(tiles) => {
                    if !unmapped.is_empty() && remapped_soon(unmapped.remove(&(self.id, c)), crate::host::now_us()) {
                        REMAPS_SOON.fetch_add(1, Ordering::Relaxed);
                    }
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
        USED[self.class as usize].fetch_add(len, Ordering::Relaxed);
        Some(Span { sparse: self.clone(), first, last, bytes: len })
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
                r.dead.push(self.id);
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
        USED[self.sparse.class as usize].fetch_sub(self.bytes, Ordering::Relaxed);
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

/// The buffers' queue operations, ahead of the lists of the submission being prepared
/// (`Host::submit`, under the submission lock): every taken chunk mapped; every chunk idle for
/// [`IDLE_US`] (sooner while the card's use is past its target, [`idle_us`]), and every mapped chunk of a buffer that ended, mapped to NULL, its piece going
/// back once this submission has finished (and an ended buffer with it).
pub(crate) fn send(host: &crate::host::Host) {
    summary();
    if !PENDING.load(Ordering::Acquire) {
        return;
    }
    let now = crate::host::now_us();
    // The card's figures (this frame's, `crate::cardmem::figures`), read before the lock: only
    // the heaps' lock is taken under it (module comment).
    let tight_us = idle_tight_us();
    let tight = tight_us.is_some() && crate::cardmem::figures().is_some_and(|f| f.used > f.target());
    let (mut maps, mut unmaps) = (Vec::new(), Vec::new());
    // Whether a chunk of the pieces' buffers is among those mapped (module comment).
    let mut geometry = false;
    let mut back: Vec<crate::heaps::Tiles> = Vec::new();
    let mut ended: Vec<ID3D12Resource> = Vec::new();
    {
        let mut r = registry();
        let Registry { buffers, to_map, idle, dead, unmapped, .. } = &mut *r;
        // Only the chunks unmapped less than a second ago are kept.
        unmapped.retain(|_, at| remapped_soon(Some(*at), now));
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
            MAPS_SAID[e.class as usize].fetch_add(1, Ordering::Relaxed);
        }
        let idle_for = idle_us(tight, tight_us);
        let gone = due(idle, now, idle_for, |id, c, at| {
            buffers.get(&id).filter(|e| !e.dead).is_some_and(|e| {
                e.chunks.get(&c).is_some_and(|k| k.mapped && k.users == 0 && k.idle_at == Some(at))
            })
        });
        for (at, id, c) in gone {
            let Some(e) = buffers.get_mut(&id) else { continue };
            let Some(k) = e.chunks.remove(&c) else { continue };
            let tiles = (e.chunk / TILE) as u32;
            unmaps.push(Op { resource: e.resource.clone(), tile: c * tiles, tiles, heap: None });
            back.push(k.tiles);
            let class = e.class as usize;
            MAPPED[class].fetch_sub(1, Ordering::Relaxed);
            UNMAPS[class].fetch_add(1, Ordering::Relaxed);
            UNMAPS_SAID[class].fetch_add(1, Ordering::Relaxed);
            HELD[class].fetch_sub(e.chunk, Ordering::Relaxed);
            GIVEN[class].fetch_add(e.chunk, Ordering::Relaxed);
            unmapped.insert((id, c), now);
            if at.saturating_add(IDLE_US) > now {
                GIVEN_TIGHT[class].fetch_add(e.chunk, Ordering::Relaxed);
            }
        }
        for id in std::mem::take(dead) {
            let Some(e) = buffers.remove(&id) else { continue };
            let (tiles, class) = ((e.chunk / TILE) as u32, e.class as usize);
            for (c, k) in e.chunks {
                unmaps.push(Op { resource: e.resource.clone(), tile: c * tiles, tiles, heap: None });
                back.push(k.tiles);
                MAPPED[class].fetch_sub(1, Ordering::Relaxed);
                UNMAPS[class].fetch_add(1, Ordering::Relaxed);
                UNMAPS_SAID[class].fetch_add(1, Ordering::Relaxed);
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

/// The arrays of one `UpdateTileMappings`: `group`, ops of one buffer and heap, as ranges
/// (neighbours merged, [`merge`]).
struct Mapping<'a> {
    group: &'a [Op],
    coords: Vec<D3D12_TILED_RESOURCE_COORDINATE>,
    sizes: Vec<D3D12_TILE_REGION_SIZE>,
    flags: Vec<D3D12_TILE_RANGE_FLAGS>,
    offsets: Vec<u32>,
    counts: Vec<u32>,
}

/// `LEONIDA_TILE_MERGE` (on by default; `0`, `off`, `false` or `no` turn it off): the ranges of
/// one `UpdateTileMappings` that follow each other in the buffer, and in the heap where they are
/// mapped to one, go as one range. Smaller chunks (`crate::pieces` `LEONIDA_PIECE_CHUNK_KB`)
/// make more ranges for the same bytes; the calls stay one a buffer and heap. The mapping is
/// the same tile for tile.
fn merge_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let (on, set) = crate::perf_flags::default_on("LEONIDA_TILE_MERGE");
        tracing::info!(on, source = crate::perf_flags::source(set), "reserved buffers: neighbouring tile ranges merged (LEONIDA_TILE_MERGE)");
        on
    })
}

/// Ranges of one buffer and heap (each: the buffer's first tile, the tiles, and the heap's
/// first tile, `None` to NULL), in the buffer's order, with each range that starts where the
/// last ended, in the buffer and in the heap (or both to NULL), joined to it. The same tiles
/// map to the same heap tiles.
fn merge(mut ranges: Vec<(u32, u32, Option<u32>)>) -> Vec<(u32, u32, Option<u32>)> {
    ranges.sort_unstable_by_key(|r| r.0);
    let mut out: Vec<(u32, u32, Option<u32>)> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if let Some(last) = out.last_mut()
            && last.0.checked_add(last.1) == Some(r.0)
            && match (last.2, r.2) {
                (None, None) => true,
                (Some(a), Some(b)) => a.checked_add(last.1) == Some(b),
                _ => false,
            }
        {
            last.1 += r.1;
            continue;
        }
        out.push(r);
    }
    out
}

/// `ops` grouped by buffer and heap (to NULL: a buffer), each group's arrays
/// made: the CPU work of [`update`], done before the graphics queue's lock.
fn prepare(ops: &mut [Op]) -> Vec<Mapping<'_>> {
    let key = |o: &Op| (o.resource.as_raw() as usize, o.heap.as_ref().map_or(0, |h| h.0.as_raw() as usize));
    ops.sort_by_key(key);
    let merging = merge_on();
    let mut mappings = Vec::new();
    for group in ops.chunk_by(|a, b| key(a) == key(b)) {
        let mut ranges: Vec<(u32, u32, Option<u32>)> =
            group.iter().map(|o| (o.tile, o.tiles, o.heap.as_ref().map(|h| h.1))).collect();
        if merging {
            let before = ranges.len();
            ranges = merge(ranges);
            MERGED.fetch_add((before - ranges.len()) as u64, Ordering::Relaxed);
        }
        let coords: Vec<D3D12_TILED_RESOURCE_COORDINATE> =
            ranges.iter().map(|r| D3D12_TILED_RESOURCE_COORDINATE { X: r.0, Y: 0, Z: 0, Subresource: 0 }).collect();
        let sizes: Vec<D3D12_TILE_REGION_SIZE> =
            ranges.iter().map(|r| D3D12_TILE_REGION_SIZE { NumTiles: r.1, UseBox: false.into(), ..Default::default() }).collect();
        let flags: Vec<D3D12_TILE_RANGE_FLAGS> = ranges
            .iter()
            .map(|r| if r.2.is_some() { D3D12_TILE_RANGE_FLAG_NONE } else { D3D12_TILE_RANGE_FLAG_NULL })
            .collect();
        let offsets: Vec<u32> = ranges.iter().map(|r| r.2.unwrap_or(0)).collect();
        let counts: Vec<u32> = ranges.iter().map(|r| r.1).collect();
        CALLS.fetch_add(1, Ordering::Relaxed);
        RANGES.fetch_add(ranges.len() as u64, Ordering::Relaxed);
        mappings.push(Mapping { group, coords, sizes, flags, offsets, counts });
    }
    mappings
}

/// `mappings` on `queue`: one `UpdateTileMappings` each.
fn update(queue: &ID3D12CommandQueue, mappings: &[Mapping<'_>]) {
    for m in mappings {
        let n = m.coords.len() as u32;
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

/// The shortest time between two INFO lines of [`summary`], in microseconds.
const SUMMARY_EVERY_US: u64 = 30_000_000;

/// Every [`SUMMARY_EVERY_US`] (from [`send`], each submission; one atomic read otherwise), an
/// INFO line on the reserved buffers' memory while any is alive: per [`Class`], the bytes
/// mapped (chunks with memory) against those their users asked for; since the start, the bytes
/// unmapped for idleness (given back to the heaps), and of them those unmapped sooner for the
/// card's pressure; the card's heaps of placed buffers emptied and released (`crate::heaps`);
/// since the last line, the chunks mapped and unmapped and the mapping calls and ranges.
fn summary() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_us();
    let last = LAST.load(Ordering::Relaxed);
    if now < last.saturating_add(SUMMARY_EVERY_US)
        || LAST.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_err()
    {
        return;
    }
    if last == 0 || BUFFERS.iter().all(|b| b.load(Ordering::Relaxed) == 0) {
        return;
    }
    let mb = |b: u64| b >> 20;
    let get = |a: &[AtomicU64; CLASSES], c: Class| a[c as usize].load(Ordering::Relaxed);
    let class = |c: Class| {
        format!(
            "mapped {} MB, used {} MB, tiles given back to the heaps {} MB ({} MB sooner under pressure)",
            mb(get(&HELD, c)),
            mb(get(&USED, c)),
            mb(get(&GIVEN, c)),
            mb(get(&GIVEN_TIGHT, c)),
        )
    };
    let swap = |a: &AtomicU64| a.swap(0, Ordering::Relaxed);
    let [emptied, emptied_bytes] = crate::heaps::card_released();
    tracing::info!(
        "reserved buffers' memory: streamed geometry {} (chunks of {} KiB); ray tracing's structures {}; positions' \
         pool {}; (tiles given back free room in the heaps, not the card's memory: a heap of placed buffers goes \
         back only once empty) the card's heaps of placed buffers emptied and released since the start: {emptied} \
         ({} MB); since the last line: {} chunks mapped, {} unmapped, {} mapped again within a second of their \
         unmapping, {} mapping calls of {} ranges ({} neighbours merged)",
        class(Class::Geometry),
        crate::pieces::chunk() >> 10,
        class(Class::Structures),
        class(Class::Positions),
        mb(emptied_bytes),
        MAPS_SAID.iter().map(swap).sum::<u64>(),
        UNMAPS_SAID.iter().map(swap).sum::<u64>(),
        swap(&REMAPS_SOON),
        swap(&CALLS),
        swap(&RANGES),
        swap(&MERGED),
    );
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
mod idle_tests {
    use super::{IDLE_US, REMAP_SOON_US, VecDeque, due, idle_tight_us_of, idle_us, merge, remapped_soon};
    use std::collections::BTreeMap;

    const MS: u64 = 1000;

    #[test]
    fn the_time_under_pressure_is_a_quarter_second_by_default_and_can_be_turned_off() {
        assert_eq!(idle_tight_us_of(None), Some(250 * MS));
        assert_eq!(idle_tight_us_of(Some(" ")), Some(250 * MS));
        assert_eq!(idle_tight_us_of(Some("soon")), Some(250 * MS));
        assert_eq!(idle_tight_us_of(Some("500")), Some(500 * MS));
        assert_eq!(idle_tight_us_of(Some("0")), None);
        assert_eq!(idle_tight_us_of(Some("OFF")), None);
        // Held between 50 ms and the time without pressure.
        assert_eq!(idle_tight_us_of(Some("1")), Some(50 * MS));
        assert_eq!(idle_tight_us_of(Some("60000")), Some(IDLE_US));
        // Only under pressure, and only where it is on.
        let tight = idle_tight_us_of(None);
        assert_eq!(idle_us(false, tight), IDLE_US);
        assert_eq!(idle_us(true, tight), 250 * MS);
        assert_eq!(idle_us(true, None), IDLE_US);
    }

    /// A chunk's state for [`due`]'s `still`: its users and since when it
    /// is idle.
    type Chunks = BTreeMap<(u64, u32), (u32, Option<u64>)>;

    fn still(chunks: &Chunks) -> impl FnMut(u64, u32, u64) -> bool + '_ {
        |id, c, at| chunks.get(&(id, c)).is_some_and(|&(users, idle_at)| users == 0 && idle_at == Some(at))
    }

    #[test]
    fn an_idle_chunk_is_unmapped_after_a_quarter_second_under_pressure_and_two_seconds_otherwise() {
        let tight = idle_tight_us_of(None);
        let chunks: Chunks = BTreeMap::from([((7, 0), (0, Some(0))), ((7, 1), (0, Some(100 * MS)))]);
        // 300 ms on, no pressure: nothing is due, the queue stays.
        let mut idle = VecDeque::from([(0, 7, 0), (100 * MS, 7, 1)]);
        assert!(due(&mut idle, 300 * MS, idle_us(false, tight), still(&chunks)).is_empty());
        assert_eq!(idle.len(), 2);
        // Under pressure: the chunk idle for 300 ms goes, the one idle for 200 ms stays.
        assert_eq!(due(&mut idle, 300 * MS, idle_us(true, tight), still(&chunks)), vec![(0, 7, 0)]);
        assert_eq!(idle, VecDeque::from([(100 * MS, 7, 1)]));
        // Without pressure the other goes at two seconds after its last user.
        assert!(due(&mut idle, 2_099 * MS, idle_us(false, tight), still(&chunks)).is_empty());
        assert_eq!(due(&mut idle, 2_100 * MS, idle_us(false, tight), still(&chunks)), vec![(100 * MS, 7, 1)]);
        assert!(idle.is_empty());
    }

    #[test]
    fn a_chunk_used_again_is_not_unmapped_even_under_pressure() {
        let tight = idle_tight_us_of(None);
        // Chunk 0: idle at 0, then a piece took it again (a user). Chunk 1:
        // idle at 0, used, then idle again at 900 ms (a later entry).
        let mut chunks: Chunks = BTreeMap::from([((3, 0), (1, None)), ((3, 1), (0, Some(900 * MS)))]);
        let mut idle = VecDeque::from([(0, 3, 0), (0, 3, 1), (900 * MS, 3, 1)]);
        // At 1 s under pressure the stale entries are dropped, nothing unmapped.
        assert!(due(&mut idle, 1_000 * MS, idle_us(true, tight), still(&chunks)).is_empty());
        assert_eq!(idle, VecDeque::from([(900 * MS, 3, 1)]), "the later entry stands for chunk 1");
        // Chunk 1 is idle since 900 ms: it goes 250 ms later. Chunk 0 never,
        // while its user holds it.
        assert_eq!(due(&mut idle, 1_150 * MS, idle_us(true, tight), still(&chunks)), vec![(900 * MS, 3, 1)]);
        chunks.insert((3, 0), (1, None));
        assert!(due(&mut idle, 60_000 * MS, idle_us(true, tight), still(&chunks)).is_empty());
    }

    #[test]
    fn a_chunk_mapped_again_within_a_second_of_its_unmapping_is_counted() {
        assert!(!remapped_soon(None, 5 * REMAP_SOON_US));
        assert!(remapped_soon(Some(1_000 * MS), 1_250 * MS), "back and forth under pressure");
        assert!(remapped_soon(Some(1_000 * MS), 1_000 * MS + REMAP_SOON_US - 1));
        assert!(!remapped_soon(Some(1_000 * MS), 1_000 * MS + REMAP_SOON_US));
    }

    #[test]
    fn neighbouring_ranges_merge_only_where_buffer_and_heap_both_follow() {
        // Chunks of 16 tiles: 0 and 1 follow in the buffer and the heap; 2
        // follows in the buffer only; 4 stands apart.
        let ranges = vec![(16, 16, Some(116)), (0, 16, Some(100)), (32, 16, Some(400)), (64, 16, Some(132))];
        assert_eq!(merge(ranges), vec![(0, 32, Some(100)), (32, 16, Some(400)), (64, 16, Some(132))]);
        // To NULL: neighbours in the buffer merge.
        assert_eq!(merge(vec![(32, 16, None), (0, 16, None), (16, 16, None), (80, 16, None)]), vec![(0, 48, None), (80, 16, None)]);
        // A mapping and an unmapping never merge.
        assert_eq!(merge(vec![(0, 16, None), (16, 16, Some(16))]).len(), 2);
        // Every tile keeps its heap tile.
        let tile_of = |rs: &[(u32, u32, Option<u32>)], t: u32| {
            rs.iter().find(|r| r.0 <= t && t < r.0 + r.1).and_then(|r| r.2.map(|h| h + t - r.0))
        };
        let ranges = vec![(0, 16, Some(100)), (16, 16, Some(116)), (48, 16, Some(0))];
        let merged = merge(ranges.clone());
        for t in 0..64 {
            assert_eq!(tile_of(&ranges, t), tile_of(&merged, t));
        }
    }
}
