//! The title's alias pool on the host: its resources' host copies share
//! memory where the title has them share physical pages.
//!
//! The title's render targets, the other textures its passes write and its
//! pass-lifetime buffers lie in one reservation, the alias pool, whose
//! address pages show few physical pages: resources whose passes do not
//! overlap are given the same pages.
//! A drive as a Series S had 1,739 MiB of addresses over 360 MiB of pages.
//! A host copy of memory of its own for each resource holds what the
//! addresses come to, not what the pages do: 1,072 MiB for the 530
//! resources used in one run, 1,645 for all 644.
//!
//! Here the pool's resources are placed in one heap, and two of them
//! overlap in it only if the title has them share a physical page. That
//! restriction is what makes the title's own records enough: the title
//! takes a resource into use by a barrier from the undefined layout, with
//! the discard flag or a clear behind it for a texture, and at that barrier
//! puts every resource that shares a page with it back to undefined
//! (`crate::barriers` passes them unchanged), which is what D3D12 asks of
//! resources that share memory. Two resources the title does not have
//! share get no such barriers between them, however far apart their passes
//! are, so they never overlap here. The title's pages cannot be followed
//! page by page: it gives a resource pages that are not next to each
//! other, and a placed resource is one range of its heap. So the layer
//! packs them itself under the restriction, which came to 387 MiB for
//! those 530 resources and 476 for the 644.
//!
//! **The members** are the title's objects at addresses in the pool
//! ([`member`], at `crate::resource` `create_at_address`; [`gone`] at their
//! end). The title places the pool and creates every object of it before
//! any is used, at start-up and again at a frame reset, where it frees the
//! reservation and takes a new one.
//!
//! **The layout** of a reservation is made at the first host copy asked
//! for in it ([`texture`], [`buffer`]): each member's size and alignment
//! from the device, the physical pages under it from `leonida_hle`
//! (`crate::regions::pool_pages`), the members packed largest first at the
//! lowest offset where everything they would overlap shares a page with
//! them, and a heap of what that comes to. A host whose heaps hold one kind
//! of resource gets a heap for targets, one for other textures and one for
//! buffers. A member made after the layout, or whose description is not
//! the one laid out, gets memory of its own as before (counted).
//!
//! A placed resource holds its heap (private data), so a layout whose
//! reservation the title freed is dropped here and its heap goes with the
//! last resource in it.
//!
//! Sharing is for a card that has no room for a host copy each
//! (`crate::cardmem::share_pool`); with room, nothing here is used.
//!
//! **Tiles** (`LEONIDA_ALIAS_TILED=1`, off by default). A placed resource
//! is one range of its heap, so the packing above holds more than the
//! title's pages: two members that share one page overlap over the whole
//! of the smaller, and one that shares a page with two members that do not
//! share pushes them apart. With the switch on, and where the host can
//! ([`tiled_host`]: one heap for any resource, tiled resources of the
//! second tier, an NVIDIA card, not under Wine), a member's copy is a
//! reserved resource instead and each of its 64 KiB tiles is mapped to a
//! tile of the heap ([`tiles::lay_out`]): one heap tile for each of the
//! title's pages, its `k`th tile on the tile of its `k`th page (address
//! order), so that members share heap tiles exactly where the title has
//! them share pages. A heap tile holds only members that share a page with
//! each other, the restriction above tile by tile. What the host cannot
//! reserve (depth and stencil, several samples, 1D, 3D under the third
//! tier) is placed whole in the same heap. A copy larger than the title's
//! takes its further tiles wherever every member there shares with it.
//! The idea and its measure (476-499 MB placed against 389 MB in tiles for
//! the 644 resources of a drive as a Series S) are from the VODKA port's
//! v0.6.0 (GPL-3.0, as this file); the layout here is written anew.
//!
//! **Tiles and the queues** (why no queue reaches a tile before it is
//! mapped). A reserved copy is made on whichever thread asks for it, and
//! its mappings wait here ([`map`]) for [`send`], which puts them on the
//! graphics queue (`UpdateTileMappings`, ordered on its queue with the
//! lists sent there). Nothing has used the copy then: a list names it only
//! once it exists, and its first use reaches a queue only through a
//! submission, under the submission lock, as [`send`] is.
//! - Graphics queue: [`send`] runs at the head of every submission's sends
//!   (`Host::submit` and `Host::execute_own`, before `object_send`, the
//!   first send to the queue), again before the owned sends' copies and
//!   again with `crate::sparse::send` just ahead of the lists, for copies
//!   made by other threads while the submission was prepared. Every list
//!   that may use a copy goes to the queue after its mappings.
//! - Compute queue: a send is marked (`Host::tiles_send`, as the sparse
//!   buffers' new mappings), the graphics queue's fence is signalled
//!   behind it before the submission's lists go (`Host::sends_signal`), and
//!   every compute submission from there on waits for that value. A
//!   submission that is not sent ahead settles every flight first and runs
//!   on the graphics queue.
//! - Copy queue: the race. The owned sends (`Host::small_send`,
//!   `Host::small_and_heap_send`) copy the title's bytes into GPU-owned
//!   copies on the copy queue, which runs beside the graphics queue: a copy
//!   into a reserved buffer made since the last send would write tiles not
//!   mapped yet (lost on tier 2) and the bytes would be missing; the VODKA
//!   port met this after shipping and fixed it in its `ab873b8`. Here,
//!   before those copies, [`send`] puts the mappings on the graphics queue
//!   and signals the tiles' fence behind them (`Host::geometry_tiles_sent`),
//!   and the copy queue waits for that fence (`Host::copies_behind_tiles`)
//!   before the copies. Only a submission that sent new mappings (the
//!   pool's start and its frame resets) makes the copy queue wait.
//! - No unmapping: a copy keeps its mappings for its life and holds the
//!   heap ([`hold`]); the host lets it go once every submission that may
//!   use it has finished. So no mapping changes under work in flight, and
//!   no queue waits as `crate::sparse`'s unmaps do.
//! - A read outside a submission (`Host::read_now`) of a copy no
//!   submission used yet reads tiles maybe not mapped: on tier 2 that
//!   reads zero, a defined result, where a placed copy shows another
//!   member's bytes.
//!
//! Lock order: [`STATE`] is taken under a texture's own lock
//! (`crate::resource` `hosted`); a buffer's copy asks for its place with no
//! lock of `crate::shadow`'s held. Under it only the reservations' lock
//! (`crate::regions`) is taken, and `leonida_hle`'s table of pages is
//! asked without waiting for it. A place is fixed per member and nothing
//! is reserved by asking: a copy made and let go unused (another thread's
//! was stored first) leaves nothing behind.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_D3D12_OPTIONS, D3D12_FEATURE_DATA_D3D12_OPTIONS, D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_FLAGS, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_DIMENSION_TEXTURE1D, D3D12_RESOURCE_DIMENSION_TEXTURE3D, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
    D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_HEAP_TIER_2, D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE,
    D3D12_TILE_MAPPING_FLAG_NONE, D3D12_TILE_REGION_SIZE, D3D12_TILED_RESOURCE_COORDINATE, D3D12_TILED_RESOURCES_TIER_2,
    D3D12_TILED_RESOURCES_TIER_3, ID3D12Heap, ID3D12Resource,
};

const PAGE: usize = 64 << 10;

/// A title object at an address of the pool.
struct Member {
    /// The object (several may be made at one address; the last is the
    /// member).
    object: usize,
    /// The end of its title memory.
    end: usize,
    /// Its host copy's description (a buffer's: its bytes on 64 KiB), and
    /// the formats a texture's host copy is made castable to
    /// (`crate::formatviews::casts_for`).
    desc: D3D12_RESOURCE_DESC,
    casts: Box<[u32]>,
}

/// Where a member's host copy lies.
struct Place {
    heap: usize,
    offset: u64,
    desc: D3D12_RESOURCE_DESC,
    /// In tiles (module comment, "Tiles"): the heap tile of each of its
    /// tiles; `None`: placed whole at `offset`.
    tiles: Option<Arc<[u32]>>,
}

/// Where a member's host copy goes ([`texture`], [`buffer`]).
pub(crate) enum Where {
    /// Placed whole in the heap, at the offset.
    Placed(ID3D12Heap, u64),
    /// Reserved, its tiles mapped to the heap tiles named, in order
    /// ([`map`]).
    Tiled(ID3D12Heap, Arc<[u32]>),
}

/// A reservation's layout.
struct Layout {
    range: (usize, usize),
    /// Which placement of the pool it is of
    /// (`crate::regions::pool_placements`).
    placement: u64,
    heaps: Vec<ID3D12Heap>,
    places: HashMap<usize, Place>,
    /// In tiles: which heap tiles live members' copies are mapped to
    /// ([`map`], [`gone`]), for the count of tiles in use.
    uses: Option<tiles::Uses>,
}

