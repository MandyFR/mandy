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
//! (`crate::regions::pool_pages`), the members packed where everything they
//! would overlap shares a page with them, in the smaller of two orders
//! (`pack_placed`), and a heap of what that comes to. A host whose heaps hold one kind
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
//! **Tiles** (`LEONIDA_ALIAS_TILED`, on by default; `0` turns it off). A placed resource
//! is one range of its heap, so the packing above holds more than the
//! title's pages: two members that share one page overlap over the whole
//! of the smaller, and one that shares a page with two members that do not
//! share pushes them apart. With the switch on, and where the host can
//! ([`tiled_host`]: one heap for any resource, tiled resources of the
//! second tier, an NVIDIA card, not under Wine), a member's copy is a
//! reserved resource instead and each of its 64 KiB tiles is mapped to a
//! tile of the heap ([`tiles::lay_out`]): one heap tile for each of the
//! title's pages, its tile at an offset on the tile of the page the title
//! mapped at that offset ([`page_slots`]), so that members share heap tiles
//! exactly where the title has them share pages. An offset with no page
//! under it, or with one the member has at a lower offset already, gets a
//! heap tile of its own: counting only the distinct pages put every tile
//! behind it on another page's, so that a write of what shares that page
//! went over other texels. A heap tile holds only members that share a page with
//! each other, the restriction above tile by tile, in every build
//! ([`tiles::lay_out`] splits the members over a page into groups that do;
//! a layout that broke it would be dropped for the placed one). What the
//! host cannot reserve (depth and stencil, several samples, 1D, 3D under
//! the third tier) is placed whole in the same heap. A copy larger than the
//! title's takes its further tiles wherever every member there shares with
//! it. Measured elsewhere at 476-499 MB placed against 389 MB in tiles for
//! the 644 resources of a drive as a Series S.
//!
//! Two members that share a page but overlap on it only in part (one has
//! bytes there the other does not cover) are kept apart in tiles
//! ([`kept_apart`]): on the console a write of one leaves the other's bytes
//! outside the overlap as they were, and a pass may read them; on the host
//! each copy has a layout of its own, swizzled per 64 KiB tile, so a write
//! of one scrambles the whole shared tile of the other (seen as a fringe at
//! the water's edge). Overlapping whole on every page they share, nothing
//! of either is kept there on the console either, and they share as the
//! title has them. Two textures with a byte in common are not kept apart any
//! more: the title cannot have both in use, and takes each anew ([`part`],
//! `LEONIDA_ALIAS_PART`; [`watch`] looks at what it has in use at once).
//!
//! **Formats kept apart** ([`kept_apart_by`], in both layouts).
//! Overlapping whole on every page they share is not enough for the HDR
//! colour textures: each copy's bytes are laid out by the host on its own
//! terms, so where two of them cover different parts of each other the
//! title's untouched texels of one are not the host's. Seen as a blue
//! fringe at the shoreline (the RGBA32F texture the shoreline pass writes
//! and reads later, and the R11G11B10 target over part of it) and as bright
//! fringes on foliage and water. So, in this order (a pair counts for the
//! first rule that keeps it apart):
//! - the shoreline's pair (the RGBA32F unordered view and the R11G11B10
//!   target and unordered view) is kept apart where it overlaps in part, in
//!   both layouts;
//! - in tiles, two 2D textures of different formats among R11G11B10,
//!   RGBA16F and RGBA32F, written as targets or unordered views, share no
//!   tile unless they cover the same title bytes, all of them;
//! - a member `LEONIDA_ALIAS_OWN` names shares with no other member. By
//!   default the word `read`: the few kinds the title reads before it writes
//!   them ([`read_first`]), first the `R11G11B10_FLOAT` textures shaders write of
//!   half the size of another, the word `half` ([`light_of_half_a_size`]). The title traces the
//!   water's reflections into such a one, only where there is water, and its
//!   temporal resolve looks for light around a texel in it: with the memory
//!   shared it took what another member had left there, as vivid outlines at
//!   night on what stands before the water, green or blue by what lay there.
//!   (The resolve now asks which texels a ray wrote,
//!   `RAY_CHECKED_TAPS` in `leonida_shader`; the memory of their own covers
//!   what else reads these.) No other target of the format was found to be
//!   read before it is written, on a tour with every texture the title
//!   discards filled with a colour (source: `docs/credits.md`). `26`, the
//!   default before, keeps every member of that DXGI format apart: 152 MiB on
//!   an RTX 4070 Laptop 8 GB at 1440p. Numbers name any formats and `none`
//!   nothing. Where no target of half a size is found, the whole format is
//!   kept apart as `26` does. Where the list leaves no heap, or what a list
//!   given by name costs over the layout without it does not fit in the card's
//!   room (with the heaps of the layouts it replaces; always where the system
//!   gives no figures), the layout is made again without it ([`lay_out`],
//!   [`keeps_own`]).
//!
//! The first layout's line says at `INFO` how many pairs each rule kept
//! apart and the heap each costs against the layout before it.
//!
//! **The heap in pieces** (`LEONIDA_ALIAS_PIECE_MB`, in tiles only; unset: in
//! a frame reset of the title's alone). A new heap of 800 to 1450 MB is cut by
//! the driver in parts of 512 MB, and each asks the card for room in one
//! stretch. At a change of the render size there is none: what was evicted to
//! make room still lies on the card until its place is asked for
//! (`crate::roomfirst`), and Windows puts the part in the PC's memory, for its
//! life. Measured on an RTX 4070 Laptop 8 GB, with a program that makes the same
//! heaps on a card as full as the title's: such a heap was read over the bus
//! after every change, made again eight times too, where small heaps for the
//! same bytes were all on the card. So a layout made in a frame reset takes the
//! past one's heap where that serves it (`crate::roomfirst::past_heap`), and
//! else is cut into heaps of 16 MB, those of the past one first: a copy's tiles
//! are mapped into each heap it lies in ([`tiles::in_pieces`]), a member placed
//! whole lies inside one ([`tiles::unbroken`]; a larger one makes them all
//! larger), and each heap holds the next ([`chain`]), so that a copy that holds
//! the first keeps all. The start's pool is one heap, as it always was.
//!
//! **What a member keeps** ([`apart`], off unless asked for). Two members that share
//! one page share it alone: the title may write one and then read what the
//! other holds on its further pages. The layouts above let them overlap past
//! it (a whole one over the whole of the smaller, a copy's tiles past its
//! pages over any tile of what shares with it), and the further pages came out
//! with the first one's bytes: vivid outlines at night on what stands before
//! the water. With `LEONIDA_ALIAS_OVERLAP_LIMIT` a pair overlaps by the title
//! bytes it has in common at most, in tiles page by page on the pages both
//! cover whole; with `LEONIDA_ALIAS_HDR_APART` the smaller of two textures of
//! different HDR formats that do not cover the same pages alike shares with no
//! member. Each takes the place of the rules above it goes further than (the
//! pairs overlapping in part on a page; the shoreline's and the HDR
//! textures'); the list of `LEONIDA_ALIAS_OWN` holds with them. The memory
//! they cost is in the first layout's line. What a texture taken into use
//! holds of the member before it is `crate::barriers`' (`LEONIDA_DISCARD_ZERO`).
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
//!   mapped yet (lost on tier 2) and the bytes would be missing. Here,
//!   before those copies, [`send`] puts the mappings on the graphics queue
//!   and signals the tiles' fence behind them (`Host::geometry_tiles_sent`),
//!   and the copy queue waits for that fence (`Host::copies_behind_tiles`)
//!   before the copies ([`copies_wait_due`]). Only copies behind a send of
//!   new mappings make the copy queue wait: at the pool's start and its
//!   frame resets, and wherever a buffer member's copy is first made, which
//!   may be mid-run (counted with the pieces' waits,
//!   `crate::pieces::copies_waited`).
//! - No unmapping: a copy keeps its mappings for its life and holds the
//!   heap ([`hold`]); the host lets it go once every submission that may
//!   use it has finished. So no mapping changes under work in flight, and
//!   no queue waits as `crate::sparse`'s unmaps do. A copy let go unused
//!   (another thread's was stored first) is let go by [`send`] through
//!   `crate::host::retire`, as `crate::sparse` lets its ended buffers go,
//!   not while its mapping may still be on the queue.
//! - A read outside a submission (`Host::read_now`) of a copy no
//!   submission used yet reads tiles maybe not mapped: on tier 2 that
//!   reads zero, a defined result, where a placed copy shows another
//!   member's bytes.
//!
//! With the switch off, what remains of this on the submission path is a
//! few relaxed atomic reads per submission ([`send`], [`copies_wait_due`]),
//! no write.
//!
//! Lock order: [`STATE`] is taken under a texture's own lock
//! (`crate::resource` `hosted`); a buffer's copy asks for its place with no
//! lock of `crate::shadow`'s held. Under it only the reservations'
//! (`crate::regions`) and the list of past heaps' ([`PAST`]) are taken, and
//! `leonida_hle`'s table of pages is
//! asked without waiting for it. A place is fixed per member and nothing
//! is reserved by asking: a copy made and let go unused (another thread's
//! was stored first) leaves nothing behind.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_D3D12_OPTIONS, D3D12_FEATURE_DATA_D3D12_OPTIONS, D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_FLAGS, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_DIMENSION_TEXTURE1D, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_DIMENSION_TEXTURE3D,
    D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAGS, D3D12_RESOURCE_HEAP_TIER_2, D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE,
    D3D12_TILE_MAPPING_FLAG_NONE, D3D12_TILE_RANGE_FLAG_NONE, D3D12_TILE_RANGE_FLAG_SKIP, D3D12_TILE_RANGE_FLAGS,
    D3D12_TILE_REGION_SIZE, D3D12_TILED_RESOURCE_COORDINATE, D3D12_TILED_RESOURCES_TIER_2,
    D3D12_TILED_RESOURCES_TIER_3, ID3D12Heap, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::core::Interface;

mod apart;
mod part;
pub(crate) mod watch;

const PAGE: usize = 64 << 10;

/// A title object at an address of the pool.
struct Member {
    /// The object (several may be made at one address; the last is the
    /// member).
    object: usize,
    /// The layout that gave this object a place ([`Layout::id`]), with
    /// `LEONIDA_ALIAS_LET_GO`.
    layout: Option<u64>,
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
    /// Its copy must have exactly those tiles ([`apart::Laid::exact`]).
    exact: bool,
}

/// Where a member's host copy goes ([`texture`], [`buffer`]).
pub(crate) enum Where {
    /// Placed whole in the heap, at the offset.
    Placed(ID3D12Heap, u64),
    /// Reserved, its tiles mapped to the heap tiles named, in order
    /// ([`map`]).
    Tiled(Arc<Pieces>, Arc<[u32]>),
}

/// The heaps of a layout in tiles (module comment, "The heap in pieces"), in
/// the order of its tiles, each held by the one before it ([`chain`]).
pub(crate) struct Pieces {
    heaps: Vec<ID3D12Heap>,
    /// The tiles of each (the last may have fewer); 0: one heap of them all.
    tiles: u32,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pieces {}
// SAFETY: as above.
unsafe impl Sync for Pieces {}

/// A reservation's layout.
struct Layout {
    /// Its number, never another's.
    id: u64,
    range: (usize, usize),
    /// Which placement of the pool it is of
    /// (`crate::regions::pool_placements`).
    placement: u64,
    heaps: Vec<ID3D12Heap>,
    /// In tiles: the same heaps, for the copies' mappings.
    pieces: Option<Arc<Pieces>>,
    /// Its heaps' bytes.
    held: u64,
    places: HashMap<usize, Place>,
    /// In tiles: which heap tiles live members' copies are mapped to
    /// ([`map`], [`gone`]), for the count of tiles in use.
    uses: Option<tiles::Uses>,
    /// With `LEONIDA_ALIAS_LET_GO`, the views of its members the title
    /// released: entry and generation, never a resource or a hold on one.
    released: HashSet<u64>,
    /// The title released all of it at a frame reset ([`reset_begins`]): its
    /// heaps are leaving the card, no copy is placed in them any more.
    ended: bool,
}

#[derive(Default)]
struct State {
    /// By address.
    members: BTreeMap<usize, Member>,
    layouts: Vec<Layout>,
    /// Reservations (with their placement) no heap could be made for: not
    /// tried again.
    refused: Vec<(usize, usize, u64)>,
    /// With `LEONIDA_ALIAS_LET_GO`: objects out of `members` that the title
    /// has not released yet, by object and address, with their layout.
    late: HashMap<(usize, usize), u64>,
    reset: ResetViews,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for State {}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

// Past placements let go (`LEONIDA_ALIAS_LET_GO`, on by default).
//
// A copy placed in the pool's heap holds the heap ([`hold`]), and a slot of a
// title heap holds the resource it shows until it is made again. After the
// title placed its pool anew (a frame reset: another resolution, say), slots
// it does not write again go on holding copies of the placement before, and
// with them its whole heap. Here the views of the pool's objects are noted as
// the title releases the objects ([`gone`], before their views expire); once
// their layout is over, the slots that still show them are made null
// (`crate::descriptor::unmake_reset_views`).
//
// **Why no list reads a slot made null.** A slot is touched only if the view
// it was made from has expired (the title released the object) and it was not
// made again since, asked under the lock every making holds. The views wait
// three frames, for lists recorded before the reset to reach the queues, and
// the host queues are settled under the submission lock before any slot is
// written. A slot another holds (`crate::texevents::linger_over`) is tried
// again later. Source: `docs/credits.md`.
//
// **Targets with memory of their own** (`LEONIDA_RESET_TARGET_VIEWS`, on).
// The slots the title writes no more after a reset also show its old targets
// that lie in no layout, and kept each on the card for good. Their views wait
// apart until the targets together hold [`LOOSE_LEAST`], as making slots null
// settles the queues, or go with a past placement's.
//
// **How often.** Each try settles both queues and walks every slot. The next
// one waits twice as long as the last did, from 3 frames up to [`MOST_WAIT`],
// whatever brought the views; and after [`TRIES`] tries that made no slot null
// the views are kept with no try due, until views that are new come. (A slot
// held for good asked for a settle every 120 frames, for ever; objects that end
// one after another could ask for one every 3.)

impl State {
    fn add_member(&mut self, address: usize, member: Member, track: bool) {
        if let Some(old) = self.members.insert(address, member)
            && track
            && let Some(id) = old.layout
        {
            self.late.insert((old.object, address), id);
        }
    }

    /// `layout` is made: each of its places is its member's.
    fn publish(&mut self, layout: Layout) {
        for address in layout.places.keys() {
            if let Some(member) = self.members.get_mut(address) {
                member.layout = Some(layout.id);
            }
        }
        self.layouts.push(layout);
    }

    /// The layout `object` at `address` had its place in, the object being
    /// released.
    fn remove_member(&mut self, object: usize, address: usize) -> Option<u64> {
        if let Some(id) = self.late.remove(&(object, address)) {
            return Some(id);
        }
        self.members.get(&address).filter(|m| m.object == object)?;
        self.members.remove(&address)?.layout
    }

    fn unreleased(&self, ids: &[u64]) -> usize {
        let members = self.members.values().filter_map(|m| m.layout.as_ref());
        self.late.values().chain(members).filter(|id| ids.contains(id)).count()
    }

    /// The layouts whose every object the title released end, each once, and give
    /// up their heaps.
    fn end_released(&mut self) -> Vec<(u64, Vec<ID3D12Heap>, u64)> {
        let left: Vec<usize> = self.layouts.iter().map(|l| self.unreleased(&[l.id])).collect();
        let over = self.layouts.iter_mut().zip(left).filter(|(l, left)| *left == 0 && !l.ended);
        over.map(|(l, _)| {
            (l.ended, l.pieces) = (true, None);
            l.places.clear();
            (l.id, std::mem::take(&mut l.heaps), l.held)
        })
        .collect()
    }

    /// The views of every object the title released that wait to be let go, with
    /// no try due for them any more.
    fn views_now(&mut self) -> HashSet<u64> {
        let mut keys = std::mem::take(&mut self.reset.keys);
        keys.extend(self.reset.loose.drain());
        (self.reset.loose_bytes, self.reset.after) = (0, 0);
        for layout in self.layouts.iter_mut().filter(|l| l.ended) {
            keys.extend(layout.released.drain());
        }
        keys
    }

    fn release_views(&mut self, id: u64, keys: Vec<u64>, frame: u64) {
        if let Some(layout) = self.layouts.iter_mut().find(|l| l.id == id) {
            layout.released.extend(keys);
        } else {
            // Its layout went before, or while the views were looked up.
            self.reset.enqueue(keys, frame);
        }
    }

    /// The layouts of other placements than `placement`, and of reservations
    /// not in `ranges`, to `retired`; their released views wait to be let go.
    fn prune(&mut self, placement: u64, ranges: &[(usize, usize)], frame: u64, retired: &mut Vec<Layout>) {
        self.refused.retain(|r| r.2 == placement && ranges.contains(&(r.0, r.1)));
        for i in (0..self.layouts.len()).rev() {
            let layout = &self.layouts[i];
            if layout.placement == placement && ranges.contains(&layout.range) {
                continue;
            }
            let mut layout = self.layouts.swap_remove(i);
            for &address in layout.places.keys() {
                if self.members.get(&address).is_some_and(|m| m.layout == Some(layout.id))
                    && let Some(old) = self.members.remove(&address)
                {
                    self.late.insert((old.object, address), layout.id);
                }
            }
            self.reset.enqueue(layout.released.drain(), frame);
            retired.push(layout);
        }
    }
}

/// The bytes of released targets outside every layout that are worth a try of
/// their own (it settles the queues): a small target that ends in play is not,
/// a frame reset lets go of far more.
const LOOSE_LEAST: u64 = 128 << 20;
/// The longest wait between two tries, in frames.
const MOST_WAIT: u64 = 96;
/// The tries in a row that made no slot null before the views only wait.
const TRIES: u8 = 8;

/// The views of retired layouts, and of targets outside a layout once they are
/// worth it. As in slotfree, allow three submit
/// frames for lists recorded before a reset to reach the queues. The host
/// must still drain those queues before changing any shader-visible slot.
#[derive(Default)]
struct ResetViews {
    /// The frame from which a try is due; 0: none is.
    after: u64,
    keys: HashSet<u64>,
    /// The last try's frame, and the wait after it: a try is a settle of the
    /// queues, whatever asked for it and whatever came of it.
    last: Option<u64>,
    interval: u64,
    /// Tries since a slot was last made null or a new view came.
    fruitless: u8,
    /// Of targets outside a layout, not yet [`LOOSE_LEAST`] together; their bytes.
    loose: HashSet<u64>,
    loose_bytes: u64,
}

impl ResetViews {
    fn enqueue(&mut self, keys: impl IntoIterator<Item = u64>, frame: u64) {
        let mut keys = keys.into_iter();
        if let Some(first) = keys.next() {
            let before = self.keys.len();
            self.keys.insert(first);
            self.keys.extend(keys);
            self.keys.extend(self.loose.drain());
            self.loose_bytes = 0;
            if self.keys.len() > before {
                self.fruitless = 0;
            }
            self.schedule(frame);
        }
    }

    /// The views `keys` of a target of `bytes` outside every layout, which the
    /// title released. They wait until [`LOOSE_LEAST`] is reached, or go with a
    /// try asked for in this frame; one asked for before is not put off.
    fn enqueue_loose(&mut self, keys: impl IntoIterator<Item = u64>, bytes: u64, frame: u64) {
        self.loose.extend(keys);
        self.loose_bytes = self.loose_bytes.saturating_add(bytes);
        let joins = self.after == frame.saturating_add(3);
        if joins || (self.loose_bytes >= LOOSE_LEAST && self.after == 0) {
            let keys = std::mem::take(&mut self.loose);
            self.enqueue(keys, frame);
        }
    }

    fn schedule(&mut self, frame: u64) {
        if self.fruitless >= TRIES {
            self.after = 0;
            return;
        }
        let earliest = self.last.map_or(0, |last| last.saturating_add(self.interval));
        // Even a duplicate arrival needs its full recording grace period.
        self.after = self.after.max(frame.saturating_add(3)).max(earliest);
    }

    /// After a try that made `cleared` slots null, `keys` are for another.
    fn retry(&mut self, keys: HashSet<u64>, frame: u64, cleared: u32) {
        if cleared != 0 {
            self.fruitless = 0;
        }
        let again = !keys.is_empty();
        self.keys.extend(keys);
        if again || (self.after == 0 && !self.keys.is_empty()) {
            self.schedule(frame);
        }
    }

    /// The queues were settled for a try: the views to look for, if the
    /// submissions started have all finished. Counted either way.
    fn drained(&mut self, frame: u64, submissions: (u64, u64)) -> Option<HashSet<u64>> {
        self.interval = match self.last {
            Some(last) if frame.saturating_sub(last) <= 2 * MOST_WAIT => (self.interval * 2).min(MOST_WAIT),
            _ => 3,
        };
        self.last = Some(frame);
        self.fruitless = self.fruitless.saturating_add(1);
        let keys = self.take(frame, submissions);
        if !self.keys.is_empty() {
            self.schedule(frame);
        }
        keys
    }

    fn take(&mut self, frame: u64, (started, finished): (u64, u64)) -> Option<HashSet<u64>> {
        if self.after == 0 || self.keys.is_empty() || frame < self.after || started != finished {
            return None;
        }
        self.after = 0;
        let keys = std::mem::take(&mut self.keys);
        if self.loose_bytes >= LOOSE_LEAST {
            let loose = std::mem::take(&mut self.loose);
            self.enqueue(loose, frame);
        }
        Some(keys)
    }
}

/// Fast negative check at each submission. Only written under STATE.
static RESET_AFTER: AtomicU64 = AtomicU64::new(0);

// The submitting thread asks [`reset_due`], settles the queues, and comes back
// to [`reset_views`]: when it began, then how long the settle took.
thread_local! {
    static SETTLE_BEGAN: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
    static SETTLE_TOOK: std::cell::Cell<Option<std::time::Duration>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn reset_due() -> bool {
    let after = RESET_AFTER.load(Acquire);
    if after == 0 || crate::frame::current() < after {
        return false;
    }
    SETTLE_BEGAN.set(Some(std::time::Instant::now()));
    true
}

/// Under the submission lock after settling. Another reset may have
/// extended the wait since reset_due, so recheck while taking the keys.
pub(crate) fn reset_views() -> Option<HashSet<u64>> {
    SETTLE_TOOK.set(SETTLE_BEGAN.take().map(|began| began.elapsed()));
    let mut g = state();
    let reset = &mut g.as_mut()?.reset;
    let keys = reset.drained(crate::frame::current(), crate::host::submissions());
    RESET_AFTER.store(reset.after, Release);
    drop(g);
    if keys.is_none() {
        tried(0, 0, std::time::Duration::ZERO);
    }
    keys
}

/// What a try cost, said once for each: the queues' settle and the `walk` over
/// the slots, with the slots left for another try.
pub(crate) fn tried(cleared: u32, left: u32, walk: std::time::Duration) {
    if let Some(settle) = SETTLE_TOOK.take() {
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
        tracing::info!(cleared, left, settle_ms = ms(settle), walk_ms = ms(walk), "view slots: looked at for what the title let go");
    }
}

/// The views waiting to be looked for, taken with no wait.
#[cfg(test)]
pub(crate) fn waiting_views() -> HashSet<u64> {
    state().as_mut().map(|s| std::mem::take(&mut s.reset.keys)).unwrap_or_default()
}

/// The slots made from `keys` could not be made null yet, `cleared` others were.
/// Called only after releasing every heap's slot locks.
pub(crate) fn retry_views(keys: HashSet<u64>, cleared: u32) {
    if keys.is_empty() && cleared == 0 {
        return;
    }
    let mut g = state();
    let s = g.get_or_insert_with(State::default);
    s.reset.retry(keys, crate::frame::current(), cleared);
    RESET_AFTER.store(s.reset.after, Release);
}

/// The heaps of a past layout that are still alive, their addresses and bytes:
/// no reference of ours, each leaves [`PAST`] as the host destroys it
/// ([`heap_destroyed`]). Looked for together: a layout made in a frame reset has a
/// heap a piece (13 of 64 MB in play at 1440p, and up to 60 of 16 MB), and what
/// holds one holds those behind it ([`chain`]).
struct Past {
    heaps: Vec<(usize, u64)>,
    since: std::time::Instant,
    /// What holds it was looked for.
    looked: bool,
}

/// The heaps [`over`] saw off and the host has not destroyed. Taken last, with
/// no other lock asked under it.
static PAST: Mutex<Vec<Past>> = Mutex::new(Vec::new());
/// A past heap goes within a few frames; one alive this long is held.
const HELD_LONG: std::time::Duration = std::time::Duration::from_secs(10);

fn past() -> std::sync::MutexGuard<'static, Vec<Past>> {
    PAST.lock().unwrap_or_else(|e| e.into_inner())
}

/// The host destroyed the pool's heap that was at `heap` (`crate::hostmem`), or
/// the next placement took it over.
pub(crate) fn heap_destroyed(heap: usize) {
    over_with(&mut past(), heap);
}

fn over_with(past: &mut Vec<Past>, heap: usize) {
    past.retain_mut(|p| {
        p.heaps.retain(|h| h.0 != heap);
        !p.heaps.is_empty()
    });
}

/// Of `past`, those held for [`HELD_LONG`] at `now`, each layout given once: its
/// heaps, address and bytes.
fn held_long(past: &mut [Past], now: std::time::Instant) -> Vec<Vec<(usize, u64)>> {
    let long = past.iter_mut().filter(|p| !p.looked && now.saturating_duration_since(p.since) >= HELD_LONG);
    long.map(|p| {
        p.looked = true;
        p.heaps.clone()
    })
    .collect()
}

/// Says once what holds the heaps of each past layout that did not go (hundreds
/// of MB of an 8 GB card), and has the slots among it that show released objects
/// made null as any other. On a thread of its own: it asks every slot, once a
/// layout.
fn look_for_holders() {
    let held = held_long(&mut past(), std::time::Instant::now());
    if held.is_empty() {
        return;
    }
    let look = move || {
        for heaps in held {
            let holders = crate::descriptor::holders(&heaps.iter().map(|h| h.0).collect());
            let still: Vec<u64> = {
                let past = past();
                heaps.iter().filter(|h| past.iter().any(|p| p.heaps.contains(h))).map(|h| h.1).collect()
            };
            if still.is_empty() {
                continue;
            }
            tracing::info!(
                heaps = still.len(),
                mb = still.iter().sum::<u64>() >> 20,
                slots_of_released_objects = holders.expired.len(),
                slots_of_live_objects = holders.live,
                slots_by_address = holders.placed,
                other_slots = holders.other,
                not_asked = holders.busy,
                "alias pool: a past placement's heaps are still held after ten seconds (LEONIDA_ALIAS_LET_GO)"
            );
            retry_views(holders.expired, 0);
        }
    };
    if let Err(error) = std::thread::Builder::new().name("leonida-past-heaps".into()).spawn(look) {
        tracing::debug!(%error, "alias pool: no thread to look for what holds a past heap");
    }
}

/// The title's frame reset makes things again from here on
/// (`crate::dlss::resetting`). In its own order the pool ends first, every
/// object released and the addresses given back; then come its other targets,
/// owner by owner, each let go of and made again; the next pool is reserved and
/// filled last, still inside the reset. So a layout with no object left is over
/// now, not at the next reservation ([`State::prune`]), by when most of the next
/// size's surfaces are made: its heaps are noted (`crate::roomfirst`).
pub(crate) fn reset_begins() {
    if !crate::perf_flags::alias_let_go() {
        return;
    }
    let ended = state().as_mut().map(State::end_released).unwrap_or_default();
    for (id, heaps, held) in ended {
        note_past(&heaps);
        crate::roomfirst::pool_over(id, &heaps, held);
    }
}

/// The views to look for now, with the card idle ([`State::views_now`]).
pub(crate) fn views_now() -> HashSet<u64> {
    if !crate::perf_flags::alias_let_go() {
        return HashSet::new();
    }
    let mut g = state();
    let Some(s) = g.as_mut() else { return HashSet::new() };
    let keys = s.views_now();
    RESET_AFTER.store(s.reset.after, Release);
    keys
}

/// Once a second: a placement can be over with no copy asked of the next.
pub(crate) fn trim_layouts() {
    if !crate::perf_flags::alias_let_go() {
        return;
    }
    look_for_holders();
    let mut retired = Vec::new();
    let mut g = state();
    let Some(s) = g.as_mut() else { return };
    if s.layouts.is_empty() && s.refused.is_empty() {
        return;
    }
    let (placement, ranges) = crate::regions::pool_snapshot();
    s.prune(placement, &ranges, crate::frame::current(), &mut retired);
    RESET_AFTER.store(s.reset.after, Release);
    drop(g);
    over(&retired);
    drop(retired);
}

/// Copies asked for at the pool's addresses that got memory of their own beside
/// its heaps, since the start: made after the layout, unlike the one laid out,
/// asked for while the pages could not be, refused by the host.
pub(crate) fn own_copies() -> [u64; 4] {
    [LATE, UNLIKE, BUSY, REFUSED].map(|c| COUNT[c].load(Relaxed))
}

/// Objects of the layouts numbered `ids`, which are over, that the title has not
/// released.
pub(crate) fn unreleased(ids: &[u64]) -> usize {
    state().as_ref().map_or(0, |s| s.unreleased(ids))
}

/// `heaps`, of a layout that is over, are looked for until the host destroys them.
fn note_past(heaps: &[ID3D12Heap]) {
    if heaps.is_empty() {
        return;
    }
    let heaps = heaps.iter().map(|heap| (heap.as_raw() as usize, heap_size(heap))).collect();
    past().push(Past { heaps, since: std::time::Instant::now(), looked: false });
}

/// The layouts `retired` are over: said, and their heaps noted for the next
/// frame's begin (`crate::roomfirst`).
fn over(retired: &[Layout]) {
    if retired.is_empty() {
        return;
    }
    for layout in retired {
        note_past(&layout.heaps);
    }
    for layout in retired.iter().filter(|l| !l.ended) {
        crate::roomfirst::pool_over(layout.id, &layout.heaps, layout.held);
    }
    let mb = retired.iter().map(|l| l.held).sum::<u64>() >> 20;
    tracing::info!(layouts = retired.len(), mb, "alias pool: past placements let go (LEONIDA_ALIAS_LET_GO)");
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
/// Pairs kept apart in tiles ([`kept_apart`]); layouts in tiles that broke
/// the restriction and were placed instead (expected 0).
const TILED_APART: usize = 13;
const TILED_UNSOUND: usize = 14;
/// Pairs kept apart by format ([`kept_apart_by`]), and layouts made
/// again without `LEONIDA_ALIAS_OWN`'s list for want of a heap or room.
const FORMAT_APART: usize = 15;
const OWN_DROPPED: usize = 16;
const COUNTS: usize = 17;
static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// Whether a layout's line was said at `INFO` once ([`lay_out_with`]).
static FORMAT_SAID: AtomicBool = AtomicBool::new(false);
/// Of the layout made last: members, the bytes of a host copy each, the
/// heaps' bytes, the title's own pages under the members.
static LAST: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The bytes of the title's pages under the members of the layout made last
/// (`crate::cardsave::account`).
pub(crate) fn title_pages() -> u64 {
    LAST[3].load(Relaxed)
}

/// The title made `object`, of host description `desc`, at `[address,
/// end)` (a buffer's: its bytes on 64 KiB): a member, if the address is in
/// the pool.
/// `casts`: the formats a texture's host copy is made castable to.
pub(crate) fn member(object: usize, address: usize, end: usize, desc: D3D12_RESOURCE_DESC, casts: Box<[u32]>) {
    if crate::regions::pool_range_of(address).is_none() {
        return;
    }
    let member = Member { object, layout: None, end, desc, casts };
    state().get_or_insert_with(State::default).add_member(address, member, crate::perf_flags::alias_let_go());
}

/// `object` ended, before its views expire. `address`: of one at an address of
/// title memory. `target`: the bytes of its host copy, for a texture draws or
/// shaders write with memory of its own.
pub(crate) fn gone(object: usize, address: Option<usize>, target: Option<u64>) {
    let placed_in = address.and_then(|address| end_member(object, address));
    let target = target.filter(|_| placed_in.is_none() && crate::perf_flags::reset_target_views());
    if (placed_in.is_none() && target.is_none()) || !crate::perf_flags::alias_let_go() {
        return;
    }
    // The table of views is never asked under this module's lock.
    let keys = crate::descriptor::pool_view_keys(object);
    if keys.is_empty() {
        return;
    }
    let mut g = state();
    let s = g.get_or_insert_with(State::default);
    let frame = crate::frame::current();
    match placed_in {
        Some(id) => s.release_views(id, keys, frame),
        None => s.reset.enqueue_loose(keys, target.unwrap_or(0), frame),
    }
    RESET_AFTER.store(s.reset.after, Release);
}

/// `object` at `address` is no member any more: the layout it had its place in.
fn end_member(object: usize, address: usize) -> Option<u64> {
    let mut g = state();
    let s = g.as_mut()?;
    if s.members.get(&address).is_some_and(|m| m.object == object) {
        let id = s.remove_member(object, address);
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
        id
    } else {
        s.remove_member(object, address)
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
    if crate::regions::pool_range_of(address).is_some() {
        crate::roomfirst::before_new(true);
    }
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

/// The private data a resource holds its heap by ([`hold`]).
// {8E0B2F64-6C1D-4E57-9A33-51D0C7A4E2B9}
const KEY: windows::core::GUID = windows::core::GUID::from_u128(0x8e0b2f64_6c1d_4e57_9a33_51d0c7a4e2b9);

/// Whether `resource`, the host copy of the title's at address `at`, lies in a
/// heap it holds ([`hold`]): of a texture, the alias pool's.
pub(crate) fn pooled(at: usize, resource: &ID3D12Resource) -> bool {
    let mut size = 0u32;
    // SAFETY: a plain query; only the size is asked for.
    let asked = unsafe { resource.GetPrivateData(&KEY, &mut size, None) };
    let pooled = asked.is_ok() && size != 0;
    if pooled {
        watch::made(at, resource);
    }
    pooled
}

/// The address of the heap `resource` lies in and holds ([`hold`]).
pub(crate) fn held_heap(resource: &ID3D12Resource) -> Option<usize> {
    let mut heap: Option<windows::core::IUnknown> = None;
    let mut size = size_of_val(&heap) as u32;
    // SAFETY: under this key only [`hold`]'s interfaces are kept; the query adds
    // a reference to the one it gives, which `heap` lets go.
    unsafe { resource.GetPrivateData(&KEY, &mut size, Some((&raw mut heap).cast())) }.ok()?;
    heap.map(|h| h.as_raw() as usize)
}

/// The private data a heap of a layout holds the next by ([`chain`]).
// {8E0B2F64-6C1D-4E57-9A33-51D0C7A4E2BA}
const NEXT: windows::core::GUID = windows::core::GUID::from_u128(0x8e0b2f64_6c1d_4e57_9a33_51d0c7a4e2ba);

/// Each of `heaps` holds the next until the host destroys it, so that what
/// holds the first ([`hold`]) keeps them all. `false` where one cannot.
fn chain(heaps: &[ID3D12Heap]) -> bool {
    if let Some(last) = heaps.last() {
        // (One taken from a past layout may hold that one's next.)
        // SAFETY: a plain call on a live object: no data, which lets go of what is there.
        let _ = unsafe { last.SetPrivateData(&NEXT, 0, None) };
    }
    // SAFETY: a plain call on live objects, as in [`hold`].
    heaps.windows(2).all(|pair| unsafe { pair[0].SetPrivateDataInterface(&NEXT, &pair[1]) }.is_ok())
}

/// `heap` holds no other any more: a past layout's that the next one takes over.
pub(crate) fn unchain(heap: &ID3D12Heap) {
    // SAFETY: a plain call on a live object: no data, which lets go of what is there.
    let _ = unsafe { heap.SetPrivateData(&NEXT, 0, None) };
}

const PER_MB: u32 = ((1 << 20) / PAGE) as u32;
/// The size, in tiles, of the heaps a layout made in a frame reset is cut into:
/// the smallest offered, and larger where a member placed whole is. The room there
/// is lies in many stretches by then. On an RTX 4070 Laptop 8 GB with 4.4 GB of
/// the rest of a title on the card, pieces of 64 MB left 128 to 1088 MB in the
/// PC's memory after changes that asked for 6.4 to 6.9 GB of a budget of 7.0,
/// pieces of 32 MB 0 to 256 and pieces of 16 MB none.
const PIECE: u32 = 16 * PER_MB;

/// The size of the pool's heaps in tiles asked for with
/// `LEONIDA_ALIAS_PIECE_MB` (module comment, "The heap in pieces"): `None` unset
/// or a word that is no number ([`PIECE`] in a frame reset, else one heap); one
/// heap of them all (0) with `0`; else a power of two from 16 to 512 MiB (the
/// next one up), always.
fn piece_asked(value: Option<&str>) -> Option<u32> {
    match value.and_then(|v| v.trim().parse::<u32>().ok())? {
        0 => Some(0),
        mb => Some(mb.clamp(16, 512).next_power_of_two() * PER_MB),
    }
}

/// [`piece_asked`] of the environment, read once and said.
fn piece() -> Option<u32> {
    static TILES: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *TILES.get_or_init(|| {
        let tiles = piece_asked(std::env::var("LEONIDA_ALIAS_PIECE_MB").ok().as_deref());
        if let Some(tiles) = tiles {
            tracing::info!(mb = (tiles as usize * PAGE) >> 20, "alias pool: its tiles in heaps of this size, 0 for one (LEONIDA_ALIAS_PIECE_MB)");
        }
        tiles
    })
}

/// `resource`, placed in `heap`, holds it until the host destroys it.
/// `false` where it cannot be made to (said once): the caller lets the
/// resource go and makes the copy on its own.
pub(crate) fn hold(resource: &ID3D12Resource, heap: &ID3D12Heap) -> bool {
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
    use windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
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
        let kept = |l: &Layout| l.placement == placement && live.contains(&l.range);
        // Their heaps go with their last resources: room for the new one
        // ([`keeps_own`]).
        let replaced: u64 = s.layouts.iter().filter(|l| !kept(l)).map(|l| l.held).sum();
        if crate::perf_flags::alias_let_go() {
            let mut retired = Vec::new();
            s.prune(placement, &live, crate::frame::current(), &mut retired);
            RESET_AFTER.store(s.reset.after, Release);
            over(&retired);
        } else {
            s.layouts.retain(kept);
        }
        s.refused.retain(|r| r.2 == placement && live.contains(&(r.0, r.1)));
        if s.refused.contains(&(range.0, range.1, placement)) {
            return None;
        }
        match lay_out(&s.members, range, placement, replaced) {
            Ok(layout) => s.publish(layout),
            Err(Why::Busy) => {
                COUNT[BUSY].fetch_add(1, Relaxed);
                return None;
            }
            Err(Why::NoHeap | Why::NoRoom) => {
                COUNT[NO_HEAP].fetch_add(1, Relaxed);
                s.refused.push((range.0, range.1, placement));
                return None;
            }
        }
    }
    let layout = s.layouts.iter().find(|l| l.range == range && l.placement == placement && !l.ended)?;
    let Some(place) = layout.places.get(&address) else {
        COUNT[LATE].fetch_add(1, Relaxed);
        return None;
    };
    if !same(&place.desc, desc) {
        COUNT[UNLIKE].fetch_add(1, Relaxed);
        return None;
    }
    Some(match &place.tiles {
        Some(tiles) => Where::Tiled(layout.pieces.clone()?, tiles.clone()),
        None => Where::Placed(layout.heaps[place.heap].clone(), place.offset),
    })
}

/// Whether the pool is laid out in tiles where the host can, and whether
/// `LEONIDA_ALIAS_TILED` was set (on by default, `0` turns it off; module
/// comment, "Tiles"). Said once, with whether it is the default.
fn tiled_asked() -> (bool, bool) {
    static ON: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let (on, set) = crate::perf_flags::default_on("LEONIDA_ALIAS_TILED");
        tracing::info!(on, source = crate::perf_flags::source(set), "perf: alias pool in 64 KiB tiles (LEONIDA_ALIAS_TILED)");
        (on, set)
    })
}

/// What [`tiled_host`] will say, for a choice made before the pool is laid out
/// (`crate::cardmem::share_pool`): every NVIDIA card with Direct3D 12 on Windows
/// that this runs on has the two tiers it asks for besides.
pub(crate) fn tiles_expected() -> bool {
    tiled_asked().0
        && crate::host::host_if_initialized()
            .is_some_and(|host| host.is_discrete_nvidia() && !crate::host::on_wine() && host.device10().is_some())
}

/// Whether this host lays the pool out in tiles: asked for, one heap for
/// every kind of resource, tiled resources of the second tier at least
/// (reads of a tile not mapped give zero, writes to one are dropped; the
/// first tier leaves both undefined), an NVIDIA card (the only one the
/// layout was run on; others keep the placed layout until one is tried) and
/// not under Wine (vkd3d's sparse binding; see `crate::sparse`). Said once,
/// with why not.
fn tiled_host(host: &crate::host::Host, options: &D3D12_FEATURE_DATA_D3D12_OPTIONS, one_heap: bool) -> bool {
    let (asked, set) = tiled_asked();
    if !asked {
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
        // On by default, a host that cannot is no surprise: said at info.
        Some(why) if !set => tracing::info!(tier, "alias pool: placed resources kept, not tiles: {why}"),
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
    pieces: Arc<Pieces>,
    /// Its tiles, from its first in order: runs of heap tiles next to each
    /// other (first, count).
    runs: Vec<(u32, u32)>,
    tiles: u32,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Mapping {}

/// What waits for the graphics queue ([`map`], [`send`]) and whether the
/// copy queue must go behind the tiles' fence ([`copies_wait_due`]). One
/// for the process ([`MAPPINGS`]); the tests make their own.
struct Pending<T> {
    queued: Mutex<Vec<T>>,
    /// Something was queued since the last send.
    due: AtomicBool,
    /// Mappings were sent that the copy queue has not been put behind yet.
    copies_due: AtomicBool,
}

impl<T> Pending<T> {
    const fn new() -> Self {
        Self { queued: Mutex::new(Vec::new()), due: AtomicBool::new(false), copies_due: AtomicBool::new(false) }
    }

    /// `item` waits for the next send. (Marked after it is in: a send that
    /// misses the mark leaves it to the next, and the copy it maps reaches
    /// a list only through a later submission, whose sends see it.)
    fn push(&self, item: T) {
        self.queued.lock().unwrap_or_else(|e| e.into_inner()).push(item);
        self.due.store(true, Release);
    }

    /// Everything queued since the last send, to `send`, which puts it on
    /// the graphics queue and signals the tiles' fence behind it; the copy
    /// queue is due to wait from then on, not before. Nothing (one relaxed
    /// read) when nothing was queued. Whether anything was sent.
    fn send(&self, send: impl FnOnce(Vec<T>)) -> bool {
        if !self.due.load(Relaxed) || !self.due.swap(false, Acquire) {
            return false;
        }
        let queued = std::mem::take(&mut *self.queued.lock().unwrap_or_else(|e| e.into_inner()));
        if queued.is_empty() {
            return false;
        }
        send(queued);
        self.copies_due.store(true, Release);
        true
    }

    /// Whether the copy queue must go behind the tiles' fence before its
    /// next copies: something was sent since it last was asked. `true`
    /// once per send.
    fn copies_wait_due(&self) -> bool {
        self.copies_due.load(Relaxed) && self.copies_due.swap(false, Acquire)
    }
}

static MAPPINGS: Pending<Mapping> = Pending::new();

/// Whether the copy queue must go behind the tiles' fence before its next
/// copies (`Host::copies_behind_tiles`): mappings were sent ([`send`]) since
/// it last did. Asked, under the submission lock, right before the owned
/// sends' copies; `false` always with the placed layout (one relaxed read),
/// so that path is as before.
pub(crate) fn copies_wait_due() -> bool {
    MAPPINGS.copies_wait_due()
}

/// Of the heap tiles laid out for a member, those a reserved copy of
/// `count` tiles is mapped to, its first `count`; `None` for a copy of no
/// tile or of more tiles than laid out ([`map`] refuses it).
fn tiles_for(count: u32, laid_out: &[u32]) -> Option<&[u32]> {
    if count == 0 {
        return None;
    }
    laid_out.get(..count as usize)
}

/// Whether the member at `address` laid out on `tiles` needs all of them
/// ([`Place::exact`]).
fn exact_at(address: usize, tiles: &Arc<[u32]>) -> bool {
    let g = state();
    let places = g.iter().flat_map(|s| &s.layouts).filter_map(|l| l.places.get(&address));
    places.into_iter().any(|p| p.exact && p.tiles.as_ref().is_some_and(|t| Arc::ptr_eq(t, tiles)))
}

/// The reserved copy `resource` of the member at `address`
/// ([`Where::Tiled`]) gets its tiles mapped to the heap tiles `tiles` names in
/// `pieces`, on the graphics queue ahead of anything that may use it ([`send`],
/// module comment), and holds the heaps ([`hold`] of the first, [`chain`]).
/// `false` where it has more tiles than laid out or cannot hold them (counted):
/// the caller lets it go and makes the copy on its own.
pub(crate) fn map(address: usize, resource: &ID3D12Resource, pieces: &Arc<Pieces>, tiles: &Arc<[u32]>) -> bool {
    let (Some(host), Some(heap)) = (crate::host::host(), pieces.heaps.first()) else { return false };
    let mut count = 0u32;
    // SAFETY: a plain query on a live reserved resource; only the count is
    // asked for.
    unsafe { host.device.GetResourceTiling(resource, Some(&mut count), None, None, None, 0, std::ptr::null_mut()) };
    let fits = count as usize == tiles.len() || !exact_at(address, tiles);
    let Some(mine) = tiles_for(count, tiles).filter(|_| fits && hold(resource, heap)) else {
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
    };
    MAPPINGS.push(Mapping { resource: resource.clone(), pieces: pieces.clone(), runs: tiles::runs(mine), tiles: count });
    COUNT[TILED_MAPPED].fetch_add(1, Relaxed);
    // For the count of tiles in use: the layout whose heaps they are.
    let mut g = state();
    if let Some(s) = g.as_mut()
        && let Some(uses) = s
            .layouts
            .iter_mut()
            .find(|l| l.pieces.as_ref().is_some_and(|p| Arc::ptr_eq(p, pieces)) && address >= l.range.0 && address < l.range.1)
            .and_then(|l| l.uses.as_mut())
    {
        uses.map(address, mine);
    }
    true
}

/// The mappings queued since the last send ([`map`]), on the graphics queue,
/// then the tiles' fence signalled behind them there for the copy queue
/// (`Host::copies_behind_tiles`, [`copies_wait_due`]). Under the submission
/// lock, at every place the module comment ("Tiles and the queues") names.
/// Nothing to do (one relaxed read) when nothing was queued.
pub(crate) fn send(host: &crate::host::Host) {
    MAPPINGS.send(|mappings| send_now(host, mappings));
}

/// One mapping of a copy to one of the heaps it lies in: the heap, and of each
/// range a flag, its first tile there and its count.
type Ranges = (usize, Vec<D3D12_TILE_RANGE_FLAGS>, Vec<u32>, Vec<u32>);

/// The mappings of `m`, one for each heap its copy lies in. Each names all of
/// the copy's tiles, those of the other heaps to be left as they are.
fn ranges_of(m: &Mapping) -> Vec<Ranges> {
    let flag = |r: &(Option<u32>, u32)| if r.0.is_some() { D3D12_TILE_RANGE_FLAG_NONE } else { D3D12_TILE_RANGE_FLAG_SKIP };
    let calls = tiles::in_pieces(&m.runs, m.pieces.tiles).into_iter();
    calls
        .map(|(heap, ranges)| {
            let starts = ranges.iter().map(|r| r.0.unwrap_or(0)).collect();
            (heap as usize, ranges.iter().map(flag).collect(), starts, ranges.iter().map(|r| r.1).collect())
        })
        .collect()
}

/// Puts the mappings `calls` of `m` ([`ranges_of`]) on `queue`.
fn put(queue: &windows::Win32::Graphics::Direct3D12::ID3D12CommandQueue, m: &Mapping, calls: &[Ranges]) {
    let first = [D3D12_TILED_RESOURCE_COORDINATE::default()];
    let size = [D3D12_TILE_REGION_SIZE { NumTiles: m.tiles, UseBox: false.into(), ..Default::default() }];
    for (heap, flags, starts, counts) in calls {
        let Some(heap) = m.pieces.heaps.get(*heap) else { continue };
        // SAFETY: a queue of ours, a live reserved resource and heap (held by
        // the mapping); one region of all its tiles from its first, in its
        // tile order; as many ranges as the three arrays hold, those not
        // skipped all inside the heap (laid out so).
        unsafe {
            queue.UpdateTileMappings(
                &m.resource,
                1,
                Some(first.as_ptr()),
                Some(size.as_ptr()),
                heap,
                starts.len() as u32,
                // (All of them in this heap: no flags.)
                flags.contains(&D3D12_TILE_RANGE_FLAG_SKIP).then_some(flags.as_ptr()),
                Some(starts.as_ptr()),
                Some(counts.as_ptr()),
                D3D12_TILE_MAPPING_FLAG_NONE,
            );
        }
    }
}

fn send_now(host: &crate::host::Host, mappings: Vec<Mapping>) {
    // The arrays made before the graphics queue's lock is taken.
    let arrays: Vec<Vec<Ranges>> = mappings.iter().map(ranges_of).collect();
    // New mappings: nothing sent before them reaches their tiles through
    // these copies, so no wait ahead (`Host::tiles_send`); the send is
    // marked for the compute queue.
    host.tiles_send(false, |queue| {
        for (m, calls) in mappings.iter().zip(&arrays) {
            put(queue, m, calls);
        }
    });
    // For the copy queue's copies into these copies (module comment); the
    // copy queue is due to wait once this returns ([`Pending::send`]).
    host.geometry_tiles_sent();
    COUNT[TILED_SENT].fetch_add(mappings.len() as u64, Relaxed);
    if crate::cardzones::times() {
        say_tiles_in_use();
    }
    // The resources and heaps the mappings hold, once every submission
    // running now has finished (this one is counted started): a copy let go
    // unused has no other owner, and its mapping is on the queue
    // (`crate::sparse` lets its ended buffers go so).
    crate::host::retire(mappings);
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
    /// The list of `LEONIDA_ALIAS_OWN` costs more than the card's room
    /// ([`keeps_own`]): made again without it.
    NoRoom,
}

/// The largest size of `sizes` (bytes, alignment) and the largest
/// alignment, no less than 64 KiB; those the host could not say are left
/// out. What a member is laid out with, so that its copy, however it is
/// made, never takes more than its place.
fn largest(sizes: &[Option<(u64, u64)>]) -> (u64, u64) {
    sizes.iter().flatten().fold((0, PAGE as u64), |(size, alignment), &(s, a)| (size.max(s), alignment.max(a)))
}

/// A member's title bytes on one page under it: the page, and from and to
/// (offsets in the page).
type Span = ([usize; 2], usize, usize);

/// The bytes two members have on the same pages at the same offsets.
fn common_bytes(a: &[Span], b: &[Span]) -> u64 {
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

/// Whether `a` and `b` overlap only in part on a page they share: on it,
/// one of them has bytes outside their common bytes there ([`common_bytes`]
/// of that page), bytes the console keeps when the other is written. Bytes
/// on pages they do not share are not counted: no heap tile of theirs is
/// shared there.
fn in_part(a: &[Span], b: &[Span]) -> bool {
    let on = |spans: &[Span], page: [usize; 2]| -> u64 {
        spans.iter().filter(|s| s.0 == page).map(|s| s.2.saturating_sub(s.1) as u64).sum()
    };
    a.iter().any(|&(page, ..)| {
        let theirs = on(b, page);
        if theirs == 0 {
            return false;
        }
        let a_there: Vec<Span> = a.iter().copied().filter(|s| s.0 == page).collect();
        let b_there: Vec<Span> = b.iter().copied().filter(|s| s.0 == page).collect();
        let common = common_bytes(&a_there, &b_there);
        common < on(a, page) || common < theirs
    })
}

/// Kept apart in tiles (module comment, "Tiles"): every pair that shares a
/// page and overlaps on one of the pages it shares only in part
/// ([`in_part`]; `spans` gives each member's bytes). `shares` then says the
/// two share nothing, and the layout gives them no heap tile in common
/// ([`tiles::lay_out`]). Overlapping whole on every page they share, they
/// share as the title has them. How many pairs.
#[cfg_attr(not(test), allow(dead_code))]
fn kept_apart(spans: &[&[Span]], shares: &mut [Vec<bool>]) -> usize {
    let mut apart = 0;
    for i in 0..spans.len() {
        for j in i + 1..spans.len() {
            if shares[i][j] && in_part(spans[i], spans[j]) {
                shares[i][j] = false;
                shares[j][i] = false;
                apart += 1;
            }
        }
    }
    apart
}

/// The formats whose members share with no other (module comment, "Formats
/// kept apart"): `LEONIDA_ALIAS_OWN`, DXGI format numbers above 0 or `half`
/// ([`Own::HALF`]) or `read` ([`Own::READ`]) separated by commas or spaces; not
/// set, `read`, or `half` with `LEONIDA_ALIAS_PART=0`; empty or an off word, none. Adapted from
/// skuza-oss/vodka 0585b40 (GPL-3.0-or-later, its `AliasPolicy`; see the
/// README's credits).
#[derive(Clone, Debug, PartialEq)]
struct Own {
    formats: Vec<i32>,
    /// The words of the switch that are no format: not a number, 0 or
    /// below (said once, left out).
    rejected: Vec<String>,
    /// Not given by name: the picture needs it, so what it costs does not
    /// take it away ([`lay_out`]), only a heap that cannot be made.
    by_default: bool,
}

impl Own {
    /// The word `half` among the formats, of which none is under 1: not a whole
    /// format but the light targets of half another's size
    /// ([`light_of_half_a_size`]).
    const HALF: i32 = -1;
    /// The word `read`: those, and the other kinds the title reads before it
    /// writes them ([`read_first`]). The default, but with `LEONIDA_ALIAS_PART=0`.
    const READ: i32 = -2;

    fn parse(value: Option<&str>, unset: i32) -> Self {
        let Some(value) = value else {
            return Self { formats: vec![unset], rejected: Vec::new(), by_default: true };
        };
        if ["0", "off", "false", "no", "none"].iter().any(|off| value.trim().eq_ignore_ascii_case(off)) {
            return Self { formats: Vec::new(), rejected: Vec::new(), by_default: false };
        }
        let (mut formats, mut rejected) = (Vec::new(), Vec::new());
        for word in value.split(|c: char| c == ',' || c.is_whitespace()).filter(|w| !w.is_empty()) {
            let format = match word.parse::<i32>() {
                Ok(format) if format > 0 => format,
                _ if word.eq_ignore_ascii_case("half") => Self::HALF,
                _ if word.eq_ignore_ascii_case("read") => Self::READ,
                _ => {
                    rejected.push(word.to_owned());
                    continue;
                }
            };
            if !formats.contains(&format) {
                formats.push(format);
            }
        }
        Self { formats, rejected, by_default: false }
    }

    fn current() -> &'static Self {
        static OWN: std::sync::LazyLock<Own> = std::sync::LazyLock::new(|| {
            let unset = if part::Level::current() == part::Level::Off { Own::HALF } else { Own::READ };
            let own = Own::parse(std::env::var("LEONIDA_ALIAS_OWN").ok().as_deref(), unset);
            if !own.rejected.is_empty() {
                tracing::warn!(
                    rejected = ?own.rejected,
                    "alias pool: LEONIDA_ALIAS_OWN: words that are no DXGI format number above 0, `half` nor `read` left out"
                );
            }
            tracing::info!(formats = own_text(&own.formats), "alias pool: formats kept on their own (LEONIDA_ALIAS_OWN)");
            own
        });
        &OWN
    }

    /// Whether a member of `format` may be one that `formats` keeps apart.
    fn may_name(formats: &[i32], format: DXGI_FORMAT) -> bool {
        let light = format == DXGI_FORMAT_R11G11B10_FLOAT;
        formats.contains(&format.0)
            || (formats.contains(&Self::HALF) && light)
            || (formats.contains(&Self::READ)
                && (light || matches!(format, DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R8G8_UNORM)))
    }
}

/// The list as it is written: `half, 10`.
fn own_text(formats: &[i32]) -> String {
    let word = |&f: &i32| match f {
        Own::HALF => "half".to_owned(),
        Own::READ => "read".to_owned(),
        f => f.to_string(),
    };
    formats.iter().map(word).collect::<Vec<_>>().join(", ")
}

/// Whether `desc` is a light target of half the size of another of `all`: a
/// plain `R11G11B10_FLOAT` texture shaders write, each side the half of the
/// other's, rounded down or up (module comment, "Formats kept apart").
fn light_of_half_a_size<'a>(desc: &D3D12_RESOURCE_DESC, mut all: impl Iterator<Item = &'a D3D12_RESOURCE_DESC>) -> bool {
    let light = |d: &D3D12_RESOURCE_DESC| {
        d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && d.Format == DXGI_FORMAT_R11G11B10_FLOAT
            && (d.MipLevels, d.DepthOrArraySize) == (1, 1)
    };
    light(desc)
        && desc.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
        && all.any(|d| light(d) && half_the_size(desc, d))
}

/// Whether each side of `a` is the half of `b`'s, rounded down or up.
fn half_the_size(a: &D3D12_RESOURCE_DESC, b: &D3D12_RESOURCE_DESC) -> bool {
    let half = |side: u64, whole: u64| side == whole / 2 || side == whole.div_ceil(2);
    half(a.Width, b.Width) && half(a.Height.into(), b.Height.into())
}

/// The kinds the title's shaders read before they write them, beside the light
/// targets of half a size (`half`, one of which `trace` is): the chains of four
/// mips of RGBA16F shaders write at that size or that size on 8 or on 16 (half of
/// the render size on 32: 864x480 beside the 856x480 of a render at 1712x960), and
/// the R8G8_UNORM targets of twice it. By the same tour as those of
/// `barriers/zeros/kinds.txt` marked `read`, which are given zeros instead with
/// `LEONIDA_DISCARD_ZERO=need`: here nothing is known of the pictures' sizes, so
/// they go by the light targets'.
fn read_first(desc: &D3D12_RESOURCE_DESC, trace: &D3D12_RESOURCE_DESC) -> bool {
    let on_8 = |side: u64, of: u64| [of, of.next_multiple_of(8), of.next_multiple_of(16)].contains(&side);
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.DepthOrArraySize != 1 {
        return false;
    }
    match (desc.Format, desc.MipLevels) {
        (DXGI_FORMAT_R16G16B16A16_FLOAT, 4) => {
            desc.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
                && on_8(desc.Width, trace.Width)
                && on_8(desc.Height.into(), trace.Height.into())
        }
        (DXGI_FORMAT_R8G8_UNORM, 1) => {
            desc.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET) && half_the_size(trace, desc)
        }
        _ => false,
    }
}

/// The members `formats` keeps apart from every other ([`Own`]). Where it asks
/// for the light targets of half a size and there is none, sizes are not what
/// they were taken for: then every member of that format, as before the word.
fn alone(members: &[Formed], formats: &[i32]) -> Vec<bool> {
    let all = || members.iter().map(|m| &m.desc);
    let asked = formats.contains(&Own::HALF) || formats.contains(&Own::READ);
    let half: Vec<bool> = all().map(|d| asked && light_of_half_a_size(d, all())).collect();
    let whole_format = asked && !half.contains(&true);
    let traces: Vec<&D3D12_RESOURCE_DESC> =
        all().zip(&half).filter(|(_, half)| **half && formats.contains(&Own::READ)).map(|(d, _)| d).collect();
    let named = |f: DXGI_FORMAT| formats.contains(&f.0) || (whole_format && f == DXGI_FORMAT_R11G11B10_FLOAT);
    let read = |d: &D3D12_RESOURCE_DESC| traces.iter().any(|trace| read_first(d, trace));
    members.iter().zip(&half).map(|(m, &half)| half || named(m.desc.Format) || read(&m.desc)).collect()
}

/// The sizes of the members kept `alone`, for the layout's line: how many of
/// each, the largest first.
fn alone_text(members: &[Formed], alone: &[bool]) -> String {
    let mut sizes: BTreeMap<std::cmp::Reverse<(u64, u32, i32)>, usize> = BTreeMap::new();
    for m in members.iter().zip(alone).filter(|(_, alone)| **alone).map(|(m, _)| &m.desc) {
        *sizes.entry(std::cmp::Reverse((m.Width, m.Height, m.Format.0))).or_default() += 1;
    }
    let said = |(std::cmp::Reverse((w, h, f)), n): (&_, &usize)| format!("{n} of {w}x{h} f{f}");
    sizes.iter().map(said).collect::<Vec<_>>().join(", ")
}

/// `attempt` with `own`'s formats kept on their own; where that leaves no
/// heap ([`Why::NoHeap`]) or no room on the card ([`Why::NoRoom`]) and a
/// member of the range is of one of its formats (`any_own`), `attempt`
/// again without them, rather than a copy of its own memory for every
/// member. Adapted from skuza-oss/vodka 0585b40
/// (GPL-3.0-or-later, its `lay_out`).
fn with_own_or_without<T>(own: &Own, any_own: bool, mut attempt: impl FnMut(&[i32]) -> Result<T, Why>) -> Result<T, Why> {
    match attempt(&own.formats) {
        Err(why @ (Why::NoHeap | Why::NoRoom)) if any_own && !own.formats.is_empty() => {
            COUNT[OWN_DROPPED].fetch_add(1, Relaxed);
            static SAID: [std::sync::Once; 2] = [std::sync::Once::new(), std::sync::Once::new()];
            let (n, reason) = match why {
                Why::NoRoom => (1, "no room on the card for what it costs"),
                _ => (0, "no heap"),
            };
            SAID[n].call_once(|| {
                tracing::warn!(
                    "alias pool: {reason} with the formats of LEONIDA_ALIAS_OWN on their own: laid out again with \
                     them shared (said once, counted)"
                );
            });
            attempt(&[])
        }
        result => result,
    }
}

/// Whether the card has room for `bytes` more ([`keeps_own`]): under the
/// target, less the free space the streamed textures' heaps are held at.
/// No figures: no room said. Adapted from skuza-oss/vodka 0585b40
/// (GPL-3.0-or-later, `AliasPolicy::fits`).
fn room_for(figures: Option<&crate::cardmem::Figures>, bytes: u64) -> bool {
    figures.is_some_and(|f| bytes <= f.target().saturating_sub(f.used).saturating_sub(f.reserve()))
}

/// Whether the list of `LEONIDA_ALIAS_OWN` is kept for a layout
/// ([`lay_out_with`]): what it costs over the same layout without it
/// (`extra`, heap bytes, may be 0 or less), with what was let through
/// earlier in the same frame (`taken`: the figures are the frame's), fits
/// in the card's room ([`room_for`]) and the heaps of the layouts it
/// replaces (`replaced`, let go with their last resources). Costing
/// nothing, it is kept; with no figures and a cost, it is not.
fn keeps_own(figures: Option<&crate::cardmem::Figures>, extra: i64, replaced: u64, taken: u64) -> bool {
    extra <= 0 || room_for(figures, (taken + extra as u64).saturating_sub(replaced))
}

/// What [`keeps_own`] let through this frame: the frame and the bytes.
static ROOM_TAKEN: [AtomicU64; 2] = [AtomicU64::new(u64::MAX), AtomicU64::new(0)];

/// The bytes let through in `frame` so far (under [`STATE`]).
fn room_taken(frame: u64) -> u64 {
    if ROOM_TAKEN[0].load(Relaxed) == frame { ROOM_TAKEN[1].load(Relaxed) } else { 0 }
}

/// `bytes` more let through in `frame` (under [`STATE`]).
fn take_room(frame: u64, bytes: u64) {
    let before = room_taken(frame);
    ROOM_TAKEN[0].store(frame, Relaxed);
    ROOM_TAKEN[1].store(before + bytes, Relaxed);
}

/// The by-format part of a layout's line: the pairs of each rule, the list
/// `own` the layout was made with, and the heap each rule costs where that
/// was measured.
fn format_text(apart: FormatApart, own: &[i32], costs: Option<FormatCosts>) -> String {
    let mib = |cost: fn(&FormatCosts) -> i64| match costs {
        Some(c) => format!(" ({:.1} MiB)", cost(&c) as f64 / f64::from(1 << 20)),
        None => String::new(),
    };
    format!(
        "; by format, kept apart: {} shoreline pairs{}, {} other pairs of HDR textures overlapping in part{}, {} pairs \
         with a member kept on its own (LEONIDA_ALIAS_OWN [{}]){}{}",
        apart.shore,
        mib(|c| c.shore),
        apart.hdr,
        mib(|c| c.hdr),
        apart.own,
        own_text(own),
        mib(|c| c.own),
        match costs {
            Some(c) => format!(", {:.1} MiB of heap in all", (c.shore + c.hdr + c.own) as f64 / f64::from(1 << 20)),
            None => String::new(),
        },
    )
}

/// The bits of a texture's flags these rules look at.
fn written_as(desc: &D3D12_RESOURCE_DESC) -> D3D12_RESOURCE_FLAGS {
    desc.Flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)
}

/// The shoreline's pair: the RGBA32F unordered view the shoreline pass
/// writes and reads later, and the R11G11B10 target and unordered view the
/// title has over part of it. Adapted from skuza-oss/vodka f66e98a
/// (GPL-3.0-or-later, `is_shoreline_float_pair`, rison1337's #443); here
/// the flags are looked for, whatever others the host's description has.
fn shoreline_pair(a: &D3D12_RESOURCE_DESC, b: &D3D12_RESOURCE_DESC) -> bool {
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT};
    let (storage, target) = match (a.Format, b.Format) {
        (DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R11G11B10_FLOAT) => (a, b),
        (DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT) => (b, a),
        _ => return false,
    };
    let has = |d: &D3D12_RESOURCE_DESC, flags: D3D12_RESOURCE_FLAGS| (d.Flags & flags) == flags;
    storage.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && target.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && has(storage, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
        && has(target, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
}

/// Whether two members of `bytes_a` and `bytes_b` title bytes, `common`
/// of them in common, overlap in part: one has bytes the other does not
/// cover.
fn partly(bytes_a: u64, bytes_b: u64, common: u64) -> bool {
    common < bytes_a || common < bytes_b
}

/// Whether `a` and `b` (description, title bytes) are the shoreline's pair
/// ([`shoreline_pair`]) overlapping in part, in both layouts. Adapted from
/// skuza-oss/vodka f66e98a (GPL-3.0-or-later, `incompatible_float_alias`,
/// rison1337's #443). `common` is asked only where the descriptions match.
fn shore_apart((a, bytes_a): (&D3D12_RESOURCE_DESC, u64), (b, bytes_b): (&D3D12_RESOURCE_DESC, u64), common: impl FnOnce() -> u64) -> bool {
    shoreline_pair(a, b) && partly(bytes_a, bytes_b, common())
}

/// Whether `a` and `b` (description, title bytes) are kept apart in tiles
/// as HDR textures: two 2D textures of different formats among R11G11B10,
/// RGBA16F and RGBA32F, written as targets or unordered views, unless they
/// cover the same title bytes, all of them. Adapted from skuza-oss/vodka
/// ad61e45 (GPL-3.0-or-later, `incompatible_tiled_2d_pair`, adwen-007's
/// #729). `common` is asked only where the descriptions match.
fn hdr_apart((a, bytes_a): (&D3D12_RESOURCE_DESC, u64), (b, bytes_b): (&D3D12_RESOURCE_DESC, u64), common: impl FnOnce() -> u64) -> bool {
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
    };
    let hdr = |d: &D3D12_RESOURCE_DESC| {
        d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && (written_as(d) & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)).0 != 0
            && matches!(d.Format, DXGI_FORMAT_R11G11B10_FLOAT | DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R32G32B32A32_FLOAT)
    };
    a.Format != b.Format && hdr(a) && hdr(b) && (bytes_a != bytes_b || common() < bytes_a)
}