#[derive(Default)]
struct State {
    /// By address.
    members: BTreeMap<usize, Member>,
    layouts: Vec<Layout>,
    /// Reservations (with their placement) no heap could be made for: not
    /// tried again.
    refused: Vec<(usize, usize, u64)>,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for State {}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

// Since the start.
const LAID_OUT: usize = 0;
const PLACED_TEXTURES: usize = 1;
const PLACED_BUFFERS: usize = 2;
/// A host copy asked for at a pool address that the layout does not have
/// (made after it), and one whose description is not the one laid out.
const LATE: usize = 3;
const UNLIKE: usize = 4;
/// The pages could not be asked without waiting; a heap was refused; a
/// placement was refused (the caller then makes the copy on its own).
const BUSY: usize = 5;
const NO_HEAP: usize = 6;
const REFUSED: usize = 7;
/// Heaps made whose residency priority was asked for
/// ([`pool_heap_priority`]), and of them those the device took.
const PRIORITY_ASKED: usize = 8;
const PRIORITY_SET: usize = 9;
/// Reserved copies whose mappings were queued ([`map`]); those refused (more
/// tiles than laid out, or the heap not held: made on their own); mappings
/// sent to the graphics queue ([`send`]).
const TILED_MAPPED: usize = 10;
const TILED_REFUSED: usize = 11;
const TILED_SENT: usize = 12;
const COUNTS: usize = 13;
static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// Of the layout made last: members, the bytes of a host copy each, the
/// heaps' bytes.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// The title made `object`, of host description `desc`, at `[address,
/// end)` (a buffer's: its bytes on 64 KiB): a member, if the address is in
/// the pool.
/// `casts`: the formats a texture's host copy is made castable to.
pub(crate) fn member(object: usize, address: usize, end: usize, desc: D3D12_RESOURCE_DESC, casts: Box<[u32]>) {
    if crate::regions::pool_range_of(address).is_none() {
        return;
    }
    state().get_or_insert_with(State::default).members.insert(address, Member { object, end, desc, casts });
}

/// `object` at `address` ended.
pub(crate) fn gone(object: usize, address: usize) {
    let mut g = state();
    let Some(s) = g.as_mut() else { return };
    if s.members.get(&address).is_some_and(|m| m.object == object) {
        s.members.remove(&address);
        // Its copy's tiles no longer count as in use (the copy itself goes
        // when the host lets it go).
        for layout in &mut s.layouts {
            if let Some(uses) = layout.uses.as_mut()
                && address >= layout.range.0
                && address < layout.range.1
            {
                uses.unmap(address);
            }
        }
    }
}

/// Where the host copy of the texture at `address`, of host description
/// `desc`, goes: placed in a heap at an offset, or reserved with its tiles
/// mapped ([`Where`]). `None`: it is made with memory of its own.
pub(crate) fn texture(address: usize, desc: &D3D12_RESOURCE_DESC) -> Option<Where> {
    let found = place(address, desc);
    if found.is_some() {
        COUNT[PLACED_TEXTURES].fetch_add(1, Relaxed);
    }
    found
}

/// As [`texture`], for the host copy of the buffer at `address` of `size`
/// bytes (on 64 KiB).
pub(crate) fn buffer(address: usize, size: u64) -> Option<Where> {
    let found = place(address, &buffer_desc(size));
    if found.is_some() {
        COUNT[PLACED_BUFFERS].fetch_add(1, Relaxed);
    }
    found
}

/// A placement the host refused: the caller made the copy on its own.
pub(crate) fn refused() {
    COUNT[REFUSED].fetch_add(1, Relaxed);
}

/// `resource`, placed in `heap`, holds it until the host destroys it.
/// `false` where it cannot be made to (said once): the caller lets the
/// resource go and makes the copy on its own.
pub(crate) fn hold(resource: &ID3D12Resource, heap: &ID3D12Heap) -> bool {
    // {8E0B2F64-6C1D-4E57-9A33-51D0C7A4E2B9}
    const KEY: windows::core::GUID = windows::core::GUID::from_u128(0x8e0b2f64_6c1d_4e57_9a33_51d0c7a4e2b9);
    // SAFETY: a plain call on a live object; the host takes a reference of
    // its own to the heap and releases it when it destroys the resource.
    match unsafe { resource.SetPrivateDataInterface(&KEY, heap) } {
        Ok(()) => true,
        Err(e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!(error = %e, "alias pool: a resource placed in its heap could not be made to hold the heap: made on its own (said once)"));
            false
        }
    }
}

/// The description of a host buffer of `size` bytes, as
/// `Host::uav_buffer_from` makes it.
pub(crate) fn buffer_desc(size: u64) -> D3D12_RESOURCE_DESC {
    use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    }
}

fn same(a: &D3D12_RESOURCE_DESC, b: &D3D12_RESOURCE_DESC) -> bool {
    (a.Dimension, a.Width, a.Height, a.DepthOrArraySize, a.MipLevels, a.Format, a.SampleDesc.Count, a.SampleDesc.Quality, a.Flags)
        == (b.Dimension, b.Width, b.Height, b.DepthOrArraySize, b.MipLevels, b.Format, b.SampleDesc.Count, b.SampleDesc.Quality, b.Flags)
}

fn place(address: usize, desc: &D3D12_RESOURCE_DESC) -> Option<Where> {
    let range = crate::regions::pool_range_of(address)?;
    if !crate::cardmem::share_pool() {
        return None;
    }
    let placement = crate::regions::pool_placements();
    let mut g = state();
    let s = g.as_mut()?;
    if !s.layouts.iter().any(|l| l.range == range && l.placement == placement) {
        // The layouts of placements before this one go, and of reservations
        // the title freed: their heaps stay with what is still placed in
        // them.
        let live = crate::regions::pool_ranges();
        s.layouts.retain(|l| l.placement == placement && live.contains(&l.range));
        s.refused.retain(|r| r.2 == placement && live.contains(&(r.0, r.1)));
        if s.refused.contains(&(range.0, range.1, placement)) {
            return None;
        }
        match lay_out(&s.members, range, placement) {
            Ok(layout) => s.layouts.push(layout),
            Err(Why::Busy) => {
                COUNT[BUSY].fetch_add(1, Relaxed);
                return None;
            }
            Err(Why::NoHeap) => {
                COUNT[NO_HEAP].fetch_add(1, Relaxed);
                s.refused.push((range.0, range.1, placement));
                return None;
            }
        }
    }
    let layout = s.layouts.iter().find(|l| l.range == range && l.placement == placement)?;
    let Some(place) = layout.places.get(&address) else {
        COUNT[LATE].fetch_add(1, Relaxed);
        return None;
    };
    if !same(&place.desc, desc) {
        COUNT[UNLIKE].fetch_add(1, Relaxed);
        return None;
    }
    let heap = layout.heaps[place.heap].clone();
    Some(match &place.tiles {
        Some(tiles) => Where::Tiled(heap, tiles.clone()),
        None => Where::Placed(heap, place.offset),
    })
}

/// Whether the pool is laid out in tiles where the host can
/// (`LEONIDA_ALIAS_TILED`, off by default; module comment, "Tiles").
fn tiled_asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_ALIAS_TILED"))
}

/// Whether this host lays the pool out in tiles: asked for, one heap for
/// every kind of resource, tiled resources of the second tier at least
/// (reads of a tile not mapped give zero, writes to one are dropped; the
/// first tier leaves both undefined), an NVIDIA card (the only one the
/// layout was run on; others keep the placed layout until one is tried) and
/// not under Wine (vkd3d's sparse binding; see `crate::sparse`). Said once,
/// with why not.
fn tiled_host(host: &crate::host::Host, options: &D3D12_FEATURE_DATA_D3D12_OPTIONS, one_heap: bool) -> bool {
    if !tiled_asked() {
        return false;
    }
    let nvidia = host.is_discrete_nvidia();
    let tier = options.TiledResourcesTier.0;
    let why_not = if !one_heap {
        Some("the host's heaps hold one kind of resource (resource heap tier 1)")
    } else if tier < D3D12_TILED_RESOURCES_TIER_2.0 {
        Some("tiled resources under the second tier")
    } else if !nvidia {
        Some("not an NVIDIA card (not tried there)")
    } else if crate::host::on_wine() {
        Some("under Wine")
    } else if host.device10().is_none() {
        Some("no ID3D12Device10 (CreateReservedResource2)")
    } else {
        None
    };
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| match why_not {
        None => tracing::info!(tier, "alias pool: laid out in 64 KiB tiles (LEONIDA_ALIAS_TILED)"),
        Some(why) => tracing::warn!(tier, "alias pool: LEONIDA_ALIAS_TILED asked, placed resources kept: {why}"),
    });
    why_not.is_none()
}