/// A member as [`kept_apart_by`] sees it: its host description, its title
/// bytes and its bytes on each page.
struct Formed<'a> {
    desc: D3D12_RESOURCE_DESC,
    bytes: u64,
    spans: &'a [Span],
}

/// A rule by format (module comment, "Formats kept apart").
#[derive(Clone, Copy)]
enum Rule<'a> {
    /// The shoreline's pair overlapping in part ([`shore_apart`]), in both
    /// layouts.
    Shore,
    /// HDR textures of different formats overlapping in part
    /// ([`hdr_apart`]), in tiles only.
    Hdr,
    /// A member this list keeps apart with any other ([`alone`]:
    /// `LEONIDA_ALIAS_OWN`, [`Own`]).
    Own(&'a [i32]),
}

/// Kept apart by `rule` in the layout in tiles (`tiled`) or placed: every
/// pair `shares` lets share that the rule keeps apart. `shares` then says
/// the two share nothing. How many pairs.
fn kept_apart_by(members: &[Formed], rule: Rule, tiled: bool, shares: &mut [Vec<bool>]) -> usize {
    if (matches!(rule, Rule::Hdr) && !tiled) || matches!(rule, Rule::Own([])) {
        return 0;
    }
    let alone = match rule {
        Rule::Own(formats) => alone(members, formats),
        _ => Vec::new(),
    };
    let mut apart = 0;
    for i in 0..members.len() {
        for j in i + 1..members.len() {
            if !shares[i][j] {
                continue;
            }
            let (a, b) = (&members[i], &members[j]);
            let (a2, b2) = ((&a.desc, a.bytes), (&b.desc, b.bytes));
            let common = || common_bytes(a.spans, b.spans);
            let keep_apart = match rule {
                Rule::Shore => shore_apart(a2, b2, common),
                Rule::Hdr => hdr_apart(a2, b2, common),
                Rule::Own(_) => alone[i] || alone[j],
            };
            if keep_apart {
                shares[i][j] = false;
                shares[j][i] = false;
                apart += 1;
            }
        }
    }
    apart
}

/// Pairs kept apart by format, of each rule, in the order they are applied
/// ([`kept_apart_by`]): a pair counts for the first rule that keeps
/// it apart.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct FormatApart {
    shore: usize,
    hdr: usize,
    own: usize,
}

/// The rules by format in their order: the shoreline's pair, the HDR
/// textures (in tiles), the formats `own` kept on their own, as
/// [`lay_out_with`] applies them one by one (the tests' whole).
#[cfg_attr(not(test), allow(dead_code))]
fn kept_apart_by_format(members: &[Formed], own: &[i32], tiled: bool, shares: &mut [Vec<bool>]) -> FormatApart {
    FormatApart {
        shore: kept_apart_by(members, Rule::Shore, tiled, shares),
        hdr: kept_apart_by(members, Rule::Hdr, tiled, shares),
        own: kept_apart_by(members, Rule::Own(own), tiled, shares),
    }
}

/// Heap bytes each rule by format costs: the layout after it less the
/// layout before it, in their order ([`FormatApart`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct FormatCosts {
    shore: i64,
    hdr: i64,
    own: i64,
}

/// The `shares` of a layout before the rules by format and after each of
/// the first two: what [`format_costs`] lays out again.
#[derive(Default)]
struct Layers {
    before: Option<Vec<Vec<bool>>>,
    after_shore: Option<Vec<Vec<bool>>>,
    after_hdr: Option<Vec<Vec<bool>>>,
}