/// What the host cannot make reserved in the tiled layout, so it is placed
/// whole in the heap: depth and stencil, several samples, 1D textures and 3D
/// ones under the third tier.
fn whole_in_tiles(desc: &D3D12_RESOURCE_DESC, tier: i32) -> bool {
    (desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL).0 != 0
        || desc.SampleDesc.Count > 1
        || desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE1D
        || (desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D && tier < D3D12_TILED_RESOURCES_TIER_3.0)
}

/// `desc` as its reserved copy is made: a texture laid out in 64 KiB tiles;
/// a buffer as it is.
pub(crate) fn reserved_desc(desc: &D3D12_RESOURCE_DESC) -> D3D12_RESOURCE_DESC {
    let mut desc = *desc;
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER {
        desc.Layout = D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE;
    }
    desc.Alignment = 0;
    desc
}

/// A reserved copy's mappings, waiting for [`send`].
struct Mapping {
    resource: ID3D12Resource,
    heap: ID3D12Heap,
    /// Its tiles, from its first in order: runs of heap tiles next to each
    /// other (first, count).
    runs: Vec<(u32, u32)>,
    tiles: u32,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Mapping {}

static MAPPINGS: Mutex<Vec<Mapping>> = Mutex::new(Vec::new());
static MAPPINGS_DUE: AtomicBool = AtomicBool::new(false);
/// Mappings were sent ([`send`]) that the copy queue has not been put
/// behind yet ([`copies_wait_due`]).
static COPIES_DUE: AtomicBool = AtomicBool::new(false);

/// Whether the copy queue must go behind the tiles' fence before its next
/// copies (`Host::copies_behind_tiles`): mappings were sent since it last
/// did. Asked, under the submission lock, right before the owned sends'
/// copies; `false` always with the placed layout, so that path is as
/// before.
pub(crate) fn copies_wait_due() -> bool {
    COPIES_DUE.swap(false, Relaxed)
}

/// The reserved copy `resource` of the member at `address`
/// ([`Where::Tiled`]) gets its tiles mapped to `heap`'s tiles `tiles` names,
/// on the graphics queue ahead of anything that may use it ([`send`], module
/// comment), and holds the heap ([`hold`]). `false` where it has more tiles
/// than laid out or cannot hold the heap (counted): the caller lets it go
/// and makes the copy on its own.
pub(crate) fn map(address: usize, resource: &ID3D12Resource, heap: &ID3D12Heap, tiles: &Arc<[u32]>) -> bool {
    let Some(host) = crate::host::host() else { return false };
    let mut count = 0u32;
    // SAFETY: a plain query on a live reserved resource; only the count is
    // asked for.
    unsafe { host.device.GetResourceTiling(resource, Some(&mut count), None, None, None, 0, std::ptr::null_mut()) };
    if count == 0 || count as usize > tiles.len() || !hold(resource, heap) {
        COUNT[TILED_REFUSED].fetch_add(1, Relaxed);
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                count,
                laid_out = tiles.len(),
                "alias pool: a reserved copy has more tiles than laid out (or could not hold its heap): made on its \
                 own (said once; counted)"
            );
        });
        return false;
    }
    let mine = &tiles[..count as usize];
    MAPPINGS.lock().unwrap_or_else(|e| e.into_inner()).push(Mapping {
        resource: resource.clone(),
        heap: heap.clone(),
        runs: tiles::runs(mine),
        tiles: count,
    });
    MAPPINGS_DUE.store(true, Release);
    COUNT[TILED_MAPPED].fetch_add(1, Relaxed);
    // For the count of tiles in use: the layout whose heap it is.
    let mut g = state();
    if let Some(s) = g.as_mut()
        && let Some(uses) = s
            .layouts
            .iter_mut()
            .find(|l| l.heaps.iter().any(|h| h == heap) && address >= l.range.0 && address < l.range.1)
            .and_then(|l| l.uses.as_mut())
    {
        uses.map(address, mine);
    }
    true
}

/// The mappings queued since the last send ([`map`]), on the graphics queue,
/// then the tiles' fence signalled behind them there for the copy queue
/// (`Host::copies_behind_tiles`). Under the submission lock, at every place
/// the module comment ("Tiles and the queues") names. Nothing to do (one
/// atomic load) when nothing was queued.
pub(crate) fn send(host: &crate::host::Host) {
    if !MAPPINGS_DUE.swap(false, Acquire) {
        return;
    }
    let mappings = std::mem::take(&mut *MAPPINGS.lock().unwrap_or_else(|e| e.into_inner()));
    if mappings.is_empty() {
        return;
    }
    // The arrays made before the graphics queue's lock is taken.
    let arrays: Vec<(Vec<u32>, Vec<u32>)> =
        mappings.iter().map(|m| (m.runs.iter().map(|r| r.0).collect(), m.runs.iter().map(|r| r.1).collect())).collect();
    // New mappings: nothing sent before them reaches their tiles through
    // these copies, so no wait ahead (`Host::tiles_send`); the send is
    // marked for the compute queue.
    host.tiles_send(false, |queue| {
        for (m, (starts, counts)) in mappings.iter().zip(&arrays) {
            let first = [D3D12_TILED_RESOURCE_COORDINATE::default()];
            let size = [D3D12_TILE_REGION_SIZE { NumTiles: m.tiles, UseBox: false.into(), ..Default::default() }];
            // SAFETY: our queue, a live reserved resource and heap (held by
            // the mapping); one region of all its tiles from its first, in
            // its tile order; as many ranges as both arrays hold, all inside
            // the heap (laid out so).
            unsafe {
                queue.UpdateTileMappings(
                    &m.resource,
                    1,
                    Some(first.as_ptr()),
                    Some(size.as_ptr()),
                    &m.heap,
                    starts.len() as u32,
                    None,
                    Some(starts.as_ptr()),
                    Some(counts.as_ptr()),
                    D3D12_TILE_MAPPING_FLAG_NONE,
                );
            }
        }
    });
    // For the copy queue's copies into these copies (module comment).
    host.geometry_tiles_sent();
    COPIES_DUE.store(true, Relaxed);
    COUNT[TILED_SENT].fetch_add(mappings.len() as u64, Relaxed);
    if crate::cardzones::times() {
        say_tiles_in_use();
    }
    // (The resources and heaps the mappings held are let go here, after
    // the calls: each resource is held by its owner too.)
}

/// With `LEONIDA_CARD_TIMES`: the pool's heap tiles under live members'
/// copies against the heaps' tiles, when it moved by a MiB or more.
fn say_tiles_in_use() {
    static SAID: AtomicU64 = AtomicU64::new(u64::MAX);
    let (used, heap) = tiles_in_use();
    let was = SAID.load(Relaxed);
    if was != u64::MAX && (used * PAGE as u64).abs_diff(was * PAGE as u64) < 1 << 20 {
        return;
    }
    SAID.store(used, Relaxed);
    tracing::info!(
        "alias pool in tiles: {} MiB of its heap tiles under live copies, of {} MiB of heap (LEONIDA_CARD_TIMES)",
        (used * PAGE as u64) >> 20,
        (heap * PAGE as u64) >> 20,
    );
}

/// Of the live layouts in tiles: heap tiles under live members' copies, and
/// the heaps' tiles.
fn tiles_in_use() -> (u64, u64) {
    let g = state();
    let Some(s) = g.as_ref() else { return (0, 0) };
    s.layouts.iter().filter_map(|l| l.uses.as_ref()).fold((0, 0), |(u, h), uses| (u + uses.used() as u64, h + uses.tiles() as u64))
}

enum Why {
    Busy,
    NoHeap,
}

/// The largest size of `sizes` (bytes, alignment) and the largest
/// alignment, no less than 64 KiB; those the host could not say are left
/// out. What a member is laid out with, so that its copy, however it is
/// made, never takes more than its place.
fn largest(sizes: &[Option<(u64, u64)>]) -> (u64, u64) {
    sizes.iter().flatten().fold((0, PAGE as u64), |(size, alignment), &(s, a)| (size.max(s), alignment.max(a)))
}

/// What [`kept_apart`] looks at of a member: its host description, its
/// title bytes, its host copy's bytes and its bytes on each page under it
/// (page, from, to).
struct Look<'a> {
    desc: &'a D3D12_RESOURCE_DESC,
    bytes: u64,
    size: u64,
    spans: &'a [([usize; 2], usize, usize)],
}

/// The bytes two members have on the same pages at the same offsets.
fn common_bytes(a: &[([usize; 2], usize, usize)], b: &[([usize; 2], usize, usize)]) -> u64 {
    let mut total = 0u64;
    for &(page, a0, a1) in a {
        for &(other, b0, b1) in b {
            if page == other && a1.min(b1) > a0.max(b0) {
                total += (a1.min(b1) - a0.max(b0)) as u64;
            }
        }
    }
    total
}

/// Whether `a` and `b` are the water's pair: a 2D RGBA32F texture written
/// unordered (and nothing else) and a 2D R11G11B10 target also written
/// unordered, in either order.
///
/// The shoreline pass writes the first and samples it later, and the title
/// puts the second over part of its pages. On the console the bytes of the
/// first outside the second's are kept, and the pass reads them. On the
/// host both have layouts of their own, which in tiles are swizzled per 64
/// KiB tile: where the two share a heap tile, a write of the second
/// scrambles the whole tile of the first, not just the bytes the title
/// overlaps, and the edge of the water shows a blue fringe (reported on the
/// VODKA port, its tickets #295 and #322, fixed there by keeping the two
/// apart in tiles).
fn water_pair(a: &D3D12_RESOURCE_DESC, b: &D3D12_RESOURCE_DESC) -> bool {
    use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT};
    let one_way = |storage: &D3D12_RESOURCE_DESC, target: &D3D12_RESOURCE_DESC| {
        storage.Format == DXGI_FORMAT_R32G32B32A32_FLOAT
            && target.Format == DXGI_FORMAT_R11G11B10_FLOAT
            && storage.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && target.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && storage.Flags == D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
            && target.Flags == (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
    };
    one_way(a, b) || one_way(b, a)
}

/// The members of `looks` kept apart in tiles: for every pair that shares a
/// page, is the water's pair ([`water_pair`]) and overlaps only in part
/// (one has title bytes outside their common bytes: where the title
/// overlaps them whole, nothing of either is kept and sharing is as on the
/// console), `shares` says they share nothing, and the smaller of the two
/// (host bytes; the later on a tie) is returned, once, to take tiles of its
/// own instead of those of its pages.
fn kept_apart(looks: &[Look<'_>], shares: &mut [Vec<bool>]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for i in 0..looks.len() {
        for j in i + 1..looks.len() {
            if !shares[i][j] || !water_pair(looks[i].desc, looks[j].desc) {
                continue;
            }
            let common = common_bytes(looks[i].spans, looks[j].spans);
            if common >= looks[i].bytes && common >= looks[j].bytes {
                continue;
            }
            shares[i][j] = false;
            shares[j][i] = false;
            let smaller = if looks[i].size < looks[j].size { i } else { j };
            if !out.contains(&smaller) {
                out.push(smaller);
            }
        }
    }
    out
}

/// Which heap a resource of `desc` goes in on a host whose heaps hold one
/// kind: targets, other textures, buffers.
fn kind(desc: &D3D12_RESOURCE_DESC) -> usize {
    if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
        2
    } else if (desc.Flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)).0 != 0 {
        0
    } else {
        1
    }
}

/// The layout of reservation `range`, the pool's `placement`th, for
/// `members` (module comment).
fn lay_out(members: &BTreeMap<usize, Member>, range: (usize, usize), placement: u64) -> Result<Layout, Why> {
    let host = crate::host::host().ok_or(Why::NoHeap)?;
    let pages = crate::regions::pool_pages(range.0, range.1).ok_or(Why::Busy)?;
    // (The pages come in address order.)
    let under = |from: usize, to: usize| {
        let first = pages.partition_point(|p| p.0 < from & !(PAGE - 1));
        pages[first..].iter().take_while(move |p| p.0 < to).map(|p| p.1)
    };
    struct One {
        address: usize,
        desc: D3D12_RESOURCE_DESC,
        size: u64,
        alignment: u64,
        heap: usize,
        /// In the tiled layout: placed whole, not reserved.
        whole: bool,
        /// The title's pages under it, in address order, each once.
        pages: Vec<[usize; 2]>,
        /// Its title bytes, and on each page under it the bytes of it there
        /// (page, from, to: offsets in the page).
        bytes: u64,
        spans: Vec<([usize; 2], usize, usize)>,
    }
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    // SAFETY: a plain query into a structure of the size given.
    let one_heap = unsafe {
        host.device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            (&raw mut options).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
        )
    }
    .is_ok()
        && options.ResourceHeapTier.0 >= D3D12_RESOURCE_HEAP_TIER_2.0;
    let tiled = tiled_host(host, &options, one_heap);
    let tier = options.TiledResourcesTier.0;
    let mut ones: Vec<One> = Vec::new();
    let mut by_page: HashMap<[usize; 2], Vec<usize>> = HashMap::new();
    for (&address, m) in members.range(range.0..range.1) {
        // One the title gave no pages has no memory of the pool's.
        let mut its: Vec<[usize; 2]> = Vec::new();
        for page in under(address, m.end) {
            if !its.contains(&page) {
                its.push(page);
            }
        }
        if its.is_empty() {
            continue;
        }
        let whole = !tiled || whole_in_tiles(&m.desc, tier);
        let (size, alignment) = if m.desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
            (m.desc.Width.next_multiple_of(PAGE as u64), PAGE as u64)
        } else {
            // SAFETY: a plain query on a live device.
            let info = unsafe { host.device.GetResourceAllocationInfo(0, &[m.desc]) };
            if info.SizeInBytes == u64::MAX || info.Alignment == 0 {
                continue;
            }
            // What it takes made castable, where the host says: no less
            // than that. In tiles, no less than reserved in 64 KiB tiles
            // either, made castable or not: the copy may be made either way
            // (`crate::resource` drops the casts where the host refuses
            // them), and `map` refuses a copy with more tiles than laid out.
            let placed = Some((info.SizeInBytes, info.Alignment));
            let castable = castable_info(host, &m.desc, &m.casts);
            let (in_tiles, castable_in_tiles) = if whole {
                (None, None)
            } else {
                let reserved = reserved_desc(&m.desc);
                // SAFETY: as above.
                let info = unsafe { host.device.GetResourceAllocationInfo(0, &[reserved]) };
                (
                    (info.SizeInBytes != u64::MAX && info.Alignment != 0).then_some((info.SizeInBytes, info.Alignment)),
                    castable_info(host, &reserved, &m.casts),
                )
            };
            largest(&[placed, castable, in_tiles, castable_in_tiles])
        };
        for &page in &its {
            by_page.entry(page).or_default().push(ones.len());
        }
        let first = pages.partition_point(|p| p.0 < address & !(PAGE - 1));
        let spans = pages[first..]
            .iter()
            .take_while(|p| p.0 < m.end)
            .map(|p| (p.1, address.max(p.0) - p.0, m.end.min(p.0 + PAGE) - p.0))
            .collect();
        ones.push(One {
            address,
            desc: m.desc,
            size,
            alignment,
            heap: if one_heap { 0 } else { kind(&m.desc) },
            whole,
            pages: its,
            bytes: (m.end - address) as u64,
            spans,
        });
    }
    let mut shares: Vec<Vec<bool>> = vec![vec![false; ones.len()]; ones.len()];
    for there in by_page.values() {
        for &i in there {
            for &j in there {
                shares[i][j] = i != j;
            }
        }
    }
    // In tiles, the water's pair is kept apart ([`kept_apart`]): neither
    // shares a heap tile with the other, and the smaller takes tiles of its
    // own rather than those of its pages. (The placed layout is left as it
    // was: its image is the reference.)
    let mut apart_pages: Vec<usize> = Vec::new();
    if tiled {
        let looks: Vec<Look<'_>> =
            ones.iter().map(|o| Look { desc: &o.desc, bytes: o.bytes, size: o.size, spans: &o.spans }).collect();
        apart_pages = kept_apart(&looks, &mut shares);
    }
    for &i in &apart_pages {
        ones[i].pages.clear();
    }
    let heaps_n = if one_heap { 1 } else { 3 };
    let mut offsets = vec![0u64; ones.len()];
    // Each heap's top and alignment.
    let mut tops: Vec<(u64, u64)> = vec![(0, PAGE as u64); heaps_n];
    let mut tile_maps: Vec<Option<Arc<[u32]>>> = vec![None; ones.len()];
    let mut uses = None;
    if tiled {
        // Tiles (module comment): one heap, a tile for each of the title's
        // pages.
        let input: Vec<tiles::Member> = ones
            .iter()
            .map(|o| tiles::Member {
                tiles: o.size.div_ceil(PAGE as u64) as u32,
                align: (o.alignment / PAGE as u64).max(1) as u32,
                whole: o.whole,
                pages: o.pages.clone(),
            })
            .collect();
        let laid = tiles::lay_out(&input, &shares);
        debug_assert!(tiles::sound(&input, &shares, &laid));
        for (i, o) in ones.iter().enumerate() {
            if o.whole {
                offsets[i] = u64::from(laid.whole[i]) * PAGE as u64;
            }
        }
        for (i, map) in laid.maps.into_iter().enumerate() {
            tile_maps[i] = map.map(Into::into);
        }
        let alignment = ones.iter().filter(|o| o.whole).map(|o| o.alignment).max().unwrap_or(PAGE as u64);
        tops[0] = (u64::from(laid.top) * PAGE as u64, alignment);
        // The whole ones are in use from here (they are placed, not mapped).
        let mut counted = tiles::Uses::new(laid.top);
        for (i, o) in ones.iter().enumerate().filter(|(_, o)| o.whole) {
            let first = laid.whole[i];
            let range: Vec<u32> = (first..first + input[i].tiles).collect();
            counted.map(o.address, &range);
        }
        uses = Some(counted);
    } else {
        // Largest first, each at the lowest offset (0, or the end of one
        // placed) where everything placed that it would overlap shares a
        // page with it.
        let mut order: Vec<usize> = (0..ones.len()).collect();
        order.sort_by_key(|&i| (std::cmp::Reverse(ones[i].size), ones[i].address));
        let mut placed: Vec<Vec<(u64, u64, usize)>> = vec![Vec::new(); heaps_n];
        let mut ends: Vec<Vec<u64>> = vec![vec![0]; heaps_n];
        for &i in &order {
            let one = &ones[i];
            let there = &mut placed[one.heap];
            let at = ends[one.heap]
                .iter()
                .map(|&end| end.next_multiple_of(one.alignment))
                .find(|&at| there.iter().all(|&(from, to, j)| to <= at || from >= at + one.size || shares[i][j]))
                .unwrap_or(0);
            offsets[i] = at;
            there.push((at, at + one.size, i));
            let end = at + one.size;
            let ends = &mut ends[one.heap];
            if let Err(spot) = ends.binary_search(&end) {
                ends.insert(spot, end);
            }
        }
        for (n, there) in placed.iter().enumerate() {
            tops[n] = (
                there.iter().map(|p| p.1).max().unwrap_or(0),
                there.iter().map(|p| ones[p.2].alignment).max().unwrap_or(PAGE as u64),
            );
        }
    }
    let flags: [D3D12_HEAP_FLAGS; 3] = if one_heap {
        [D3D12_HEAP_FLAG_NONE; 3]
    } else {
        [D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS]
    };
    let mut heaps: Vec<ID3D12Heap> = Vec::new();
    let mut held = 0u64;
    for (n, &(top, alignment)) in tops.iter().enumerate() {
        let top = top.max(PAGE as u64).next_multiple_of(PAGE as u64);
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: top.next_multiple_of(alignment),
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Alignment: alignment,
            Flags: flags[n],
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: plain creation.
        let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
        let Some(heap) = made.as_ref().ok().and(heap) else {
            tracing::warn!(
                error = ?made.err(),
                bytes = desc.SizeInBytes,
                "alias pool: no heap for its host copies: each gets memory of its own"
            );
            return Err(Why::NoHeap);
        };
        crate::hostmem::heap(crate::hostmem::Pool::AliasPool, &heap);
        // The pool's members are the title's render targets and depth
        // buffers, the other textures its passes write and its pass-lived
        // buffers. With a host copy each, the committed ones are tagged by
        // `crate::resource` (`residency::for_texture_flags`: targets and
        // depth high, written textures elevated). Placed here they all take
        // their heap's priority, the targets' (high), unless turned off
        // (`residency::alias_pool`, LEONIDA_RESIDENCY_ALIAS_POOL=0): the heap
        // is the hot memory of every pass, whatever it holds.
        if let Some(priority) = pool_heap_priority(crate::residency::alias_pool()) {
            COUNT[PRIORITY_ASKED].fetch_add(1, Relaxed);
            if crate::residency::set_heap(&host.device, &heap, priority) {
                COUNT[PRIORITY_SET].fetch_add(1, Relaxed);
            }
        }
        crate::host::name(&heap, || format!("the alias pool {:#x}+{:#x}, heap {n}", range.0, range.1 - range.0));
        held += desc.SizeInBytes;
        heaps.push(heap);
    }
    let own: u64 = ones.iter().map(|o| o.size).sum();
    COUNT[LAID_OUT].fetch_add(1, Relaxed);
    LAST[0].store(ones.len() as u64, Relaxed);
    LAST[1].store(own, Relaxed);
    LAST[2].store(held, Relaxed);
    // The counter: the reservation, the title's pages under its members,
    // what the host holds for them. A few a run (the start and frame
    // resets): at info with LEONIDA_CARD_TIMES.
    let line = Sizes {
        reserved: (range.1 - range.0) as u64,
        title_pages: (by_page.len() * PAGE) as u64,
        heaps: held,
        own_each: own,
    };
    let whole = if tiled { ones.iter().filter(|o| o.whole).count() } else { ones.len() };
    let text = format!(
        "alias pool: {:#x}+{:#x} laid out on the host in {}: {}; {} members of {} with pages under them ({} placed \
         whole), in {} heap(s), members overlapping only where the title has them share a page",
        range.0,
        range.1 - range.0,
        if tiled { "64 KiB tiles" } else { "placed resources" },
        line.text(),
        ones.len(),
        members.range(range.0..range.1).count(),
        whole,
        heaps.len(),
    );
    if crate::cardzones::times() {
        tracing::info!("{text} (LEONIDA_CARD_TIMES)");
    } else {
        tracing::debug!("{text}");
    }
    let places = ones
        .iter()
        .zip(tile_maps)
        .enumerate()
        .map(|(i, (o, tiles))| (o.address, Place { heap: o.heap, offset: offsets[i], desc: o.desc, tiles }))
        .collect();
    Ok(Layout { range, placement, heaps, places, uses })
}