/// What each rule costs ([`FormatCosts`], where every layer is there) and
/// what the list of `LEONIDA_ALIAS_OWN` alone costs (where the layer after
/// the HDR rule is), against `full`, the heap bytes of the layout made,
/// with `heap` the heap bytes of the same layout for other `shares`.
fn format_costs(full: i64, heap: impl Fn(&[Vec<bool>]) -> i64, layers: &Layers) -> (Option<FormatCosts>, Option<i64>) {
    let after_hdr = layers.after_hdr.as_deref().map(&heap);
    let own = after_hdr.map(|h| full - h);
    let costs = match (layers.before.as_deref(), layers.after_shore.as_deref(), after_hdr) {
        (Some(before), Some(after_shore), Some(after_hdr)) => {
            let (before, after_shore) = (heap(before), heap(after_shore));
            Some(FormatCosts { shore: after_shore - before, hdr: after_hdr - after_shore, own: full - after_hdr })
        }
        _ => None,
    };
    (costs, own)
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
/// `members` (module comment), with `LEONIDA_ALIAS_OWN`'s formats kept on
/// their own, or without them where that leaves no heap or no room on the
/// card ([`with_own_or_without`]). `replaced`: the heap bytes
/// of the layouts it replaces.
fn lay_out(members: &BTreeMap<usize, Member>, range: (usize, usize), placement: u64, replaced: u64) -> Result<Layout, Why> {
    let own = Own::current();
    let any_own = members.range(range.0..range.1).any(|(_, m)| Own::may_name(&own.formats, m.desc.Format));
    with_own_or_without(own, any_own, |formats| {
        lay_out_with(members, range, placement, formats, (!formats.is_empty() && !own.by_default).then_some(replaced))
    })
}

/// [`lay_out`] with the members of the formats `own` kept on their own;
/// with `room` (a list: the heap bytes of the layouts replaced), refused
/// ([`Why::NoRoom`]) where what the list costs does not fit in the card's
/// room ([`keeps_own`]).
fn lay_out_with(
    members: &BTreeMap<usize, Member>,
    range: (usize, usize),
    placement: u64,
    own: &[i32],
    room: Option<u64>,
) -> Result<Layout, Why> {
    let host = crate::host::host().ok_or(Why::NoHeap)?;
    let pages = crate::regions::pool_pages(range.0, range.1).ok_or(Why::Busy)?;
    struct One {
        address: usize,
        desc: D3D12_RESOURCE_DESC,
        /// Its title bytes.
        bytes: u64,
        size: u64,
        alignment: u64,
        heap: usize,
        /// In the tiled layout: placed whole, not reserved.
        whole: bool,
        /// The title's page under each of its tiles ([`page_slots`]).
        pages: Vec<Option<[usize; 2]>>,
        /// Its title bytes on each page under it.
        spans: Vec<Span>,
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
    let mut tiled = tiled_host(host, &options, one_heap);
    let tier = options.TiledResourcesTier.0;
    let mut ones: Vec<One> = Vec::new();
    let mut by_page: HashMap<[usize; 2], Vec<usize>> = HashMap::new();
    for (&address, m) in members.range(range.0..range.1) {
        // One the title gave no pages has no memory of the pool's.
        let its = page_slots(&pages, address, m.end);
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
        for page in its.iter().flatten() {
            by_page.entry(*page).or_default().push(ones.len());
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
            bytes: (m.end - address) as u64,
            size,
            alignment,
            heap: if one_heap { 0 } else { kind(&m.desc) },
            whole,
            pages: its,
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
    // In tiles, a pair that overlaps only in part on a page it shares is
    // kept apart ([`kept_apart`]): no heap tile in common. (The placed
    // layout is left as it was by this rule: its image is the reference;
    // the format rules below hold in both.) Textures are not, where they have
    // bytes in common (`LEONIDA_ALIAS_PART`, [`part`]). For the first
    // layout's line, and with `LEONIDA_CARD_TIMES`, the layout is made without
    // the rule too, for what it costs, and at each level.
    let first_line = !FORMAT_SAID.load(Relaxed);
    let rules = apart::Rules::current();
    let as_pages = rules.any().then(|| shares.clone());
    let as_title = (tiled && !rules.any() && (first_line || crate::cardzones::times())).then(|| shares.clone());
    let formed: Vec<Formed> = ones.iter().map(|o| Formed { desc: o.desc, bytes: o.bytes, spans: &o.spans }).collect();
    let level = if tiled && !rules.any() { part::Level::current() } else { part::Level::Off };
    let in_part = if tiled && !rules.limit { part::pairs(&formed, &shares) } else { Vec::new() };
    if watch::on() {
        watch::laid(ones.iter().map(|o| (o.address, o.desc)), &part::over_each_other(&formed, &shares));
        let mut names: Vec<[usize; 2]> = by_page.keys().copied().collect();
        names.sort_unstable();
        let numbers: HashMap<[usize; 2], usize> = names.into_iter().enumerate().map(|(n, page)| (page, n)).collect();
        for (i, o) in ones.iter().enumerate() {
            let line = watch::member_text(i, &o.desc, (o.address, o.bytes), (o.size, o.whole), &o.spans, &numbers);
            tracing::info!("{line}");
        }
    }
    let apart = part::keep_apart(&in_part, level, &mut shares);
    // Then by format, in both layouts, rule by rule ([`kept_apart_by`]).
    // The first layout's line says what each costs (and each one's with
    // `LEONIDA_CARD_TIMES`): the layout is made before each rule too
    // ([`format_costs`]). With a list for `LEONIDA_ALIAS_OWN` and a member
    // of its formats, the layout is made without the list too, for what it
    // costs against the card's room ([`keeps_own`]).
    let by_format = (first_line || crate::cardzones::times()) && !rules.any();
    let room = room.filter(|_| ones.iter().any(|o| Own::may_name(own, o.desc.Format)));
    let mut layers = Layers { before: by_format.then(|| shares.clone()), ..Layers::default() };
    let by_rule = !rules.hdr && level != part::Level::All;
    let shore = if by_rule { kept_apart_by(&formed, Rule::Shore, tiled, &mut shares) } else { 0 };
    layers.after_shore = by_format.then(|| shares.clone());
    let hdr = if by_rule { kept_apart_by(&formed, Rule::Hdr, tiled, &mut shares) } else { 0 };
    layers.after_hdr = (by_format || room.is_some()).then(|| shares.clone());
    let format_apart = FormatApart { shore, hdr, own: kept_apart_by(&formed, Rule::Own(own), tiled, &mut shares) };
    // Heap bytes each rule costs (`by_format`), and the list alone (`room`).
    let mut format_cost: Option<FormatCosts> = None;
    let mut own_cost: Option<i64> = None;
    let heaps_n = if one_heap { 1 } else { 3 };
    let mut offsets = vec![0u64; ones.len()];
    // Each heap's top and alignment.
    let mut tops: Vec<(u64, u64)> = vec![(0, PAGE as u64); heaps_n];
    let mut tile_maps: Vec<Option<Arc<[u32]>>> = vec![None; ones.len()];
    let mut uses = None;
    // Heap tiles the rule costs, and what there is of each kind of pair.
    let mut apart_cost: Option<(i64, String)> = None;
    // What the two rules of [`apart`] cost over the layout without them, and the
    // members the HDR one keeps on their own.
    let mut keeps: Option<(usize, i64)> = None;
    let mut exact = vec![false; ones.len()];
    let bytes = |tops: &[(u64, u64)]| tops.iter().map(|&(top, alignment)| heap_bytes(top, alignment) as i64).sum::<i64>();
    let items: Vec<apart::Item> = ones
        .iter()
        .map(|o| apart::Item {
            address: o.address,
            desc: o.desc,
            bytes: o.bytes,
            size: o.size,
            alignment: o.alignment,
            heap: o.heap,
            whole: o.whole,
            pages: &o.pages,
            spans: &o.spans,
        })
        .collect();
    // Each member's heap; in pieces, a whole one's.
    let mut heap_of: Vec<usize> = ones.iter().map(|o| o.heap).collect();
    // The heaps' tiles, in pieces (module comment, "The heap in pieces"). (The
    // layouts of [`apart`] know no pieces.)
    let in_pieces = tiled && !rules.any();
    let pieces_of = if in_pieces { piece().unwrap_or(0) } else { 0 };
    let largest_whole = ones.iter().filter(|o| o.whole).map(|o| o.size.div_ceil(PAGE as u64) as u32).max().unwrap_or(0);
    let whole_alignment = ones.iter().filter(|o| o.whole).map(|o| o.alignment).max().unwrap_or(PAGE as u64);
    let no_smaller = |tiles: u32| if tiles == 0 { 0 } else { tiles.max(largest_whole.next_power_of_two()) };
    let mut pieces_of = no_smaller(pieces_of);
    let laid = if tiled {
        // Tiles (module comment): a tile for each of the title's pages.
        let input: Vec<tiles::Member> = ones
            .iter()
            .map(|o| tiles::Member {
                tiles: o.size.div_ceil(PAGE as u64) as u32,
                align: (o.alignment / PAGE as u64).max(1) as u32,
                whole: o.whole,
                pages: o.pages.clone(),
            })
            .collect();
        let laid = if rules.any() {
            let full = apart::lay_out(&items, &mut shares, rules, true, heaps_n);
            own_cost = layers.after_hdr.as_ref().filter(|_| room.is_some()).map(|before| {
                bytes(&full.tops) - bytes(&apart::lay_out(&items, &mut before.clone(), rules, true, heaps_n).tops)
            });
            // Without them, as before: the pairs in part, then the shoreline's
            // and the HDR textures'.
            let cost = as_pages.clone().filter(|_| first_line || crate::cardzones::times()).map_or(0, |mut before| {
                let spans: Vec<&[Span]> = ones.iter().map(|o| o.spans.as_slice()).collect();
                kept_apart(&spans, &mut before);
                kept_apart_by(&formed, Rule::Shore, true, &mut before);
                kept_apart_by(&formed, Rule::Hdr, true, &mut before);
                kept_apart_by(&formed, Rule::Own(own), true, &mut before);
                bytes(&full.tops) - i64::from(tiles::lay_out_in(&input, &before, 0).top) * PAGE as i64
            });
            keeps = Some((full.isolated, cost));
            exact = full.exact;
            tiles::Laid {
                whole: full.offsets.iter().map(|&at| (at / PAGE as u64) as u32).collect(),
                maps: full.maps,
                top: (full.tops[0].0 / PAGE as u64) as u32,
                work: 0,
            }
        } else {
            let laid = tiles::lay_out_in(&input, &shares, pieces_of);
            let bytes = heap_bytes(u64::from(laid.top) * PAGE as u64, whole_alignment);
            if in_pieces && piece().is_none() && crate::roomfirst::past_too_small(bytes) {
                pieces_of = no_smaller(PIECE);
                tiles::lay_out_in(&input, &shares, pieces_of)
            } else {
                laid
            }
        };
        // Sound by construction; checked in every build all the same, as a
        // tile under two members that do not share would show one's bytes
        // scrambled by the other's writes: the placed layout instead.
        if tiles::sound(&input, &shares, &laid) && tiles::unbroken(&input, &laid, pieces_of) {
            let tiles_of = |shares: &[Vec<bool>]| i64::from(tiles::lay_out_in(&input, shares, pieces_of).top);
            let full = i64::from(laid.top);
            if !rules.any() {
                (format_cost, own_cost) = format_costs(full * PAGE as i64, |shares| tiles_of(shares) * PAGE as i64, &layers);
            }
            if let Some(as_title) = &as_title {
                // The rule's own cost: before the rules by format.
                let before = layers.before.as_deref().map_or(full, tiles_of);
                let heap = |shares: &[Vec<bool>]| tiles_of(shares) as u64 * PAGE as u64;
                apart_cost = Some((before - tiles_of(as_title), part::text(&formed, &in_part, as_title, heap)));
            }
            Some((input, laid))
        } else {
            COUNT[TILED_UNSOUND].fetch_add(1, Relaxed);
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                tracing::warn!(
                    "alias pool: a layout in tiles put members that do not share on one heap tile: placed resources \
                     instead (said once; counted)"
                );
            });
            None
        }
    } else {
        None
    };
    if let Some((input, laid)) = laid {
        for (i, o) in ones.iter().enumerate() {
            if o.whole {
                let (heap, at) = tiles::piece_at(laid.whole[i], pieces_of);
                (heap_of[i], offsets[i]) = (heap as usize, u64::from(at) * PAGE as u64);
            }
        }
        for (i, map) in laid.maps.into_iter().enumerate() {
            tile_maps[i] = map.map(Into::into);
        }
        let alignment = whole_alignment;
        tops = tiles::piece_sizes(laid.top, pieces_of).into_iter().map(|n| (u64::from(n) * PAGE as u64, alignment)).collect();
        // The whole ones are in use from here (they are placed, not mapped).
        let mut counted = tiles::Uses::new(laid.top);
        for (i, o) in ones.iter().enumerate().filter(|(_, o)| o.whole) {
            let first = laid.whole[i];
            let range: Vec<u32> = (first..first + input[i].tiles).collect();
            counted.map(o.address, &range);
        }
        uses = Some(counted);
    } else {
        tiled = false;
        let blocks: Vec<Block> =
            ones.iter().map(|o| Block { address: o.address, size: o.size, alignment: o.alignment, heap: o.heap }).collect();
        if rules.any() {
            let full = apart::lay_out(&items, &mut shares, rules, false, heaps_n);
            own_cost = layers.after_hdr.as_ref().filter(|_| room.is_some()).map(|before| {
                bytes(&full.tops) - bytes(&apart::lay_out(&items, &mut before.clone(), rules, false, heaps_n).tops)
            });
            let cost = as_pages.filter(|_| first_line || crate::cardzones::times()).map_or(0, |mut before| {
                kept_apart_by(&formed, Rule::Shore, false, &mut before);
                kept_apart_by(&formed, Rule::Own(own), false, &mut before);
                bytes(&full.tops) - bytes(&pack_placed(&blocks, &before, heaps_n).1)
            });
            keeps = Some((full.isolated, cost));
            (offsets, tops) = (full.offsets, full.tops);
        } else {
            (offsets, tops) = pack_placed(&blocks, &shares, heaps_n);
            (format_cost, own_cost) =
                format_costs(bytes(&tops), |shares| bytes(&pack_placed(&blocks, shares, heaps_n).1), &layers);
        }
    }
    // With a list and a member of its formats: kept only where what it
    // costs fits in the card's room, else made again without it.
    let frame = crate::frame::current();
    if let (Some(replaced), Some(extra)) = (room, own_cost) {
        let taken = room_taken(frame);
        let figures = crate::cardmem::figures();
        if !keeps_own(figures.as_ref(), extra, replaced, taken) {
            tracing::info!(
                extra,
                replaced,
                taken,
                ?figures,
                "alias pool: no room on the card for what the formats of LEONIDA_ALIAS_OWN on their own cost"
            );
            return Err(Why::NoRoom);
        }
    }
    let flags: [D3D12_HEAP_FLAGS; 3] = if one_heap {
        [D3D12_HEAP_FLAG_NONE; 3]
    } else {
        [D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS]
    };
    let mut heaps: Vec<ID3D12Heap> = Vec::new();
    let mut taken: Vec<ID3D12Heap> = Vec::new();
    let mut held = 0u64;
    for (n, &(top, alignment)) in tops.iter().enumerate() {
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: heap_bytes(top, alignment),
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Alignment: alignment,
            // (In pieces: one heap would do for all.)
            Flags: flags.get(n).copied().unwrap_or(D3D12_HEAP_FLAG_NONE),
        };
        // In a frame reset of the title's: the past layout's, already on the
        // card, where it serves.
        if let Some(heap) = crate::roomfirst::past_heap(&desc) {
            // (No past heap any more: nothing looks for what holds it.)
            heap_destroyed(heap.as_raw() as usize);
            held += heap_size(&heap);
            taken.push(heap.clone());
            heaps.push(heap);
            continue;
        }
        let mut heap: Option<ID3D12Heap> = None;
        let before = crate::demoted::before(&host.device);
        // SAFETY: plain creation.
        let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
        crate::demoted::made(&host.device, before, desc.SizeInBytes);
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
    if tiled && !chain(&heaps) {
        tracing::warn!("alias pool: its heaps could not be made to hold each other: each copy gets memory of its own");
        return Err(Why::NoHeap);
    }
    crate::roomfirst::took_over(&taken);
    let pieces = tiled.then(|| Arc::new(Pieces { heaps: heaps.clone(), tiles: pieces_of }));
    let own_each: u64 = ones.iter().map(|o| o.size).sum();
    COUNT[LAID_OUT].fetch_add(1, Relaxed);
    // Counted for the layout made only (not one refused and made again).
    COUNT[TILED_APART].fetch_add(apart as u64, Relaxed);
    COUNT[FORMAT_APART].fetch_add((format_apart.shore + format_apart.hdr + format_apart.own) as u64, Relaxed);
    if let Some(extra) = own_cost.filter(|&extra| extra > 0 && room.is_some()) {
        take_room(frame, extra as u64);
    }
    LAST[0].store(ones.len() as u64, Relaxed);
    LAST[1].store(own_each, Relaxed);
    LAST[2].store(held, Relaxed);
    LAST[3].store((by_page.len() * PAGE) as u64, Relaxed);
    // The counter: the reservation, the title's pages under its members,
    // what the host holds for them. A few a run (the start and frame
    // resets): at info with LEONIDA_CARD_TIMES.
    let line = Sizes {
        reserved: (range.1 - range.0) as u64,
        title_pages: (by_page.len() * PAGE) as u64,
        heaps: held,
        own_each,
    };
    let whole = if tiled { ones.iter().filter(|o| o.whole).count() } else { ones.len() };
    // In tiles: the pairs kept apart, and where it was measured the heap they
    // cost against the layout without the rule.
    let apart_text = match (tiled, apart_cost) {
        (false, _) => String::new(),
        (true, None) => format!("; {apart} pairs overlapping in part on a shared page kept apart"),
        (true, Some((tiles, kinds))) => format!(
            "; {apart} pairs overlapping in part on a shared page kept apart, {} KiB of heap for it{kinds}",
            tiles * (PAGE as i64 >> 10)
        ),
    };
    // By format: the pairs, the list, and the heap they cost where it was
    // measured.
    let mut by_format_text = format_text(format_apart, own, format_cost);
    let kept_alone = alone_text(&formed, &alone(&formed, own));
    if !kept_alone.is_empty() {
        by_format_text.push_str(&format!("; on their own: {kept_alone}"));
    }
    if let Some((isolated, cost)) = keeps {
        by_format_text.push_str(&format!(
            "; overlaps held to the common title bytes: {}, {isolated} HDR textures overlapping in part on their own, \
             {:.1} MiB of heap for both (LEONIDA_ALIAS_OVERLAP_LIMIT, LEONIDA_ALIAS_HDR_APART)",
            if rules.limit { "on" } else { "off" },
            cost as f64 / f64::from(1 << 20),
        ));
    }
    // Tiles that stand for no page ([`page_slots`]), and the members with one.
    let skips: Vec<usize> = ones.iter().map(|o| o.pages.iter().filter(|p| p.is_none()).count()).collect();
    let skipped_text = match skips.iter().sum::<usize>() {
        0 => String::new(),
        n => format!("; {n} offsets of {} members over a hole or a page mapped twice", skips.iter().filter(|&&n| n > 0).count()),
    };
    let text = format!(
        "alias pool: {:#x}+{:#x} laid out on the host in {}: {}; {} members of {} with pages under them ({} placed \
         whole), in {} heap(s), members overlapping only where the title has them share a \
         page{skipped_text}{apart_text}{by_format_text}",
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
    } else if first_line && !FORMAT_SAID.swap(true, Relaxed) {
        tracing::info!("{text} (the first layout's, said once)");
    } else {
        // (One at each frame reset.)
        tracing::info!("{text}");
    }
    let places = ones
        .iter()
        .zip(tile_maps)
        .enumerate()
        .map(|(i, (o, tiles))| (o.address, Place { heap: heap_of[i], offset: offsets[i], desc: o.desc, tiles, exact: exact[i] }))
        .collect();
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_ID.fetch_add(1, Relaxed);
    Ok(Layout { id, range, placement, heaps, pieces, held, places, uses, released: HashSet::new(), ended: false })
}

/// The bytes of the heaps of the placements that stand.
pub(crate) fn held_now() -> u64 {
    state().as_ref().map_or(0, |s| s.layouts.iter().filter(|l| !l.ended).map(|l| l.held).sum())
}

pub(crate) fn heap_size(heap: &ID3D12Heap) -> u64 {
    // SAFETY: a plain query of a live heap.
    unsafe { heap.GetDesc() }.SizeInBytes
}

/// The title's page under each 64 KiB of the member at `[address, end)`, by
/// its offset from the member's first page, out of what is `mapped` in the
/// pool (address, page; in address order). `None` where nothing is mapped,
/// and where the page is one the member has at a lower offset: neither
/// stands for a page, but both keep their place, so that the tiles behind
/// them stay on their own pages'. Empty for a member with no page at all.
/// (Source: docs/credits.md.)
fn page_slots(mapped: &[(usize, [usize; 2])], address: usize, end: usize) -> Vec<Option<[usize; 2]>> {
    let base = address & !(PAGE - 1);
    let first = mapped.partition_point(|p| p.0 < base);
    let mut slots: Vec<Option<[usize; 2]>> = Vec::new();
    for &(at, page) in mapped[first..].iter().take_while(|p| p.0 < end) {
        slots.resize((at - base) / PAGE, None);
        let again = slots.contains(&Some(page));
        slots.push((!again).then_some(page));
    }
    slots
}

/// A member as the placed layout sees it.
#[derive(Clone, Copy)]
struct Block {
    address: usize,
    size: u64,
    alignment: u64,
    /// Which heap (one kind of resource each where the host's heaps hold
    /// one kind, [`kind`]).
    heap: usize,
}

/// The placed layout (module comment) of `blocks` in `heaps` heaps, with
/// `shares[i][j]` saying whether the title has `i` and `j` share a page: each
/// at an offset (0, or the end of one placed) on its alignment where
/// everything placed that it would overlap shares a page with it. Laid out
/// largest first at the lowest such offset, and once more in another order
/// ([`apart::pack_by_conflicts`]); the smaller of the two is taken, the first
/// where they are alike. Each one's offset, and each heap's top and alignment
/// ([`heap_bytes`]).
fn pack_placed(blocks: &[Block], shares: &[Vec<bool>], heaps: usize) -> (Vec<u64>, Vec<(u64, u64)>) {
    let first = pack_largest_first(blocks, shares, heaps);
    let items: Vec<_> = blocks.iter().map(|b| (b.size, b.alignment, b.heap, b.address)).collect();
    let offsets = apart::pack_by_conflicts(&items, shares, heaps);
    let tops = tops_of(blocks, &offsets, heaps);
    let bytes = |tops: &[(u64, u64)]| tops.iter().map(|&(top, alignment)| heap_bytes(top, alignment)).sum::<u64>();
    if bytes(&tops) < bytes(&first.1) { (offsets, tops) } else { first }
}

/// Each heap's top and alignment with `blocks` at `offsets`.
fn tops_of(blocks: &[Block], offsets: &[u64], heaps: usize) -> Vec<(u64, u64)> {
    let mut tops = vec![(0, 0); heaps];
    for (block, at) in blocks.iter().zip(offsets) {
        let (top, alignment) = &mut tops[block.heap];
        *top = (*top).max(at + block.size);
        *alignment = (*alignment).max(block.alignment);
    }
    // (A heap with none in it.)
    tops.into_iter().map(|(top, alignment)| (top, if alignment == 0 { PAGE as u64 } else { alignment })).collect()
}

/// [`pack_placed`], largest first, each at the lowest offset.
fn pack_largest_first(blocks: &[Block], shares: &[Vec<bool>], heaps: usize) -> (Vec<u64>, Vec<(u64, u64)>) {
    let mut order: Vec<usize> = (0..blocks.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(blocks[i].size), blocks[i].address));
    let mut placed: Vec<Vec<(u64, u64, usize)>> = vec![Vec::new(); heaps];
    let mut ends: Vec<Vec<u64>> = vec![vec![0]; heaps];
    let mut offsets = vec![0u64; blocks.len()];
    for &i in &order {
        let one = &blocks[i];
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
    let tops = tops_of(blocks, &offsets, heaps);
    (offsets, tops)
}

/// The bytes of a heap whose members end at `top`, of `alignment`: at
/// least a 64 KiB tile, on 64 KiB and on its alignment.
fn heap_bytes(top: u64, alignment: u64) -> u64 {
    top.max(PAGE as u64).next_multiple_of(PAGE as u64).next_multiple_of(alignment)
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
         instead {} (expected 0); pairs kept apart {}, by format {} (layouts made again without LEONIDA_ALIAS_OWN's \
         list for want of a heap or room {}); layouts placed instead for a tile under members that do not \
         share {} (expected 0); heap tiles under live copies {} MiB of {} MiB",
        c[TILED_MAPPED],
        c[TILED_SENT],
        c[TILED_REFUSED],
        c[TILED_APART],
        c[FORMAT_APART],
        c[OWN_DROPPED],
        c[TILED_UNSOUND],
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
        /// The title's page under each of its tiles (`super::page_slots`):
        /// each page once, `None` for a tile that stands for none.
        pub(crate) pages: Vec<Option<[usize; 2]>>,
    }

    /// A layout: each whole member's first tile (0 for the others), each
    /// reserved member's heap tile for each of its tiles in order (`None`
    /// for the whole ones), and the heap's tiles.
    pub(crate) struct Laid {
        pub(crate) whole: Vec<u32>,
        pub(crate) maps: Vec<Option<Vec<u32>>>,
        pub(crate) top: u32,
        /// What it took: a member asked about a tile, and each member
        /// already there it was compared with (the tests' bound).
        #[cfg_attr(not(test), allow(dead_code))]
        pub(crate) work: u64,
    }

    /// The heap tiles and the members on each.
    struct Heap<'a> {
        on: Vec<Vec<usize>>,
        shares: &'a [Vec<bool>],
        work: std::cell::Cell<u64>,
    }

    impl Heap<'_> {
        /// Whether tile `t` (one past the end: a new one) takes member `i`:
        /// it is not on it yet and shares a page with every member there.
        fn takes(&self, t: usize, i: usize) -> bool {
            let there = self.on.get(t).map_or(&[][..], Vec::as_slice);
            let mut compared = 0u64;
            let takes = there.iter().all(|&j| {
                compared += 1;
                j != i && self.shares[i][j]
            });
            self.work.set(self.work.get() + 1 + compared);
            takes
        }

        fn put(&mut self, t: usize, i: usize) {
            if self.on.len() <= t {
                self.on.resize(t + 1, Vec::new());
            }
            self.on[t].push(i);
        }
    }

    /// The layout of `members`, `shares[i][j]` saying whether `i` and `j`
    /// may share a heap tile (the title has them share a page, and they are
    /// not kept apart).
    ///
    /// A member's `k`th tile stands for the page at its `k`th place, if there
    /// is one there. The reserved members
    /// over a page go in groups that all share with each other, in member
    /// order: one group where `shares` says so of all of them (as the
    /// title's pages alone do), more where a pair of them is kept apart.
    /// Each group of a page gets one heap tile, so members share heap tiles
    /// where they share pages, never across groups. First the whole ones,
    /// largest first, each at the lowest tile on its alignment where every
    /// tile of its range takes it; a group over a page of one with no tile
    /// yet goes on the tile that stands for that page in its range, where
    /// that tile takes the whole group. Then every other group, in the
    /// order of the pages' names, on the first tile of the whole ones' that
    /// takes all of it, else on a new tile. Then a reserved member's tiles
    /// past its pages (a host copy larger than the title's), each on the
    /// first tile that takes it, else on a new one. Last, its tiles that
    /// stand for no page among its pages, each on a new tile nothing else
    /// goes on. Every member goes on a
    /// tile only where it shares with every member there, so every tile
    /// holds only members that share with each other, and none twice
    /// ([`sound`]), whatever `shares` says.
    ///
    /// With `piece`, the heap is cut into heaps of so many tiles: a whole one
    /// goes where it lies in one ([`unbroken`]; none if it is larger than a
    /// piece, and the caller makes them no smaller). 0: one heap.
    pub(crate) fn lay_out_in(members: &[Member], shares: &[Vec<bool>], piece: u32) -> Laid {
        let n = members.len();
        let mut heap = Heap { on: Vec::new(), shares, work: std::cell::Cell::new(0) };
        // The reserved members over each page: those whose own tiles stand
        // for it (a page past a member's tiles is not one of its tiles).
        let mut over: HashMap<[usize; 2], Vec<usize>> = HashMap::new();
        for (i, m) in members.iter().enumerate().filter(|(_, m)| !m.whole) {
            for page in m.pages.iter().take(m.tiles as usize).flatten() {
                over.entry(*page).or_default().push(i);
            }
        }
        // Each page's groups, in the pages' order (index into `groups`).
        let mut pages: Vec<[usize; 2]> = over.keys().copied().collect();
        pages.sort_unstable();
        let mut groups: Vec<([usize; 2], Vec<usize>)> = Vec::new();
        let mut groups_of: HashMap<[usize; 2], Vec<usize>> = HashMap::new();
        for page in pages {
            let mut these: Vec<Vec<usize>> = Vec::new();
            for &j in &over[&page] {
                match these.iter_mut().find(|g| g.iter().all(|&k| shares[j][k])) {
                    Some(g) => g.push(j),
                    None => these.push(vec![j]),
                }
            }
            for g in these {
                groups_of.entry(page).or_default().push(groups.len());
                groups.push((page, g));
            }
        }
        let mut tile_of: Vec<Option<u32>> = vec![None; groups.len()];
        let mut whole = vec![0u32; n];
        let mut wholes: Vec<usize> = (0..n).filter(|&i| members[i].whole && members[i].tiles > 0).collect();
        wholes.sort_by_key(|&i| (std::cmp::Reverse(members[i].tiles), i));
        for i in wholes {
            let m = &members[i];
            let (count, step) = (m.tiles as usize, m.align.max(1) as usize);
            let broken = |at: usize| m.tiles <= piece && piece_at(at as u32, piece).0 != piece_at((at + count - 1) as u32, piece).0;
            let mut at = 0;
            while broken(at) || !(0..count).all(|k| heap.takes(at + k, i)) {
                at += step;
            }
            for k in 0..count {
                heap.put(at + k, i);
            }
            whole[i] = at as u32;
            for (k, page) in m.pages.iter().take(count).enumerate() {
                let Some(page) = page else { continue };
                for &g in groups_of.get(page).map_or(&[][..], Vec::as_slice) {
                    let them = &groups[g].1;
                    if tile_of[g].is_none() && them.iter().all(|&j| heap.takes(at + k, j)) {
                        for &j in them {
                            heap.put(at + k, j);
                        }
                        tile_of[g] = Some((at + k) as u32);
                    }
                }
            }
        }
        let whole_top = heap.on.len();
        for (g, (_, them)) in groups.iter().enumerate() {
            if tile_of[g].is_some() {
                continue;
            }
            let t = (0..whole_top).find(|&t| them.iter().all(|&j| heap.takes(t, j))).unwrap_or(heap.on.len());
            for &j in them {
                heap.put(t, j);
            }
            tile_of[g] = Some(t as u32);
        }
        // Each reserved member's heap tile for each page under it.
        let mut tile_for: HashMap<(usize, [usize; 2]), u32> = HashMap::new();
        for ((page, them), tile) in groups.iter().zip(&tile_of) {
            if let Some(tile) = *tile {
                for &j in them {
                    tile_for.insert((j, *page), tile);
                }
            }
        }
        let mut maps: Vec<Option<Vec<u32>>> = vec![None; n];
        // The tiles that stand for no page among a member's pages.
        let mut own: Vec<(usize, usize)> = Vec::new();
        for (i, m) in members.iter().enumerate().filter(|(_, m)| !m.whole) {
            let mut map: Vec<u32> = Vec::with_capacity(m.tiles as usize);
            for page in m.pages.iter().take(m.tiles as usize) {
                let tile = page.and_then(|p| tile_for.get(&(i, p)).copied());
                if tile.is_none() {
                    own.push((i, map.len()));
                }
                map.push(tile.unwrap_or(u32::MAX));
            }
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
        // Behind every other tile, so that nothing went on them.
        for (i, k) in own {
            let t = heap.on.len();
            heap.put(t, i);
            if let Some(map) = &mut maps[i] {
                map[k] = t as u32;
            }
        }
        Laid { whole, maps, top: heap.on.len() as u32, work: heap.work.get() }
    }

    /// [`lay_out_in`] one heap.
    #[cfg(test)]
    pub(crate) fn lay_out(members: &[Member], shares: &[Vec<bool>]) -> Laid {
        lay_out_in(members, shares, 0)
    }

    /// The heap of tile `t` and its tile there, in heaps of `piece` tiles (0:
    /// one heap).
    pub(crate) fn piece_at(t: u32, piece: u32) -> (u32, u32) {
        if piece == 0 { (0, t) } else { (t / piece, t % piece) }
    }

    /// The tiles of each heap of a layout of `top` tiles in heaps of `piece`
    /// (0: one heap): one heap at least, only the last smaller.
    pub(crate) fn piece_sizes(top: u32, piece: u32) -> Vec<u32> {
        if piece == 0 || top <= piece {
            return vec![top];
        }
        (0..top.div_ceil(piece)).map(|n| piece.min(top - n * piece)).collect()
    }

    /// Whether every whole member lies in one heap of `piece` tiles.
    pub(crate) fn unbroken(members: &[Member], laid: &Laid, piece: u32) -> bool {
        members.iter().zip(&laid.whole).filter(|(m, _)| m.whole && m.tiles > 0).all(|(m, &at)| {
            piece_at(at, piece).0 == piece_at(at + m.tiles - 1, piece).0
        })
    }

    /// The runs of one copy's tiles (first heap tile and count, in the order of
    /// its own tiles), for the heaps of `piece` tiles they lie in: for each such
    /// heap, in order, what a mapping of all the copy's tiles to it names, a
    /// range's first tile there and its count, `None` for tiles of other heaps.
    /// 0: the one heap, the runs as they are.
    pub(crate) fn in_pieces(runs: &[(u32, u32)], piece: u32) -> Vec<(u32, Vec<(Option<u32>, u32)>)> {
        // Cut where a run goes on in the next heap.
        let mut parts: Vec<(u32, u32, u32)> = Vec::new();
        for &(mut first, mut count) in runs {
            while count > 0 {
                let (heap, at) = piece_at(first, piece);
                let n = if piece == 0 { count } else { count.min(piece - at) };
                parts.push((heap, at, n));
                (first, count) = (first + n, count - n);
            }
        }
        let mut heaps: Vec<u32> = parts.iter().map(|p| p.0).collect();
        heaps.sort_unstable();
        heaps.dedup();
        let ranges = |heap: u32| {
            let mut out: Vec<(Option<u32>, u32)> = Vec::new();
            for &(of, at, n) in &parts {
                match out.last_mut() {
                    _ if of == heap => out.push((Some(at), n)),
                    Some((None, skipped)) => *skipped += n,
                    _ => out.push((None, n)),
                }
            }
            out
        };
        heaps.into_iter().map(|heap| (heap, ranges(heap))).collect()
    }

    /// Whether `laid` keeps the rules of [`lay_out_in`] for `members`: every
    /// reserved member has a heap tile for each of its tiles, none twice;
    /// every whole one lies on its alignment inside the heap; every tile
    /// holds only members that share a page with each other.
    pub(crate) fn sound(members: &[Member], shares: &[Vec<bool>], laid: &Laid) -> bool {
        let mut on: Vec<Vec<usize>> = vec![Vec::new(); laid.top as usize];
        for (i, m) in members.iter().enumerate() {
            let tiles: Vec<u32> = match (&laid.maps[i], m.whole) {
                (None, true) => {
                    let at = laid.whole[i];
                    if !at.is_multiple_of(m.align.max(1)) {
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
mod let_go_tests {
    use super::*;

    fn member_of(object: usize, layout: u64) -> Member {
        Member { object, layout: Some(layout), end: PAGE, desc: buffer_desc(PAGE as u64), casts: Box::new([]) }
    }

    fn layout(id: u64, placement: u64) -> Layout {
        let place = Place { heap: 0, offset: 0, desc: buffer_desc(PAGE as u64), tiles: None, exact: false };
        Layout {
            id,
            range: (0, PAGE),
            placement,
            heaps: Vec::new(),
            pieces: None,
            held: 0,
            places: HashMap::from([(0, place)]),
            uses: None,
            released: HashSet::new(),
            ended: false,
        }
    }

    #[test]
    fn rapid_resets_and_retries_extend_grace_even_for_duplicate_keys() {
        let mut reset = ResetViews::default();
        let next = (1 << 32) | 11;
        reset.enqueue([11, next], 10);
        reset.enqueue([11, 11], 12);
        reset.enqueue([next], 11);
        assert!(reset.take(14, (60, 60)).is_none());
        assert_eq!(reset.take(15, (60, 60)), Some(HashSet::from([11, next])));
        reset.enqueue([11], u64::MAX - 1);
        assert!(reset.take(u64::MAX - 1, (61, 61)).is_none());
        assert_eq!(reset.take(u64::MAX, (61, 61)), Some(HashSet::from([11])));
    }

    #[test]
    fn releases_one_after_another_cannot_put_off_a_layouts_try_nor_shorten_its_wait() {
        let mut reset = ResetViews::default();
        reset.enqueue([1], 10);
        for frame in 11..=13 {
            reset.enqueue_loose([frame], LOOSE_LEAST, frame);
        }
        assert_eq!(reset.take(13, (4, 4)), Some(HashSet::from([1])));
        reset.retry(HashSet::from([1]), 13, 0);
        assert!(reset.take(15, (4, 4)).is_none());
        assert!(reset.take(16, (5, 4)).is_none());
        assert_eq!(reset.take(16, (5, 5)), Some(HashSet::from([1, 11, 12, 13])));
    }

    #[test]
    fn slots_left_for_another_try_wait_twice_as_long_each_time() {
        let mut reset = ResetViews::default();
        reset.enqueue([1], 0);
        let mut frame = 3;
        for wait in [3, 6, 12, 24, 48, 96, 96, 96] {
            let keys = reset.drained(frame, (5, 5)).unwrap();
            reset.retry(keys, frame, 0);
            reset.enqueue([2], frame);
            assert!(reset.take(frame + wait - 1, (5, 5)).is_none());
            frame += wait;
        }
        assert_eq!(reset.drained(frame, (5, 5)), Some(HashSet::from([1, 2])));
        reset.enqueue([3], frame + 200);
        assert_eq!(reset.drained(frame + 203, (6, 6)), Some(HashSet::from([3])));
        assert_eq!(reset.interval, 3, "long after the last one, a try is a first one");
    }

    #[test]
    fn after_eight_tries_for_nothing_only_new_views_ask_for_another() {
        for loose in [false, true] {
            let mut reset = ResetViews::default();
            reset.enqueue([1], 0);
            for attempt in 1..=TRIES {
                let frame = reset.after;
                let keys = reset.drained(frame, (5, 5)).unwrap();
                reset.retry(keys, frame, 0);
                assert_eq!(reset.after == 0, attempt == TRIES);
            }
            let later = reset.last.unwrap() + 200;
            reset.retry(HashSet::from([1]), later, 0);
            reset.enqueue([1], later);
            assert_eq!(reset.after, 0, "the same view again is no news");
            assert_eq!(reset.keys, HashSet::from([1]), "and is not forgotten");
            if loose {
                reset.enqueue_loose([2], LOOSE_LEAST, later);
            } else {
                reset.enqueue([2], later);
            }
            assert_eq!(reset.after, later + 3);
            assert_eq!(reset.drained(later + 3, (6, 6)), Some(HashSet::from([1, 2])));
        }
    }

    #[test]
    fn a_slot_made_null_starts_the_count_again_and_leaves_the_wait() {
        let mut reset = ResetViews::default();
        reset.enqueue([1, 2], 0);
        for _ in 0..7 {
            let frame = reset.after;
            let keys = reset.drained(frame, (5, 5)).unwrap();
            reset.retry(keys, frame, 0);
        }
        let late = reset.after + 1;
        assert_eq!(reset.drained(late, (5, 5)), Some(HashSet::from([1, 2])));
        reset.retry(HashSet::from([2]), late, 1);
        assert_eq!((reset.after, reset.fruitless), (late + MOST_WAIT, 0));
        // The queues were not empty when they were asked: a try all the same.
        assert!(reset.drained(late + MOST_WAIT, (6, 5)).is_none());
        assert_eq!((reset.after, reset.fruitless), (late + 2 * MOST_WAIT, 1));
    }

    #[test]
    fn a_past_layout_is_looked_into_once_whatever_its_pieces_and_only_when_some_stay() {
        let since = std::time::Instant::now();
        let layout = |heaps: std::ops::Range<usize>, since| Past { heaps: heaps.map(|h| (h, 8)).collect(), since, looked: false };
        // One of 90 pieces, the first 60 of which went, and one of one heap.
        let mut past = vec![layout(1..91, since), layout(100..101, since + HELD_LONG / 2)];
        (1..61).for_each(|heap| over_with(&mut past, heap));
        assert!(held_long(&mut past, since + HELD_LONG - std::time::Duration::from_millis(1)).is_empty());
        let held = held_long(&mut past, since + HELD_LONG);
        assert_eq!(held, [(61..91).map(|h| (h, 8)).collect::<Vec<_>>()], "one look for all of them");
        assert_eq!(held_long(&mut past, since + 2 * HELD_LONG), [[(100, 8)]]);
        assert!(held_long(&mut past, since + 3 * HELD_LONG).is_empty());
        (61..91).for_each(|heap| over_with(&mut past, heap));
        assert_eq!(past.len(), 1, "a layout with no heap left is over");
    }

    #[test]
    fn targets_outside_a_layout_wait_until_they_are_worth_a_try() {
        let mut reset = ResetViews::default();
        reset.enqueue_loose([1, 2], LOOSE_LEAST - 1, 10);
        assert_eq!(reset.after, 0);
        assert!(reset.take(20, (50, 50)).is_none());
        reset.enqueue_loose([3], 1, 30);
        // The rest of the same reset goes along.
        reset.enqueue_loose([4], 1, 30);
        assert!(reset.take(32, (70, 70)).is_none());
        assert_eq!(reset.take(33, (70, 70)), Some(HashSet::from([1, 2, 3, 4])));
        assert_eq!((reset.after, reset.loose_bytes), (0, 0));
        // A layout's try takes them too.
        reset.enqueue_loose([5], 1, 40);
        reset.enqueue([7], 41);
        let keys = reset.take(44, (80, 80)).unwrap();
        assert_eq!(keys, HashSet::from([5, 7]));
        assert_eq!(reset.loose_bytes, 0);
        // One let go while slots wait for another try does not hurry it.
        reset.retry(keys, 44, 0);
        reset.enqueue_loose([6], 1, 45);
        assert_eq!(reset.take(47, (90, 90)), Some(HashSet::from([5, 7])));
        assert_eq!(reset.loose, HashSet::from([6]));
    }

    #[test]
    fn a_cut_retires_without_another_placement_and_late_drop_starts_new_grace() {
        let mut s = State::default();
        let mut retired = Vec::new();
        let mut member = member_of(17, 7);
        member.layout = None;
        s.add_member(0, member, true);
        s.publish(layout(7, 1));
        assert_eq!(s.members[&0].layout, Some(7));
        s.release_views(7, vec![42, 42], 9);
        s.prune(1, &[(0, PAGE)], 10, &mut retired);
        assert!(retired.is_empty() && s.reset.keys.is_empty());
        s.prune(1, &[(0, PAGE - 1)], 11, &mut retired);
        assert_eq!(retired.len(), 1);
        assert!(s.layouts.is_empty());
        assert_eq!(s.reset.take(14, (30, 30)), Some(HashSet::from([42])));
        assert_eq!((s.unreleased(&[7]), s.unreleased(&[6])), (1, 0));
        let id = s.remove_member(17, 0).unwrap();
        assert_eq!(s.unreleased(&[7]), 0, "released");
        assert!(s.remove_member(17, 0).is_none());
        s.release_views(id, vec![43], 15);
        assert!(s.reset.take(17, (35, 35)).is_none());
        assert_eq!(s.reset.take(18, (35, 35)), Some(HashSet::from([43])));
    }

    #[test]
    fn replacement_and_eviction_during_lookup_cannot_capture_the_new_layout() {
        let mut s = State::default();
        s.layouts.push(layout(1, 1));
        s.add_member(0, member_of(10, 1), true);
        s.add_member(0, member_of(11, 1), true);
        let id = s.remove_member(10, 0).unwrap();
        assert_eq!(s.members[&0].object, 11);
        // STATE is unlocked for descriptor lookup. Even the address and
        // placement of a newly published layout can match the old ones.
        s.prune(1, &[], 7, &mut Vec::new());
        s.layouts.push(layout(2, 1));
        s.add_member(0, member_of(12, 2), true);
        s.release_views(id, vec![100], 8);
        assert_eq!(s.remove_member(11, 0), Some(1));
        assert!(s.remove_member(11, 0).is_none());
        assert_eq!(s.remove_member(12, 0), Some(2));
        s.release_views(2, vec![200], 9);
        assert_eq!(s.layouts[0].released, HashSet::from([200]));
        assert_eq!(s.reset.keys, HashSet::from([100]));
        assert!(s.late.is_empty());
    }

    #[test]
    fn a_layout_ends_at_the_reset_once_the_title_released_all_of_it_and_once() {
        let ids = |s: &mut State| s.end_released().iter().map(|e| e.0).collect::<Vec<_>>();
        let mut s = State::default();
        s.layouts.push(layout(1, 1));
        s.add_member(0, member_of(10, 1), true);
        assert!(ids(&mut s).is_empty(), "the title holds an object of it");
        // Another object took its place, and it was not released.
        s.add_member(0, Member { layout: None, ..member_of(11, 1) }, true);
        assert!(ids(&mut s).is_empty() && s.unreleased(&[1]) == 1);
        assert_eq!(s.remove_member(10, 0), Some(1));
        s.layouts.push(layout(2, 1));
        s.add_member(PAGE, member_of(12, 2), true);
        s.release_views(1, vec![100], 7);
        s.release_views(2, vec![200], 7);
        s.reset.enqueue([300], 7);
        s.reset.enqueue_loose([400], 1, 9);
        assert_eq!(ids(&mut s), [1], "the other is still in use");
        assert!(ids(&mut s).is_empty(), "once");
        assert_eq!(s.layouts.iter().map(|l| l.ended).collect::<Vec<_>>(), [true, false]);
        assert_eq!(s.views_now(), HashSet::from([100, 300, 400]), "all that wait but the views of the one in use");
        assert!(s.views_now().is_empty() && s.reset.after == 0, "no try is due for them any more");
    }

    /// On the card: a reserved buffer over three heaps, its bytes written through it and read from each heap where
    /// its tile lies, and the heaps alive while the buffer is, though nothing else holds them.
    #[test]
    #[ignore = "requires a D3D12 device"]
    fn a_copy_over_several_heaps_writes_each_tile_where_it_is_laid_out() {
        use windows::Win32::Graphics::Direct3D12::*;
        let host = crate::host::host().expect("D3D12 host");
        let device = &host.device;
        const TILES: usize = 6;
        let map: [u32; TILES] = [3, 9, 4, 5, 0, 8];
        let bytes = TILES * PAGE;
        let heap = |kind, size: u64| {
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: size,
                Properties: D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() },
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
                ..Default::default()
            };
            let mut heap: Option<ID3D12Heap> = None;
            // SAFETY: a plain heap creation.
            unsafe { device.CreateHeap(&desc, &mut heap) }.unwrap();
            heap.unwrap()
        };
        let plain = |size: u64| D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_NONE, ..buffer_desc(size) };
        let placed = |heap: &ID3D12Heap, size: u64, state| {
            let mut made: Option<ID3D12Resource> = None;
            // SAFETY: a plain buffer over the whole heap.
            unsafe { device.CreatePlacedResource(heap, 0, &plain(size), state, None, &mut made) }.unwrap();
            made.unwrap()
        };
        let heaps: Vec<ID3D12Heap> = [4u64, 4, 2].iter().map(|n| heap(D3D12_HEAP_TYPE_DEFAULT, n * PAGE as u64)).collect();
        assert!(chain(&heaps));
        let pieces = Arc::new(Pieces { heaps: heaps.clone(), tiles: 4 });
        let mut reserved: Option<ID3D12Resource> = None;
        // SAFETY: plain creations and commands on live objects of this test, waited for before they go.
        unsafe {
            device.CreateReservedResource(&plain(bytes as u64), D3D12_RESOURCE_STATE_COMMON, None, &mut reserved).unwrap();
            let reserved = reserved.unwrap();
            assert!(hold(&reserved, &heaps[0]));
            let whole = 10 * PAGE;
            let ours = [heap(D3D12_HEAP_TYPE_UPLOAD, bytes as u64), heap(D3D12_HEAP_TYPE_READBACK, whole as u64)];
            let up = placed(&ours[0], bytes as u64, D3D12_RESOURCE_STATE_GENERIC_READ);
            let back = placed(&ours[1], whole as u64, D3D12_RESOURCE_STATE_COPY_DEST);
            let mut at: *mut std::ffi::c_void = std::ptr::null_mut();
            up.Map(0, None, Some(&mut at)).unwrap();
            for k in 0..TILES {
                at.cast::<u8>().add(k * PAGE).write_bytes(k as u8 + 1, PAGE);
            }
            up.Unmap(0, None);
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            let m = Mapping { resource: reserved.clone(), pieces: pieces.clone(), runs: tiles::runs(&map), tiles: TILES as u32 };
            let calls = ranges_of(&m);
            assert_eq!(calls.iter().map(|c| c.0).collect::<Vec<_>>(), [0, 1, 2]);
            put(&queue, &m, &calls);
            let over: Vec<ID3D12Resource> =
                heaps.iter().zip([4usize, 4, 2]).map(|(h, n)| placed(h, (n * PAGE) as u64, D3D12_RESOURCE_STATE_COMMON)).collect();
            list.CopyBufferRegion(&reserved, 0, &up, 0, bytes as u64);
            // The heaps' own buffers take the memory over from the copy.
            list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    Aliasing: std::mem::ManuallyDrop::new(D3D12_RESOURCE_ALIASING_BARRIER {
                        pResourceBefore: std::mem::ManuallyDrop::new(None),
                        pResourceAfter: std::mem::ManuallyDrop::new(None),
                    }),
                },
                ..Default::default()
            }]);
            for (n, buffer) in over.iter().enumerate() {
                let size = [4usize, 4, 2][n] * PAGE;
                list.CopyBufferRegion(&back, (n * 4 * PAGE) as u64, buffer, 0, size as u64);
            }
            list.Close().unwrap();
            use windows::core::Interface;
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.Signal(&fence, 1).unwrap();
            fence.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default()).unwrap();
            back.Map(0, None, Some(&mut at)).unwrap();
            let seen = std::slice::from_raw_parts(at.cast::<u8>(), whole);
            for (k, &t) in map.iter().enumerate() {
                let tile = &seen[t as usize * PAGE..][..PAGE];
                assert!(tile.iter().all(|&b| b == k as u8 + 1), "tile {k} of the copy on heap tile {t}: {:?}", &tile[..4]);
            }
            back.Unmap(0, None);
            // The buffer alone keeps every heap.
            let last = heaps[2].clone();
            drop((m, pieces, heaps, over));
            assert_eq!(crate::host::references(&last), 2, "ours and the heap before it");
            drop((list, allocator, queue, reserved));
            assert_eq!(crate::host::references(&last), 1, "the buffer let the heaps go");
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
    use super::tiles::{Member, Uses, heap_byte, in_pieces, lay_out, lay_out_in, piece_at, piece_sizes, runs, sound, unbroken};
    use super::{
        Block, D3D12_RESOURCE_DESC, D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE, Pending, Span, buffer_desc, common_bytes,
        heap_bytes, in_part, kept_apart, largest, pack_largest_first, pack_placed, page_slots, reserved_desc, tiles_for, whole_in_tiles,
    };

    const T: u64 = 64 << 10;
    /// A page in bytes, as a span's offsets count them.
    const P: usize = 64 << 10;
    /// The most work a pool the size of the title's may take to lay out
    /// ([`super::tiles::Laid`]'s `work`): measured at 769,087 as the pages
    /// say, 1,387,313 with a pair in three kept apart; about twice that.
    const WORK_BOUND: u64 = 3_000_000;

    /// The tests' xorshift, from one seed.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n.max(1)
        }
    }

    /// A random pool of up to 40 members over up to 81 pages: reserved ones
    /// and a fifth placed whole, host copies smaller than, as large as or
    /// larger than the title's.
    fn random_pool(rnd: &mut Rng) -> Vec<Member> {
        let n = 1 + rnd.below(40) as usize;
        let pool = 2 + rnd.below(80) as usize;
        let mut members = Vec::new();
        for _ in 0..n {
            let mut pages: Vec<usize> = Vec::new();
            for _ in 0..1 + rnd.below(10) {
                let p = rnd.below(pool as u64) as usize;
                if !pages.contains(&p) {
                    pages.push(p);
                }
            }
            let tiles = (pages.len() as u64 + rnd.below(5)).saturating_sub(2).max(1) as u32;
            let whole = rnd.below(5) == 0;
            let align = if whole { 1 << rnd.below(3) } else { 1 };
            // (A few with an offset over no page of its own.)
            let mut pages: Vec<_> = pages.into_iter().map(|n| Some(page(n))).collect();
            if rnd.below(4) == 0 {
                pages.insert(rnd.below(pages.len() as u64) as usize, None);
            }
            members.push(Member { tiles, align, whole, pages });
        }
        members
    }

    /// Every page of `pages` whole, as a member's spans.
    fn full(pages: &[usize]) -> Vec<Span> {
        pages.iter().map(|&n| (page(n), 0, P)).collect()
    }

    fn page(n: usize) -> [usize; 2] {
        [7, n]
    }

    fn reserved(tiles: u32, pages: &[usize]) -> Member {
        Member { tiles, align: 1, whole: false, pages: pages.iter().map(|&n| Some(page(n))).collect() }
    }

    /// Who shares a page with whom, from the members' pages (as the pool
    /// says it).
    fn shares_of(members: &[Member]) -> Vec<Vec<bool>> {
        let n = members.len();
        let mut s = vec![vec![false; n]; n];
        for i in 0..n {
            for j in 0..n {
                s[i][j] = i != j && members[i].pages.iter().any(|p| p.is_some() && members[j].pages.contains(p));
            }
        }
        s
    }

    #[test]
    fn the_size_of_the_pieces_is_read_in_mebibytes_and_given_in_tiles() {
        use super::piece_asked;
        for unset in [None, Some(""), Some(" "), Some("off"), Some(" no "), Some("much"), Some("-1")] {
            assert_eq!(piece_asked(unset), None, "{unset:?}");
        }
        assert_eq!(piece_asked(Some("0")), Some(0), "one heap, in a frame reset too");
        assert_eq!(piece_asked(Some(" 16 ")), Some(super::PIECE));
        assert_eq!(piece_asked(Some("128")), Some(128 * 16));
        assert_eq!(piece_asked(Some("100")), Some(128 * 16));
        assert_eq!(piece_asked(Some("1")), Some(16 * 16));
        assert_eq!(piece_asked(Some("4096")), Some(512 * 16));
    }

    #[test]
    fn a_copys_runs_are_cut_at_the_heaps_and_each_heap_is_given_all_its_tiles() {
        // One heap: as before.
        assert_eq!(in_pieces(&[(3, 3), (9, 1), (0, 2)], 0), vec![(0, vec![(Some(3), 3), (Some(9), 1), (Some(0), 2)])]);
        // Heaps of four tiles: 3 | 4 5, 9, 0 1.
        let cut = in_pieces(&[(3, 3), (9, 1), (0, 2)], 4);
        assert_eq!(
            cut,
            vec![
                (0, vec![(Some(3), 1), (None, 3), (Some(0), 2)]),
                (1, vec![(None, 1), (Some(0), 2), (None, 3)]),
                (2, vec![(None, 3), (Some(1), 1), (None, 2)]),
            ]
        );
        assert!(in_pieces(&[], 4).is_empty());
        // Whatever the runs: each tile of the copy is given its own heap tile by one call, and left alone by the
        // others, and every call names all of the copy's tiles.
        let mut rnd = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..300 {
            let map: Vec<u32> = (0..1 + rnd.below(60)).map(|_| rnd.below(100) as u32).collect();
            let piece = rnd.below(20) as u32;
            let mut got = vec![None; map.len()];
            for (heap, ranges) in in_pieces(&runs(&map), piece) {
                let mut k = 0;
                for (at, count) in ranges {
                    for n in 0..count {
                        if let Some(at) = at {
                            assert!(piece == 0 || at + n < piece, "inside its heap");
                            assert_eq!(got[k].replace(heap * piece + at + n), None, "given once");
                        }
                        k += 1;
                    }
                }
                assert_eq!(k, map.len());
            }
            assert_eq!(got, map.iter().map(|&t| Some(t)).collect::<Vec<_>>());
        }
    }

    #[test]
    fn the_heaps_of_a_layout_in_pieces_hold_its_tiles_and_no_more() {
        assert_eq!(piece_sizes(10, 0), [10]);
        assert_eq!(piece_sizes(10, 4), [4, 4, 2]);
        assert_eq!(piece_sizes(8, 4), [4, 4]);
        assert_eq!(piece_sizes(3, 4), [3]);
        assert_eq!(piece_sizes(0, 4), [0]);
        assert_eq!((piece_at(9, 4), piece_at(9, 0)), ((2, 1), (0, 9)));
    }

    #[test]
    fn a_whole_one_lies_inside_one_heap_of_a_layout_in_pieces() {
        // Three of 3 tiles that share nothing: end to end in one heap, one to a heap of 4.
        let members: Vec<Member> = (0..3).map(|i| Member { tiles: 3, align: 1, whole: true, pages: vec![Some(page(i))] }).collect();
        let shares = shares_of(&members);
        assert_eq!(lay_out(&members, &shares).whole, [0, 3, 6]);
        let laid = lay_out_in(&members, &shares, 4);
        assert_eq!(laid.whole, [0, 4, 8]);
        assert!(unbroken(&members, &laid, 4) && !unbroken(&members, &lay_out(&members, &shares), 4));
        let mut rnd = Rng(0x2545_f491_4f6c_dd1d);
        for _ in 0..400 {
            let members = random_pool(&mut rnd);
            let shares = shares_of(&members);
            let largest = members.iter().filter(|m| m.whole).map(|m| m.tiles).max().unwrap_or(1);
            let piece = largest.next_power_of_two().max(4) << rnd.below(3);
            let cut = lay_out_in(&members, &shares, piece);
            assert!(sound(&members, &shares, &cut));
            assert!(unbroken(&members, &cut, piece));
            assert_eq!(piece_sizes(cut.top, piece).iter().sum::<u32>(), cut.top);
        }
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
    fn the_places_of_a_member_are_its_offsets_with_holes_and_pages_mapped_twice() {
        let [a, b, c] = [1, 2, 3].map(page);
        // Another member before and one behind; a hole at the third place.
        let mapped = [(0, c), (2 * P, a), (3 * P, b), (5 * P, c), (6 * P, a)];
        assert_eq!(page_slots(&mapped, 2 * P, 6 * P), [Some(a), Some(b), None, Some(c)]);
        // From the middle of a page, and to the middle of one: the same places.
        assert_eq!(page_slots(&mapped, 2 * P + 100, 5 * P + 1), [Some(a), Some(b), None, Some(c)]);
        // A page mapped twice stands for its first place alone.
        assert_eq!(page_slots(&mapped, 2 * P, 7 * P), [Some(a), Some(b), None, Some(c), None]);
        // A hole at the start, and a member with no page.
        assert_eq!(page_slots(&mapped, P, 3 * P), [None, Some(a)]);
        assert!(page_slots(&mapped, 4 * P, 5 * P).is_empty());
        assert!(page_slots(&mapped, 7 * P, 9 * P).is_empty());
    }

    #[test]
    fn a_hole_or_a_page_mapped_twice_moves_no_other_tile() {
        // A over page 1, nothing, page 2; B over page 2: B's tile is A's
        // third, not its second.
        for whole in [false, true] {
            let a = Member { tiles: 3, align: 1, whole, pages: vec![Some(page(1)), None, Some(page(2))] };
            let members = [a, reserved(1, &[2])];
            let shares = shares_of(&members);
            let laid = lay_out(&members, &shares);
            assert!(sound(&members, &shares, &laid));
            assert_eq!(laid.top, 3);
            let b = laid.maps[1].as_ref().unwrap()[0];
            match &laid.maps[0] {
                Some(a) => assert_eq!(a[2], b),
                None => assert_eq!(laid.whole[0] + 2, b),
            }
        }
        // The tile of the empty place is nobody else's, a copy with tiles
        // past its pages included.
        let a = Member { tiles: 3, align: 1, whole: false, pages: vec![Some(page(1)), None, Some(page(2))] };
        let members = [a, reserved(4, &[2])];
        let shares = shares_of(&members);
        let laid = lay_out(&members, &shares);
        assert!(sound(&members, &shares, &laid));
        let (a, b) = (laid.maps[0].as_ref().unwrap(), laid.maps[1].as_ref().unwrap());
        assert_eq!(a[2], b[0]);
        assert!(!b.contains(&a[1]), "{a:?} {b:?}");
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
            Member { tiles: 2, align: 2, whole: true, pages: vec![Some(page(1)), Some(page(2))] },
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
        let mut rnd = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..300 {
            let members = random_pool(&mut rnd);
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
    fn random_pools_with_pairs_kept_apart_are_laid_out_soundly() {
        // As the pool's pages say who shares, then a random part of the
        // pairs that share kept apart: members over one page that may not
        // share must never get one heap tile.
        let mut rnd = Rng(0x2545_f491_4f6c_dd1d);
        for _ in 0..300 {
            let members = random_pool(&mut rnd);
            let mut shares = shares_of(&members);
            let every = 1 + rnd.below(4);
            for i in 0..members.len() {
                for j in i + 1..members.len() {
                    if shares[i][j] && rnd.below(every) == 0 {
                        shares[i][j] = false;
                        shares[j][i] = false;
                    }
                }
            }
            let laid = lay_out(&members, &shares);
            assert!(sound(&members, &shares, &laid), "unsound layout");
            let each: u64 = members.iter().map(|m| u64::from(m.tiles + m.align - 1)).sum();
            assert!(u64::from(laid.top) <= each, "{} tiles for {each}", laid.top);
        }
    }

    #[test]
    fn a_pool_the_size_of_the_titles_is_laid_out_in_bounded_work() {
        // About the pool of a drive as a Series S: 650 members over 4,400
        // pages, each sharing with a few neighbours, some larger on the
        // host. Bounded in work (a member asked about a tile, and each
        // member there it is compared with), not in time: the same on any
        // machine and under any load.
        let mut members = Vec::new();
        for i in 0..650usize {
            let first = (i * 37) % 4400;
            let count = 1 + (i * 7) % 24;
            let pages: Vec<usize> = (0..count).map(|k| (first + k * 3) % 4400).collect();
            let tiles = count as u32 + u32::from(i % 5 == 0) * 2;
            members.push(reserved(tiles, &pages));
        }
        members.push(Member { tiles: 64, align: 64, whole: true, pages: (0..64).map(|n| Some(page(n))).collect() });
        let mut shares = shares_of(&members);
        let laid = lay_out(&members, &shares);
        assert!(sound(&members, &shares, &laid));
        assert!(laid.work < WORK_BOUND, "{} for the pool", laid.work);
        // A pair in three kept apart: more groups, the work still bounded.
        let mut k = 0;
        for i in 0..members.len() {
            for j in i + 1..members.len() {
                if shares[i][j] {
                    k += 1;
                    if k % 3 == 0 {
                        shares[i][j] = false;
                        shares[j][i] = false;
                    }
                }
            }
        }
        let laid = lay_out(&members, &shares);
        assert!(sound(&members, &shares, &laid));
        assert!(laid.work < WORK_BOUND, "{} with pairs kept apart", laid.work);
    }

    #[test]
    fn a_copys_tiles_past_its_pages_are_found_in_one_pass_over_the_heap() {
        // W, placed whole, over 100 pages; R over one page of its own, 40
        // tiles on the host, sharing nothing with W. R's 39 tiles past its
        // page are found by one cursor over the heap (W's 100 tiles, R's
        // own, then new ones): 541 here, not a scan from the first tile for
        // each (about 9,900).
        let members = [
            Member { tiles: 100, align: 1, whole: true, pages: (0..100).map(|n| Some(page(n))).collect() },
            reserved(40, &[200]),
        ];
        let shares = shares_of(&members);
        let laid = lay_out(&members, &shares);
        assert!(sound(&members, &shares, &laid));
        assert_eq!(laid.maps[1].as_deref(), Some(&(100..140).collect::<Vec<u32>>()[..]));
        assert!(laid.work < 1_000, "{}", laid.work);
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

    #[test]
    fn members_over_one_page_that_may_not_share_never_get_one_heap_tile() {
        // A and B over page 1, kept apart: the layout used to trust the
        // pages and put both on page 1's tile.
        let members = [reserved(1, &[1]), reserved(2, &[1, 2])];
        let apart = vec![vec![false; 2]; 2];
        let laid = lay_out(&members, &apart);
        assert!(sound(&members, &apart, &laid));
        let (a, b) = (laid.maps[0].as_ref().unwrap(), laid.maps[1].as_ref().unwrap());
        assert!(b.iter().all(|t| !a.contains(t)), "{a:?} {b:?}");
        // A third over the page that shares with both goes with the first
        // (one group), the second alone: two heap tiles for the page.
        let members = [reserved(1, &[1]), reserved(1, &[1]), reserved(1, &[1])];
        let mut shares = shares_of(&members);
        shares[0][1] = false;
        shares[1][0] = false;
        let laid = lay_out(&members, &shares);
        assert!(sound(&members, &shares, &laid));
        let tile = |i: usize| laid.maps[i].as_ref().unwrap()[0];
        assert_eq!(tile(0), tile(2));
        assert_ne!(tile(0), tile(1));
        assert_eq!(laid.top, 2);
        // Over a page of a whole one it is kept apart from: not on its
        // tiles.
        let members = [Member { tiles: 2, align: 1, whole: true, pages: vec![Some(page(1)), Some(page(2))] }, reserved(1, &[2])];
        let apart = vec![vec![false; 2]; 2];
        let laid = lay_out(&members, &apart);
        assert!(sound(&members, &apart, &laid));
        let r = laid.maps[1].as_ref().unwrap()[0];
        assert!(r < laid.whole[0] || r >= laid.whole[0] + 2, "{r} in {}..+2", laid.whole[0]);
    }

    #[test]
    fn a_pair_overlapping_in_part_on_a_shared_page_is_kept_apart_whatever_it_is() {
        // Two buffers, not the water's textures: A over pages 1 2 whole, B
        // over the first half of page 2 only.
        let a = full(&[1, 2]);
        let b = [(page(2), 0, P / 2)];
        assert!(in_part(&a, &b) && in_part(&b, &a));
        let mut shares = vec![vec![false, true], vec![true, false]];
        assert_eq!(kept_apart(&[&a, &b], &mut shares), 1);
        assert!(!shares[0][1] && !shares[1][0]);
        // Laid out so: no heap tile in common, B keeping its page.
        let members = [reserved(2, &[1, 2]), reserved(1, &[2])];
        let laid = lay_out(&members, &shares);
        assert!(sound(&members, &shares, &laid));
        let (ma, mb) = (laid.maps[0].as_ref().unwrap(), laid.maps[1].as_ref().unwrap());
        assert!(mb.iter().all(|t| !ma.contains(t)), "{ma:?} {mb:?}");
        // Next to each other on a page, no byte in common: the console
        // keeps both, so they are kept apart too.
        let left = [(page(3), 0, P / 2)];
        let right = [(page(3), P / 2, P)];
        assert!(in_part(&left, &right));
        // The water's pair (a texture over pages 1-4, a target over the
        // second half of page 4 and page 5) is one case of the rule.
        let storage = full(&[1, 2, 3, 4]);
        let target = [(page(4), P / 2, P), (page(5), 0, P)];
        assert_eq!(common_bytes(&storage, &target), (P / 2) as u64);
        assert!(in_part(&storage, &target));
        // Of three, only the pair that overlaps in part.
        let c = full(&[2]);
        let mut shares = vec![vec![false, true, true], vec![true, false, true], vec![true, true, false]];
        assert_eq!(kept_apart(&[&a, &b, &c], &mut shares), 2);
        assert!(shares[0][2] && !shares[0][1] && !shares[1][2]);
    }

    #[test]
    fn a_pair_overlapping_whole_on_every_shared_page_shares_as_the_title_has_it() {
        // A over pages 1-3, B over 3-4, each whole: page 3 is all of both
        // there; the pages they do not share are not counted.
        let a = full(&[1, 2, 3]);
        let b = full(&[3, 4]);
        assert!(!in_part(&a, &b) && !in_part(&b, &a));
        let mut shares = vec![vec![false, true], vec![true, false]];
        assert_eq!(kept_apart(&[&a, &b], &mut shares), 0);
        assert!(shares[0][1] && shares[1][0]);
        let members = [reserved(3, &[1, 2, 3]), reserved(2, &[3, 4])];
        let laid = lay_out(&members, &shares);
        assert_eq!(laid.maps[0].as_ref().unwrap()[2], laid.maps[1].as_ref().unwrap()[0]);
        assert_eq!(laid.top, 4);
        // B ending in half of a page A has nothing on: still whole where
        // they share.
        let b_short = [(page(3), 0, P), (page(4), 0, P / 2)];
        assert!(!in_part(&a, &b_short));
        // The same bytes of a page each: whole.
        let half = [(page(6), P / 4, 3 * P / 4)];
        assert!(!in_part(&half, &half));
        // No page in common: not in part, and a pair that does not share is
        // left alone.
        assert!(!in_part(&full(&[7]), &full(&[8])));
        let mut none = vec![vec![false; 2]; 2];
        assert_eq!(kept_apart(&[&full(&[6]), &half], &mut none), 0);
    }

    #[test]
    fn mappings_go_to_the_queue_once_and_the_copy_queue_waits_behind_each_send() {
        let pending: Pending<u32> = Pending::new();
        // Nothing queued: nothing sent, no wait.
        assert!(!pending.send(|_| panic!("nothing was queued")));
        assert!(!pending.copies_wait_due());
        pending.push(1);
        pending.push(2);
        // Not due before the send, nor while it runs (the fence is
        // signalled in it).
        assert!(!pending.copies_wait_due());
        let mut got = Vec::new();
        assert!(pending.send(|items| {
            assert!(!pending.copies_wait_due());
            got = items;
        }));
        assert_eq!(got, vec![1, 2]);
        // The send took its mark back: the next submission's send is one
        // relaxed read again, not the lock.
        assert!(!pending.due.load(std::sync::atomic::Ordering::Relaxed));
        // Due once, for the next copies.
        assert!(pending.copies_wait_due());
        assert!(!pending.copies_wait_due());
        // Sent once.
        assert!(!pending.send(|_| panic!("sent twice")));
        // Queued after a send: the next one sends it.
        pending.push(3);
        assert!(pending.send(|items| assert_eq!(items, vec![3])));
        // Two sends before the copies: one wait covers both (the fence's
        // last value), and a send does not take the wait back.
        pending.push(4);
        assert!(pending.send(|items| assert_eq!(items, vec![4])));
        assert!(pending.copies_wait_due());
        assert!(!pending.copies_wait_due());
    }

    #[test]
    fn mappings_queued_by_other_threads_while_sends_run_are_each_sent_once() {
        let pending: Pending<u32> = Pending::new();
        let mut got: Vec<u32> = Vec::new();
        std::thread::scope(|s| {
            for t in 0..4u32 {
                let pending = &pending;
                s.spawn(move || {
                    for k in 0..2000 {
                        pending.push(t * 2000 + k);
                    }
                });
            }
            while got.len() < 8000 {
                pending.send(|items| got.extend(items));
                std::thread::yield_now();
            }
        });
        assert!(!pending.send(|_| panic!("left behind")));
        got.sort_unstable();
        assert_eq!(got, (0..8000).collect::<Vec<u32>>());
        assert!(pending.copies_wait_due());
    }

    #[test]
    fn a_copy_with_no_tile_or_more_tiles_than_laid_out_is_refused() {
        let laid_out = [4, 5, 9];
        assert_eq!(tiles_for(3, &laid_out), Some(&laid_out[..]));
        assert_eq!(tiles_for(2, &laid_out), Some(&laid_out[..2]));
        assert_eq!(tiles_for(4, &laid_out), None);
        assert_eq!(tiles_for(u32::MAX, &laid_out), None);
        assert_eq!(tiles_for(0, &laid_out), None);
        assert_eq!(tiles_for(1, &[]), None);
    }

    /// The placed layout as it was before tiles, sizes included: a
    /// texture's size and alignment from the host's placed and castable
    /// ones, then the packing and the heaps' bytes, as written then.
    fn placed_as_before(
        infos: &[((u64, u64), Option<(u64, u64)>, usize, usize)],
        shares: &[Vec<bool>],
        heaps_n: usize,
    ) -> (Vec<u64>, Vec<(u64, u64)>) {
        let page = T;
        let ones: Vec<(usize, u64, u64, usize)> = infos
            .iter()
            .map(|&(info, castable, heap, address)| {
                (
                    address,
                    info.0.max(castable.map_or(0, |c| c.0)),
                    info.1.max(castable.map_or(0, |c| c.1)).max(page),
                    heap,
                )
            })
            .collect();
        let mut order: Vec<usize> = (0..ones.len()).collect();
        order.sort_by_key(|&i| (std::cmp::Reverse(ones[i].1), ones[i].0));
        let mut placed: Vec<Vec<(u64, u64, usize)>> = vec![Vec::new(); heaps_n];
        let mut ends: Vec<Vec<u64>> = vec![vec![0]; heaps_n];
        let mut offsets = vec![0u64; ones.len()];
        for &i in &order {
            let (_, size, alignment, heap) = ones[i];
            let there = &mut placed[heap];
            let at = ends[heap]
                .iter()
                .map(|&end| end.next_multiple_of(alignment))
                .find(|&at| there.iter().all(|&(from, to, j)| to <= at || from >= at + size || shares[i][j]))
                .unwrap_or(0);
            offsets[i] = at;
            there.push((at, at + size, i));
            let end = at + size;
            let ends = &mut ends[heap];
            if let Err(spot) = ends.binary_search(&end) {
                ends.insert(spot, end);
            }
        }
        let heaps = placed
            .iter()
            .map(|there| {
                let top = there.iter().map(|p| p.1).max().unwrap_or(0).max(page).next_multiple_of(page);
                let alignment = there.iter().map(|p| ones[p.2].2).max().unwrap_or(page);
                (top.next_multiple_of(alignment), alignment)
            })
            .collect();
        (offsets, heaps)
    }

    #[test]
    fn the_placed_layout_is_the_one_before_tiles() {
        // The switch off: each member at its largest placed or castable size
        // ([`largest`] with no size in tiles), packed ([`pack_largest_first`])
        // into heaps of [`heap_bytes`]: the offsets and heaps as before. And
        // [`pack_placed`] keeps that one or a smaller one as sound.
        let mut rnd = Rng(0x1234_5678_9abc_def1);
        let mut smaller = 0;
        for _ in 0..300 {
            let n = 1 + rnd.below(40) as usize;
            let heaps_n = if rnd.below(2) == 0 { 1 } else { 3 };
            let pool = 2 + rnd.below(60) as usize;
            let mut pages: Vec<Vec<usize>> = Vec::new();
            let mut infos = Vec::new();
            for i in 0..n {
                let mut its: Vec<usize> = Vec::new();
                for _ in 0..1 + rnd.below(8) {
                    let p = rnd.below(pool as u64) as usize;
                    if !its.contains(&p) {
                        its.push(p);
                    }
                }
                pages.push(its);
                let alignment = [4096, T, 4 << 20][rnd.below(3) as usize];
                let info = ((1 + rnd.below(40)) * 4096 * (1 + rnd.below(16)), alignment);
                let castable = (rnd.below(3) == 0).then(|| (info.0 + rnd.below(4) * T, [4096, T][rnd.below(2) as usize]));
                infos.push((info, castable, rnd.below(heaps_n as u64) as usize, 0x1000_0000 + i * 0x10_0000));
            }
            let mut shares = vec![vec![false; n]; n];
            for i in 0..n {
                for j in 0..n {
                    shares[i][j] = i != j && pages[i].iter().any(|p| pages[j].contains(p));
                }
            }
            let blocks: Vec<Block> = infos
                .iter()
                .map(|&(info, castable, heap, address)| {
                    let (size, alignment) = largest(&[Some(info), castable, None, None]);
                    Block { address, size, alignment, heap }
                })
                .collect();
            let (offsets, tops) = pack_largest_first(&blocks, &shares, heaps_n);
            let bytes = |tops: &[(u64, u64)]| -> Vec<(u64, u64)> { tops.iter().map(|&(top, a)| (heap_bytes(top, a), a)).collect() };
            let first = bytes(&tops);
            assert_eq!((offsets, first.clone()), placed_as_before(&infos, &shares, heaps_n));
            // The layout taken: each on its alignment, over none it may not lie over, inside its heap, and no larger.
            let (offsets, tops) = pack_placed(&blocks, &shares, heaps_n);
            for (i, (a, &at)) in blocks.iter().zip(&offsets).enumerate() {
                assert!(at.is_multiple_of(a.alignment) && at + a.size <= tops[a.heap].0 && a.alignment <= tops[a.heap].1);
                for (j, (b, &other)) in blocks.iter().zip(&offsets).enumerate().skip(i + 1) {
                    assert!(a.heap != b.heap || shares[i][j] || at + a.size <= other || other + b.size <= at, "{i} and {j}");
                }
            }
            let sum = |heaps: &[(u64, u64)]| heaps.iter().map(|h| h.0).sum::<u64>();
            assert!(sum(&bytes(&tops)) <= sum(&first));
            smaller += usize::from(sum(&bytes(&tops)) < sum(&first));
        }
        assert!(smaller > 0, "the other order never gave less");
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

#[cfg(test)]
mod format_tests {
    use super::tiles::{Member, lay_out, sound};
    use super::{
        Block, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_DIMENSION_TEXTURE3D,
        D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, FormatApart, FormatCosts,
        Formed, Layers, Own, Span, Why, alone, alone_text, format_costs, format_text, in_part, keeps_own,
        kept_apart_by_format, pack_placed, room_for, room_taken, take_room, with_own_or_without,
    };
    use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAG_NONE;
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT, DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R11G11B10_FLOAT,
        DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
    };

    const P: usize = 64 << 10;

    fn page(n: usize) -> [usize; 2] {
        [7, n]
    }

    fn full(pages: &[usize]) -> Vec<Span> {
        pages.iter().map(|&n| (page(n), 0, P)).collect()
    }

    fn texture(format: DXGI_FORMAT, target: bool) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Format: format,
            Flags: if target {
                D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
            } else {
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
            },
            ..Default::default()
        }
    }

    fn formed<'a>(desc: D3D12_RESOURCE_DESC, spans: &'a [Span]) -> Formed<'a> {
        let bytes = spans.iter().map(|s| (s.2 - s.1) as u64).sum();
        Formed { desc, bytes, spans }
    }

    fn sharing(n: usize) -> Vec<Vec<bool>> {
        (0..n).map(|i| (0..n).map(|j| i != j).collect()).collect()
    }

    #[test]
    fn the_shoreline_pair_overlapping_in_part_is_kept_apart_in_tiles_and_placed() {
        // The RGBA32F texture over pages 1-4, the R11G11B10 target over
        // pages 3 and 4 whole: whole on every page they share, so the rule
        // by page lets them share; in part as textures.
        let storage = full(&[1, 2, 3, 4]);
        let target = full(&[3, 4]);
        assert!(!in_part(&storage, &target));
        let members = [
            formed(texture(DXGI_FORMAT_R32G32B32A32_FLOAT, false), &storage),
            formed(texture(DXGI_FORMAT_R11G11B10_FLOAT, true), &target),
        ];
        for tiled in [true, false] {
            let mut shares = sharing(2);
            // With no format kept on its own: the HDR rule alone.
            assert_eq!(kept_apart_by_format(&members, &[], tiled, &mut shares), FormatApart { shore: 1, hdr: 0, own: 0 }, "tiled {tiled}");
            assert!(!shares[0][1] && !shares[1][0]);
            if tiled {
                let input = [
                    Member { tiles: 4, align: 1, whole: false, pages: [1, 2, 3, 4].map(|n| Some(page(n))).to_vec() },
                    Member { tiles: 2, align: 1, whole: false, pages: [3, 4].map(|n| Some(page(n))).to_vec() },
                ];
                let laid = lay_out(&input, &shares);
                assert!(sound(&input, &shares, &laid));
                let (a, b) = (laid.maps[0].as_ref().unwrap(), laid.maps[1].as_ref().unwrap());
                assert!(b.iter().all(|t| !a.contains(t)), "{a:?} {b:?}");
                assert_eq!(laid.top, 6);
            } else {
                let p = P as u64;
                let blocks = [
                    Block { address: P, size: 4 * p, alignment: p, heap: 0 },
                    Block { address: 3 * P, size: 2 * p, alignment: p, heap: 0 },
                ];
                let (offsets, tops) = pack_placed(&blocks, &shares, 1);
                assert!(offsets[1] >= offsets[0] + 4 * p || offsets[1] + 2 * p <= offsets[0], "{offsets:?}");
                assert_eq!(tops[0].0, 6 * p);
            }
        }
        // Over the same bytes, all of them: they share as the title has them.
        let same = full(&[1, 2, 3, 4]);
        let whole = [members[0].clone_with(&storage), formed(texture(DXGI_FORMAT_R11G11B10_FLOAT, true), &same)];
        for tiled in [true, false] {
            let mut shares = sharing(2);
            assert_eq!(kept_apart_by_format(&whole, &[], tiled, &mut shares), FormatApart::default());
            assert!(shares[0][1]);
        }
    }

    impl Formed<'_> {
        fn clone_with<'b>(&self, spans: &'b [Span]) -> Formed<'b> {
            Formed { desc: self.desc, bytes: self.bytes, spans }
        }
    }

    #[test]
    fn in_tiles_hdr_textures_of_different_formats_overlapping_in_part_share_no_tile() {
        let big = full(&[1, 2, 3, 4]);
        let small = full(&[2]);
        let hdr16 = texture(DXGI_FORMAT_R16G16B16A16_FLOAT, true);
        let hdr32 = texture(DXGI_FORMAT_R32G32B32A32_FLOAT, false);
        let mut shares = sharing(2);
        let pair = [formed(hdr16, &big), formed(hdr32, &small)];
        assert_eq!(kept_apart_by_format(&pair, &[], true, &mut shares).hdr, 1);
        // Placed, only the shoreline's pair is.
        let mut shares = sharing(2);
        assert_eq!(kept_apart_by_format(&pair, &[], false, &mut shares), FormatApart::default());
        // The same format, a colour format, a texture only read or a 3D
        // one: left as the pages have them.
        let rgba8 = texture(DXGI_FORMAT_R8G8B8A8_UNORM, true);
        let read = D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_NONE, ..hdr32 };
        let volume = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..hdr32 };
        for other in [hdr16, rgba8, read, volume] {
            let mut shares = sharing(2);
            let pair = [formed(hdr16, &big), formed(other, &small)];
            assert_eq!(kept_apart_by_format(&pair, &[], true, &mut shares), FormatApart::default());
            assert!(shares[0][1]);
        }
    }

    #[test]
    fn a_member_of_a_format_kept_on_its_own_shares_with_none() {
        let own = Own::parse(Some("26"), Own::HALF);
        assert_eq!(own, Own { formats: vec![DXGI_FORMAT_R11G11B10_FLOAT.0], rejected: Vec::new(), by_default: false });
        // An R11G11B10 target over the same bytes as a colour target and a
        // buffer-like member on one of its pages: apart from both, even
        // overlapping whole; the two others still share.
        let a = full(&[1, 2]);
        let b = full(&[1, 2]);
        let c = full(&[2]);
        let members = [
            formed(texture(DXGI_FORMAT_R11G11B10_FLOAT, true), &a),
            formed(texture(DXGI_FORMAT_R8G8B8A8_UNORM, true), &b),
            formed(D3D12_RESOURCE_DESC::default(), &c),
        ];
        for tiled in [true, false] {
            let mut shares = sharing(3);
            assert_eq!(kept_apart_by_format(&members, &own.formats, tiled, &mut shares), FormatApart { shore: 0, hdr: 0, own: 2 });
            assert!(!shares[0][1] && !shares[0][2] && !shares[1][0] && !shares[2][0]);
            assert!(shares[1][2] && shares[2][1]);
        }
    }

    #[test]
    fn by_default_the_light_targets_of_half_a_size_share_with_none() {
        let own = Own::parse(None, Own::HALF);
        assert_eq!(own, Own { formats: vec![Own::HALF], rejected: Vec::new(), by_default: true });
        assert_eq!(Own::parse(Some("Half"), Own::READ), Own { by_default: false, ..own.clone() });
        let sized = |width, height, desc: D3D12_RESOURCE_DESC| D3D12_RESOURCE_DESC {
            Width: width,
            Height: height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            ..desc
        };
        let light = texture(DXGI_FORMAT_R11G11B10_FLOAT, true);
        let pages = full(&[1, 2]);
        let kept = |descs: &[D3D12_RESOURCE_DESC], formats: &[i32]| {
            let members: Vec<Formed> = descs.iter().map(|&d| formed(d, &pages)).collect();
            alone(&members, formats)
        };
        // At 1440p, DLSS Quality: the scene's light at 1712x960 and what is
        // traced at half of it, whether draws write it too or shaders alone.
        let scene = sized(1712, 960, light);
        let traced = sized(856, 480, light);
        let by_shaders = sized(856, 480, texture(DXGI_FORMAT_R11G11B10_FLOAT, false));
        assert_eq!(kept(&[scene, traced, by_shaders], &own.formats), [false, true, true]);
        // Another format, one shaders do not write, a chain, a side that is not
        // the half: as the title shares them.
        let others = [
            sized(856, 480, texture(DXGI_FORMAT_R16G16B16A16_FLOAT, true)),
            D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..traced },
            D3D12_RESOURCE_DESC { MipLevels: 5, ..traced },
            sized(856, 540, light),
        ];
        for other in others {
            assert_eq!(kept(&[scene, traced, other], &own.formats), [false, true, false], "{other:?}");
        }
        // An odd side halves down or up.
        for half in [sized(853, 480, light), sized(854, 480, light)] {
            assert_eq!(kept(&[sized(1707, 960, light), half], &own.formats), [false, true]);
        }
        // None of half a size: the whole format, as `26` asks.
        let odd = [sized(1712, 960, light), sized(640, 360, light), sized(856, 480, texture(DXGI_FORMAT_R8G8B8A8_UNORM, true))];
        assert_eq!(kept(&odd, &own.formats), [true, true, false]);
        assert_eq!(kept(&odd, &[26]), [true, true, false]);
        assert_eq!(kept(&[scene, traced], &[26]), [true, true]);
        assert_eq!(kept(&[scene, traced], &[]), [false, false]);
        // The layout: the traced one is apart from the scene's and from a colour
        // target on the same pages, which go on sharing.
        let colour = sized(1712, 960, texture(DXGI_FORMAT_R8G8B8A8_UNORM, true));
        let members = [scene, traced, colour].map(|d| formed(d, &pages));
        for tiled in [true, false] {
            let mut shares = sharing(3);
            assert_eq!(kept_apart_by_format(&members, &own.formats, tiled, &mut shares).own, 2);
            assert!(!shares[0][1] && !shares[1][2] && shares[0][2]);
        }
        assert_eq!(alone_text(&members, &alone(&members, &own.formats)), "1 of 856x480 f26");
        assert_eq!(alone_text(&members, &alone(&members, &[26])), "1 of 1712x960 f26, 1 of 856x480 f26");
    }

    #[test]
    fn the_kinds_read_before_they_are_written_go_by_the_light_traced_at_half_a_size() {
        let read = Own::parse(None, Own::READ);
        assert_eq!((read.formats.as_slice(), read.by_default), ([Own::READ].as_slice(), true));
        assert_eq!(Own::parse(Some("read, 2"), Own::HALF).formats, [Own::READ, 2]);
        let sized = |width, height, mips, desc: D3D12_RESOURCE_DESC| D3D12_RESOURCE_DESC {
            Width: width,
            Height: height,
            DepthOrArraySize: 1,
            MipLevels: mips,
            ..desc
        };
        let light = texture(DXGI_FORMAT_R11G11B10_FLOAT, true);
        let hdr = texture(DXGI_FORMAT_R16G16B16A16_FLOAT, false);
        let two = texture(DXGI_FORMAT_R8G8_UNORM, true);
        let pages = full(&[1]);
        let kept = |descs: &[D3D12_RESOURCE_DESC], own: i32| {
            let members: Vec<Formed> = descs.iter().map(|&d| formed(d, &pages)).collect();
            alone(&members, &[own])
        };
        let of = [
            sized(1712, 960, 1, light),
            sized(856, 480, 1, light),
            sized(856, 480, 4, hdr),
            sized(1712, 960, 1, two),
            // Another number of mips, another size, two channels no draw writes.
            sized(856, 480, 1, hdr),
            sized(428, 240, 4, hdr),
            sized(1712, 960, 1, texture(DXGI_FORMAT_R8G8_UNORM, false)),
            sized(856, 480, 1, two),
        ];
        assert_eq!(kept(&of, Own::READ), [false, true, true, true, false, false, false, false]);
        assert_eq!(kept(&of, Own::HALF), [false, true, false, false, false, false, false, false]);
        // The chain on 8 where the half is not.
        let odd = [sized(1706, 960, 1, light), sized(853, 480, 1, light), sized(856, 480, 4, hdr), sized(1706, 960, 1, two)];
        assert_eq!(kept(&odd, Own::READ), [false, true, true, true]);
        // And on 16 where that is not the size on 8: both are there at 1712x960.
        let both = [of[0], of[1], of[2], sized(864, 480, 4, hdr), sized(872, 480, 4, hdr)];
        assert_eq!(kept(&both, Own::READ), [false, true, true, true, false]);
        // No light of half a size: the whole format, and nothing to go by for the others.
        assert_eq!(kept(&of[2..4], Own::READ), [false, false]);
        for format in [DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R8G8_UNORM] {
            assert!(Own::may_name(&[Own::READ], format));
        }
        assert!(!Own::may_name(&[Own::HALF], DXGI_FORMAT_R8G8_UNORM));
    }

    #[test]
    fn an_empty_list_keeps_no_format_on_its_own() {
        let none = Own::parse(Some(""), Own::HALF);
        assert_eq!(none, Own { formats: Vec::new(), rejected: Vec::new(), by_default: false });
        for off in ["0", " none ", "OFF"] {
            assert_eq!(none, Own::parse(Some(off), Own::HALF), "{off}");
        }
        assert_eq!(Own::parse(Some(" 26, 10 2 26"), Own::HALF).formats, vec![26, 10, 2]);
        // Words that are no format above 0 are left out and kept to be said.
        let typo = Own::parse(Some("0, -3 R11 26;"), Own::HALF);
        assert_eq!(typo.formats, Vec::<i32>::new());
        assert_eq!(typo.rejected, ["0", "-3", "R11", "26;"]);
        let some = Own::parse(Some("x 26"), Own::HALF);
        assert_eq!((some.formats, some.rejected), (vec![26], vec!["x".to_owned()]));
        let a = full(&[1, 2]);
        let b = full(&[1, 2]);
        let members = [formed(texture(DXGI_FORMAT_R11G11B10_FLOAT, true), &a), formed(texture(DXGI_FORMAT_R8G8B8A8_UNORM, true), &b)];
        let mut shares = sharing(2);
        assert_eq!(kept_apart_by_format(&members, &none.formats, true, &mut shares), FormatApart::default());
        assert!(shares[0][1] && shares[1][0]);
    }

    #[test]
    fn with_no_heap_or_no_room_the_list_is_dropped_and_the_layout_made_again() {
        // A heap only without formats on their own.
        fn attempt(tried: &mut Vec<Vec<i32>>) -> impl FnMut(&[i32]) -> Result<usize, Why> + '_ {
            move |formats: &[i32]| {
                tried.push(formats.to_vec());
                if formats.is_empty() { Ok(7) } else { Err(Why::NoHeap) }
            }
        }
        let r11 = Own::parse(Some("26"), Own::HALF);
        let mut tried = Vec::new();
        assert!(matches!(with_own_or_without(&r11, true, attempt(&mut tried)), Ok(7)));
        assert_eq!(tried, vec![vec![26], vec![]]);
        // No member of those formats: not again.
        let mut tried = Vec::new();
        assert!(matches!(with_own_or_without(&r11, false, attempt(&mut tried)), Err(Why::NoHeap)));
        assert_eq!(tried.len(), 1);
        // No list: made once, as asked.
        let mut tried = Vec::new();
        assert!(matches!(with_own_or_without(&Own::parse(Some(""), Own::HALF), true, attempt(&mut tried)), Ok(7)));
        assert_eq!(tried, vec![Vec::<i32>::new()]);
        // A layout put off (busy) is not made again here.
        let mut calls = 0;
        let busy = with_own_or_without(&r11, true, |_| -> Result<(), Why> {
            calls += 1;
            Err(Why::Busy)
        });
        assert!(matches!(busy, Err(Why::Busy)));
        assert_eq!(calls, 1);
        // No room on the card: made again as with no heap.
        let mut tried = Vec::new();
        let no_room = with_own_or_without(&r11, true, |formats: &[i32]| -> Result<usize, Why> {
            tried.push(formats.to_vec());
            if formats.is_empty() { Ok(3) } else { Err(Why::NoRoom) }
        });
        assert!(matches!(no_room, Ok(3)));
        assert_eq!(tried, vec![vec![26], vec![]]);
    }

    /// 8 GiB of budget, 6 GiB used: target 7.5 GiB, reserve 512 MiB, so
    /// 1 GiB of room.
    fn eight_gib_six_used() -> crate::cardmem::Figures {
        crate::cardmem::Figures { budget: 8 << 30, unplanned: 8 << 30, system: 8 << 30, margin: 0, used: 6 << 30 }
    }

    #[test]
    fn the_room_is_the_target_less_the_use_and_the_reserve() {
        let f = eight_gib_six_used();
        let room = f.target() - f.used - f.reserve();
        assert_eq!(room, 1 << 30);
        assert!(room_for(Some(&f), room));
        assert!(!room_for(Some(&f), room + 1));
        assert!(room_for(Some(&f), 0));
        assert!(!room_for(None, 0));
        // Used past the target: no room, not an underflow.
        let full = crate::cardmem::Figures { used: 8 << 30, ..f };
        assert!(!room_for(Some(&full), 1));
    }

    #[test]
    fn the_default_list_is_kept_only_where_what_it_costs_fits() {
        let f = eight_gib_six_used();
        let room = 1i64 << 30;
        // Costing nothing (or less): kept, figures or not.
        assert!(keeps_own(Some(&f), 0, 0, 0));
        assert!(keeps_own(Some(&f), -(64 << 20), 0, 0));
        assert!(keeps_own(None, 0, 0, 0));
        // What it costs against the room, not the whole heap.
        assert!(keeps_own(Some(&f), room, 0, 0));
        assert!(!keeps_own(Some(&f), room + 1, 0, 0));
        // The replaced layouts' heaps go: room for them.
        assert!(keeps_own(Some(&f), room + (256 << 20), 256 << 20, 0));
        assert!(!keeps_own(Some(&f), room + (256 << 20) + 1, 256 << 20, 0));
        // What was let through earlier in the frame counts.
        assert!(keeps_own(Some(&f), 512 << 20, 0, 512 << 20));
        assert!(!keeps_own(Some(&f), (512 << 20) + 1, 0, 512 << 20));
        // No figures and a cost: refused.
        assert!(!keeps_own(None, 1, 0, 0));
        assert!(!keeps_own(None, 1, 1 << 40, 0));
    }

    #[test]
    fn what_was_let_through_counts_for_its_frame_only() {
        take_room(41, 100);
        take_room(41, 20);
        assert_eq!(room_taken(41), 120);
        assert_eq!(room_taken(42), 0);
        take_room(42, 5);
        assert_eq!((room_taken(41), room_taken(42)), (0, 5));
    }

    #[test]
    fn the_line_names_the_list_the_layout_was_made_with() {
        let apart = FormatApart { shore: 3, hdr: 1, own: 2 };
        let costs = FormatCosts { shore: 1 << 20, hdr: -(1 << 19), own: 3 << 20 };
        let line = format_text(apart, &[26], Some(costs));
        assert!(line.contains("3 shoreline pairs (1.0 MiB)"), "{line}");
        assert!(line.contains("1 other pairs of HDR textures overlapping in part (-0.5 MiB)"), "{line}");
        assert!(line.contains("2 pairs with a member kept on its own (LEONIDA_ALIAS_OWN [26]) (3.0 MiB)"), "{line}");
        assert!(line.ends_with(", 3.5 MiB of heap in all"), "{line}");
        let line = format_text(FormatApart::default(), &[], None);
        assert!(line.contains("(LEONIDA_ALIAS_OWN [])") && !line.contains("MiB"), "{line}");
        assert!(format_text(apart, &[26, 10], None).contains("(LEONIDA_ALIAS_OWN [26, 10])"));
        assert!(format_text(apart, &[Own::HALF, 10], None).contains("(LEONIDA_ALIAS_OWN [half, 10])"));
    }

    #[test]
    fn each_rule_costs_the_layout_after_it_less_the_layout_before_it() {
        // Heap bytes by how many pairs still share: fewer sharing, more heap.
        let shares = |n: usize| vec![vec![true; n], vec![false; 4 - n]];
        let heap = |s: &[Vec<bool>]| 100 - 10 * s[0].len() as i64;
        let layers = Layers { before: Some(shares(4)), after_shore: Some(shares(3)), after_hdr: Some(shares(1)) };
        // Full: nothing shares (100).
        let (costs, own) = format_costs(100, heap, &layers);
        assert_eq!(costs, Some(FormatCosts { shore: 10, hdr: 20, own: 10 }));
        assert_eq!(own, Some(10));
        // Only the layer after the HDR rule (the room check): the list alone.
        let room_only = Layers { after_hdr: Some(shares(2)), ..Layers::default() };
        assert_eq!(format_costs(100, heap, &room_only), (None, Some(20)));
        assert_eq!(format_costs(100, heap, &Layers::default()), (None, None));
    }

    #[test]
    fn members_in_either_order_are_kept_apart_alike() {
        // As the pool gives them: by address, the smaller one first.
        let storage = full(&[1, 2, 3, 4]);
        let target = full(&[1, 2]);
        let r11 = texture(DXGI_FORMAT_R11G11B10_FLOAT, true);
        let r32 = texture(DXGI_FORMAT_R32G32B32A32_FLOAT, false);
        for tiled in [true, false] {
            let mut shares = sharing(2);
            let members = [formed(r11, &target), formed(r32, &storage)];
            assert_eq!(kept_apart_by_format(&members, &[], tiled, &mut shares).shore, 1, "tiled {tiled}");
            let mut shares = sharing(2);
            let members = [formed(r32, &storage), formed(r11, &target)];
            assert_eq!(kept_apart_by_format(&members, &[], tiled, &mut shares).shore, 1, "tiled {tiled}");
        }
        // The R11G11B10 on its own whichever comes first; with the
        // shoreline's partner, the shoreline's rule comes first.
        let rgba8 = texture(DXGI_FORMAT_R8G8B8A8_UNORM, true);
        for members in [[formed(r11, &target), formed(rgba8, &storage)], [formed(rgba8, &storage), formed(r11, &target)]] {
            let mut shares = sharing(2);
            assert_eq!(kept_apart_by_format(&members, &[26], true, &mut shares), FormatApart { shore: 0, hdr: 0, own: 1 });
        }
        let mut shares = sharing(2);
        let members = [formed(r11, &target), formed(r32, &storage)];
        assert_eq!(kept_apart_by_format(&members, &[26], true, &mut shares), FormatApart { shore: 1, hdr: 0, own: 0 });
        // A pair the pages do not have share is left alone and not counted.
        let mut shares = vec![vec![false; 2]; 2];
        let members = [formed(r11, &target), formed(r32, &storage)];
        assert_eq!(kept_apart_by_format(&members, &[26], true, &mut shares), FormatApart::default());
        assert_eq!(kept_apart_by_format(&members, &[], false, &mut shares), FormatApart::default());
    }

    #[test]
    fn hdr_textures_of_one_size_on_different_pages_are_kept_apart_in_tiles() {
        // Same title bytes each, none in common: in part as textures.
        let a = full(&[1, 2]);
        let b = full(&[3, 4]);
        let hdr16 = texture(DXGI_FORMAT_R16G16B16A16_FLOAT, true);
        let hdr32 = texture(DXGI_FORMAT_R32G32B32A32_FLOAT, false);
        let mut shares = sharing(2);
        assert_eq!(kept_apart_by_format(&[formed(hdr16, &a), formed(hdr32, &b)], &[], true, &mut shares).hdr, 1);
        // One size, the same bytes, all of them: they share.
        let c = full(&[1, 2]);
        let mut shares = sharing(2);
        assert_eq!(kept_apart_by_format(&[formed(hdr16, &a), formed(hdr32, &c)], &[], true, &mut shares).hdr, 0);
        // Placed, the shoreline's pair of one size on different pages too.
        let r11 = texture(DXGI_FORMAT_R11G11B10_FLOAT, true);
        let mut shares = sharing(2);
        assert_eq!(kept_apart_by_format(&[formed(hdr32, &a), formed(r11, &b)], &[], false, &mut shares).shore, 1);
    }

    #[test]
    fn the_shoreline_pair_is_found_by_its_flags_present_in_2d() {
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS, D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE,
        };
        let storage = full(&[1, 2, 3, 4]);
        let target = full(&[3, 4]);
        let r32 = texture(DXGI_FORMAT_R32G32B32A32_FLOAT, false);
        let r11 = texture(DXGI_FORMAT_R11G11B10_FLOAT, true);
        let apart = |a: D3D12_RESOURCE_DESC, b: D3D12_RESOURCE_DESC| {
            let mut shares = sharing(2);
            kept_apart_by_format(&[formed(a, &storage), formed(b, &target)], &[], false, &mut shares).shore == 1
        };
        assert!(apart(r32, r11));
        // Other flags beside them: still the pair.
        let more = D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS;
        assert!(apart(D3D12_RESOURCE_DESC { Flags: r32.Flags | more, ..r32 }, D3D12_RESOURCE_DESC { Flags: r11.Flags | more, ..r11 }));
        // The storage a target too: it holds the unordered view all the same.
        assert!(apart(texture(DXGI_FORMAT_R32G32B32A32_FLOAT, true), r11));
        // Without the storage's view, the target's target or view, in 3D, or
        // of another format: not the pair.
        let no_view = D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE, ..r32 };
        assert!(!apart(no_view, r11));
        assert!(!apart(r32, texture(DXGI_FORMAT_R11G11B10_FLOAT, false)));
        assert!(!apart(r32, D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..r11 }));
        assert!(!apart(D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..r32 }, r11));
        assert!(!apart(r32, D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..r11 }));
        assert!(!apart(texture(DXGI_FORMAT_R16G16B16A16_FLOAT, false), r11));
    }
}