/// The sizes of a layout's line: the title's reservation, the title's
/// pages under its members, the host's heaps, and what a host copy of its
/// own each would hold.
struct Sizes {
    reserved: u64,
    title_pages: u64,
    heaps: u64,
    own_each: u64,
}

impl Sizes {
    fn text(&self) -> String {
        let mib = |b: u64| b.div_ceil(1 << 20);
        format!(
            "{} MiB reserved by the title, {} MiB of its pages used, {} MiB in the host's heaps ({} MiB with a copy of its \
             own each)",
            mib(self.reserved),
            mib(self.title_pages),
            mib(self.heaps),
            mib(self.own_each),
        )
    }
}

/// The residency priority of the pool's heaps, with the switch
/// (`crate::residency::alias_pool`) `on`: the render targets' own
/// ([`Priority::Critical`](crate::residency::Priority::Critical)), not the
/// elevated tier under it, which still ranks below the card buffer heaps a
/// new heap takes room from; with it off, the heaps keep the default.
fn pool_heap_priority(on: bool) -> Option<crate::residency::Priority> {
    on.then_some(crate::residency::Priority::Critical)
}

/// Whether the pool's heaps got their residency priority, for the report:
/// `off` when none was asked for (the switch off, or no heap made yet),
/// `yes` when every heap asked for took it, `no` when any did not
/// (`SetResidencyPriority` unsupported or failed).
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
fn priority_applied(asked: u64, set: u64) -> &'static str {
    match (asked, set) {
        (0, _) => "off",
        (asked, set) if set >= asked => "yes",
        _ => "no",
    }
}

/// The size and alignment of a texture of `desc` made castable to `casts`,
/// where there are any and the host has the call that says.
fn castable_info(host: &crate::host::Host, desc: &D3D12_RESOURCE_DESC, casts: &[u32]) -> Option<(u64, u64)> {
    use windows::Win32::Graphics::Direct3D12::{D3D12_MIP_REGION, D3D12_RESOURCE_DESC1, ID3D12Device12};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
    use windows::core::Interface;
    if casts.is_empty() {
        return None;
    }
    let device: ID3D12Device12 = host.device.cast().ok()?;
    let desc1 = D3D12_RESOURCE_DESC1 {
        Dimension: desc.Dimension,
        Alignment: desc.Alignment,
        Width: desc.Width,
        Height: desc.Height,
        DepthOrArraySize: desc.DepthOrArraySize,
        MipLevels: desc.MipLevels,
        Format: desc.Format,
        SampleDesc: desc.SampleDesc,
        Layout: desc.Layout,
        Flags: desc.Flags,
        SamplerFeedbackMipRegion: D3D12_MIP_REGION::default(),
    };
    let formats: Vec<DXGI_FORMAT> = casts.iter().map(|&f| DXGI_FORMAT(f as i32)).collect();
    let (count, list) = (formats.len() as u32, formats.as_ptr());
    // SAFETY: one description, its one list of `count` formats.
    let info = unsafe { device.GetResourceAllocationInfo3(0, 1, &desc1, Some(&count), Some(&list), None) };
    (info.SizeInBytes != u64::MAX && info.Alignment != 0).then_some((info.SizeInBytes, info.Alignment))
}

/// The diagnostics report's line.
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].load(Relaxed));
    let members = state().as_ref().map_or(0, |s| s.members.len());
    tracing::debug!(
        "memory of the alias pool, shared on the host (on: {}): {members} title objects in it now; layouts made {}, the last \
         of {} members, {} MB with memory of its own each, {} MB in its heaps; host copies placed in a heap since the start: \
         {} textures, {} buffers; made with memory of their own: {} not in the layout (made after it), {} of another \
         description than laid out, {} whose placement the host refused (each expected 0); layouts put off because the \
         pages' table was busy {}, heaps refused {}; heaps at the render targets' residency priority: applied {} ({} of \
         {} asked)",
        u8::from(crate::cardmem::share_pool()),
        c[LAID_OUT],
        LAST[0].load(Relaxed),
        LAST[1].load(Relaxed) >> 20,
        LAST[2].load(Relaxed) >> 20,
        c[PLACED_TEXTURES],
        c[PLACED_BUFFERS],
        c[LATE],
        c[UNLIKE],
        c[REFUSED],
        c[BUSY],
        c[NO_HEAP],
        priority_applied(c[PRIORITY_ASKED], c[PRIORITY_SET]),
        c[PRIORITY_SET],
        c[PRIORITY_ASKED],
    );
    let (used, heap) = tiles_in_use();
    tracing::debug!(
        "alias pool in tiles (LEONIDA_ALIAS_TILED): copies whose mappings were queued {}, sent {}, made on their own \
         instead {} (expected 0); heap tiles under live copies {} MiB of {} MiB",
        c[TILED_MAPPED],
        c[TILED_SENT],
        c[TILED_REFUSED],
        (used * PAGE as u64) >> 20,
        (heap * PAGE as u64) >> 20,
    );
}

/// The bookkeeping of the layout in tiles (module comment, "Tiles"): which
/// heap tile each member's tiles go to, the runs a mapping is sent as, and
/// which heap tiles live copies are mapped to. No device here: what the
/// tests check without a card.
pub(crate) mod tiles {
    use std::collections::HashMap;

    /// A member as the layout sees it, in 64 KiB tiles.
    pub(crate) struct Member {
        /// Its host copy's tiles (reserved), or its size in tiles (whole).
        pub(crate) tiles: u32,
        /// A whole one's alignment in tiles (1 for 64 KiB).
        pub(crate) align: u32,
        /// Placed whole (one range of the heap), not reserved.
        pub(crate) whole: bool,
        /// The title's pages under it, in address order, each once.
        pub(crate) pages: Vec<[usize; 2]>,
    }

    /// A layout: each whole member's first tile (0 for the others), each
    /// reserved member's heap tile for each of its tiles in order (`None`
    /// for the whole ones), and the heap's tiles.
    pub(crate) struct Laid {
        pub(crate) whole: Vec<u32>,
        pub(crate) maps: Vec<Option<Vec<u32>>>,
        pub(crate) top: u32,
    }

    /// The heap tiles and the members on each.
    struct Heap<'a> {
        on: Vec<Vec<usize>>,
        shares: &'a [Vec<bool>],
    }

    impl Heap<'_> {
        /// Whether tile `t` (one past the end: a new one) takes member `i`:
        /// it is not on it yet and shares a page with every member there.
        fn takes(&self, t: usize, i: usize) -> bool {
            self.on.get(t).is_none_or(|there| there.iter().all(|&j| j != i && self.shares[i][j]))
        }

        fn put(&mut self, t: usize, i: usize) {
            if self.on.len() <= t {
                self.on.resize(t + 1, Vec::new());
            }
            self.on[t].push(i);
        }
    }

    /// The layout of `members`, `shares[i][j]` saying whether the title has
    /// `i` and `j` share a page.
    ///
    /// A member's `k`th tile stands for its `k`th page, and every page with
    /// members over it gets one heap tile, so members share heap tiles where
    /// they share pages. First the whole ones, largest first, each at the
    /// lowest tile on its alignment where every tile of its range takes it;
    /// a page of one with no tile yet goes on the tile that stands for it in
    /// that range, with the reserved members over the page, where that tile
    /// takes them all. Then every other page, in the order of the pages'
    /// names, on the first tile of the whole ones' that takes all the
    /// members over it, else on a new tile. Last, a reserved member's tiles
    /// past its pages (a host copy larger than the title's), each on the
    /// first tile that takes it, else on a new one. Every tile holds only
    /// members that share a page with each other, and no member twice
    /// ([`sound`]).
    pub(crate) fn lay_out(members: &[Member], shares: &[Vec<bool>]) -> Laid {
        let n = members.len();
        let mut heap = Heap { on: Vec::new(), shares };
        // The reserved members over each page: those whose own tiles stand
        // for it (a page past a member's tiles is not one of its tiles).
        let mut over: HashMap<[usize; 2], Vec<usize>> = HashMap::new();
        for (i, m) in members.iter().enumerate().filter(|(_, m)| !m.whole) {
            for &page in m.pages.iter().take(m.tiles as usize) {
                over.entry(page).or_default().push(i);
            }
        }
        let mut tile_of: HashMap<[usize; 2], u32> = HashMap::new();
        let mut whole = vec![0u32; n];
        let mut wholes: Vec<usize> = (0..n).filter(|&i| members[i].whole && members[i].tiles > 0).collect();
        wholes.sort_by_key(|&i| (std::cmp::Reverse(members[i].tiles), i));
        for i in wholes {
            let m = &members[i];
            let (count, step) = (m.tiles as usize, m.align.max(1) as usize);
            let mut at = 0;
            while !(0..count).all(|k| heap.takes(at + k, i)) {
                at += step;
            }
            for k in 0..count {
                heap.put(at + k, i);
            }
            whole[i] = at as u32;
            for (k, page) in m.pages.iter().take(count).enumerate() {
                if tile_of.contains_key(page) {
                    continue;
                }
                let them = over.get(page).map_or(&[][..], Vec::as_slice);
                if them.iter().all(|&j| heap.takes(at + k, j)) {
                    for &j in them {
                        heap.put(at + k, j);
                    }
                    tile_of.insert(*page, (at + k) as u32);
                }
            }
        }
        let whole_top = heap.on.len();
        let mut rest: Vec<[usize; 2]> = over.keys().filter(|p| !tile_of.contains_key(*p)).copied().collect();
        rest.sort_unstable();
        for page in rest {
            let them = &over[&page];
            let t = (0..whole_top).find(|&t| them.iter().all(|&j| heap.takes(t, j))).unwrap_or(heap.on.len());
            for &j in them {
                heap.put(t, j);
            }
            tile_of.insert(page, t as u32);
        }
        let mut maps: Vec<Option<Vec<u32>>> = vec![None; n];
        for (i, m) in members.iter().enumerate().filter(|(_, m)| !m.whole) {
            let mut map: Vec<u32> = m.pages.iter().take(m.tiles as usize).map(|p| tile_of[p]).collect();
            // Its tiles past its pages. (A tile that does not take it now
            // never will while only its own tiles are added: one cursor.)
            let mut t = 0;
            while map.len() < m.tiles as usize {
                if heap.takes(t, i) {
                    heap.put(t, i);
                    map.push(t as u32);
                }
                t += 1;
            }
            maps[i] = Some(map);
        }
        Laid { whole, maps, top: heap.on.len() as u32 }
    }

    /// Whether `laid` keeps the rules of [`lay_out`] for `members`: every
    /// reserved member has a heap tile for each of its tiles, none twice;
    /// every whole one lies on its alignment inside the heap; every tile
    /// holds only members that share a page with each other.
    pub(crate) fn sound(members: &[Member], shares: &[Vec<bool>], laid: &Laid) -> bool {
        let mut on: Vec<Vec<usize>> = vec![Vec::new(); laid.top as usize];
        for (i, m) in members.iter().enumerate() {
            let tiles: Vec<u32> = match (&laid.maps[i], m.whole) {
                (None, true) => {
                    let at = laid.whole[i];
                    if at % m.align.max(1) != 0 {
                        return false;
                    }
                    (at..at + m.tiles).collect()
                }
                (Some(map), false) => {
                    let mut seen = map.clone();
                    seen.sort_unstable();
                    seen.dedup();
                    if map.len() != m.tiles as usize || seen.len() != map.len() {
                        return false;
                    }
                    map.clone()
                }
                _ => return false,
            };
            for t in tiles {
                let Some(there) = on.get_mut(t as usize) else { return false };
                there.push(i);
            }
        }
        on.iter().all(|there| there.iter().all(|&i| there.iter().all(|&j| i == j || shares[i][j])))
    }

    /// `tiles` as runs of heap tiles next to each other (first, count), in
    /// order: the ranges of one `UpdateTileMappings`.
    pub(crate) fn runs(tiles: &[u32]) -> Vec<(u32, u32)> {
        let mut out: Vec<(u32, u32)> = Vec::new();
        for &t in tiles {
            match out.last_mut() {
                Some((first, count)) if first.checked_add(*count) == Some(t) => *count += 1,
                _ => out.push((t, 1)),
            }
        }
        out
    }

    /// Where byte `at` of a reserved copy lies in the heap, given its map:
    /// in the heap tile of its tile (`map[at / 64 KiB]`), at the same offset
    /// in it. (What [`lay_out`]'s tile of a page means in bytes.)
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn heap_byte(map: &[u32], at: u64) -> Option<u64> {
        const TILE: u64 = 64 << 10;
        let t = *map.get(usize::try_from(at / TILE).ok()?)?;
        Some(u64::from(t) * TILE + at % TILE)
    }

    /// Which heap tiles live copies are mapped to: each tile's count of
    /// live members on it, by member (its address). For the count of tiles
    /// in use; a member mapped again (a second copy at its address) is
    /// counted once.
    pub(crate) struct Uses {
        refs: Vec<u32>,
        of: HashMap<usize, Box<[u32]>>,
        used: u32,
    }

    impl Uses {
        pub(crate) fn new(top: u32) -> Self {
            Self { refs: vec![0; top as usize], of: HashMap::new(), used: 0 }
        }

        /// The member at `key` mapped to `tiles`. `false` if it is mapped
        /// already (nothing changes).
        pub(crate) fn map(&mut self, key: usize, tiles: &[u32]) -> bool {
            if self.of.contains_key(&key) {
                return false;
            }
            for &t in tiles {
                if let Some(r) = self.refs.get_mut(t as usize) {
                    if *r == 0 {
                        self.used += 1;
                    }
                    *r += 1;
                }
            }
            self.of.insert(key, tiles.into());
            true
        }

        /// The member at `key` ended. `false` if it was not mapped.
        pub(crate) fn unmap(&mut self, key: usize) -> bool {
            let Some(tiles) = self.of.remove(&key) else { return false };
            for &t in &tiles {
                if let Some(r) = self.refs.get_mut(t as usize)
                    && *r > 0
                {
                    *r -= 1;
                    if *r == 0 {
                        self.used -= 1;
                    }
                }
            }
            true
        }

        /// Heap tiles with at least one live member on them.
        pub(crate) fn used(&self) -> u32 {
            self.used
        }

        /// The heap's tiles.
        pub(crate) fn tiles(&self) -> u32 {
            self.refs.len() as u32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{pool_heap_priority, priority_applied};
    use crate::residency::Priority;

    #[test]
    fn the_report_says_whether_the_pools_heaps_got_their_priority() {
        assert_eq!(priority_applied(0, 0), "off");
        assert_eq!(priority_applied(3, 3), "yes");
        assert_eq!(priority_applied(3, 2), "no");
        assert_eq!(priority_applied(1, 0), "no");
    }

    #[test]
    fn the_pools_heaps_take_the_render_targets_priority_when_on() {
        // The render targets' tier, not the elevated one under it, and the
        // default priority (no call) with the switch off.
        assert_eq!(pool_heap_priority(true), Some(Priority::Critical));
        assert_ne!(pool_heap_priority(true), Some(Priority::Elevated));
        assert_eq!(pool_heap_priority(false), None);
    }
}

#[cfg(test)]
mod tile_tests {
    use super::tiles::{Member, Uses, heap_byte, lay_out, runs, sound};
    use super::{
        D3D12_RESOURCE_DESC, D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE, Look, buffer_desc, common_bytes, kept_apart,
        largest, reserved_desc, water_pair, whole_in_tiles,
    };

    const T: u64 = 64 << 10;

    fn page(n: usize) -> [usize; 2] {
        [7, n]
    }

    fn reserved(tiles: u32, pages: &[usize]) -> Member {
        Member { tiles, align: 1, whole: false, pages: pages.iter().map(|&n| page(n)).collect() }
    }

    /// Who shares a page with whom, from the members' pages (as the pool
    /// says it).
    fn shares_of(members: &[Member]) -> Vec<Vec<bool>> {
        let n = members.len();
        let mut s = vec![vec![false; n]; n];
        for i in 0..n {
            for j in 0..n {
                s[i][j] = i != j && members[i].pages.iter().any(|p| members[j].pages.contains(p));
            }
        }
        s
    }

    #[test]
    fn a_copys_tiles_go_to_the_queue_as_runs_of_heap_tiles() {
        assert_eq!(runs(&[3, 4, 5, 9, 0, 1]), vec![(3, 3), (9, 1), (0, 2)]);
        assert_eq!(runs(&[]), Vec::<(u32, u32)>::new());
        // Never one run over a tile given twice, nor past the last tile.
        assert_eq!(runs(&[2, 2]), vec![(2, 1), (2, 1)]);
        assert_eq!(runs(&[u32::MAX, 0]), vec![(u32::MAX, 1), (0, 1)]);
    }

    #[test]
    fn a_byte_of_a_copy_lies_at_its_offset_in_the_heap_tile_its_tile_is_mapped_to() {
        let map = [5, 2, 9];
        assert_eq!(heap_byte(&map, 0), Some(5 * T));
        assert_eq!(heap_byte(&map, T - 1), Some(5 * T + T - 1));
        assert_eq!(heap_byte(&map, T + 100), Some(2 * T + 100));
        assert_eq!(heap_byte(&map, 2 * T + 7), Some(9 * T + 7));
        assert_eq!(heap_byte(&map, 3 * T), None);
    }

    #[test]
    fn members_share_heap_tiles_exactly_where_they_share_pages() {
        // A over pages 1 2 3, B over 3 4: they share page 3 alone. C over 5
        // shares nothing.
        let members = [reserved(3, &[1, 2, 3]), reserved(2, &[3, 4]), reserved(1, &[5])];
        let shares = shares_of(&members);
        let laid = lay_out(&members, &shares);
        assert!(sound(&members, &shares, &laid));
        let a = laid.maps[0].as_ref().unwrap();
        let b = laid.maps[1].as_ref().unwrap();
        let c = laid.maps[2].as_ref().unwrap();
        // A's third tile and B's first stand for page 3: one heap tile.
        assert_eq!(a[2], b[0]);
        assert!(!a[..2].contains(&b[1]));
        assert!(!a.contains(&c[0]) && !b.contains(&c[0]));
        // One heap tile per page: five, not the six a copy of its own each
        // would take, nor the five of placing B over A's end.
        assert_eq!(laid.top, 5);
    }

    #[test]
    fn a_copy_larger_than_its_pages_takes_tiles_only_where_everything_shares_with_it() {
        // A: 4 tiles over 2 pages (1 2); B over page 2; C over page 9.
        let members = [reserved(4, &[1, 2]), reserved(1, &[2]), reserved(1, &[9])];
        let shares = shares_of(&members);
        let laid = lay_out(&members, &shares);
        assert!(sound(&members, &shares, &laid));
        let a = laid.maps[0].as_ref().unwrap();
        let c = laid.maps[2].as_ref().unwrap();
        assert_eq!(a.len(), 4);
        // Its tiles past its pages never on C's tile (they share nothing).
        assert!(!a.contains(&c[0]));
        assert_eq!(laid.top, 5);
    }

    #[test]
    fn a_whole_one_lies_on_its_alignment_with_the_copies_over_its_pages_on_its_tiles() {
        // D: depth, placed whole, 2 tiles aligned on 2, over pages 1 2. A
        // over page 2 (shares with D); E over 3 (shares with nobody).
        let members = [
            Member { tiles: 2, align: 2, whole: true, pages: vec![page(1), page(2)] },
            reserved(1, &[2]),
            reserved(2, &[3, 4]),
        ];
        let shares = shares_of(&members);
        let laid = lay_out(&members, &shares);
        assert!(sound(&members, &shares, &laid));
        assert!(laid.maps[0].is_none());
        assert_eq!(laid.whole[0] % 2, 0);
        // A on D's second tile, the one that stands for page 2.
        assert_eq!(laid.maps[1].as_deref(), Some(&[laid.whole[0] + 1][..]));
        assert!(laid.maps[2].as_ref().unwrap().iter().all(|&t| t >= laid.whole[0] + 2 || t < laid.whole[0]));
    }

    #[test]
    fn random_pools_are_laid_out_soundly_and_no_larger_than_a_copy_each() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n.max(1)
        };
        for _ in 0..300 {
            let n = 1 + rnd(40) as usize;
            let pool = 2 + rnd(80) as usize;
            let mut members = Vec::new();
            for _ in 0..n {
                let mut pages: Vec<usize> = Vec::new();
                for _ in 0..1 + rnd(10) {
                    let p = rnd(pool as u64) as usize;
                    if !pages.contains(&p) {
                        pages.push(p);
                    }
                }
                // Host copies smaller than, as large as or larger than the
                // title's.
                let tiles = (pages.len() as u64 + rnd(5)).saturating_sub(2).max(1) as u32;
                let whole = rnd(5) == 0;
                let align = if whole { 1 << rnd(3) } else { 1 };
                members.push(Member { tiles, align, whole, pages: pages.into_iter().map(page).collect() });
            }
            let shares = shares_of(&members);
            let laid = lay_out(&members, &shares);
            assert!(sound(&members, &shares, &laid), "unsound layout");
            // Never more than a copy of its own each (plus the alignment
            // the whole ones may skip).
            let each: u64 = members.iter().map(|m| u64::from(m.tiles + m.align - 1)).sum();
            assert!(u64::from(laid.top) <= each, "{} tiles for {each}", laid.top);
        }
    }

    #[test]
    fn a_pool_the_size_of_the_titles_is_laid_out_quickly() {
        // About the pool of a drive as a Series S: 650 members over 4,400
        // pages, each sharing with a few neighbours, some larger on the
        // host.
        let mut members = Vec::new();
        for i in 0..650usize {
            let first = (i * 37) % 4400;
            let count = 1 + (i * 7) % 24;
            let pages: Vec<usize> = (0..count).map(|k| (first + k * 3) % 4400).collect();
            let tiles = count as u32 + u32::from(i % 5 == 0) * 2;
            members.push(reserved(tiles, &pages));
        }
        members.push(Member { tiles: 64, align: 64, whole: true, pages: (0..64).map(page).collect() });
        let shares = shares_of(&members);
        let began = std::time::Instant::now();
        let laid = lay_out(&members, &shares);
        let took = began.elapsed();
        assert!(sound(&members, &shares, &laid));
        assert!(took < std::time::Duration::from_secs(2), "{took:?}");
    }

    #[test]
    fn tiles_in_use_follow_maps_and_ends_and_come_back_for_reuse() {
        let mut uses = Uses::new(6);
        assert_eq!(uses.tiles(), 6);
        assert!(uses.map(0x100, &[0, 1, 2]));
        // B shares tile 2 with A.
        assert!(uses.map(0x200, &[2, 3]));
        assert_eq!(uses.used(), 4);
        // No double map: a second copy at A's address counts once.
        assert!(!uses.map(0x100, &[0, 1, 2]));
        assert_eq!(uses.used(), 4);
        // A ends: tile 2 is still B's.
        assert!(uses.unmap(0x100));
        assert_eq!(uses.used(), 2);
        assert!(!uses.unmap(0x100));
        // A again (the title made it anew): its tiles are used again.
        assert!(uses.map(0x100, &[0, 1, 2]));
        assert_eq!(uses.used(), 4);
        assert!(uses.unmap(0x200));
        assert!(uses.unmap(0x100));
        assert_eq!(uses.used(), 0);
        // A tile past the heap is not counted.
        assert!(uses.map(0x300, &[5, 6]));
        assert_eq!(uses.used(), 1);
    }

    #[test]
    fn what_cannot_be_reserved_is_placed_whole_and_a_texture_is_reserved_in_tiles() {
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_RESOURCE_DIMENSION_TEXTURE1D, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_DIMENSION_TEXTURE3D,
            D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_TILED_RESOURCES_TIER_2,
            D3D12_TILED_RESOURCES_TIER_3,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
        let (t2, t3) = (D3D12_TILED_RESOURCES_TIER_2.0, D3D12_TILED_RESOURCES_TIER_3.0);
        let target = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Alignment: 65536,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        assert!(!whole_in_tiles(&target, t2));
        assert!(whole_in_tiles(&D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, ..target }, t3));
        assert!(whole_in_tiles(&D3D12_RESOURCE_DESC { SampleDesc: DXGI_SAMPLE_DESC { Count: 4, Quality: 0 }, ..target }, t3));
        assert!(whole_in_tiles(&D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE1D, ..target }, t3));
        let volume = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..target };
        assert!(whole_in_tiles(&volume, t2));
        assert!(!whole_in_tiles(&volume, t3));
        assert!(!whole_in_tiles(&buffer_desc(1 << 20), t2));
        assert_eq!(reserved_desc(&target).Layout, D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE);
        assert_eq!(reserved_desc(&target).Alignment, 0);
        let buffer = buffer_desc(1 << 16);
        assert_eq!(reserved_desc(&buffer).Layout, buffer.Layout);
    }
    fn water() -> (D3D12_RESOURCE_DESC, D3D12_RESOURCE_DESC) {
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        };
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT};
        let storage = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let target = D3D12_RESOURCE_DESC {
            Format: DXGI_FORMAT_R11G11B10_FLOAT,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..storage
        };
        (storage, target)
    }

    #[test]
    fn the_waters_pair_is_told_by_its_formats_and_flags_in_either_order() {
        use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_DIMENSION_TEXTURE3D, D3D12_RESOURCE_FLAG_NONE};
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8_UNORM;
        let (storage, target) = water();
        assert!(water_pair(&storage, &target));
        assert!(water_pair(&target, &storage));
        assert!(!water_pair(&storage, &storage));
        assert!(!water_pair(&storage, &D3D12_RESOURCE_DESC { Format: DXGI_FORMAT_R8_UNORM, ..target }));
        assert!(!water_pair(&storage, &D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_NONE, ..target }));
        assert!(!water_pair(&D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..storage }, &target));
    }

    #[test]
    fn the_waters_pair_overlapping_in_part_is_kept_apart_in_tiles() {
        let (storage, target) = water();
        let p = 64 << 10;
        // The storage over pages 1-4 whole; the target over the second half
        // of page 4 and page 5: they share page 4 in part.
        let s_spans = [(page(1), 0, p), (page(2), 0, p), (page(3), 0, p), (page(4), 0, p)];
        let t_spans = [(page(4), p / 2, p), (page(5), 0, p)];
        assert_eq!(common_bytes(&s_spans, &t_spans), (p / 2) as u64);
        let looks = [
            Look { desc: &storage, bytes: 4 * T, size: 4 * T, spans: &s_spans },
            Look { desc: &target, bytes: 3 * T / 2, size: 2 * T, spans: &t_spans },
        ];
        let mut shares = vec![vec![false, true], vec![true, false]];
        assert_eq!(kept_apart(&looks, &mut shares), vec![1]);
        assert!(!shares[0][1] && !shares[1][0]);
        // Laid out so (the smaller's pages cleared): no tile in common.
        let members = [reserved(4, &[1, 2, 3, 4]), reserved(2, &[])];
        let laid = lay_out(&members, &shares);
        assert!(sound(&members, &shares, &laid));
        let (a, b) = (laid.maps[0].as_ref().unwrap(), laid.maps[1].as_ref().unwrap());
        assert!(b.iter().all(|t| !a.contains(t)), "{a:?} {b:?}");
        // Without the rule the target's first tile would be the storage's
        // fourth.
        let joined = lay_out(&[reserved(4, &[1, 2, 3, 4]), reserved(2, &[4, 5])], &[vec![false, true], vec![true, false]]);
        assert_eq!(joined.maps[0].as_ref().unwrap()[3], joined.maps[1].as_ref().unwrap()[0]);
    }

    #[test]
    fn the_waters_pair_overlapping_whole_or_another_pair_shares_as_before() {
        let (storage, target) = water();
        let p = 64 << 10;
        let spans = [(page(1), 0, p), (page(2), 0, p)];
        // Overlapping whole: nothing of either is kept, sharing stays.
        let looks = [
            Look { desc: &storage, bytes: 2 * T, size: 2 * T, spans: &spans },
            Look { desc: &target, bytes: 2 * T, size: 2 * T, spans: &spans },
        ];
        let mut shares = vec![vec![false, true], vec![true, false]];
        assert!(kept_apart(&looks, &mut shares).is_empty());
        assert!(shares[0][1]);
        // Another pair overlapping in part: as before.
        let half = [(page(2), 0, p / 2)];
        let looks = [
            Look { desc: &storage, bytes: 2 * T, size: 2 * T, spans: &spans },
            Look { desc: &storage, bytes: T / 2, size: T, spans: &half },
        ];
        assert!(kept_apart(&looks, &mut shares).is_empty());
        assert!(shares[1][0]);
        // Not sharing a page: nothing to do.
        let mut none = vec![vec![false; 2]; 2];
        let looks = [
            Look { desc: &storage, bytes: 2 * T, size: 2 * T, spans: &spans },
            Look { desc: &target, bytes: T / 2, size: T, spans: &half },
        ];
        assert!(kept_apart(&looks, &mut none).is_empty());
    }

    #[test]
    fn a_member_is_laid_out_at_its_largest_size_however_it_is_made() {
        // Placed, castable, in tiles, in tiles castable: the largest of
        // each, alignment no less than 64 KiB, the unknown left out.
        assert_eq!(largest(&[Some((10 * T, T)), Some((11 * T, T)), Some((12 * T, T)), None]), (12 * T, T));
        assert_eq!(largest(&[Some((13 * T, 4096)), None, Some((12 * T, T)), Some((12 * T, T))]), (13 * T, T));
        assert_eq!(largest(&[Some((T, 4 << 20)), Some((2 * T, T))]), (2 * T, 4 << 20));
        assert_eq!(largest(&[None, None]), (0, T));
        // So its tiles never exceed what was laid out: a copy of any of
        // those sizes fits.
        let (size, _) = largest(&[Some((10 * T + 1, T)), Some((12 * T, T))]);
        assert!(size.div_ceil(T) >= 12);
    }
}
