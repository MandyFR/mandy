//! The hooks we place in the title's own code, by build: where each
//! function is, what its first instructions are (the signature a detour
//! checks before it writes, and what it moves), and what the function
//! means to us. Offsets are for one exact executable. The title's code is
//! named by its length and hash ([`Code`]): none of its bytes are here.

use leonida_core::title_code::Code;

/// A title function to detour.
#[derive(Debug, Clone, Copy)]
pub struct Function {
    /// Its offset in the image.
    pub rva: usize,
    /// Its first whole instructions, five bytes or more: what the detour's
    /// jump displaces. None is a relative branch or a branch's target.
    pub entry: Code,
    /// Offsets in `entry` of the 32-bit displacements of RIP-relative
    /// operands.
    pub rip_relative: &'static [usize],
}

impl Function {
    /// Whether the code at its place in the image mapped at `base` is the one expected.
    ///
    /// # Safety
    /// The image is mapped at `base` and the function lies inside it.
    pub unsafe fn stands(&self, base: usize) -> bool {
        // SAFETY: this function's contract.
        unsafe { self.entry.read(base + self.rva) }.is_some()
    }
}

/// Streamed buffers on the card as pieces of the layer's buffers
/// (`leonida_gpu` `pieces`, `apps/leonida` `pieces.rs`): the title functions
/// that give a buffer object its GPU address or read one, replaced whole
/// (each with its first instructions, compared before the replacement's
/// jump is written over them), the loads of +0x18 as a GPU address
/// rewritten to read +0x38, and the title functions, globals and offsets the
/// replacements use.
#[derive(Debug, Clone, Copy)]
pub struct Pieces {
    /// `gbuf_create_resource(buf, init) -> byte`: the buffer's memory (its
    /// own allocation when `init` is null or its +0x10 is 0, with `init`'s
    /// +0 source of +8 bytes copied in), a resource object at its GPU
    /// address for a buffer that wants one, +0x18 the memory, +0x38 the GPU
    /// address or, for bind & 4, a constant-view record made from it.
    pub create: Function,
    /// `tex_lock(lock) -> byte`: points the lock at a texture's or a
    /// buffer's memory (`rage_tex_lock`: +0 the pointer, +8 and +0xC the
    /// pitches, +0x10 the resource to unmap, +0x18 the size, +0x30 the
    /// resource, +0x38 the subresource).
    pub lock: Function,
    /// `gctx_set_root_srv(context, address, size) -> size` and
    /// `cctx_set_root_srv`: store a root shader resource view's address and
    /// size in the recording context.
    pub graphics_root_view: Function,
    pub compute_root_view: Function,
    /// `xmem_bvh_title_geometry_from_drawable_q(out, geometry, opaque,
    /// own_format)`: a 48-byte ray-tracing geometry from a drawable's.
    pub bvh_geometry: Function,
    /// `gbuf_uav_alias_slot_create_q(slot, key, source) -> byte`: an
    /// unordered-access buffer over the compute graph's constants.
    pub uav_alias: Function,
    /// The thirteen `mov rdx, [reg+18h]` that load a buffer's memory as the
    /// address given to a root view setter.
    pub loads: &'static [Load],
    pub calls: PiecesCalls,
    pub globals: PiecesGlobals,
    /// In the graphics context: the root view's address and size, the
    /// dirty byte (bit 0x10), the transient page whose reference the setter
    /// lets go. In the compute context: the address, the size, the dirty
    /// byte.
    pub graphics_address_at: usize,
    pub graphics_size_at: usize,
    pub graphics_dirty_at: usize,
    pub graphics_page_at: usize,
    pub compute_address_at: usize,
    pub compute_size_at: usize,
    pub compute_dirty_at: usize,
}

/// An instruction or a few in title code rewritten in place: the code there
/// (`old`), the bytes written over it (`to`, from its byte `at` on) and what
/// it then is (`new`, the same length).
#[derive(Debug, Clone, Copy)]
pub struct Load {
    pub rva: usize,
    pub old: Code,
    pub at: usize,
    pub to: &'static [u8],
    pub new: Code,
}

/// The title's table of its global illumination's quality levels, Low to Ultra, a row each
/// (`apps/leonida` `gi_levels.rs`). Read at every frame reset.
#[derive(Debug, Clone, Copy)]
pub struct GiLevels {
    /// Where the first row is.
    pub table: usize,
}

impl GiLevels {
    /// A row's bytes, and the table's.
    pub const ROW: usize = 0x100;
    pub const SIZE: usize = Self::ROW * 4;
    /// The rows of these levels; Ultra's is the last.
    pub const MEDIUM: usize = 1;
    pub const ULTRA: usize = 3;
    /// In a row, three switches of a dword each: reflections on half the grid, for each of the
    /// title's kinds of reflecting surface.
    pub const HALF_GRID: usize = 0x20;
    /// In a row, three ranges of four floats, the first two of them the ends. The title takes the
    /// reciprocal of their distance.
    pub const RANGES: [usize; 3] = [0x80, 0x90, 0xA0];
}

/// The two lists of tiles the title keeps for its reflections, for each of its kinds of reflecting
/// surface: one by texels of the half grid, one by pixels (`apps/leonida` `gi_levels.rs`).
#[derive(Debug, Clone, Copy)]
pub struct ReflectionLists {
    /// The frame reset's callback `(reset)` that makes the reflections' textures and buffers for
    /// the quality level, each from the object its slot holds. On the full grid (Ultra) one list
    /// does, and the second list's slots get the first's buffer and view.
    pub setup: Function,
    /// The places of the first list's slots and the second's: the buffers, then their views. A
    /// pointer for each kind.
    pub slots: [(usize, usize); 2],
}

impl ReflectionLists {
    /// The kinds of reflecting surface.
    pub const KINDS: usize = 3;
}

/// Where the title asks itself whether it traces rays, for what is of no use where they find nothing (`apps/leonida`
/// `no_rays.rs`). It has a way of its own for "no" at each of them: it takes it while there is nothing to trace, in its
/// menus and as a world loads.
#[derive(Debug, Clone, Copy)]
pub struct NoRays {
    /// The question: `(scene)`, whether that scene has a structure to trace in `al`.
    pub asked: Function,
    /// Its calls that get "no", five bytes each, by what is saved there.
    pub calls: &'static [(&'static str, &'static [usize])],
    /// The branches that go around a dispatch for every material the title has: the way they take where it has none.
    pub around: &'static [Load],
}

/// The light that bounces in the world, which the title keeps in grids of probes around the camera, one
/// around the other (`apps/leonida` `world_light.rs`).
#[derive(Debug, Clone, Copy)]
pub struct WorldLight {
    /// Makes the grids' textures and buffers for a quality level of the global illumination
    /// `(level)`: once at the renderer's start and again at every frame reset, each from the object
    /// its slot holds, and empty. No size of the picture is among what it reads.
    pub make: Function,
    /// In it, the three reads of the level's row ([`GiLevels::table`], [`WorldLight::ROW_READS`]):
    /// `mov edx, [rax+..]; mov cl, [rax+..]; mov eax, [rax+..]`. Compared, not changed.
    pub reads: Function,
    /// How many entries are in a list the title makes once, at its start: one buffer is as long.
    pub listed: usize,
    /// How many grids there are. Read while they are made, and only then set to the level's: a
    /// change of their number sizes them by the one before.
    pub grids: usize,
    /// The first and the last of the slots it fills (a pointer each, 0 where nothing is).
    pub slots: [usize; 2],
}

impl WorldLight {
    /// What it reads of a level's row: the texels of a probe, whether there is a volume (a byte)
    /// and the number of grids.
    pub const ROW_READS: [usize; 3] = [0xF0, 0xF4, 0xF8];
}

/// The modifier of the picture a script sets, and the request to the automatic exposure that comes with it
/// (`apps/leonida` `phone_exposure.rs`).
#[derive(Debug, Clone, Copy)]
pub struct PhoneExposure {
    /// Sets the modifier with this name's hash `(hash)`, and clears it `()`: the entry a detour moves of
    /// each, then the whole of it, whose last instruction is a jump to the request.
    pub set: Function,
    pub set_code: Function,
    pub clear: Function,
    pub clear_code: Function,
    /// Stores its argument in the counter.
    pub request: Function,
    /// Where the exposure reads the counter, and where it takes one from it. Compared, not changed.
    pub reads: Function,
    pub counts_down: Function,
    /// For how many frames yet the exposure takes its target at once (a dword).
    pub counter: usize,
    /// The modifier a script has set, by its place among the title's (an `i32`, -1 for none).
    pub modifier: usize,
}

impl PhoneExposure {
    /// The hash of the phone's modifier, `spotmeter_phone`.
    pub const PHONE: u32 = 0x89FC_4A95;
    /// What both functions ask for.
    pub const REQUEST: u32 = 3;

    /// All the code relied on, the two entries within.
    pub fn code(&self) -> [Function; 5] {
        [self.set_code, self.clear_code, self.request, self.reads, self.counts_down]
    }
}

/// The object the title's state machine calls [`Hooks::ingame_tick`] with: the state it is in and the one it goes to,
/// an `i16` each. The machine compares the two after every call, and a call that ends the session has written the second.
pub struct GameState;

impl GameState {
    pub const NOW: usize = 0x10;
    pub const NEXT: usize = 0x12;
}

/// The far corners of the view from which the title finds the area it keeps objects in full detail in
/// (`apps/leonida` `near_detail.rs`).
#[derive(Debug, Clone, Copy)]
pub struct ViewCorners {
    /// `(view, x, y, near, far)`: where a point of the screen, in pixels, lies in the world on the view's near
    /// and far planes, a point of four `f32` each. The whole function, a leaf; compared, not changed.
    pub corner: Function,
    /// The calls for that area: four of a view with a lens, then four of one without.
    pub calls: [CallSite; 8],
}

impl ViewCorners {
    /// In a view, three matrices of 16 `f32`, for points written as rows: the world as the camera sees it, the lens,
    /// and the picture's place in pixels.
    pub const CAMERA: usize = 0x40;
    pub const LENS: usize = 0x80;
    pub const SCREEN: usize = 0x200;
}

/// Title functions the pieces' replacements call, by offset in the image.
#[derive(Debug, Clone, Copy)]
pub struct PiecesCalls {
    /// `xmem_alloc_gpu_memory(gpu_kind, cpu_kind, size, align) -> memory`.
    pub alloc_gpu_memory: usize,
    /// `xmem_free_gpu_memory(cpu_kind, memory)`.
    pub free_gpu_memory: usize,
    /// `gbuf_wants_d3d_resource(buf) -> byte`.
    pub wants_d3d_resource: usize,
    /// `rdev_check_hresult_fatal_q(hr)`.
    pub check_hresult: usize,
    /// `desc_view_pool_alloc_thunk(out)`: a slot of the view pool, its
    /// record's address at `out+0` (56 bytes of room).
    pub view_pool_alloc: usize,
    /// `gctx_transient_page_release_ref(context, page) -> byte`.
    pub transient_page_release: usize,
    /// `tex_get_plane_layout_cached(out, desc, bind, swizzle, plane)`: a
    /// plane's layout (0x6C8 bytes): +0x10 an array slice's bytes; per mip
    /// from +0x38, 0x70 apart: +0 the size, +8 the offset, +0x10 the dword
    /// the lock takes at +0xC, +0x1C the one it takes at +8 (the pitches).
    pub plane_layout: usize,
    /// `d3dx_format_bits_per_element_q(format) -> bits`.
    pub bits_per_element: usize,
    /// `gbuf_new_rw(count, stride, cpu_kind, init, bind, gpu_kind, format,
    /// format2, owner) -> buffer`.
    pub new_rw: usize,
    /// `gbuf_uav_alias_slot_make_views_q(views, buffer)`; the views' release
    /// `sub_141190230(views)`; `gbuf_release_q(buffer)`.
    pub alias_make_views: usize,
    pub alias_views_release: usize,
    pub buffer_release: usize,
}

/// Title globals the pieces' replacements read, by offset in the image.
#[derive(Debug, Clone, Copy)]
pub struct PiecesGlobals {
    /// `g_rdev_device` (its method +0x428 makes a resource at an address)
    /// and `g_rdev_device_main` (byte +0x18: its method +0x88 writes a
    /// constant-view record; else the record is written inline).
    pub device: usize,
    pub device_main: usize,
    /// The resource interface's identifier the creation passes, and the
    /// qword of the buffer description's format, sample count, quality and
    /// layout (`qword_14615C080`).
    pub resource_iid: usize,
    pub buffer_desc: usize,
    /// The pager's windows: A's base, their size, B's base.
    pub window_a: usize,
    pub window_size: usize,
    pub window_b: usize,
    /// The vtables a buffer object has at its creation when placed in a
    /// streamed resource (`gbuf_place_from_resource`) and when a vertex
    /// buffer (`gbuf_vertex_buffer_create`, a vertex copy's in the arena).
    pub placed_vtable: usize,
    pub vertex_vtable: usize,
}

/// The streaming pager's statements about its physical chunks, the bytes
/// the GPU reads of a streamed resource.
#[derive(Debug, Clone, Copy)]
pub struct StreamedChunks {
    /// `xmem_pager_writeback_ranges_if_unaliased_q(map)`: every store's
    /// place function ends with it, on the resource's map, once the
    /// resource is built. It walks the map's physical chunks and on the
    /// console writes their cache lines back only when the pager's two
    /// windows are one: the title's own point at which those chunks are
    /// final. The map: byte +0 the virtual chunks' count, +1 the physical
    /// chunks', chunks of 24 bytes `{source, destination, size}` from +16,
    /// the physical ones after the virtual ones; a destination is an
    /// address in window A.
    pub place: Function,
    /// `xmem_stream_free_single_chunk_q(address, size, is_physical)`:
    /// gives one chunk's range back to the pager (its address space is
    /// free at once, for the next hand-out).
    pub release: Function,
    /// `xmem_resource_map_release_q(manager, map)`: releases a resource's
    /// chunks, the last first. Chunks under 0x801 bytes go back to the tiny
    /// slab one by one (`release` sees only a slab block that empties),
    /// and a map with a page count at +2 goes back whole
    /// (`xmem_stream_free_resource_map`), neither through `release`.
    pub release_map: Function,
    /// Offsets in the image of the title's globals: window A's base (the
    /// CPU's), the windows' size, window B's base (the GPU's).
    pub window_a: usize,
    pub window_size: usize,
    pub window_b: usize,
    /// The three functions that write the vertices of a vertex-buffer
    /// editor copy, each `fn(owner, ...)` of at most four integer
    /// arguments: `gbuf_vertex_copy_fill_q`,
    /// `gbuf_vertex_copy_fill_from_editor_q`, `gbuf_vertex_copy_fill_b_q`.
    /// The copy's memory is an allocation in the pager's windows that its
    /// vertex buffer uses in place (made before any vertex is written); the
    /// bytes are final when the function returns, with the copy at
    /// owner +32 and its memory at copy +24.
    pub vertex_copy_fills: [Function; 3],
}

/// The write-combined heap's write windows: where a buffer there is
/// written by the CPU and where it stops being written (`leonida_gpu`
/// `wcheap`). `tex_lock` and `gbuf_create_resource`, whose events it hears
/// too, are replaced whole with them inside ([`Pieces`]). The lock (`rage_tex_lock`, 64 bytes): +0 the pointer, +0x18
/// the size (four bytes), +0x30 the resource, +0x3C the mode (a byte: 1
/// read, 2 write, 3 read-write, 4 discard, 5 no-overwrite). The buffer
/// (`rage_gpu_buffer`): +8 the count (four bytes), +0xC the stride (low 12
/// bits of two bytes), +0x10 mem_flags (two bytes: cpu_kind in bits 0-1,
/// bit 2 memory it owns, & 0x1F80 is 0x980 for a texture), +0x18 the
/// memory.
#[derive(Debug, Clone, Copy)]
pub struct WcHeapWrites {
    /// `gbuf_ring_lock_write(ring, lock) -> bool`: sets the lock's resource
    /// to the ring's member for this frame and mode 2, then jumps to
    /// `tex_lock`. Detoured in diagnostics builds only, for the watched
    /// rings below.
    pub ring_lock: Function,
    /// `tex_unlock(lock)`: the end of every write window; called even when
    /// the lock failed (the caller zeroed the lock).
    pub unlock: Function,
    /// `gbuf_release_parts(parts)`: gives a buffer's memory back (+0x18,
    /// the memory if the buffer owns it, else 0; +0x10 cpu_kind, a byte).
    pub release: Function,
    /// `gbuf_ring_fill(ring, flags, factory) -> bool` (a byte): makes the
    /// ring's two or three members through `factory->make`, synchronously
    /// on the calling thread; every buffer ring makes its members here,
    /// whatever their bind: ring members are told apart by it.
    pub ring_fill: Function,
    /// The functions that make rings whose members are the GPU's from their
    /// creation (each at most three arguments): the ring members with a
    /// GPU-write bind made while one runs on its thread are taken; a write
    /// lock's close sends the whole member up, and shader writes stay on the
    /// card. Each makes its rings through `gbuf_ring_create` and so
    /// `gbuf_ring_fill`, synchronously on its thread:
    /// - `sub_145D158A0(sim)`, the shallow-water simulation's two rings
    ///   (`gbuf_ring_create_rw_q`, two members, bind 0x88): no CPU code
    ///   writes or locks them after their creation; shaders write them and
    ///   read them;
    /// - `gbuf_rtobj_create_instance_rings_q(object)`, the ray-tracing
    ///   scene object's instance rings (+104[i], `gbuf_ring_create_rw_q`):
    ///   the CPU writes whole instance descriptions under the ring lock in
    ///   `rt_MakeBvhRecord_Prebuild`, then in the same `rt_scene_fill` the
    ///   top-level build reads them and `instance_rotation_fixup` rewrites
    ///   them in place, which the frame's resolve programs read; no CPU code
    ///   reads them. It also makes each object's u16 index rings (+120[i],
    ///   bind 8), which are not taken;
    /// - `gbuf_ring_create_rw_uav3_q(ring, count, stride)`, one ring of three
    ///   members, bind 0x88, per call; its only callers make ring
    ///   14AB1A5A8+0x10 (`sub_1415E2A60`, 128 records of 1472 B) and the
    ///   per-view record writer's ring (`sub_14577D1E0`, writer+40, 6976
    ///   records of 164 B). The CPU writes each between a lock and its
    ///   unlock in one render-update run (nodes 44 and 103) or one run of
    ///   graph b (nodes 228 and 235), before the frame that dispatches the
    ///   programs reading it is recorded; programs rewrite +180 of each
    ///   record (`BuildProjDecalTrailProjectionBoxInstances`) or whole
    ///   records below the count (`FarScatter`); no CPU code reads them.
    pub taken_rings: [Function; 4],
    /// The functions that make rings whose members are buffer objects of
    /// the CPU-written class despite a
    /// copy-destination bind (each at most three arguments): the ring
    /// members made while one runs on its thread are in the class, so the
    /// whole member goes up at each close of a write lock on it and nothing
    /// asks the write watch for it. Each makes its ring through
    /// `gbuf_ring_create` and so `gbuf_ring_fill`, synchronously on its
    /// thread:
    /// - `gbuf_rec64_ring_create()`, the rec64 ring (`g_gbuf_rec64_ring`,
    ///   two members of 24,000 x 64 B, bind 0x108, so a resource and a
    ///   state-track slot) and nothing else that reaches
    ///   `gbuf_create_resource`; one caller. The CPU writes a member whole
    ///   from its shadow between `gbuf_ring_lock_write` and `tex_unlock` in
    ///   `gbuf_rec64_ring_upload_shadow`; the ring's other users bind the
    ///   current member's SRV, transition it to the SRV state, or release
    ///   it: no copy or unordered view reaches a member.
    pub object_rings: [Function; 1],
    /// `gbuf_release(buf)`: what a buffer object's destructor calls while
    /// its memory or resource is set; passes `gbuf_release_parts` the
    /// memory only when the buffer allocated it (mem_flags bit 2), so a
    /// buffer on borrowed memory is named here only.
    pub buffer_release: Function,
    /// The rings and the thread state of the open-lock diagnostic.
    pub watched_rings: WatchedRings,
}

/// The two rings whose write lock stays open while the render side
/// records and submits, and what the ring functions read of the calling
/// thread to choose a member (`gbuf_ring_lock_write`, `gbuf_ring_current_index`).
#[derive(Debug, Clone, Copy)]
pub struct WatchedRings {
    /// Offsets in the image of the globals that hold them
    /// (`rage_gpu_buffer_ring *`: members +0, flags +0x18, counter +0x20).
    pub rings: &'static [usize],
    /// The thread's flags byte in the title's static TLS block, and the
    /// bits tested: set, the snapshot count is used, else the live one.
    pub thread_flags: usize,
    pub thread_mask: u8,
    /// Offsets of the live game tick count (a dword) and of the pointer to
    /// the snapshot count.
    pub live_counter: usize,
    pub snapshot_counter: usize,
}

/// The title's viewport records (`g_frame_viewports_q`), from which its
/// post-processing pass takes the planes and the field of view it gives
/// its upscaler: the camera of the frame being drawn, for frame generation
/// (`leonida_gpu::dlssfg`).
#[derive(Debug, Clone, Copy)]
pub struct Viewports {
    /// Offset in the image of the records, and the size of one.
    pub table: usize,
    pub record: usize,
    /// Offsets in the image of the two indices of the record in use (two
    /// dwords): the first for a thread whose flags have none of
    /// `thread_mask`, the second for the others (the threads that draw).
    pub index: [usize; 2],
    /// The thread's flags in the title's static TLS block.
    pub thread_flags: usize,
    pub thread_mask: u32,
    /// In a record: the camera matrix (sixteen floats: the rows right, up,
    /// back and position in the world), and the near and far distance, the
    /// vertical field of view in degrees and the aspect (four floats).
    pub camera: usize,
    pub perspective: usize,
}

/// The title's two stores of render-target memory sized for the console
/// it sees, each fixed at start and never grown, each ending the title at
/// a break when a set of targets does not fit. Offsets in the image.
#[derive(Debug, Clone, Copy)]
pub struct Capacities {
    /// The write-combined heap's size (memtype 2) in the two rows of
    /// `g_mem_memtype_size_table`, Series S then Series X: the u64 and its
    /// value. `xmem_init_memtype_heaps` commits that much once and gives
    /// it to the heap's allocator (`xmem_extheap_ctor`), which keeps
    /// offsets and lengths as u32: under 4 GiB. Every dedicated render
    /// target, and every buffer and texture made with CPU kind 0 or 1,
    /// draws on it; `xmem_allocator_alloc_or_break` breaks when no free
    /// range fits.
    pub wc_heap: [(usize, u64); 2],
    /// `g_mem_wc_heap_allocator`, that heap's allocator object: +48 the
    /// heap's size, +88 the bytes handed out (what its entry +0x60
    /// returns), +128 the largest allocation made.
    pub wc_heap_allocator: usize,
    /// `xmem_extheap_alloc_vfn(allocator, size, align) -> address` and
    /// `xmem_extheap_free_vfn(allocator, address)`: the two entries of the
    /// allocator's class (the heap's object and the ray-tracing structure
    /// arena's) that every allocation and every free of the heap ends in;
    /// the alloc returns 0 when no range fits, the free takes no size.
    pub wc_heap_alloc: Function,
    pub wc_heap_free: Function,
    /// The alias pool's count of 64 KiB pages, Series S then Series X: the
    /// instruction that loads it (`mov eax, imm32`, `mov esi, imm32`, in
    /// the pool's page allocation called from `rdev_graphics_init_q`), its
    /// opcode byte and the count. The count goes through a 32-bit `shl 16`
    /// to bytes: under 0x10000. `xmem_aliaspool_place_resources_q` breaks
    /// when the most bytes of aliased targets and buffers alive at one
    /// render step pass it.
    pub alias_pages: [(usize, u8, u32); 2],
    /// `g_mem_aliaspool_pages`, the pool's page numbers: a u64 a page, with
    /// room for 0x4000 before the next global.
    pub alias_page_table: usize,
    /// The four instructions that address that table, each `lea reg,
    /// [rip + disp32]` of seven bytes: its offset and its register, r8 to
    /// r15 (three in the placer, one in the page allocation). No other
    /// code names the table.
    pub alias_page_table_uses: [(usize, u8); 4],
}

/// The title's 16-bit range allocator, whose two defects are issue #395's:
/// the slot ensure reads a slot's two sizes outside the allocator's lock and
/// only then runs helpers that each lock around themselves, so two workers
/// can both pass the size test on one slot and overwrite a live node (the
/// lists take a cycle: a walker spins, or a link becomes -1); and
/// `is_free_node` accepts -1 as an index, which the merge then scales by the
/// node's 20 bytes into a write far outside the array. Both fixes are ported
/// from Victory-xmem (`crates/victory-loader/src/range_allocator.rs`,
/// upstream PR #466, by vMohammad24, GPL-3.0-or-later; ported 2026-12-06):
/// same sites, same mechanism, with the detour's relay and copy of the
/// displaced instructions built by `leonida_loader::detour` (`apps/leonida`
/// `hooks.rs` `range_allocator`).
#[derive(Debug, Clone, Copy)]
pub struct RangeAllocator {
    /// `slot_ensure(this, size, slot) -> usize` (`+0xBC0380`, `.pdata`
    /// `0xBC0380..0xBC0442`, one caller at `+0x82CD41`): reads slot A's and
    /// slot B's sizes, then frees and allocates on whichever is short, and
    /// ends in a tail call that reads the slot again. Wrapped whole so the
    /// read, the four helper calls and the tail call are one step under the
    /// allocator's lock.
    pub slot_ensure: Function,
    /// Offset in the image of the allocator's recursive critical section:
    /// the lock object, its lock entry (`+0x4B40`, which counts its owner's
    /// re-entries) and its unlock entry (`+0x4D9DAB0`). The helpers the slot
    /// ensure calls take the same object, so the wrapper's lock nests.
    pub lock_object: usize,
    pub lock: usize,
    pub unlock: usize,
    /// `is_free_node`'s head check (`+0xAD52DB`), `je` -> `jbe`: the two
    /// list heads are the array's last two nodes (`capacity-2`,
    /// `capacity-1`), so "from the lower head up" is exactly the out-of-range
    /// half, -1 included, and every legal node index means what it did.
    pub is_free_node_head: Load,
    /// Offsets in the image of the allocator's globals: the node array's
    /// capacity (u32, `+0x908F01C`), the free-range watermark (u16,
    /// `+0x908F02E`) and the two reserved list heads (u16,
    /// `+0x908F030`/`+0x908F032`), which the init at `+0x5BA9270` sets to
    /// the capacity's last two nodes. Logged once at the first slot ensure,
    /// to see on the running image that they are what the patch assumes.
    pub capacity: usize,
    pub watermark: usize,
    pub head_a: usize,
    pub head_b: usize,
}

/// The title's pick of its upscaler (`LEONIDA_UPSCALER`, `leonida_gpu::dlss`).
#[derive(Debug, Clone, Copy)]
pub struct UpscalerMode {
    /// `frame_upscaler_pick_mode() -> u32`: 7 (FidelityFX) when the device
    /// class is 6 (a Series S) and the caps have 0x40, else 6 (the title's
    /// own temporal upscaler). It fills the caps on first use.
    pub pick: Function,
    /// Offset in the image of `g_frame_upscaler_caps` (a byte is enough).
    pub caps: usize,
    /// `frame_upscaler_fsr_render_size(fsr, *width, *height, output width,
    /// output height)`, the FidelityFX object's render size: the output
    /// size times 0.6667 when the device class is 6, times 1.0 otherwise.
    pub render_size: Function,
    /// `frame_reset_cb_output_render_size()`, the frame reset's callback
    /// that sets the output and the render size from the current settings
    /// and the upscaler's answer: the first that makes anything again
    /// (after the one that commits the settings), called only by the
    /// reset.
    pub reset_sizes: Function,
    /// Offset in the image of `g_frame_reset_request`, the byte the
    /// title's settings set to 1 to have the frame reset run.
    pub reset_request: usize,
}

/// The textures the card writes and the title's CPU reads by address
/// (`leonida_gpu` `copyback::buffers`): the title functions
/// `apps/leonida` `copyback.rs` replaces whole (each with its first
/// instructions, compared before the replacement's jump is written), the
/// query step's call it retargets, the title functions and globals the
/// replacements use, and the points where the diagnostics check judges the
/// water's reads.
#[derive(Debug, Clone, Copy)]
pub struct CopyBack {
    /// `tex_rtgt_cpu_view_init_q(view, rtgt, _)`: a region map's CPU view.
    pub view_init: Function,
    /// `tex_water_query_cpu_views_setup_q(query, slots, f, f, f) -> byte`
    /// (its one caller drops the result).
    pub views_setup: Function,
    /// `tex_water_uav_target_create_cpu_view_q(object, format, width,
    /// height, cpu)`: a water set target with its CPU pointer (+0x10).
    pub target_create: Function,
    /// `tex_water_targets_a_clear_cpu_q()`: set A's ten targets zeroed
    /// through their pointers.
    pub targets_a_clear: Function,
    /// `gctx_copy_from_texture_memory_q(context, item)`: a readback item's
    /// copy into its destination (+0x50).
    pub copy_from_texture: Function,
    /// `tex_readback_item_free_copy_dest_q(item)`: frees +0x50.
    pub free_copy_dest: Function,
    /// `tex_water_query_item_create(item, layout)`: one of the 32 water
    /// query items, with its target (+0x278 the target object, +0x288 its
    /// texture).
    pub query_item_create: Function,
    /// The call of `tex_cpu_address_of_q(memory, resource)` in
    /// `tex_water_query_readback_step_q` (state 3): a query target's address,
    /// read right after.
    pub query_read: CallSite,
    /// Direct calls of `LinearLayout::Init(layout, &item->desc)` where `rdx` is
    /// `item + 8` and the reader indexes `item + 0x18` directly via
    /// `LinearLayout::vt+0x10` (image export, full JPEG `GA411`, cropped JPEG `GA811`).
    pub linear_layout_inits: [CallSite; 3],
    pub calls: CopyBackCalls,
    pub globals: CopyBackGlobals,
    /// The read points the check judges: `tex_water_region_map_sample_q(query,
    /// out, xy)`, whose query holds the views' count at +12 and their CPU
    /// addresses at +24 and +120, 32 bytes apart.
    pub region_sample: Function,
    /// The CPU water query's samplers, which the check judges:
    /// `tex_water_set_b_sample_cpu(kind, cells, count, out)` reads set B's
    /// slot `(slot + 1) % 3` ([`WaterSetB`]); `tex_water_query_sample_set_a_q(entry,
    /// xy, out, out)` reads set A through the CPU pointers in `entry` at
    /// `set_a_pointers` (the current and the previous slot of each of its
    /// three samplers).
    pub set_b_sample: Function,
    pub set_b: WaterSetB,
    pub set_a_sample: Function,
    pub set_a_pointers: &'static [usize],
}

/// A direct call in title code: where it is and its five bytes.
pub use crate::mips::CallSite;

/// A fixed array of 32-byte instance records the title appends to with one
/// function and never checks for room (`apps/leonida` `instance_list.rs`,
/// `LEONIDA_INSTANCE_LIST_GUARD`): with more instances than it holds, the
/// append writes past its end, over the pointer to the next record kept just
/// after it, and the title faults later in what it overwrote.
#[derive(Debug, Clone, Copy)]
pub struct InstanceList {
    /// `append(instance) -> u64`: writes one record at the next-record
    /// pointer and moves it on. The two known callers ignore what it returns.
    pub append: Function,
    /// `add(job, batch)`: writes what one visibility job found, up to 320
    /// records that lie at `batch + 0x10`, their number (u32) at `batch + 4`,
    /// and notes the batch. The job's first word is its settings.
    pub batch: Function,
    /// In a job's settings: the address of the next-record pointer of the list
    /// the job adds to.
    pub settings_next_at: usize,
    /// The first record, in the image.
    pub first: usize,
    /// The next-record pointer, in the image, right after the last record.
    pub next_at: usize,
    /// The batches (16 bytes each: address, number), in the image, and their
    /// count (u32), right after the last.
    pub batches: usize,
    pub batches_used: usize,
}

/// The title's pool of 48-byte draw records (the records
/// `gpupool_record48_rebuild_q` writes, `HeapEvents::record_pool`), made
/// once at start for 20,000 records, and its allocator's exit with none left
/// (`apps/leonida` `draw_records.rs`, `LEONIDA_DRAW_RECORDS`). With every
/// record taken the allocator returns null and its caller writes the record
/// there: an access violation writing at title+0x4F3FC13 in dense scenes.
#[derive(Debug, Clone, Copy)]
pub struct DrawRecordRoom {
    /// The call of the function that lays the frame heaps out
    /// (title+0xCC8170); the pool is made later, from the extent it wrote.
    pub laid_out: CallSite,
    /// Offsets in the image: the records' address (u64) and their size in
    /// bytes (u32), as the layout writes them.
    pub records: usize,
    pub bytes: usize,
    /// The address and size (u64 each) of the region the layout reserves
    /// and commits whole; the records are the last thing in it, and the rest
    /// of it is unused.
    pub region: usize,
    pub region_size: usize,
    /// A record's size, and the most records the title's code holds: the
    /// list of records given back in a frame (image+0x8F71F50) has 40,000
    /// places and no bound check.
    pub record: usize,
    pub most: usize,
    /// In the allocator (title+0x4F3FAD0), after its lock is released:
    /// `mov [rsi],eax` (the index, to the caller) and `mov rax,rdi` (the
    /// address). With no record left rdi is null there.
    pub taken: Function,
    /// Offset in the image of the index (u32) of the record that stands for
    /// none: made first, what a set starts with, never given back.
    pub none: usize,
}

/// The title's heap of its materials' constants (`apps/leonida` `constant_room.rs`): the blocks each material of what is
/// loaded keeps its numbers and its list of textures in, for the card to read, cut by the 16 bytes from one stretch of the
/// graphics regions. A block changed while the card may read it is cut anew, the old one put on a list and given back
/// some frames later.
///
/// The allocator (`allocator`) looks through a bitmap, a set bit for each free unit, twice around. It has no way to say
/// that it found nothing: the block then handed out is the 16 bytes before the heap, or it reads on far past the bitmap.
#[derive(Debug, Clone, Copy)]
pub struct ConstantRoom {
    /// `(out, bytes)`: cuts a block. Compared whole: the places below are in it.
    pub allocator: (usize, Code),
    /// `(block, bytes, 16)`: gives one back, its bits set again with nothing checked.
    pub free: (usize, Code),
    /// Offsets in the image: the heap's address and its bytes (u64 each), its bitmap (a pointer), the bitmap's words of 32
    /// units and the units (u32 each), and the byte set once the heap is made.
    pub heap: usize,
    pub bytes: usize,
    pub bitmap: usize,
    pub words: usize,
    pub units: usize,
    pub made: usize,
    /// How many blocks each of the lists of those to give back later holds (u32).
    pub waiting: [usize; 3],
    pub growth: ConstantGrowth,
}

impl ConstantRoom {
    /// The bytes of a unit.
    pub const UNIT: usize = 16;
}

/// Where that heap is made, and where its allocator finds no room.
///
/// The heap is laid out with the title's frame heaps ([`DrawRecordRoom`]), the last thing but the draw records in a region
/// the title reserves and commits whole and does not fill: what it asks for is kept in a global before the heap is made,
/// and the records are laid behind it by that same global, read again after.
#[derive(Debug, Clone, Copy)]
pub struct ConstantGrowth {
    /// The call `(heap, bytes)` that makes the heap, and the code around it: what it asks for stored, the call, the global
    /// read again.
    pub make: CallSite,
    pub around: (usize, Code),
    /// What makes it, compared whole: the function called and the one it calls, which sets the globals.
    pub maker: [(usize, Code); 2],
    /// The heap's bytes as the layout keeps them (u64).
    pub laid_bytes: usize,
    /// In the allocator, where it finds no run after its second time around: two moves, entered at the first alone.
    /// `rcx` is where the block goes and `rdx` the units asked for. (Where it finds every word of the bitmap empty it
    /// goes on elsewhere, but with units past those it counts always free it finds none empty.)
    pub no_run: (usize, Code),
    /// Its end, which hands out the block in `rax`.
    pub given: usize,
}

/// The rain collision volume's height range, read by the height map's
/// build after the next tick may have rewritten it
/// (`leonida_hle::rainrange`): where the layer copies it and the two reads
/// it points at the copy.
#[derive(Debug, Clone, Copy)]
pub struct RainHeightRange {
    /// `pass_rain_collision_render_prepare_q(phase) -> byte`, the phase's
    /// vt+0x88, run for every phase at the update/render sync: copies the
    /// phase's view (+32) to the copy its depth draws use (+1984).
    pub prepare: Function,
    /// The two calls of `pass_rain_collision_phase_get()` in
    /// `pass_weathering_heightmap_build`, each followed by one load from
    /// what it returns: the top (`[rax+range_at]`), then the bottom
    /// (`[rax+range_at+4]`). The function's other reads are of the render
    /// index's viewport.
    pub reads: [CallSite; 2],
    /// In the phase object: the top, then the bottom (two floats, world
    /// heights), written only by the phase's update
    /// (`pass_rain_collision_update_view`).
    pub range_at: usize,
}

/// Title functions the copy-back replacements call, by offset in the image.
#[derive(Debug, Clone, Copy)]
pub struct CopyBackCalls {
    /// `d3dx_format_bits_per_element_q(format) -> bits`.
    pub bits_per_element: usize,
    /// `sub_1400063F0() -> thread id` (`GetCurrentThreadId`, zero-extended),
    /// which the title keeps in its TLS block.
    pub thread_id: usize,
    /// `tex_water_uav_target_create_q(object, format, width, height, lifetime,
    /// cpu, _)`.
    pub uav_target_create: usize,
    /// `tex_water_uav_target_create_square_q(object, format, size, lifetime,
    /// bind)`.
    pub uav_target_create_square: usize,
    /// `sub_141FB66C0(buffer, layout)`: one of a query item's two plain
    /// CPU buffers.
    pub query_item_buffer: usize,
    /// The three CPU sampler view fills the query setup calls first:
    /// `tex_cpu_view_fill_watersystemheightmap_q`,
    /// `tex_cpu_view_fill_heightmap_bc7_q`, `tex_cpu_view_fill_rgba8_256x128_q`.
    pub fill_watersystemheightmap: usize,
    pub fill_heightmap_bc7: usize,
    pub fill_rgba8_256x128: usize,
    /// `tex_get_gpu_address(texture) -> address`.
    pub gpu_address: usize,
    /// `gctx_cmdlist_begin(context + list_begin_at)`.
    pub cmdlist_begin: usize,
    /// `j_j_xmem_free_any_allocator_0(memory)`.
    pub free: usize,
    /// `tex_linear_layout_init_q(layout, desc)` (`0x141F7A220`).
    pub linear_layout_init: usize,
}

/// Title globals and offsets the copy-back replacements read.
#[derive(Debug, Clone, Copy)]
pub struct CopyBackGlobals {
    /// `g_tex_region_map_layout_q`: the region views' layout object.
    pub region_map_layout: usize,
    /// The three sampler views the query setup needs filled (their first
    /// qword: the view's address field is tested): `xmmword_147ED03D0`,
    /// `qword_147EC8950`, `xmmword_147ED0410`.
    pub views: [usize; 3],
    /// `qword_147EC8678`: what the setup puts at query+0xD0; and the float
    /// at `qword_14A91D740` it puts at query+0xD8.
    pub query_sampler: usize,
    pub query_scale: usize,
    /// In the graphics context: its command list (`+0x127C8`) and what
    /// `gctx_cmdlist_begin` takes (`+0x12780`).
    pub context_list: usize,
    pub context_begin: usize,
    /// In the calling thread's TLS block 0: the thread id cached (`+0x1438`)
    /// and its flag (`+0x1440`).
    pub tls_thread_id: usize,
    pub tls_thread_id_set: usize,
}

/// Water set B as `tex_water_set_b_sample_cpu` reads it: a ring of three
/// slots of records `{+0x10 CPU pointer, +0x28 CPU pointer, +0x30 written
/// flag}`; the GPU writes slot `[slot]`, the CPU reads `(slot + 1) % 3`.
#[derive(Debug, Clone, Copy)]
pub struct WaterSetB {
    /// Offset in the image of `g_tex_water_set_b_slot`.
    pub slot: usize,
    /// Per kind (0, 1, 2; a kind past 1 reads as 2): offset in the image of
    /// slot 0's first record, the stride of the slots, and the records a
    /// slot has, `record` apart.
    pub kinds: [(usize, usize, usize); 3],
    pub record: usize,
    /// Offsets in a record of its targets' CPU pointers and of its written
    /// flag (1 once the slot's write is recorded).
    pub pointers: [usize; 2],
    pub written: usize,
}

/// The video player's statement that a decoded frame is complete, which
/// the texture events (`leonida_gpu` `texevents`) hear for the movie's
/// planes: the decoder writes them through pointers it keeps, with no
/// lock.
#[derive(Debug, Clone, Copy)]
pub struct VideoPlanes {
    /// `tex_bink_writeback_frame_planes(player)`: called at the end of
    /// `tex_bink_decode_frame` after the decode was waited for; it covers
    /// every present plane of the set just decoded (CLWB), and does nothing
    /// unless the player has plane textures of its own and plays. One
    /// argument in rcx.
    pub writeback: Function,
    /// Offsets in the player: a byte that is 0 when the player has plane
    /// textures of its own (1: none, nothing is decoded), the state byte and
    /// its value while playing (the only state in which frames are decoded),
    /// the set just decoded (a dword, Bink's `FrameNum`), and the sets'
    /// planes: plane `p` of set `i` at `sets_at + set_stride * i +
    /// plane_stride * p`, its pointer (window A) at +0 and, present when not
    /// 0, its `Allocate` dword at +8.
    pub no_textures_at: usize,
    pub state_at: usize,
    pub playing: u8,
    pub set_at: usize,
    pub sets_at: usize,
    pub set_stride: usize,
    pub plane_stride: usize,
    /// Sets and planes a set the player has at most.
    pub sets: u32,
    pub planes: u32,
}

/// Mip streaming's decisions, for the diagnostics counts that follow each
/// mip slot (`leonida_gpu` `texevents` `mips`). Read in the title's code;
/// a mip slot is named by the u16 at texinfo+6, the index into the slot array.
#[derive(Debug, Clone, Copy)]
pub struct MipCounts {
    /// `tex_mip_job_add_entry_q(job, texinfo, target, prio) -> u32`: adds
    /// one entry to the job, cur = the slot's +13 byte, wanted = r8b
    /// `target` (a level count; more is a load). Returns 0 added, 1 the
    /// job's page budget (job+36) passed, 2 its ring full. Four register
    /// arguments, none on the stack; one caller,
    /// `tex_mip_job_fill_from_requests_q` @0x144F9A598, which sets
    /// `starved` on a 1.
    pub add_entry: Function,
    /// `tex_mip_request_eligible_q(class, slot, job, target, force) -> u8`:
    /// ecx the class key (low 12 bits the class), dx the slot, r8 the job,
    /// r9b the target, the fifth (force) on the stack. Unless force, 0
    /// when `(slot+12 == 0 || n >= target) && job+0x90 >= limits[0]`, or
    /// `job+0x70 >= limits[1]`, or `job+0x74 > limits[2]`, in that order
    /// (n = class word +4 bits 24-26); then 0 when the slot's +10 word is
    /// nonzero and the class has n >= 2 (or n == 1 with more than one
    /// level entry): one job per texture. One caller, the same @0x144F9A4C8.
    pub eligible: Function,
    /// `tex_stream_budget_lower_caps(&saved, shortfall, lo, hi) -> u32`:
    /// lowers the lowest-priority owners' caps one band until the
    /// shortfall (rdx, bytes) is covered, adding what it saves to the i64
    /// at rcx; does nothing for a shortfall of 0. Four register arguments.
    pub lower_caps: Function,
    /// `tex_stream_records_expire_q(map)`: ages every record and releases
    /// the handle of each whose age reached its timeout, through
    /// `release`. One argument.
    pub expire: Function,
    /// `tex_stream_handle_release(&handle)`: a live handle (low 29 bits
    /// nonzero) leaves its owner's band; the handle := 0x80000000. One
    /// argument; called from many sites.
    pub release: Function,
    /// `tex_stream_record_init_q(record, handle, band, ...)`: a stream
    /// record made (seven arguments, three on the stack, the sixth a float).
    pub record_init: Function,
    /// `tex_stream_owner_set_band(owner, band)`: the owner's band (byte
    /// +13 bits 4-6) moves to dl (0..3, 3 the finest; 4 none); returns at
    /// once when it is already that band. Two arguments.
    pub set_band: Function,
    /// Offsets in the image: `g_tex_mip_slots` (a pointer to the 16-byte
    /// slots: +0 texture, +10 load / +11 drop counters, +12 requested,
    /// +13 last queued, +14 resident), `g_tex_mip_class_table` (56-byte
    /// classes), the three job limits (u32 each, 4 apart), and
    /// `g_mem_stream_starved` (byte, set when a job's page budget refused
    /// an entry; cleared once a frame by `xmem_stream_pressure_frame_update_q`).
    /// The texture's `rage_tex_desc` is at +0x38 (u16 width, height, u8
    /// format at +7, mip levels at +0xA). Then `g_mem_stream_pressure`
    /// (byte, 1 while frames are starved), `g_mem_stream_pressure_reserve`,
    /// `g_mem_stream_pool_used`, `g_mem_stream_pool_budget` (u64 bytes
    /// each), `g_frame_step_ms_q` (u32). Then what scales the stream
    /// distance and the bands (`tex_stream_frame_tick_q`): `view`, the
    /// streaming tick's viewport (f32 field of view, f32 aspect, u32
    /// width); `scales`, four f32 (the projected scale at 3840x2160, the
    /// current viewport's, s = exp2(-mip bias) and s squared); and
    /// `mip_bias`, the samplers' global mip bias the upscaler sets (f32).
    /// `motion`, the streaming motion state: +0x10 the speed (f32), +0x1D
    /// the byte that lets `tex_stream_band_motion_demote_q` lower a rising
    /// band, +0x30 `g_tex_stream_speed_threshold_q` (f32).
    pub slots: usize,
    pub classes: usize,
    pub limits: usize,
    pub starved: usize,
    pub pressure: usize,
    pub reserve: usize,
    pub used: usize,
    pub budget: usize,
    pub step: usize,
    pub view: usize,
    pub scales: usize,
    pub mip_bias: usize,
    pub motion: usize,
}

/// The title's settings manager, through which the layer's settings
/// (`crate::settings`) reach it: at every apply of a settings block, and
/// for a change made while the game runs, by the route the title's own
/// changes take.
#[derive(Debug, Clone, Copy)]
pub struct SettingsManager {
    /// `frame_settings_mgr_apply(manager, settings, flag)`: copies a settings
    /// block (0x6F8 bytes) over the manager's current one and applies it. The
    /// only writer of the current block: the boot preset, the pending and the
    /// restart-pending blocks all go through it, the boot one before the
    /// device's frame interval and the game timer's least step are made from
    /// the frame-rate cap.
    pub apply: Function,
    /// `frame_settings_mgr_update(manager)`, the manager's vt+0x18: commits
    /// the pending block when its flag is set (`frame_settings_mgr_commit_pending`,
    /// then `apply`) and clears the flag. One argument; `al` returned.
    pub update: Function,
    /// `frame_settings_mgr_needs_update(manager) -> bool`, the manager's
    /// vt+0x20: the condition of the update's node in a job graph the title
    /// begins every frame. True while the settings file is being read or
    /// written or a pending block waits; in the world neither holds and
    /// the update is not entered.
    pub needs_update: Function,
    /// Offsets in the manager: the current block, the pending block's flag
    /// (a byte, 1 while a pending block waits for the update) and the
    /// restart-pending flag (a byte; while it is 1 the update commits
    /// nothing).
    pub current_at: usize,
    pub pending_flag_at: usize,
    pub restart_flag_at: usize,
    /// The manager's vtable slot of `frame_settings_mgr_set(manager, settings)
    /// -> bool`: nothing when the block equals the current one; else a copy
    /// of it becomes the restart-pending block when a field of the title's
    /// restart list differs (`frame_settings_needs_restart_cmp`), the pending
    /// block otherwise. The title's menu pages change a setting so: a copy
    /// of the current block, the field changed, this call.
    pub set_slot: usize,
}

/// The title's own globals for the world LOD scale and the distance made of
/// it (`leonida_hle::settings` `lod_scale_once`): the scale is a f32 at
/// +0xa15e200, reset to 1.0 by the LOD start-up (+0x1df5040, `vmovups
/// [0xa15e200], xmm0` at +0x1df504d) and to 0.0 by a subsystem init
/// (+0x5c7c855), while the object detail distance wanted another value
/// for the whole session. The hold puts that value back where the title's
/// per-frame consumer divides by it. The metres global at +0x6b520b0 is
/// written only by the title's settings apply and never clobbered, so the
/// hold never writes it.
///
/// The places and globals are ToLIManl/VIctory-Hydra's (ecbd78be7, "Stage 14"); the code here is ours.
#[derive(Debug, Clone, Copy)]
pub struct LodScale {
    /// Offset in the image of the world LOD scale (a f32).
    pub scale: usize,
    /// Offset in the image of the distance made of it (a f32).
    pub metres: usize,
}

/// The streaming pager's entry points, which the layer's allocator
/// (`leonida_gpu::pager`) replaces whole: every call the rest of the title
/// makes into the pager for memory, and the readback's destination, which
/// decides between a copy and a read in place by the pager's windows. Each
/// `entry` is the function's first whole instructions, compared before the
/// replacement's jump is written over them.
#[derive(Debug, Clone, Copy)]
pub struct StreamPager {
    /// `xmem_pager_init(window_size, pool_size) -> bool`: reserves (or takes
    /// the prereserved) windows, the pool's physical pages, its view and the
    /// pager's copy queue; 0 if window A is already set. Its one caller is
    /// `xmem_pager_init_from_budget`, at the graphics init, after the device.
    pub init: Function,
    /// `xmem_pager_alloc_resource_map(cmds, map) -> bool` and
    /// `xmem_pager_free_resource_map(cmds, map)`, under `g_xmem_pager_lock`;
    /// reached through the stream devices' vfns.
    pub alloc_map: Function,
    pub free_map: Function,
    /// `xmem_pager_span_encode(address, size) -> u64`: a read's destination
    /// as a span of pool pages, 0 for none (the read then names the address).
    pub span_encode: Function,
    /// `xmem_readback_item_alloc_dest_q(item) -> i64`, and the title
    /// functions it calls: the format substitution, the blocks of a
    /// dimension, the bits per element, the getter's make and set, whether
    /// a copy is wanted, `xmem_new16`, the size of a plain texture.
    pub readback_dest: Function,
    pub readback_calls: ReadbackCalls,
    /// Offsets in the image of `g_xmem_pager_lock` and the functions that
    /// take and give it.
    pub lock: usize,
    pub lock_fn: usize,
    pub unlock_fn: usize,
    /// `g_mem_stream_pool_used`, `g_mem_stream_pool_budget`,
    /// `g_mem_stream_starved`, the used count's peak.
    pub used: usize,
    pub budget: usize,
    pub starved: usize,
    pub peak: usize,
    /// `g_mem_stream_category_budgets`: ten budgets of eight bytes each,
    /// set with the pool's by `xmem_set_stream_budgets`; and what each category
    /// uses, eight bytes each. The stream tick reads both every frame: an owner in a
    /// category that uses more than its budget goes to a coarser band.
    pub categories: usize,
    pub categories_used: usize,
    /// `g_mem_pager_window_A_prereserved` and
    /// `g_mem_pager_window_size_prereserved`: the windows the boot reserved
    /// (`xmem_init_memtype_heaps`), whose size overrides the init's argument.
    pub prereserved: usize,
    pub prereserved_size: usize,
    /// The windows' bases and size.
    pub window_a: usize,
    pub window_size: usize,
    pub window_b: usize,
}

/// The title's streaming thread. Its loop (+0x2592C50) begins each turn with
/// a pass over the loads that want memory, and ends it with a wait without
/// end on the thread's own event, skipped while a request still stands at
/// "wants its memory" (states 2, 7 and 14 of the turn's counts): with the
/// pool at its budget it does not wait at all.
#[derive(Debug, Clone, Copy)]
pub struct StreamThread {
    /// `fn(pool) -> bool`: the pass over one of the object's two pools;
    /// called from the loop alone.
    pub pass: Function,
    /// Offset in the image of the pointer to the thread's object, whose
    /// first eight bytes are its event's handle.
    pub object: usize,
    /// Offsets in the object: the pool whose pass begins a turn, the byte
    /// that ends the loop, and the byte a thread that waits for a turn
    /// sets (the loop takes it at the start of the turn).
    pub pool_at: usize,
    pub quit_at: usize,
    pub flush_at: usize,
}

/// Title functions `xmem_readback_item_alloc_dest_q` calls, by offset.
#[derive(Debug, Clone, Copy)]
pub struct ReadbackCalls {
    /// `fn(format) -> format`, for formats 20, 40, 55 and 118.
    pub substitute: usize,
    /// `fn(dimension, format, 0) -> blocks`.
    pub blocks: usize,
    /// `d3dx_format_bits_per_element_q(format)`.
    pub bits: usize,
    /// `fn(&block) -> getter` and `fn(item, getter)`.
    pub getter: usize,
    pub set_getter: usize,
    /// `tex_readback_copy_wanted_q(attributes, flags)`.
    pub copy_wanted: usize,
    /// `xmem_new16(size)`.
    pub new16: usize,
    /// `fn(&item.desc) -> bytes`.
    pub plain_size: usize,
}

/// The title's shared tables of views, one per global shader block and
/// frame half (`g_desc_global_tables`): the first bind of a block in a
/// frame runs the block's setter and rewrites every entry of its table,
/// then sets the block's byte in `g_desc_global_table_written`; a bind
/// that finds the byte set binds the table's address alone. Nothing orders
/// the threads that record: each that binds a block before the first has
/// set its byte rewrites the same table, while one that has finished may be
/// recording draws that name it. The console reads the entries when the
/// card runs the draws; we read them when a draw is recorded.
#[derive(Debug, Clone, Copy)]
pub struct GlobalTables {
    /// `desc_global_table_bind_gfx_q(context, block)` and
    /// `desc_global_table_bind_compute_q(context, block)`, two integer
    /// arguments each.
    pub binds: [Function; 2],
    /// Offset in the image of `g_desc_global_table_written`, a byte per
    /// block (bit 0: written this frame), and the number of blocks.
    pub written: usize,
    pub blocks: usize,
}

/// What describes the title's descriptor tables to the layer
/// (`leonida_gpu` `tablefill`).
/// A transient table is filled whole by one of two functions and
/// bound right after, in the same call on the same thread; the persistent
/// tables of the global blocks are objects made once at the title's init.
#[derive(Debug, Clone, Copy)]
pub struct DescriptorTables {
    /// `descriptor_table_fill(binding block, layout, table)` (graphics, and
    /// dispatches on a graphics context) and
    /// `cctx_descriptor_table_fill_impl` (async compute), the same
    /// arguments; neither returns a value. Each is reached only through the
    /// jump of its thunk, and writes every entry the layout names into the
    /// table, which nothing writes after.
    pub fills: [Function; 2],
    /// Offset in the image of `g_desc_global_tables`, `count` pointers to
    /// the table objects (null until the title's init makes them, and for
    /// a block whose hash has no layout); of the byte
    /// `desc_global_tables_create_q` sets when it has made them all; in an
    /// object, the layout pointer (its low two bits the root table index)
    /// and the table's address.
    pub objects: usize,
    pub count: usize,
    pub made: usize,
    pub layout_at: usize,
    pub table_at: usize,
}

/// The render phases of a frame: the stretches the title's render thread
/// and its recording workers record one after another, each a numbered
/// kind of work.
#[derive(Debug, Clone, Copy)]
pub struct RenderPhases {
    /// `frame_render_phase_invoke(phase)`: calls a phase's function with
    /// its arguments, on the thread that records the phase into its
    /// contexts; the runner of serial phases and the workers' task
    /// function both go through it, and nothing else does.
    pub invoke: Function,
    /// The offset of the phase's number (32 bits) in the record it is
    /// called with.
    pub id: usize,
    /// Our names for the numbers we know.
    pub names: &'static [(u32, &'static str)],
}

/// The title's statements that a range of its graphics heap (regions R2 to
/// R4) is written, for the heap as a card buffer (`leonida_gpu` `heapfeed`).
/// Each function is reached only by direct
/// calls, a function pointer or a jump to its entry, and none has an
/// inlined copy, so a detour at the entry sees every call.
#[derive(Debug, Clone, Copy)]
pub struct HeapEvents {
    /// `xmem_cache_writeback_range(address, len) -> u64`: the only cache
    /// write-back form for R4; [address, address + len) is final at the
    /// call (a len of 0 still writes one line back: empty). The frame
    /// heaps' write-back job calls it with [base, base + bottom cursor) of
    /// heaps 1 to 3 and the whole gpupool region.
    pub writeback: Function,
    /// `frameheap_flip()`: moves each frame heap to its next buffer (new
    /// base, cursors reset). Runs on the update thread at the sync with the
    /// render thread idle; at its entry base and cursors of the ending
    /// frame still stand.
    pub flip: Function,
    /// `frame_gpuqueue_enqueue_lists(batch, ...) -> u64`: the graphics
    /// queue's enqueue. At its entry the pages on the freed chains of the
    /// batch's entries are final. Also the nested enqueue of `kick` and
    /// `end_phase_submit`, on their thread, after the list close and the
    /// trim of the cursor and before anything is posted.
    pub enqueue_lists: Function,
    /// `frame_gpuqueue_enqueue_batch(queue, batch, ...) -> u64`: the compute
    /// queues' enqueue (from the async scheduler); the same chains.
    pub enqueue_batch: Function,
    /// `frame_gpuqueue_discard_batch_items_q(queue, batch) -> u64`: a batch
    /// that is never executed (an async context that recorded nothing): the
    /// pages on its entries' freed chains go back to the free list through
    /// `transient_pages_release_marked_q`, the one release besides the
    /// enqueues'. The same chains as the enqueues; nothing is read there.
    pub discard_batch: Function,
    /// `gctx_kick_q(cmdbuf, &token, ctx) -> u64`: a graphics context's
    /// mid-frame enqueue that keeps its page; closes the list, trims the
    /// cursor, then calls `enqueue_lists` on the same thread.
    pub kick: Function,
    /// `cctx_kick_async_q(cmdbuf, &token, cctx) -> u64`: an async compute
    /// context's enqueue that keeps its page; hands the batch to the async
    /// scheduler, which may enqueue it later on another thread.
    pub kick_async: Function,
    /// `gctx_end_phase_submit(ctx)`: when the context's flag byte at
    /// `submit_flag_at` is 1, closes its lists keeping the page and calls
    /// `enqueue_lists` on the same thread.
    pub end_phase_submit: Function,
    /// The four writers of material constants in the matcb pool (R3), each
    /// `fn(material, ...)`, whose bytes are final at their return:
    /// `gbuf_material_cb_instances_create_q(material)` (every block and the
    /// texture-index table), `gbuf_material_set_cb_param_q(material, u8
    /// param, source, size)` (one block, copy-on-write when stamped),
    /// `gbuf_material_set_texture_index_q(material, slot) -> u64` and
    /// `gbuf_material_rebuild_texture_indices_q(material)` (the table).
    pub material_create: Function,
    pub material_set_param: Function,
    /// `gbuf_material_copy_param_q(material, u8 param, source material, u8
    /// source param)`: a fifth writer. It copies one parameter from another
    /// material; for a constant parameter it writes the parameter's whole
    /// block in place into the pool, whatever the instance's stamp (its
    /// callers write a material they have just made or cloned). The block
    /// is final at its return. (For a texture parameter it goes on into
    /// `gbuf_material_set_texture_index_q`.)
    pub material_copy_param: Function,
    pub material_set_texture: Function,
    pub material_rebuild_textures: Function,
    /// `gbuf_material_bind_instances_q(material, ctx, descriptor)`: binds
    /// the table and the blocks the descriptor names and stamps each named
    /// handle with the frame counter, bound or not; a handle not stamped
    /// since it was written is bound for the first time. Once per draw.
    pub material_bind: Function,
    /// `sub_144EE0570(geometry, record, ..)` (six arguments): writes one
    /// 116-byte ray-tracing hit record at `record`; `*geometry` is the
    /// material, and the record's dword at `hit_table_at` is not 0 when it
    /// names the material's texture-index table (H[n], which it stamps).
    /// Detoured in diagnostics builds only (`leonida_gpu` `tableslots`).
    pub hit_record: Function,
    pub hit_table_at: usize,
    /// `gpupool_record48_rebuild_q(set) -> u64`: writes one 48-byte record
    /// of the record pool (R3) when the set's word at `rebuild_at` is
    /// negative at entry; returns the record's index in its low bits.
    pub record_rebuild: Function,
    /// `drawpacket_build(item, model, u8, u32, u8 on the stack) -> u64`:
    /// writes the 92-byte draw record at item `record_at` (heap 1, top
    /// down) after its own write-backs, on every path; nothing writes it
    /// back.
    pub drawpacket_build: Function,
    /// `frameheap_view_finish_fill_items(vis) -> u64`: the first call of a
    /// view's finish job, on a job worker. For the view's entities that are
    /// not culled on the card it stores their instances into the per-LOD
    /// lists of their drawpacket items, which lie in frame heap 5 (R3,
    /// write-combined: no write-back announces them); the view's phases are
    /// recorded only after the job that follows releases the view's
    /// waiters, so at the function's return those lists are final. It ends
    /// in a jump to another function, whose return is its own.
    pub view_finish: Function,
    pub view_items: ViewItems,
    pub frame_heaps: FrameHeapGlobals,
    pub transient: TransientPages,
    pub materials: MaterialInstances,
    pub record_pool: RecordPool,
    /// Offset in the drawpacket item of the 92-byte record's address, and
    /// the record's size.
    pub draw_record_at: usize,
    pub draw_record: usize,
    pub page_leaving: PageLeaving,
}

/// Where a context lets its transient page go, detoured to learn what it
/// never wrote of it (`LEONIDA_FED_FLOOR`). Each takes the
/// context's page state (`cmdbuf`) first, where the cursor still stands at
/// entry. All five are needed: with one missing the switch is off.
#[derive(Debug, Clone, Copy)]
pub struct PageLeaving {
    /// The page is full: the allocation is tried again, then a new page is
    /// taken and the old one's reference dropped. Graphics, graphics with
    /// 16-byte alignment, async compute.
    pub page_full: Function,
    pub page_full_aligned: Function,
    pub async_page_full: Function,
    /// The graphics context's close, which drops the page when the byte of
    /// its second argument is 0.
    pub close: Function,
    /// The async compute context's close.
    pub async_close: Function,
}

/// The instance lists a view's finish job fills on the CPU
/// (`HeapEvents::view_finish`), as the title's structures hold them.
#[derive(Debug, Clone, Copy)]
pub struct ViewItems {
    /// Offset in `vis` of the view's id (an i32).
    pub view_at: usize,
    /// `g_frameheap_view_cpu_instance_lists` (offset in the image): per
    /// view, `list_stride` bytes apart, a u32 count at `count_at` and the
    /// address of the entries at `entries_at`.
    pub lists: usize,
    pub list_stride: usize,
    pub count_at: usize,
    pub entries_at: usize,
    /// An entry's size, and where it holds its entity.
    pub entry: usize,
    pub entry_entity_at: usize,
    /// An entity is passed over when the byte at `skip_at` has `skip_bit`.
    pub skip_at: usize,
    pub skip_bit: u8,
    /// An entity's drawpacket items: a u32 count at `item_count_at`, their
    /// addresses from `items_at`, at most `items_most` stored; an address
    /// of 0 is no item.
    pub item_count_at: usize,
    pub items_at: usize,
    pub items_most: usize,
    /// The u32 of an item that names its view (the bits from `view_shift`
    /// up) and its sub-item (`sub_mask` at `sub_shift`): the finish job
    /// takes the view's item with sub-item 0
    /// (`pass_entity_view_item_find(entity, view, 0)`).
    pub item_key_at: usize,
    pub view_shift: u32,
    pub sub_shift: u32,
    pub sub_mask: u32,
    /// An item's per-LOD lists: `lods` addresses from `lod_lists_at` (0: no
    /// list), each of as many `list_entry`-byte entries as the u32 at
    /// `record_count_at` of the item's draw record
    /// (`HeapEvents::draw_record_at`) says.
    pub lod_lists_at: usize,
    pub lods: usize,
    pub list_entry: usize,
    pub record_count_at: usize,
    /// The frame's instance map, which the finish job asks for the slot of
    /// each listed object whose entity has an item, and asks without an end:
    /// its probe goes on to the next group until it finds the key, so an
    /// object the map does not hold keeps the job (and with it the frame)
    /// turning for ever. Offset in the image of the map's u32 count of
    /// groups (a power of two); its u32 count of entries follows, its
    /// groups' address at `map + 8`. A group is `map_group` bytes: 16
    /// control bytes (the hash's low 7 bits, 0x80 empty), then 16 slots of
    /// 8 bytes whose u32 key comes first.
    pub map: usize,
    pub map_group: usize,
    /// Where an entry holds the object whose key the job asks for (the
    /// entity is at `entry_entity_at`).
    pub entry_object_at: usize,
    /// The object's key: its pool's index is the byte at `pool_at`; the
    /// pools' descriptors are eight bytes apart from `pools` (offset in the
    /// image), each with the pool's base at 0, its u32 stride at
    /// `pool_stride_at` and the address of its u32 generations at
    /// `pool_generations_at`. The key is the object's index in the pool (17
    /// bits), the pool's index (5 bits) above it and the index's
    /// generation shifted left by five in the top ten bits; an entry
    /// without an object has key 0x1FFFF.
    pub pool_at: usize,
    pub pools: usize,
    pub pool_stride_at: usize,
    pub pool_generations_at: usize,
}

/// The frame heaps as the title's globals hold them (offsets in the image),
/// valid once `frameheap_init_layout` has run.
#[derive(Debug, Clone, Copy)]
pub struct FrameHeapGlobals {
    /// `g_frameheap_base`: per heap (index 0 to 5) the current buffer's
    /// base, eight bytes; written only by plain stores (the flip, the
    /// layout).
    pub base: usize,
    /// `g_frameheap_state`: per heap eight bytes, the low dword the bottom
    /// cursor and the high dword the top cursor, both byte offsets from
    /// the base; written only by `lock cmpxchg` and the flip.
    pub state: usize,
    /// `g_frameheap_buffers`: per heap `buffer_slots` buffers of eight
    /// bytes, `buffer_stride` apart; a slot past the heap's count is 0.
    pub buffers: usize,
    pub buffer_stride: usize,
    pub buffer_slots: usize,
    /// Per heap its size in bytes and its count of buffers (u32 each).
    pub sizes: usize,
    pub counts: usize,
    /// The heaps the CPU writes bottom up and the write-back job writes
    /// back (1 to 3, in R4), and the one only the card writes (4, in R3).
    /// Heap 5 (R3) the CPU writes: the instance lists of [`ViewItems`].
    pub written_back: [usize; 3],
    pub cards: [usize; 1],
    /// The gpupool region (in R4): its address and its size in bytes (u64
    /// each), which the write-back job writes back whole.
    pub gpupool: usize,
    pub gpupool_size: usize,
}

/// The transient pool (R2) and what the enqueues read of its pages.
#[derive(Debug, Clone, Copy)]
pub struct TransientPages {
    /// Offsets in the image, written once by `transient_pool_init`:
    /// `g_transient_pool_base` (u64, page 0's address), `g_transient_pool_size`
    /// (u64 bytes), `g_transient_page_count` and `g_transient_page_size`
    /// (u32 each). Page i is [base + i * size, + size).
    pub pool_base: usize,
    pub pool_size: usize,
    pub page_count: usize,
    pub page_size: usize,
    /// In a submit batch: its first entry (a pointer). In an entry: the
    /// next entry and the head of its freed page chain (pointers; both
    /// chains end at 0). In a page record: the next record and the page's
    /// memory.
    pub batch_entries_at: usize,
    pub entry_next_at: usize,
    pub entry_freed_at: usize,
    pub page_next_at: usize,
    pub page_memory_at: usize,
    /// In an entry: the head of the chain of pages first taken while it was
    /// its context's newest entry; in a page record: the next on that chain
    /// (`transient_page_take` links them; the chain ends at 0).
    pub entry_taken_at: usize,
    pub page_next_taken_at: usize,
    /// In a context's page state (`cmdbuf`): the current page record (0
    /// none), the top-down cursor (a pointer) and the bytes left (u32).
    pub page_at: usize,
    pub cursor_at: usize,
    pub left_at: usize,
    /// The granule of the trim before a keep-enqueue: the cursor is lowered
    /// by `min(cursor % trim, bytes left)`.
    pub trim: usize,
    /// In a graphics context: its page state, and the byte
    /// `gctx_end_phase_submit` acts on when it is `submit_flag`.
    pub context_cmdbuf_at: usize,
    pub submit_flag_at: usize,
    pub submit_flag: u8,
}

/// A material's constant instances in the matcb pool. P = *material,
/// S = *P; the handles H at `handles_at` in the material (16 bytes each,
/// `{ptr, stamp}`; 0 none): block i at H[i], the texture-index table at
/// H[n] when the table has slots.
#[derive(Debug, Clone, Copy)]
pub struct MaterialInstances {
    pub handles_at: usize,
    pub handle: usize,
    pub stamp_at: usize,
    /// In S: n, the count of constant blocks (a byte); the pointer to their
    /// sizes (u16 each); the pointer to the parameter table, whose entry
    /// for parameter p (from 1) is at `param_stride * (p - 1)` and holds
    /// its block's index (u16) at `param_block_at`.
    pub block_count_at: usize,
    pub block_sizes_at: usize,
    pub params_at: usize,
    pub param_stride: usize,
    pub param_block_at: usize,
    /// In a parameter's record: its kind (a byte) at `param_kind_at`;
    /// `param_constant` is a constant parameter, whose bytes lie in a block.
    pub param_kind_at: usize,
    pub param_constant: u8,
    /// In P: t, the texture-index table's slots (a byte; 4 bytes each).
    pub table_slots_at: usize,
    pub table_slot: usize,
    /// The title's global `g_desc_view_index_base`: the record of view slot
    /// 0, from which a table's slot numbers count in records.
    pub view_index_base: usize,
    /// In the bind descriptor (bytes): the table's root constant
    /// (`no_root_constant`: none) and its view flag (non-zero: bound as a
    /// view); either names the table. Then the count c of texture indices,
    /// the c indices, the count m of blocks and the m block indices.
    pub bind_root_at: usize,
    pub bind_view_at: usize,
    pub bind_textures_at: usize,
    pub no_root_constant: u8,
}

/// The record pool (R3) as `gpupool_record48_rebuild_q` writes it.
#[derive(Debug, Clone, Copy)]
pub struct RecordPool {
    /// In the set: the word that is negative when a record is to be
    /// written (i64).
    pub rebuild_at: usize,
    /// The bits of the return value that are the record's index.
    pub index_mask: u64,
    /// Offset in the image of the pool's descriptor Q (a pointer); in Q the
    /// records' base (a pointer) and their stride (u32); a record's size.
    pub pool: usize,
    pub records_at: usize,
    pub stride_at: usize,
    pub record: usize,
}

/// TEMPORARY (phone audio): the title's speech functions, detoured in a
/// diagnostics build to log each line played and each change of a speech
/// sound's prepare result (`apps/leonida` `hooks.rs` `speech`).
#[derive(Debug, Clone, Copy)]
pub struct Speech {
    /// `aud_speech_line_play_q(line, params) -> byte`: `line+48` points at
    /// the line's description (+0 and +8 its two names, +16 its volume
    /// type), `params+96` the route object's hash, `params+404` the player
    /// index the route set; after it, `line+24` holds the speech sound
    /// (state +532, 6 is dead) and that its owner at +456. 0 is failure.
    pub line_play: Function,
    /// `aud_speech_prepare_sound_q(owner, slot, a3)` and its override
    /// `aud_speech_prepare_with_dsp_q`: 0 ready, 1 pending, 2 failed.
    pub prepare_sound: Function,
    pub prepare_with_dsp: Function,
}

/// The audio mixer's lock leak, and the title's mode without an audio
/// output (`apps/leonida` `hooks.rs` `audio_mix_unlock`).
///
/// `aud_mix_output_streams_q(manager, params)` (title+0x526_7720) takes
/// the stream manager's lock (`manager+0`, a recursive lock of the title's)
/// and, when the manager has no output stream (`manager+0x52C` is 0),
/// returns at once without giving it back. It is the engine's vtable
/// +0x80 (`aud_engine_mix_q`, title+0x526_7350), which every engine update
/// (`aud_engine_update_q`, title+0x6D_8DA0, run on a job worker) calls
/// last; the output setup also calls it to prefill, once the streams
/// exist. The manager has no stream when the title's setup of the default
/// playback device failed (`aud_engine_init_devices_q`, title+0x43A_EA20:
/// the endpoint enumeration, then `ISpatialAudioClient` and its render
/// stream, all the host's own COM): the engine then runs in its mode
/// without an output (`aud_engine_set_no_output_q(engine, on)`,
/// title+0x5A6_5430, `engine+0x3CDF9`). Its first update leaves the lock
/// held by the job worker, the audio thread (title+0x1E9_5040) waits for it
/// forever on its next pass, nothing empties the effect command buffers the
/// game thread fills each tick, and the title breaks in
/// `aud_cmdbuf_write_q` (title+0x4DC_BC9D) once one is full, about 15 s in
/// (frame 82). On the console the setup does not fail, so the path is not
/// taken. The early return is pointed at the function's own unlocking
/// exit, which ends the same way otherwise: the title then runs, without
/// sound, and the layer says so when it enters that mode. Whether sound
/// comes back is up to the title: its recovery thread (title+0x1DA_8740)
/// sets the outputs up again on a device change and leaves the mode when
/// the setup had failed at init; entered from the audio loop (no render
/// endpoint), nothing seen leaves it until the title restarts. The mode is
/// also the engine's vtable +0x10, so a virtual call elsewhere would reach
/// the hook too; none was found.
///
/// Seen on one PC on its first runs, with the default playback device's
/// spatial sound never set; after it was set once (Windows Sonic for
/// Headphones, then Off again) the setup succeeded every time. On 1.0.2.1,
/// `aud_engine_init_devices_q` (`title+0x43A_EA20`) delegates device setup to
/// `SpatialAudioInit::init` (`title+0x1E7_F580`), which runs the COM chain
/// `IMMDevice::Activate(IID_ISpatialAudioClient)` ->
/// `GetSupportedAudioObjectFormatEnumerator` -> `GetCount` ->
/// `IsAudioObjectFormatSupported` -> `ActivateSpatialAudioStream`. Virtual
/// audio routers such as SteelSeries GG Sonar (#2451) or misconfigured
/// default endpoints (#3044) fail in this chain and return 0.
/// [`SpatialAudioInit`] (`leonida_hle::spatial_fallback`) diagnoses the failing
/// COM call and recovers via stereo retry or active physical endpoint
/// fallback; `AudioMixUnlock` remains the last-resort deadlock guard if zero
/// endpoints on the system support spatial audio.
#[derive(Debug, Clone, Copy)]
pub struct AudioMixUnlock {
    /// Offset in the image of the early return's `je rel32` (after the
    /// lock and `cmp dword [rdi+52Ch], 0`), and where it goes: the plain
    /// epilogue.
    pub rva: usize,
    pub plain: usize,
    /// Offset in the image of the function's unlocking exit (`mov rcx,
    /// rdi`, the epilogue, `vzeroupper` and a jump to the unlock; `rdi`
    /// holds the manager from before the lock on), with all its code. The
    /// early return's epilogue is the same but for the unlock, so the frame
    /// is as the exit expects it.
    pub tail: usize,
    pub tail_code: Code,
    /// `aud_engine_set_no_output_q(engine, on)`: `on` (dl) 1 when the
    /// title gives up on an output, 0 when it has one again; hooked to say
    /// so, every register kept.
    pub no_output: Function,
    /// The mix's own entry (`aud_mix_output_streams_q`): `rdx` the blocks it
    /// hands to the output rings, looked at by the sound's log.
    pub mix: Function,
}

impl AudioMixUnlock {
    /// The early return as the title has it: `je rel32` to
    /// [`Self::plain`]; `None` if the distance does not fit.
    pub fn stock(&self) -> Option<[u8; 6]> {
        self.je(self.plain)
    }

    /// The `je rel32` that goes to [`Self::tail`] in place of
    /// [`Self::stock`]; `None` if the distance does not fit.
    pub fn patched(&self) -> Option<[u8; 6]> {
        self.je(self.tail)
    }

    fn je(&self, to: usize) -> Option<[u8; 6]> {
        let rel = i32::try_from(to as i64 - (self.rva as i64 + 6)).ok()?;
        let mut code = [0x0F, 0x84, 0, 0, 0, 0];
        code[2..].copy_from_slice(&rel.to_le_bytes());
        Some(code)
    }
}

/// The title's spatial audio endpoint initializer (`title+0x1E7_F580` on
/// 1.0.2.1), called from `aud_engine_init_devices_q` (`title+0x43A_EA20`)
/// with the selected `IMMDevice*`.
///
/// Inside `0x1E7_F580`, the title runs:
/// 1. `IMMDevice::Activate(IID_ISpatialAudioClient)`
/// 2. `ISpatialAudioClient::GetSupportedAudioObjectFormatEnumerator`
/// 3. `IAudioFormatEnumerator::GetCount`
/// 4. `ISpatialAudioClient::IsAudioObjectFormatSupported`
/// 5. `ISpatialAudioClient::ActivateSpatialAudioStream`
///
/// When `*force_stereo` (`title+0x9AE_A534`, `u8`, read at `0x1E7_F739` and
/// `0x1E7_F760`) is non-zero, the initializer forces stereo format selection.
/// Detoured by `leonida_hle::spatial_fallback` to diagnose COM failures and fall
/// back to a working spatial endpoint while [`AudioMixUnlock`] remains the
/// last-resort deadlock guard if no endpoint supports spatial audio.
#[derive(Debug, Clone, Copy)]
pub struct SpatialAudioInit {
    /// `aud_spatial_init_q(this, device, headphones, device_changed, config) -> u32`
    /// (`rcx`, `rdx`, `r8d`, `r9d`, `[rsp+0x28]`; returns 1 on success, 0 on failure).
    pub init: Function,
    /// Offset in the image of the title's `u8` force-stereo flag.
    pub force_stereo_rva: usize,
    /// `aud_engine_output_changed_q(engine)`, all of it: what the title's own
    /// `IMMNotificationClient` calls, on Windows' threads, when the default
    /// playback device changes. It notes that the output is to be set up
    /// again, unless that is being done just then; the audio thread sees the
    /// note, and a thread of the title's runs `aud_engine_init_devices_q`.
    pub changed: Function,
    /// How far inside the engine the manager is that `init` is given.
    pub manager_in_engine: usize,
    /// Where in the engine the note is, a `u8`.
    pub changed_note: usize,
    /// Offset in the image of the title's pointer to the engine: null before
    /// it is made and once it is freed, as the title closes.
    pub engine: usize,
}

/// The two instructions by which a loop of the title's waits for a line of memory to change, as only the console's
/// processor has them: where each is.
#[derive(Debug, Clone, Copy)]
pub struct WaitPair {
    pub monitorx: usize,
    pub mwaitx: usize,
}

/// The title's fence wait and its default comparison helper.
#[derive(Debug, Clone, Copy)]
pub struct FenceWait {
    pub wait: Function,
    pub default_compare: usize,
}

/// The frame task graph's pool of parallel-for batch contexts (`apps/leonida` `jobpool.rs`):
/// scaled at boot so that heavy frames do not run out of them and stop at the `int3` at title+0x8F67E7.
#[derive(Debug, Clone, Copy)]
pub struct JobPool {
    pub size_lookup: CallSite,
    pub lookup: usize,
    pub hash: u32,
    pub default: u32,
    pub pool: usize,
    pub element_size_at: usize,
    pub count_at: usize,
    pub in_use_at: usize,
    pub element_size: u32,
}

/// The title's take from one of its element pools (`apps/leonida` `pool_take.rs`).
///
/// `take(kind, source, key, flag, extra) -> element or 0` pops the pool's lock-free free list
/// and makes an element in the slot. When the list is empty (head `empty`) or the pool's storage
/// was never made, it runs an `int3` instead of returning its null, which every caller tests.
///
/// Signature, from the function's code and its four call sites (Microsoft x64): `ecx` kind,
/// `rdx` source, `r8` pointer to the key (a pointer-sized key, read at once), `r9` a flag of
/// which only `r9b` is read (a site sets only `r9b`, so the upper bits are not defined), and one
/// 32-bit argument at `[rsp+0x28]` on entry (every site stores a dword at `[rsp+0x20]` before
/// the call). The code reads no stack past it (`[rsp+0x80]` after its prologue is that
/// argument) and no sixth argument. It returns the element or 0 in `rax`.
#[derive(Debug, Clone, Copy)]
pub struct PoolTake {
    pub take: Function,
    /// The window holding the null return (`xor edi, edi; jmp` to the epilogue), the `int3` both
    /// checks branch to, and the `xor edi, edi` after it. `new` makes the `int3` a short jump
    /// back to the null return.
    pub trap: Load,
    /// The title's global that points at the pool, and in the pool its storage pointer, elements
    /// in use and free-list head.
    pub pool: usize,
    pub storage_at: usize,
    pub in_use_at: usize,
    pub head_at: usize,
    /// The head's low 32 bits when no element is free.
    pub empty: u32,
}

/// Two loops of the title over the children of an entity made of others
/// (title+0xDAB060 and after; `apps/leonida` `child_guard.rs`). Both read a
/// child's table of virtual functions and call through it at once, and a
/// child destroyed while the array still names it has a null one.
#[derive(Debug, Clone, Copy)]
pub struct ChildGuard {
    /// The first loop hands the parent's state on: `mov rax, [r15]` (the
    /// child) and `call [rax + slot]`. (Not a function: the two instructions
    /// a stub replaces. No branch enters at the second.)
    pub hand_on: Function,
    pub slot: u8,
    /// Where that loop tests whether a child is left, past the copy of the
    /// state into the child.
    pub hand_on_next: usize,
    /// The second loop asks each child (rdi) what it is, three times: the
    /// one instruction its first question starts with (`mov edx`, a hash).
    pub ask: Function,
    /// Where that loop goes on to the next child.
    pub ask_next: usize,
}

/// The title's pause menu, for a row of ours at its end (`apps/leonida` `pause_entry.rs`), and the few functions that
/// leaving the game from it asks for.
///
/// The menu is laid out anew each time it opens: a tree of source nodes is read (a node is 68h bytes: +0 its tag, +28h
/// its parent, +30h the next one beside it, +48h its first child, +50h and +58h its text and that text's length with
/// the bit 20h of +1Ah, +60h how many children it has), and widgets are made from it. A row more in the source is a row
/// the title makes, places, draws and moves through by itself.
#[derive(Debug, Clone, Copy)]
pub struct PauseMenu {
    /// Reads a list of the source: `(reader, node, where to)`. Of every layout the title has, and more than once for
    /// one list (its size first).
    pub read_list: Function,
    /// Puts the widgets made for a page in place: `(page, their root, first)`.
    pub attach: Function,
    /// Hands an input event to what has the focus: `(router, event)`; 1 when it was taken.
    pub route: Function,
    /// The text of a label: `(context, label, exact)`; UTF-8, null for none.
    pub text: Function,
    /// Gives a widget with a text words of its own: `(widget, words)`. It keeps a copy, which is freed with it. With them and
    /// without a label it looks nothing up. Called alone, and compared whole; the second one is what it does first.
    pub set_text: Function,
    pub set_words: Function,
    /// Marks a widget as changed, for it to be laid out and drawn anew: `(widget, what of it)`. Called alone, and compared whole.
    pub mark: Function,
    /// Called alone, and compared whole or by their first 50h bytes: a node copied with all under it `(node)`; one put
    /// after another `(node, after)`; a widget as one that has children, or null `(widget)`.
    pub copy_node: Function,
    pub put_after: Function,
    pub as_container: Function,
    /// An attribute of a node by its name `(node, name)`: its value at +8, a text when the byte at +10h is 0. (Two
    /// instructions, the second a jump: called alone.)
    pub attribute: Function,
    /// Asks for every page of the title's menus to be closed; no arguments. Of its own threads only.
    pub close_menus: Function,
    /// Natives that take nothing, by their handlers: the title's own save of the free world (1 when it is on its way),
    /// whether a save is being made, and whether the player left automatic saves on.
    pub ask_save: Function,
    pub is_saving: Function,
    pub autosave_on: Function,
    /// Reads the language of the texts (compared, not called), and where it is: the hash of its short name, 0 before
    /// one is chosen.
    pub reads_language: Function,
    pub language: usize,
    /// A byte that is not 0 while a mission is on. The save above does not look at it (the title's scripts do not ask for
    /// one meanwhile): only the layer does.
    pub on_a_mission: usize,
    /// Where the title's code ends, and its tables of functions after it.
    pub code_to: usize,
    pub tables_to: usize,
    /// The tables of functions a widget or an event is told by: a row, the two kinds of text, a picture, what of a widget
    /// can have the focus (its flag at +40h), and the press that confirms.
    pub row: usize,
    pub texts: [usize; 2],
    pub picture: usize,
    pub focusable: usize,
    pub confirm: usize,
}

impl PauseMenu {
    /// In a page: which one it is, and that of the menu's first page.
    pub const PAGE_AT: usize = 0x188;
    pub const FIRST_PAGE: u32 = 0xEC21_20BE;
    /// What of a text is marked when its words are others, as the title does it.
    pub const WORDS_CHANGED: u32 = 0x600;
    /// The rows before ours, the last one the settings', whose label this is. After them comes one hidden panel.
    pub const ROWS: usize = 6;
    pub const SETTINGS_LABEL: u32 = 0x2226_FB22;
    /// The tag of a node that has its item's name, how the names of the rows begin, and the kind of the panels.
    pub const NAME: &'static str = "Name";
    pub const ROW_NAME: Code = Code::new(17, 0xd1e0_dcb4_af31_4377);
    pub const PANEL: Code = Code::new(20, 0xf7f9_7ed5_3847_c7f1);
    /// The set of pictures the rows' icons are of, and two of them, as they are and with the focus: the settings' and a
    /// door to leave by, which the title has and shows nowhere in this menu.
    pub const ICONS: u64 = 0xF12C_8D5E_71C5_119B;
    pub const SETTINGS_ICON: [u32; 2] = [0xEEEF_2841, 0xB832_F9A3];
    pub const DOOR_ICON: [u32; 2] = [0x0BC8_0642, 0xBD1D_2485];
}

/// One of the title's two unsubscribes (`apps/leonida` `late_unsubscribe.rs`): `(registry, entry)`, no result. A
/// registry of subscribers has two lists, each with a lock word and two arrays of records that name an entry by its
/// key; each list has an unsubscribe of its own, which takes the entry out of the list and its key out of the arrays.
#[derive(Debug, Clone, Copy)]
pub struct Unsubscribe {
    /// The function; the entry is what a replacement writes over.
    pub function: Function,
    /// The whole of it.
    pub whole: Code,
    /// Offsets in the registry: the list's lock word (1 while taken) and its first entry.
    pub lock_at: usize,
    pub first_at: usize,
    /// The first array's count and its records (48 bytes each, the key at `KEY_AT`): one of the entry's is taken out,
    /// the last put in its place.
    pub records_count_at: usize,
    pub records_at: usize,
    /// The second array's: one of the entry's stays, its key made -1.
    pub marked_count_at: usize,
    pub marked_at: usize,
    pub marked_size: usize,
    pub marked_key_at: usize,
}

impl Unsubscribe {
    pub const RECORD: usize = 0x30;
    pub const KEY_AT: usize = 0x24;
}

/// The two of the build in [`hooks`] (a constant: a replacement has no other way to know which list it stands for).
pub const UNSUBSCRIBES: [Unsubscribe; 2] = [
    Unsubscribe {
        // push rax; mov r8d, 1.
        function: Function { rva: 0x507_F850, entry: Code::new(7, 0x11e2_044a_70a9_8827), rip_relative: &[] },
        whole: Code::new(0x131, 0x83fc_01b3_d105_a9a5),
        lock_at: 0x4C,
        first_at: 0x40,
        records_count_at: 0x24,
        records_at: 0x28,
        marked_count_at: 0x34,
        marked_at: 0x38,
        marked_size: 0x28,
        marked_key_at: 0x24,
    },
    Unsubscribe {
        function: Function { rva: 0x540_25C0, entry: Code::new(7, 0x11e2_044a_70a9_8827), rip_relative: &[] },
        whole: Code::new(0x135, 0xc582_2182_1305_bc73),
        lock_at: 0x7C,
        first_at: 0x70,
        records_count_at: 0x54,
        records_at: 0x58,
        marked_count_at: 0x64,
        marked_at: 0x68,
        marked_size: 0x50,
        marked_key_at: 0x48,
    },
];

/// One of the title's two small pools of slots (`apps/leonida` `slot_pools.rs`): a 64-bit word with a bit for each free
/// slot, and the slots.
#[derive(Debug, Clone, Copy)]
pub struct SlotPool {
    /// Takes the lowest free slot: no arguments, its address. The entry is what a replacement writes over.
    pub take: Function,
    /// The whole of it.
    pub whole: Code,
    /// Gives a slot back: its address. As above.
    pub give: Function,
    pub give_whole: Code,
    /// Offsets in the image: the word, and the first slot.
    pub free: usize,
    pub slots: usize,
    pub stride: usize,
    pub count: u32,
}

/// The two of the build in [`hooks`] (a constant: a replacement has no other way to know which pool it stands for): the
/// events the batches of jobs are waited for with, and locks. The title's set-up frees 40 and 16 of them.
pub const SLOT_POOLS: [SlotPool; 2] = [
    SlotPool {
        // mov rax, [rip + ...].
        take: Function { rva: 0x55D_43A0, entry: Code::new(7, 0x07c2_6fc7_512e_9dea), rip_relative: &[3] },
        whole: Code::new(48, 0xef36_c9a9_4fd7_0874),
        // lea rax, [rip + ...].
        give: Function { rva: 0x503_0CD0, entry: Code::new(7, 0x2cda_9ea7_3ca8_76bd), rip_relative: &[3] },
        give_whole: Code::new(31, 0x1d0f_8259_0675_a75f),
        free: 0x9FE_5F00,
        slots: 0x9FE_5BC0,
        stride: 8,
        count: 40,
    },
    SlotPool {
        take: Function { rva: 0xAD_5DB0, entry: Code::new(7, 0xd0c4_8284_7f5b_b83f), rip_relative: &[3] },
        whole: Code::new(55, 0xccfd_5ed6_4f72_9824),
        give: Function { rva: 0x44_8320, entry: Code::new(7, 0xc71b_ca11_bfc1_6d76), rip_relative: &[3] },
        give_whole: Code::new(37, 0x72f6_2cac_8b61_b570),
        free: 0x9FE_5F08,
        slots: 0x9FE_5D00,
        stride: 0x20,
        count: 16,
    },
];

/// The copy of the phone's photo, called right after its shutter flash is drawn over the same image (`apps/leonida`
/// `photo_flash.rs`).
#[derive(Debug, Clone, Copy)]
pub struct PhotoFlash {
    /// In the same pass, the load of the flash's colour from the pass's state (`rdi`), whose fourth float at
    /// [`Self::ALPHA`] is its alpha. (Not a function: only compared.)
    pub colour: Function,
    /// The copy, with that state in `rdi` still.
    pub copy: CallSite,
}

impl PhotoFlash {
    /// The flash's alpha in the pass's state.
    pub const ALPHA: usize = 0x1_0FEC;
}

/// The further points a vehicle's distances to the cameras are worked out from: a list on the heap that one function
/// adds to every frame, and that another copies now and then into 256 floats on its stack (`apps/leonida`
/// `detail_points.rs`).
#[derive(Debug, Clone, Copy)]
pub struct DetailPoints {
    /// The function that copies them and empties the list, whole. (Only compared.)
    pub reader: Function,
    /// What adds a point: from the load of `rdx` ahead of [`Self::room`] to the jump behind it. (Not a function.)
    pub around: Function,
    /// In there, `mov eax, [rbp + COUNT]` and `cmp eax, [rbp + ROOM]`: the list's owner in `rbp`.
    pub room: Function,
}

impl DetailPoints {
    /// In the owner: how many the list has room for, how many it has, and where they are.
    pub const ROOM: usize = 0x4C8;
    pub const COUNT: usize = 0x4CC;
    pub const POINTS: usize = 0x4D0;
}

/// The title's pool of jobs it hands to its workers, where it is found empty and where a job goes back (`apps/leonida`
/// `spare_jobs.rs`).
#[derive(Debug, Clone, Copy)]
pub struct SpareJobs {
    /// From the look at the pool's head to the end of the wait for a job. (Not a function: only compared.)
    pub taking: Function,
    /// The wait's first instruction, `mov [rsp + 0x28], r14`: the pool in `r12`, the request in `rsi`.
    pub empty: Function,
    /// Where the title goes on with its job in `rbx`.
    pub taken: usize,
    /// What gives a job (`rsi`) back to the pool. (Not a function: only compared.)
    pub giving: Function,
    /// Its first instruction, the load of the pool into `rcx`.
    pub give: Function,
    /// Where the title goes on once it is back.
    pub given: usize,
    /// The offset in the image of the pool's address.
    pub pool: usize,
}

impl SpareJobs {
    /// In a request's flags (at 8): the caller wants the job's number in the pool as well.
    pub const NUMBERED: u8 = 0x10;
    /// The bytes of a job, and where the pool has them.
    pub const JOB: usize = 0x130;
    pub const STRIDE: usize = 8;
}

/// [`SpareJobs`] of build 1.0.2.1.
pub const SPARE_JOBS: SpareJobs = SpareJobs {
    taking: Function { rva: 0x5_4907, entry: Code::new(318, 0x5c43_1f12_c146_c554), rip_relative: &[] },
    empty: Function { rva: 0x5_4982, entry: Code::new(5, 0x47bc_5304_92b6_955a), rip_relative: &[] },
    taken: 0x5_4A45,
    giving: Function { rva: 0x256_FD63, entry: Code::new(146, 0xc6fa_acce_a9ba_8bfa), rip_relative: &[] },
    give: Function { rva: 0x256_FD63, entry: Code::new(7, 0xa836_f32e_8666_918a), rip_relative: &[3] },
    given: 0x256_FDF5,
    pool: 0x764_A8F0,
};

/// A search in the title's table of what a frame draws that has no end where there is nothing to find (`apps/leonida`
/// `list_search.rs`). Every other search of the table ends at a group with a place never used.
#[derive(Debug, Clone, Copy)]
pub struct ListSearch {
    /// The function, whole.
    pub whole: Function,
    /// The jump with which it goes on to the next group (`eax`, counted up right before), and the look it goes back to.
    pub next: usize,
    pub look: usize,
    /// Its own way out, with nothing done.
    pub leave: usize,
}

impl ListSearch {
    /// The jump's five bytes.
    pub const fn jump(&self) -> [u8; 5] {
        CallSite { rva: self.next, target: self.look }.jump_bytes()
    }
}

/// How the title makes an entry of the pool a clearing of the world walks (`apps/leonida` `late_mark.rs`): it marks the
/// place as taken before the entry is made.
#[derive(Debug, Clone, Copy)]
pub struct LateMark {
    /// The function, whole.
    pub whole: Function,
    /// The mark: two loads from the pool and the `or` into the place's word. (Not a function: what a patch takes out.)
    pub mark: Function,
    /// The last step: `(at, number)`, a store.
    pub last: CallSite,
    /// The offset in the image of the pool's address.
    pub pool: usize,
}

/// Two steps of the title's graph of a frame's simulation that do not wait for each other: one places people in the world,
/// one clears it (`apps/leonida` `world_clear.rs`). (Only `asks` is changed; the rest is compared.)
#[derive(Debug, Clone, Copy)]
pub struct WorldClear {
    /// Where the function that makes the graph puts the placing's step in its frame, and the call behind it.
    pub placing: Function,
    /// How far up its frame that is.
    pub kept: u32,
    /// The making of the clearing's step, up to the load behind [`Self::asks`].
    pub clearing: Function,
    /// The call that asks for the step just made: of `current`.
    pub asks: CallSite,
    /// `(step, 1)`: the step on top of the stack waits for this one too.
    pub waits_for: Function,
    /// `() -> step`: the one on top of the stack.
    pub current: Function,
}

/// The pool of what the title's streaming knows of each texture, made once, of a fixed count (`apps/leonida`
/// `texture_room.rs`). The title stops itself where a take finds it empty (`+0x3E425DA`).
#[derive(Debug, Clone, Copy)]
pub struct TexturePool {
    /// The one call of what makes it: `(pool, count, bytes of a record)`.
    pub made: CallSite,
    /// The records the title asks for, and the most there can be: an index is 16 bits, the highest few are marks, and the
    /// table made after it from the same count is `table_more` longer.
    pub stock: u32,
    pub most: u32,
    pub table_more: u32,
    /// Where that table's length is worked out: `table_more`, then the pool's own count added to it.
    pub table_made: usize,
}

/// Where a tree gives way to its flat stand-in (`apps/leonida` `trees.rs`).
#[derive(Debug, Clone, Copy)]
pub struct Trees {
    /// How many times as far at each of the four qualities: four numbers of 32 bits, and what stands there.
    pub factors: usize,
    pub stock: [f32; 4],
}

/// The title's request to clear its light cache (`apps/leonida` `light_cache.rs`).
#[derive(Debug, Clone, Copy)]
pub struct LightCache {
    /// `mov byte [flag], 1`, the request: it writes the byte behind the flag instead, which says that the last frame had a
    /// loading screen.
    pub asks: Load,
    /// `cmp [that byte], bl`, by which each frame's preparation decides whether the cache is cleared. It is only compared.
    pub decides: Function,
}

/// A callback of the title's frame reset that makes a pass's states again from the pass's render target and its effect, and
/// reads through both without a look (`apps/leonida` `reset_pass.rs`).
#[derive(Debug, Clone, Copy)]
pub struct ResetPass {
    /// Takes nothing; nobody uses what it returns.
    pub pass: Function,
    /// The pointers to the target and to the effect.
    pub target: Loaded,
    pub effect: Loaded,
}

/// A global of the title that holds a pointer, and an instruction that loads it: a `mov` of seven bytes, the distance to the
/// global from its fourth on. It is compared before the global is read.
#[derive(Debug, Clone, Copy)]
pub struct Loaded {
    pub at: usize,
    pub by: usize,
}

impl Loaded {
    /// Where the distance is in the image, and what it is.
    pub const fn distance(&self) -> (usize, [u8; 4]) {
        (self.by + 3, (self.at.wrapping_sub(self.by + 7) as u32).to_le_bytes())
    }
}

/// Two questions of the title as what was fixed to an object that broke goes over to its other half (`apps/leonida`
/// `broken_halves.rs`).
#[derive(Debug, Clone, Copy)]
pub struct BrokenHalves {
    /// `(skeleton, number, out) -> record` of the first half: the bone a thing is fixed to. The one call of it.
    pub bone: CallSite,
    /// The function, whole.
    pub bone_code: Function,
    /// `(skeleton, out, name)` of the other half: the bone of that name.
    pub named: CallSite,
    pub named_code: Function,
    /// `(part, object, number, kind) -> made`: what moves one part of an object, by the bone of the same number. The one
    /// call of it; its caller takes "not made" for an answer.
    pub part: CallSite,
    pub part_code: Function,
    /// `(the object's, its own) -> skeleton`, as `part` asks for it.
    pub skeleton: Function,
    /// Other calls of `bone` with a number nobody compared with how many there are, whose callers have no word for "none".
    pub unsure: &'static [usize],
    /// Those whose callers have one: a bone without a name, or with nothing below it.
    pub unsure_or_none: &'static [usize],
    /// `(skeleton, number)`, no result: something is noted for a bone of the other half, by the number its name has in the
    /// first one.
    pub noted: CallSite,
    /// `(skeleton, 1, (table, its length), who has the list, 0)`: the places of all bones go into a table on the stack, one for
    /// each. The caller then reads it by the numbers in the list, which nobody compared with the length.
    pub places: CallSite,
}

/// A hit nobody survives, and the part of an object it needs without a look at whether it is there (`apps/leonida`
/// `missing_part.rs`).
#[derive(Debug, Clone, Copy)]
pub struct MissingPart {
    /// `(object, flag, hit)`, no result.
    pub hit: Function,
    /// `(what was kept for it)`, no result: work put off, which looks for the part itself and then calls `hit`.
    pub put_off: Function,
    /// `(number) -> part`, or null; whole.
    pub part: Function,
    /// Asks for a part to be made: `(maker, object, kind, part, 1, 1, 1, 1, 5)`, no result.
    pub ask: Function,
    /// The pointer to the maker, as `hit` loads it.
    pub maker: Loaded,
}

/// The collection of the scripts' objects as a session ends (`apps/leonida` `script_end.rs`), between the scripts' end
/// and that of the pools the objects are in.
#[derive(Debug, Clone, Copy)]
pub struct ScriptEnd {
    /// The calls around it, one after the other.
    pub around: Function,
    /// The one call of it there.
    pub once: CallSite,
    /// The collection, whole: no arguments, `al` whether any object had something to do at its end.
    pub collect: Function,
}

/// Whether a cutscene plays (`apps/leonida` `cutscene_question.rs`): the title looks up the script that runs and reads
/// through what it finds, which is nothing while the world loads.
#[derive(Debug, Clone, Copy)]
pub struct CutsceneQuestion {
    /// `() -> u8`.
    pub asked: Function,
    /// `(*mut u32)`: the number of the script that runs on this thread.
    pub number: Function,
    /// `(number) -> what the title keeps of it`, 0 for none.
    pub script: Function,
    /// A pointer it looks at first: with one there the answer is yes, and no script is looked up.
    pub there: usize,
}

/// The title's sets of state records, whose sizes are 16-bit
/// (`apps/leonida` `record_sets.rs`).
#[derive(Debug, Clone, Copy)]
pub struct RecordSets {
    /// Adds a record of kind 0x1A (0x30 bytes) to the set in `rcx`: the only
    /// function that makes that kind, which a new record never replaces.
    pub push: Function,
    /// The same function's code up to the call that takes the record's room
    /// (its kind and size are in it); compared, not changed, like the rest.
    pub push_code: Function,
    /// Drops the record in `rcx`: gives back what it holds and makes its
    /// kind 0.
    pub drop_record: Function,
    /// Takes the dropped records out of the set in `rcx`.
    pub close_gaps: Function,
    /// Where a set's new capacity, worked out in 32 bits, is stored in 16.
    pub capacity_store: Function,
}

impl RecordSets {
    /// The code relied on, beside the entry that is hooked.
    pub fn code(&self) -> [Function; 4] {
        [self.push_code, self.drop_record, self.close_gaps, self.capacity_store]
    }
}

/// The render side's water pass and the turn of the two lists it adds to
/// (`apps/leonida` `water_order.rs`).
#[derive(Debug, Clone, Copy)]
pub struct WaterOrder {
    /// The one call of the water pass, and the call right after it.
    pub pass: CallSite,
    pub after_pass: CallSite,
    /// Turns the lists of what stirs the water over, once a frame, on a job
    /// worker: a function of the lists' address.
    pub turn: Function,
}

/// The title's software occlusion (`apps/leonida` `occlusion_stats.rs`): the three functions that
/// rasterise large objects' stand-ins, on its job workers, to find what they hide.
#[derive(Debug, Clone, Copy)]
pub struct Occlusion {
    /// Puts a mesh's triangles in the twelve tiles of a picture: `(picture, vertices, indices,
    /// index count, vertex count, whether to clip)`, no result.
    pub bin_mesh: Function,
    /// Fill a tile with the small and with the large triangles put in it: `(their numbers, how
    /// many, the triangles, the tile's depth, the tile's place)`, no result.
    pub small: Function,
    pub large: Function,
}

/// The title's weather (`apps/leonida` `weather.rs`): its update and what it keeps.
#[derive(Debug, Clone, Copy)]
pub struct Weather {
    /// Once a frame, on the title's own thread: the weather type there was, the one that comes and
    /// how far it has, from the season's schedule. No argument and no result.
    pub update: Function,
    pub state: WeatherState,
    pub rain: RainPlaces,
    pub ground: GroundPlaces,
    pub schedule: WeatherSchedule,
}

/// The title's schedule of its weather, and what scripts put in its place (`apps/leonida`
/// `weather/schedule.rs`).
#[derive(Debug, Clone, Copy)]
pub struct WeatherSchedule {
    /// One step of a change of weather over time: `(may it end: u8) -> whether it is at its end: u8`.
    pub timed_step: Function,
    /// What lets a held weather go: no argument.
    pub let_go: Function,
    /// Where a weather is in the season's days: `(type, *days away, *part of a day away) -> found: u8`.
    pub look_up: Function,
    /// The schedule goes on from a weather: `(type, whether another may come if it is not found: u8)`.
    pub hand_over: Function,
    /// What the weather is in some hours: `(hours: f32, *what)`.
    pub ahead: Function,
    /// The day before one: `(*[set, season, day]) -> the day's record`.
    pub day_before: Function,
    /// Reads the clock and the season from a save: `(*save) -> u64`.
    pub loaded: Function,
    /// Where a script's change over time is started: held whatever the script said (`mov r8b, 1`),
    /// for what it said (`mov r8b, bl`).
    pub timed: Load,
    pub calls: WeatherCalls,
    /// The type a change over time goes to (i32, -1 for none), how long it is and what is left of it
    /// (f32, ms), and whether it is held at its end (u8).
    pub over: usize,
    pub over_length: usize,
    pub over_left: usize,
    pub over_held: usize,
    /// The way back to the schedule is under way (u8), the weather is stopped as it is (u8), and the
    /// two types a script mixes itself (i32, -1 for none).
    pub returning: usize,
    pub stopped: usize,
    pub mixed: [usize; 2],
    /// Until when the schedule waits (i32, seconds since 1970; 0 for no wait), and what it was moved
    /// by: days (i32) and a part of one (f32).
    pub wait_until: usize,
    pub moved_days: usize,
    pub moved_time: usize,
    /// The clock's date (eight i32) and the last frame's length (f32, s).
    pub clock: usize,
    pub frame_time: usize,
    /// The sets of seasons and the days: pointer and count (u16).
    pub sets: usize,
    pub sets_count: usize,
    pub days: usize,
    pub days_count: usize,
    /// The season there is: its set and its place in it (u32 each).
    pub set: usize,
    pub season: usize,
    /// The title's locks of its scripts and of its weather.
    pub script_lock: usize,
    pub weather_lock: usize,
    /// The table of what the story has reached: its size (u32) and its pointer.
    pub story_slots: usize,
    pub story_table: usize,
    /// What the story has reached by its name's hash, and the set and the season that go with it, the
    /// last one first.
    pub story: [(u32, u32, u32); 5],
}

/// Functions of the title's the schedule's hooks call, as offsets in the image.
#[derive(Debug, Clone, Copy)]
pub struct WeatherCalls {
    /// Takes and gives back a lock: `(*lock)`.
    pub lock: usize,
    pub unlock: usize,
    /// Whether the story has reached a point: `(hash) -> u8`.
    pub story_has: usize,
    /// `(hash of the set's name, hash of the season's)`, under the weather's lock.
    pub set_season: usize,
    /// Lets the held weather go at once: no argument.
    pub clear: usize,
    /// `(*date, 1970) -> i32`.
    pub seconds_since: usize,
    pub days_since: usize,
    /// `(*date, how many)`.
    pub add_days: usize,
    pub add_seconds: usize,
}

/// Offsets in the image of what the title keeps of its weather.
#[derive(Debug, Clone, Copy)]
pub struct WeatherState {
    /// How many weather types there are (u32) and the pointer to their records.
    pub types_count: usize,
    pub types: usize,
    /// The type there was and the one that comes (i32: -1 for none), and how far it has (f32, 0 to 1).
    pub before: usize,
    pub coming: usize,
    pub blend: usize,
    /// The type held until it is let go (i32, -1 for none).
    pub held: usize,
    /// The type put in the place of both once the schedule has been looked at (i32, -1 for none).
    pub instead: usize,
    /// 1 during a mission (u8).
    pub on_mission: usize,
    /// Pointer to what keeps the atmospheres missions and cutscenes ask for. How many are in force
    /// is a u32 at +4.
    pub atmospheres: usize,
}

/// Offsets in the image of what the title's rain effect works from, once a frame
/// (title+0xE5F880).
#[derive(Debug, Clone, Copy)]
pub struct RainPlaces {
    /// Three floats for the title's scripts: the drops, the mist, the snow. One that is 0 or more
    /// goes before what the title works out; negative for none. And the first two as they were, kept
    /// while the title shows a still scene (title+0x336E6D0) and put back after it.
    pub asked: usize,
    pub asked_kept: usize,
    /// In the time cycle's values of the moment (f32): the rain; what is not 0 where the rain is
    /// the clouds' ([`Self::clouds`]) instead; two that stop the rain when above 0.
    pub cycle: usize,
    pub from_clouds: usize,
    pub stops: [usize; 2],
    /// Two grids of [`Self::CELLS`] cells of 8 bytes around the camera, one read while the other is
    /// written: the card works them out with the clouds and the title reads them back each frame.
    /// A cell's rain is its byte [`Self::CELL_RAIN`].
    pub clouds: usize,
    /// How hard the effect makes it rain at the camera (f32): what wets the ground.
    pub level: usize,
    /// Pointer to the camera's state (u32), and the state the title makes no rain of its own in.
    pub camera: usize,
    pub camera_dry: u32,
}

impl RainPlaces {
    pub const CELLS: usize = 1024;
    pub const CELL_RAIN: usize = 2;
}

/// The wet ground (`apps/leonida` `weather/ground.rs`): offsets in the image, all of f32.
///
/// The ground's wetness on screen is a map of 32 km around the camera the card keeps, wetter each
/// frame where the clouds rain and drier everywhere, held between two limits of the time cycle's.
/// The title has one amount more, for the whole place, worked out by the processor once a frame
/// from the drops (title+0xD74BF0, title+0xD74D60) between the same limits: people, sounds and
/// the passes that draw puddles' ripples go by that one.
#[derive(Debug, Clone, Copy)]
pub struct GroundPlaces {
    /// Once a frame, with nothing being recorded: copies the time cycle's values to those the
    /// frame is drawn with. No argument and no result.
    pub handed_over: Function,
    /// In the time cycle's values of the moment: the least and the most the ground is wet, the
    /// least and the most the puddles are full.
    pub limits: [usize; 4],
    /// The processor's amounts before the limits: wet, puddles.
    pub kept: [usize; 2],
    /// The same two as the title's scripts ask for them; negative for none.
    pub asked: [usize; 2],
    /// In the time cycle's values too, what the map goes by: how much of the clouds rains, then
    /// its paces a second, wet, dry again, puddles full, empty again.
    pub map: [usize; 5],
}

/// The hooks of one build.
#[derive(Debug, Clone, Copy)]
pub struct Hooks {
    /// BLAKE3 of the original executable, hex.
    pub blake3: &'static str,
    pub pieces: Option<Pieces>,
    pub streamed: Option<StreamedChunks>,
    pub stream_pager: Option<StreamPager>,
    pub stream_thread: Option<StreamThread>,
    pub render_phases: Option<RenderPhases>,
    /// `frame_render_phases_create()`: builds every render phase once, in
    /// the session start that follows the start press. Its constructors
    /// create the title's second batch of pipelines, and it ends by
    /// waiting for all its pipeline jobs (`shd_pso_jobs_wait_all`).
    pub render_phases_create: Option<Function>,
    /// `frame_game_state_ingame_tick_q(state)`: one frame of the game in
    /// play, on the title's update thread, called by its state machine
    /// with the state object alone. It runs the tick's job graph (the pads
    /// are read in it, then the game updates), waits for the render thread
    /// and builds the frame's draws. The loading screen does not come
    /// through it.
    pub ingame_tick: Option<Function>,
    /// `frame_post_frame_token(token)`: the render thread, at the start of
    /// each of its frames (`frame_new_gpu_frame_q`, its one caller), posts
    /// the frame's token item to the submit thread. `token` is 0 for a
    /// frame whose record has none: the submit thread then runs the item as
    /// `WaitFrameEventX(origin)`. A record that has its token passes it,
    /// and the item makes no device call.
    pub post_frame_token: Option<Function>,
    pub fence_wait: Option<FenceWait>,
    /// The loops of [`FenceWait::wait`], the only code of the title's that waits so.
    pub wait_pairs: &'static [WaitPair],
    pub global_tables: Option<GlobalTables>,
    pub descriptor_tables: Option<DescriptorTables>,
    pub wcheap: Option<WcHeapWrites>,
    pub upscaler_mode: Option<UpscalerMode>,
    pub capacities: Option<Capacities>,
    /// The title's 16-bit range allocator: its slot ensure wrapped in the
    /// allocator's own lock, and its free-node check made to reject the -1
    /// link (issue #395, `apps/leonida` `hooks.rs` `range_allocator`).
    pub range_allocator: Option<RangeAllocator>,
    /// More recording threads than the build's five (`crate::subrender`).
    pub subrender: Option<&'static crate::subrender::Subrender>,
    pub job_pool: Option<JobPool>,
    pub pool_take: Option<PoolTake>,
    pub child_guard: Option<ChildGuard>,
    pub unsubscribes: Option<[Unsubscribe; 2]>,
    pub slot_pools: Option<[SlotPool; 2]>,
    pub list_search: Option<ListSearch>,
    pub photo_flash: Option<PhotoFlash>,
    pub detail_points: Option<DetailPoints>,
    pub spare_jobs: Option<SpareJobs>,
    pub late_mark: Option<LateMark>,
    pub world_clear: Option<WorldClear>,
    pub texture_pool: Option<TexturePool>,
    pub reset_pass: Option<ResetPass>,
    /// Where the title stores how far a drawable came since its last frame, for what its rays hit (`apps/leonida`
    /// `first_move.rs`): `eax` the way packed, `rdi` the drawable, `rsi` its old matrix. (Not a function: the one
    /// instruction a stub stands in for.)
    pub way_stored: Option<Function>,
    pub broken_halves: Option<BrokenHalves>,
    pub missing_part: Option<MissingPart>,
    pub script_end: Option<ScriptEnd>,
    pub cutscene_question: Option<CutsceneQuestion>,
    /// `() -> i32`: the frame rate the title runs for, as the command of the scripts that answers it asks (`apps/leonida` `script_rate.rs`).
    pub script_rate: Option<CallSite>,
    pub record_sets: Option<RecordSets>,
    pub water_order: Option<WaterOrder>,
    pub occlusion: Option<Occlusion>,
    pub weather: Option<Weather>,
    pub viewports: Option<Viewports>,
    /// `xmem_alloc_wc_256_or_break(size) -> address`: a block of ray-tracing structure memory
    /// from the write-combined heap (it calls `xmem_alloc_bvh_q(size, 1)` and breaks on a null
    /// return). Its callers: the structure arena's block (`xmem_bvh_arena_create_q`), each top
    /// level's block (`gbuf_rtobj_create_instance_rings_q`), the cube's and the quad's
    /// (`rt_make_single_geometry_bvh_record_q`). Its entry displaces the frame's allocation and
    /// `mov dl, 1`; the relative call after them cannot be displaced. Detoured with
    /// `bvh_free`, or neither is.
    pub bvh_alloc: Option<Function>,
    /// `xmem_free_bvh(memory)`: gives the memory of a ray-tracing structure back (to the
    /// structure arena when the arena's owns entry says it holds it, else to the
    /// write-combined heap); every caller delays it past the GPU's last use. Its callers are
    /// reached through a jump to it.
    pub bvh_free: Option<Function>,
    /// Offset in the image of `g_mem_bvh_arena_q`: the ray-tracing structure arena, an
    /// allocator object (null before it is made and after the device's end) whose vtable entry
    /// +0x48 takes (this, address) and returns, under a lock of the title's, the size of the
    /// range it handed out there, 0 for an address it did not hand out, and entry +0xC0 (this,
    /// address) whether the address lies in its block (`leonida_gpu::bvh`).
    pub bvh_arena: Option<usize>,
    /// Offset in the image of `g_mem_bvh_alloc_fail_count_q`: two qwords counting the title's
    /// failed allocations of structure memory (read by diagnostics builds).
    pub bvh_alloc_fail: Option<usize>,
    /// `desc_view_pool_free(slot)`: gives a slot of the view heap's pool of
    /// single views back by storing the free list's link into the first
    /// dword of the slot's 32-byte record; no device call. The only writer
    /// of the free list besides the pool's init and its alloc; its callers
    /// reach it through a jump and a tail call.
    pub view_pool_free: Option<Function>,
    /// `tex_stream_band_from_thresholds(d2, thresholds, n, scale) -> band`
    /// (xmm0, rdx, r8d, xmm3; the band in eax): the first `i` below `n`
    /// with `thresholds[i] > d2 * scale` (an unordered compare is not
    /// above), else `n`, through the byte table {3, 2, 1, 0, 0, 0, 0, 0}.
    /// A leaf, and the one place every streamed texture's band is chosen
    /// but for `stream_band_near`: its five callers are the entity, sized,
    /// type-2 and drawable request paths, which cap the result by the view
    /// afterwards. Replaced whole (`apps/leonida` `hooks.rs`
    /// `stream_band`).
    pub stream_band: Option<Function>,
    /// Where the entity path answers 3, the finest band, by itself: some
    /// part of the entity is nearer than the first threshold (divided by
    /// the scale). It has the distance in xmm1 and its registers back, and
    /// so goes on, with the distance in xmm0, to where the path's other
    /// ways out put the arguments together and jump to `stream_band`.
    pub stream_band_near: Option<Load>,
    pub settings: Option<SettingsManager>,
    /// The title's world LOD scale and the metres global beside it, which
    /// the object detail distance holds (`apps/leonida` `hooks.rs`
    /// `lod_scale`).
    pub lod_scale: Option<LodScale>,
    pub copy_back: Option<CopyBack>,
    pub mip_counts: Option<MipCounts>,
    pub video_planes: Option<VideoPlanes>,
    pub heap_events: Option<HeapEvents>,
    pub rain_height_range: Option<RainHeightRange>,
    pub instance_list: Option<InstanceList>,
    pub draw_record_room: Option<DrawRecordRoom>,
    /// The heap of the materials' constants (`apps/leonida` `constant_room.rs`).
    pub constant_room: Option<ConstantRoom>,
    pub speech: Option<Speech>,
    pub audio_mix_unlock: Option<AudioMixUnlock>,
    pub spatial_audio_init: Option<SpatialAudioInit>,
    pub first_person: Option<FirstPerson>,
    pub first_person_lens: Option<FirstPersonLens>,
    /// The two exposure profiles that darken the picture's edges while
    /// aiming and at speed (`apps/leonida` `hooks.rs` `no_vignette`).
    pub no_vignette: Option<NoVignette>,
    /// Where the title makes its post-processing settings from the frame's values, and which of those
    /// are the permanent vignette's and the screen gradient's (`apps/leonida` `dark_edges.rs`).
    pub picture_values: Option<PictureValues>,
    /// Where the title works out the height of the black bars of its cutscenes, once a frame
    /// (`apps/leonida` `hooks.rs` `no_letterbox`): the last of the instructions, a `vmulps` by how far
    /// the bars have come in, made a `vxorps` of a register with itself, which is no height.
    pub letterbox: Option<Load>,
    /// The jump to where the title turns the last frame's camera towards this
    /// one's (`apps/leonida` `hooks.rs` `turn_limit`), taken when the turn
    /// between them is above a rate (about 330 degrees a second) times the
    /// frame's time. The motion vectors are made from that last camera: past
    /// the limit they tell only a part of the turn. Made nops of its length,
    /// which is the way of a slower turn.
    pub turn_limit: Option<Load>,
    /// Where the draw of a character's hair works its flags out (`apps/leonida`
    /// `hooks.rs` `hair_sun_shadows`): bit 28, which has an area made for the
    /// sun's hair shadow programs, is set only when `rt_local_shadows` was
    /// above Low at the start. The block's first instructions (a test, its
    /// `je` and a load) become ones that set the bit and jump to where the
    /// block's two ways meet; the rest of it is not reached any more.
    pub hair_sun_shadows: Option<Load>,
    /// The Screen Probes reset's latch of the GI probe spacing (`apps/leonida`
    /// `hooks.rs` `gi_probe_latch`): `cmp r15d, esi; cmovae r15d, esi`, where
    /// `esi` is the selected GI quality row's spacing and `r15d` the spacing
    /// the previous reset kept, keeps the smaller of the two. Once one reset
    /// ran at Ultra (spacing 8), a later one at High (32) keeps 8 while the
    /// probe buffers are sized for 32. The `cmovae` becomes `mov r15d, esi;
    /// nop`: the selected row's spacing, always (the `cmp` and its flags stay).
    pub gi_probe_latch: Option<Load>,
    /// The quality levels of the global illumination, for the reflections' grid and Ultra's ranges.
    pub gi_levels: Option<GiLevels>,
    /// The reflections' tile lists, which stay one after a level that traces on the full grid.
    pub reflection_lists: Option<ReflectionLists>,
    /// The grids of the world's indirect light, which a frame reset makes again and empty.
    pub world_light: Option<WorldLight>,
    /// Where the title asks whether it traces rays.
    pub no_rays: Option<NoRays>,
    /// Where the set-up of the title's glass passes tells glass from the others by the kind of pass alone
    /// (`apps/leonida` `glass_under_water.rs`): `mov eax, esi; or eax, 20h; cmp eax, 2Bh` and the `je` to where glass
    /// gets the default picture behind it. The first three become ones that read the low byte of `edi` as well, which
    /// is not 0 for the pass that was given a copy of the scene; the `je` stays.
    pub glass_under_water: Option<Load>,
    /// The title's request to clear its light cache, which it loses (`apps/leonida` `light_cache.rs`).
    pub light_cache: Option<LightCache>,
    /// Where a tree gives way to its flat stand-in.
    pub trees: Option<Trees>,
    /// The exposure's jump as the player's phone comes out.
    pub phone_exposure: Option<PhoneExposure>,
    /// The far corners of the view, which swing in single precision.
    pub view_corners: Option<ViewCorners>,
    /// Takes the HDR settings: a listener of the settings manager `(the block before, the block now)`, no result
    /// (`apps/leonida` `hdr_peak.rs`).
    pub hdr_settings: Option<Function>,
    /// Offsets in the image of `mov r8d, 10h` (with a 32-bit immediate), the
    /// alignment each function that uploads a constant buffer passes to
    /// the transient pool's allocator for it: the deferred uploads
    /// (`gctx_upload_cbv_slot_impl`, `cctx_upload_cbv_slot_impl_q`), the
    /// immediate ones (`gctx_upload_cbv_now_impl`,
    /// `cctx_upload_cbv_now_impl`) and the ranges the caller fills
    /// (`gctx_fill_cbv_now_impl`, `cctx_fill_cbv_now_impl`). The
    /// allocator aligns from the pool's base, top down, and nothing else
    /// reads the alignment: the view's size is rounded by other code, no
    /// two allocations are taken to be adjacent, and a page that fills
    /// earlier is followed by a new one. With 100h the constants lie on
    /// 256 bytes, which a constant buffer view on the PC must.
    pub constant_alignments: &'static [usize],
    /// How many people and cars the title asks for its streets (`leonida_hle::population`).
    pub population: Option<Population>,
    /// The title's limit on a streamed texture's rising level while the player drives fast (wanted, current, an object
    /// or null; the level in eax), replaced whole (`apps/leonida` `stream_speed.rs`).
    pub stream_speed: Option<Function>,
    /// The pause menu, for a row that leaves the game.
    pub pause_menu: Option<PauseMenu>,
}

const HOOKS: &[Hooks] = &[Hooks {
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    fence_wait: Some(FenceWait {
        wait: Function {
            rva: 0x4FB_0AD0,
            entry: Code::new(16, 0xfbcc_3e99_239a_ff6f),
            rip_relative: &[],
        },
        default_compare: 0x10_A330,
    }),
    wait_pairs: &[
        WaitPair { monitorx: 0x4FB_0BD7, mwaitx: 0x4FB_0C00 },
        WaitPair { monitorx: 0x4FB_0D21, mwaitx: 0x4FB_0D52 },
    ],
    constant_alignments: &[0x4D9_F530, 0x4EE_CCD0, 0x3_78DD, 0x4_C11D, 0x248_D6ED, 0x248_D79D],
    pieces: Some(Pieces {
        create: Function {
            rva: 0x006_DC20,
            // Three pushes.
            entry: Code::new(5, 0x32e7_a4b4_3d7f_319c),
            rip_relative: &[],
        },
        lock: Function {
            rva: 0x512_1690,
            // Three pushes.
            entry: Code::new(6, 0xfe94_e744_7ef0_8d04),
            rip_relative: &[],
        },
        graphics_root_view: Function {
            rva: 0x4F8_0240,
            // Three pushes and the frame's allocation.
            entry: Code::new(7, 0xe38b_79e4_3fe6_f432),
            rip_relative: &[],
        },
        compute_root_view: Function {
            rva: 0x248_FF90,
            // The load of window A's base, RIP-relative.
            entry: Code::new(7, 0x5fbd_8474_58c5_a702),
            rip_relative: &[3],
        },
        bvh_geometry: Function {
            rva: 0x4EE_0430,
            // Three pushes.
            entry: Code::new(5, 0x32e7_a4b4_3d7f_319c),
            rip_relative: &[],
        },
        uav_alias: Function {
            rva: 0x06E_B570,
            // Four pushes.
            entry: Code::new(5, 0x46f5_a6ae_9142_c3da),
            rip_relative: &[],
        },
        loads: &[
            // sub_140033CC0, twice.
            Load { rva: 0x003_3EF9, old: Code::new(4, 0xcaa2_e7da_688b_7c5c), at: 3, to: &[0x38], new: Code::new(4, 0xcaa2_c7da_688b_45fc) },
            Load { rva: 0x003_433E, old: Code::new(4, 0xb522_c7cd_47c4_44d4), at: 3, to: &[0x38], new: Code::new(4, 0xb522_e7cd_47c4_7b34) },
            // sub_1409D3540.
            Load { rva: 0x09D_3995, old: Code::new(4, 0xcaa2_e7da_688b_7c5c), at: 3, to: &[0x38], new: Code::new(4, 0xcaa2_c7da_688b_45fc) },
            // xmem_vglass_draw_vertex_copy_q.
            Load { rva: 0x0EF_5F6F, old: Code::new(4, 0xcaa2_e7da_688b_7c5c), at: 3, to: &[0x38], new: Code::new(4, 0xcaa2_c7da_688b_45fc) },
            // sub_14141F930.
            Load { rva: 0x142_01C5, old: Code::new(4, 0xca9c_2bda_6885_d13a), at: 3, to: &[0x38], new: Code::new(4, 0xca9c_4bda_6886_079a) },
            // sub_1439DAA00.
            Load { rva: 0x39D_B069, old: Code::new(4, 0xb51b_cbcd_47be_2cf2), at: 3, to: &[0x38], new: Code::new(4, 0xb51b_ebcd_47be_6352) },
            // xmem_vglass_entry_draw_vertex_copy_q.
            Load { rva: 0x39D_B2F6, old: Code::new(4, 0xca9f_61da_6888_62d3), at: 3, to: &[0x38], new: Code::new(4, 0xca9f_41da_6888_2c73) },
            // gbuf_thread_ring_draw_all_q.
            Load { rva: 0x3A0_0EFC, old: Code::new(4, 0xcaa2_e7da_688b_7c5c), at: 3, to: &[0x38], new: Code::new(4, 0xcaa2_c7da_688b_45fc) },
            // pass_geom_draw_vb_override_q (displacement at +4).
            Load { rva: 0x43C_5937, old: Code::new(5, 0x73b1_14d0_e332_ab1f), at: 4, to: &[0x38], new: Code::new(5, 0x73b0_f4d0_e332_74bf) },
            // gctx_bind_vpull_vb_and_ib_q.
            Load { rva: 0x4B9_5C27, old: Code::new(4, 0xca9f_61da_6888_62d3), at: 3, to: &[0x38], new: Code::new(4, 0xca9f_41da_6888_2c73) },
            // pass_vfxvbuffer_draw_geom_cb.
            Load { rva: 0x4E9_6CBB, old: Code::new(4, 0xcaa2_e7da_688b_7c5c), at: 3, to: &[0x38], new: Code::new(4, 0xcaa2_c7da_688b_45fc) },
            // sub_144F80120.
            Load { rva: 0x4F8_01C6, old: Code::new(4, 0xcaa2_e7da_688b_7c5c), at: 3, to: &[0x38], new: Code::new(4, 0xcaa2_c7da_688b_45fc) },
            // The compute setter's one caller.
            Load { rva: 0x325_A33B, old: Code::new(4, 0xcaa2_e7da_688b_7c5c), at: 3, to: &[0x38], new: Code::new(4, 0xcaa2_c7da_688b_45fc) },
        ],
        calls: PiecesCalls {
            alloc_gpu_memory: 0x247_4690,
            free_gpu_memory: 0x010_86B0,
            wants_d3d_resource: 0x55A_C2B0,
            check_hresult: 0x4E9_B660,
            view_pool_alloc: 0x006_DE60,
            transient_page_release: 0x4DA_9F50,
            plane_layout: 0x512_1980,
            bits_per_element: 0x4D9_F3C0,
            new_rw: 0x06E_BAA0,
            alias_make_views: 0x06E_B6B0,
            alias_views_release: 0x119_0230,
            buffer_release: 0x4FA_F600,
        },
        globals: PiecesGlobals {
            device: 0x75D_F048,
            device_main: 0x875_9D00,
            resource_iid: 0x63F_A690,
            buffer_desc: 0x615_C080,
            window_a: 0x9E1_DAC0,
            window_size: 0x9E1_DAC8,
            window_b: 0x9E1_DAD0,
            placed_vtable: 0x61E_0350,
            vertex_vtable: 0x65F_6FB0,
        },
        graphics_address_at: 0xDA40,
        graphics_size_at: 0xDA60,
        graphics_dirty_at: 0x24,
        graphics_page_at: 0x4_7A00,
        compute_address_at: 0xDAC0,
        compute_size_at: 0xDAE0,
        compute_dirty_at: 0x1_252C,
    }),
    streamed: Some(StreamedChunks {
        place: Function {
            rva: 0x50F_75C0,
            // The load of window A's base, RIP-relative (then the compare
            // with window B's, a short branch and a return).
            entry: Code::new(7, 0x8b10_3dfc_5ba3_3620),
            rip_relative: &[3],
        },
        release: Function {
            rva: 0x4F8_EB60,
            // The frame's allocation.
            entry: Code::new(7, 0xc1a0_c044_395c_8c52),
            rip_relative: &[],
        },
        release_map: Function {
            rva: 0x4F8_EA40,
            // Five pushes.
            entry: Code::new(7, 0x1ac5_4164_061b_7446),
            rip_relative: &[],
        },
        window_a: 0x9E1_DAC0,
        window_size: 0x9E1_DAC8,
        window_b: 0x9E1_DAD0,
        // Each begins with four pushes (r15, r14, r13, r12).
        vertex_copy_fills: [
            Function { rva: 0x9B_1CC0, entry: Code::new(8, 0x1d8c_6e68_bc55_19d1), rip_relative: &[] },
            Function { rva: 0xF8_33E0, entry: Code::new(8, 0x1d8c_6e68_bc55_19d1), rip_relative: &[] },
            Function { rva: 0x336_1680, entry: Code::new(8, 0x1d8c_6e68_bc55_19d1), rip_relative: &[] },
        ],
    }),
    stream_pager: Some(StreamPager {
        // Four pushes (r15, r14, r13, r12).
        init: Function { rva: 0x1E6_C110, entry: Code::new(8, 0x1d8c_6e68_bc55_19d1), rip_relative: &[] },
        // Four pushes (r14, rsi, rdi, rbx).
        alloc_map: Function { rva: 0x14_C640, entry: Code::new(5, 0x46f5_a6ae_9142_c3da), rip_relative: &[] },
        // Three pushes (r15, r14, r13).
        free_map: Function { rva: 0x4F8_ED40, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        // Four pushes (r14, rsi, rdi, rbx).
        span_encode: Function { rva: 0x4FF_D920, entry: Code::new(5, 0x46f5_a6ae_9142_c3da), rip_relative: &[] },
        // Six pushes (r15, r14, rsi, rdi, rbp, rbx).
        readback_dest: Function {
            rva: 0x97_99E0,
            entry: Code::new(8, 0x98a9_81f6_60ac_e64d),
            rip_relative: &[],
        },
        readback_calls: ReadbackCalls {
            substitute: 0x248_4B20,
            blocks: 0x515_1F10,
            bits: 0x4D9_F3C0,
            getter: 0x97_9BC0,
            set_getter: 0x19_C380,
            copy_wanted: 0x4F6_68F0,
            new16: 0x4F9_7130,
            plain_size: 0x97_9820,
        },
        lock: 0x71B_FAD8,
        lock_fn: 0x4B40,
        unlock_fn: 0x4D9_DAB0,
        used: 0x98D_26D8,
        budget: 0x9C3_E060,
        starved: 0x98D_26D0,
        peak: 0x75D_DB98,
        categories: 0x98D_26E0,
        categories_used: 0x9C3_E120,
        prereserved: 0x71B_F970,
        prereserved_size: 0x71B_F980,
        window_a: 0x9E1_DAC0,
        window_size: 0x9E1_DAC8,
        window_b: 0x9E1_DAD0,
    }),
    stream_thread: Some(StreamThread {
        // Four pushes (r15, r14, r13, r12).
        pass: Function { rva: 0x259_0E60, entry: Code::new(8, 0x1d8c_6e68_bc55_19d1), rip_relative: &[] },
        object: 0x7BC_5D90,
        pool_at: 0xB0,
        quit_at: 0x10,
        flush_at: 0xBBE8,
    }),
    // `push r15`, `push r14`, `push rsi`, `push rdi`; `push rbx` and
    // `sub rsp, 40h` follow.
    render_phases_create: Some(Function { rva: 0x1D8_7EF0, entry: Code::new(6, 0xfece_a944_7f21_9bf1), rip_relative: &[] }),
    // `push rsi`, `sub rsp, 30h`; `mov rsi, rcx` and a call follow.
    ingame_tick: Some(Function { rva: 0x81_2620, entry: Code::new(5, 0xfd28_cb75_7896_35ec), rip_relative: &[] }),
    // `sub rsp, 58h`, `mov rax, cs:g_frame_index`.
    post_frame_token: Some(Function {
        rva: 0x248_44D0,
        entry: Code::new(11, 0xaf4b_2275_390c_0c05),
        rip_relative: &[7],
    }),
    render_phases: Some(RenderPhases {
        // Two loads from the record (`mov edx, [rcx+18h]`, `mov rax,
        // [rcx+8]`); a third and a jump follow.
        invoke: Function { rva: 0x43C_3890, entry: Code::new(7, 0x256e_e5dd_9ba9_6fb7), rip_relative: &[] },
        id: 0x1C,
        names: &[
            (1, "lighting"),
            (2, "radar"),
            (6, "video"),
            (7, "script"),
            (9, "trees"),
            (10, "scene"),
            (11, "scene, water"),
            (15, "scene, post effects"),
            (17, "water surface"),
            (18, "reflection map"),
            (19, "indirect lighting"),
            (21, "paraboloid shadows"),
            (22, "cascade shadows"),
            (23, "cascade shadows 0"),
            (24, "cascade shadows 1"),
            (25, "cascade shadows 2"),
            (26, "cascade shadows 3"),
            (29, "phone"),
            (30, "hud"),
            (31, "front end"),
            (32, "preamble"),
            (33, "terrain virtual texture"),
            (34, "height map"),
            (35, "g-buffer"),
            (38, "ped damage"),
            (40, "rain update"),
            (41, "rain collision map"),
            (43, "mirror reflection"),
            (44, "trail map"),
            (45, "meshlet flush"),
            (46, "ray-traced local shadows"),
            (47, "ray-traced directional shadows"),
            (48, "hair cascade shadows"),
            (59, "lens distortion"),
            (62, "begin of the frame's draws"),
            (64, "end of the frame's draws"),
            (65, "g-buffer, depth prepass"),
            (66, "g-buffer, first"),
            (69, "g-buffer, batch lod"),
            (70, "g-buffer, lod"),
            (73, "g-buffer, cutout"),
            (74, "g-buffer, decals"),
            (76, "g-buffer, trees"),
            (77, "g-buffer, grass"),
            (79, "g-buffer, hair"),
            (82, "g-buffer, last"),
        ],
    }),
    global_tables: Some(GlobalTables {
        // Each begins with four pushes (r15, r14, r13, r12).
        binds: [
            Function { rva: 0x4D_5880, entry: Code::new(8, 0x1d8c_6e68_bc55_19d1), rip_relative: &[] },
            Function { rva: 0x10_2830, entry: Code::new(8, 0x1d8c_6e68_bc55_19d1), rip_relative: &[] },
        ],
        written: 0x765_1190,
        blocks: 62,
    }),
    descriptor_tables: Some(DescriptorTables {
        // Each begins with eight pushes and the frame's allocation; the
        // first four pushes (r15, r14, r13, r12) are displaced.
        fills: [
            Function { rva: 0x4D9_EFD0, entry: Code::new(8, 0x1d8c_6e68_bc55_19d1), rip_relative: &[] },
            Function { rva: 0x4EE_C8E0, entry: Code::new(8, 0x1d8c_6e68_bc55_19d1), rip_relative: &[] },
        ],
        objects: 0x765_0D90,
        count: 124,
        made: 0x765_118C,
        layout_at: 8,
        table_at: 0x10,
    }),
    wcheap: Some(WcHeapWrites {
        ring_lock: Function {
            rva: 0x512_1550,
            // Three pushes and the frame's allocation.
            entry: Code::new(7, 0xe38b_79e4_3fe6_f432),
            rip_relative: &[],
        },
        unlock: Function {
            rva: 0x4E8_ABE0,
            // The lock kept in r8, the load of its unmap resource.
            entry: Code::new(7, 0x87da_dda0_b27d_e8ed),
            rip_relative: &[],
        },
        release: Function {
            rva: 0x4FA_FE10,
            // A push and the frame's allocation.
            entry: Code::new(5, 0xfd28_db75_7896_511c),
            rip_relative: &[],
        },
        ring_fill: Function {
            rva: 0x249_59D0,
            // Three pushes.
            entry: Code::new(6, 0xfe94_e844_7ef0_8eb7),
            rip_relative: &[],
        },
        taken_rings: [
            Function {
                rva: 0x5D1_58A0,
                // Three pushes and the frame's allocation.
                entry: Code::new(10, 0xdcda_5bc0_acad_93ec),
                rip_relative: &[],
            },
            Function {
                rva: 0x22_C990,
                // Four pushes (r15, r14, r13, r12).
                entry: Code::new(8, 0x1d8c_6e68_bc55_19d1),
                rip_relative: &[],
            },
            Function {
                rva: 0x15E_1170,
                // Three pushes and the frame's allocation.
                entry: Code::new(7, 0xe38b_b9e4_3fe7_60f2),
                rip_relative: &[],
            },
            // `gbuf_ring_1498FB580_create`: ring 1498FB580's three members
            // and nothing else; one caller. Its window opens in the game
            // tick and closes before the frame that names the member is
            // recorded.
            Function {
                rva: 0xCB_C970,
                // Three pushes and the frame's allocation.
                entry: Code::new(7, 0xe38b_e9e4_3fe7_b282),
                rip_relative: &[],
            },
        ],
        object_rings: [
            // `gbuf_rec64_ring_create`: the rec64 ring's two members.
            Function {
                rva: 0xCB_BFE0,
                // Two pushes and the frame's allocation.
                entry: Code::new(6, 0x8f00_9f00_e3b4_3033),
                rip_relative: &[],
            },
        ],
        buffer_release: Function {
            rva: 0x4FA_FDB0,
            // A push and the frame's allocation.
            entry: Code::new(5, 0xfd28_7b75_7895_adfc),
            rip_relative: &[],
        },
        watched_rings: WatchedRings {
            // ymmword_147BE0328 (per-entity slots), g_gbuf_ring_14AB56208_q
            // (fire voxel records).
            rings: &[0x7BE_0328, 0xAB5_6208],
            thread_flags: 0x12D8,
            thread_mask: 6,
            // g_frame_game_tick_count, g_frame_tick_count_render_ptr.
            live_counter: 0xABC_E29C,
            snapshot_counter: 0xABC_E2A8,
        },
    }),
    viewports: Some(Viewports {
        // g_frame_viewports_q; g_frame_render_thread +0x58 and +0x5C, as
        // pass_postfx_chain_q picks between them.
        table: 0xA94_BBB0,
        record: 0x730,
        index: [0xA21_0D10, 0xA21_0D14],
        thread_flags: 0x12D8,
        thread_mask: 0x26,
        camera: 0xC0,
        perspective: 0x6D0,
    }),
    subrender: Some(&crate::subrender::SUBRENDER),
    // The take at title+0xC32580. Callers (all four `call` sites found by a scan of every
    // executable section for `e8`/`e9` to it, and no pointer or `lea` of it): title+0x665418,
    // +0x6655F4 and +0x549D228 each `test rax, rax` the result; +0x1BD8CCD returns it from
    // `sub_141BD8C90`, whose only call (+0x1BD8C2A) tests it too.
    pool_take: Some(PoolTake {
        take: Function {
            rva: 0xC3_2580,
            entry: Code::new(8, 0x98a9_81f6_60ac_e64d),
            rip_relative: &[],
        },
        // xor edi, edi; jmp +0xA6 (the null return at +0x3B); int3; xor edi, edi.
        // The `int3` at +0x42 and the first byte of the `xor` after it become `jmp -9`, to
        // `xor edi, edi` at +0x3B; the window's last byte is left as it is. The two branches to
        // the `int3` are the `je` at +0x65 and +0x9F (title+0xC325E3, +0xC3261F). A scan of every
        // executable section for a short or near jmp, jcc or call to +0x42, +0x43 or +0x44 finds
        // only those two: 0 branches to +0x43 or +0x44.
        trap: Load {
            rva: 0xC3_263B,
            old: Code::new(10, 0xad62_df7e_addf_8156),
            at: 7,
            to: &[0xEB, 0xF7],
            new: Code::new(10, 0xdb99_7a7f_58c6_8b7d),
        },
        pool: 0xA9E_C960,
        storage_at: 0x0,
        in_use_at: 0x10,
        head_at: 0x20,
        empty: 0x1_FFFE,
    }),
    child_guard: Some(ChildGuard {
        hand_on: Function { rva: 0xDA_B0EE, entry: Code::new(6, 0xb2a4_7997_c4eb_a353), rip_relative: &[] },
        slot: 0x28,
        hand_on_next: 0xDA_B11F,
        ask: Function { rva: 0xDA_B157, entry: Code::new(5, 0x2f95_67cb_c4a6_d4a9), rip_relative: &[] },
        ask_next: 0xDA_B196,
    }),
    unsubscribes: Some(UNSUBSCRIBES),
    slot_pools: Some(SLOT_POOLS),
    list_search: Some(ListSearch {
        whole: Function { rva: 0x50E_B750, entry: Code::new(881, 0x857e_ebfd_91af_0300), rip_relative: &[] },
        next: 0x50E_B9D3,
        look: 0x50E_B80F,
        leave: 0x50E_B910,
    }),
    photo_flash: Some(PhotoFlash {
        colour: Function { rva: 0x17C_1AA2, entry: Code::new(8, 0xf3a0_5ae2_5ae3_54d9), rip_relative: &[] },
        copy: CallSite { rva: 0x17C_1B25, target: 0x28C_04D0 },
    }),
    detail_points: Some(DetailPoints {
        reader: Function { rva: 0x3D4_3BD0, entry: Code::new(4261, 0xa90d_e379_ac70_d7ca), rip_relative: &[] },
        around: Function { rva: 0x314_BC8F, entry: Code::new(23, 0x8dbe_9061_c726_3d43), rip_relative: &[] },
        room: Function { rva: 0x314_BC94, entry: Code::new(12, 0xf3c7_6adc_5100_a4d1), rip_relative: &[] },
    }),
    spare_jobs: Some(SPARE_JOBS),
    late_mark: Some(LateMark {
        whole: Function { rva: 0xE5_0F40, entry: Code::new(272, 0x55f6_aaf3_37e2_fb0c), rip_relative: &[] },
        mark: Function { rva: 0xE5_0F92, entry: Code::new(11, 0xecac_06d4_b997_eadf), rip_relative: &[] },
        last: CallSite { rva: 0xE5_1040, target: 0x4EA_3F00 },
        pool: 0xA04_EC10,
    }),
    world_clear: Some(WorldClear {
        placing: Function { rva: 0x2E1_DB5F, entry: Code::new(10, 0x20c4_c967_7540_d595), rip_relative: &[] },
        kept: 0x50,
        clearing: Function { rva: 0x2E1_DCFB, entry: Code::new(69, 0x6369_89af_8d60_ba6a), rip_relative: &[] },
        asks: CallSite { rva: 0x2E1_DD38, target: 0x12E_C1F0 },
        waits_for: Function { rva: 0x190_2FD0, entry: Code::new(16, 0xe5bc_0d28_c2ff_5132), rip_relative: &[] },
        current: Function { rva: 0x12E_C1F0, entry: Code::new(16, 0x689c_b5fb_2b8c_34b9), rip_relative: &[] },
    }),
    texture_pool: Some(TexturePool {
        made: CallSite { rva: 0x5DC_1061, target: 0x5B5_5A90 },
        stock: 40_000,
        most: 60_000,
        table_more: 4_096,
        table_made: 0x1D4_B850,
    }),
    reset_pass: Some(ResetPass {
        // push r14, rsi, rdi, rbp.
        pass: Function { rva: 0x577_D3C0, entry: Code::new(5, 0x46f5_a0ae_9142_b9a8), rip_relative: &[] },
        target: Loaded { at: 0x7B9_7610, by: 0x577_D590 },
        effect: Loaded { at: 0x861_5FE8, by: 0x577_D44D },
    }),
    way_stored: Some(Function { rva: 0x8_FBD8, entry: Code::new(6, 0xf436_f8a6_1824_9ffd), rip_relative: &[] }),
    broken_halves: Some(BrokenHalves {
        bone: CallSite { rva: 0x131_A8FA, target: 0x4DA_1090 },
        bone_code: Function { rva: 0x4DA_1090, entry: Code::new(81, 0xee8f_c7b7_89ac_dbc1), rip_relative: &[] },
        named: CallSite { rva: 0x131_A940, target: 0x6_E840 },
        named_code: Function { rva: 0x6_E840, entry: Code::new(52, 0xb33b_ace0_9aa2_bb8f), rip_relative: &[] },
        part: CallSite { rva: 0x269_1D0D, target: 0x269_1D80 },
        part_code: Function { rva: 0x269_1D80, entry: Code::new(189, 0x41d5_0c05_82bf_0f84), rip_relative: &[] },
        skeleton: Function { rva: 0x4E2_5940, entry: Code::new(70, 0xc652_f846_fd31_598a), rip_relative: &[] },
        unsure: &[
            0x6_E9B0, 0x6_EB00, 0x10_A8B3, 0x17_1691, 0x19_3BB7, 0x19_FF44, 0x1A_0030, 0x1A_03BA, 0x1A_04A5,
            0x37_2679, 0x9D_6E10, 0xA8_AF92, 0xC3_2CC9, 0xC3_3833, 0xC3_3954, 0xE4_3205, 0xFB_0351, 0x143_A528,
            0x152_737A, 0x167_9098, 0x16D_0AD1, 0x17A_6B5E, 0x17A_6B6F, 0x19D_03E0, 0x1C3_1866, 0x1C3_1942,
            0x1C3_1DBF, 0x1C3_2300, 0x1C3_2637, 0x1C3_281D, 0x245_4140, 0x245_43D8, 0x250_6DF5, 0x250_6F26,
            0x250_7208, 0x2C8_704D, 0x300_B09C, 0x30D_E410, 0x31B_6D5A, 0x33F_9E34, 0x350_D3A9, 0x3A0_69FD,
            0x3A0_6DB6, 0x3D0_2694, 0x3D0_2BBA, 0x40A_8FD2, 0x40A_92DF, 0x42E_2626, 0x436_FD24, 0x4E3_5039,
            0x4E3_519C, 0x4F5_2893, 0x506_6282, 0x512_6362, 0x518_EB7D, 0x518_F931, 0x528_AB64, 0x532_C6DC,
            0x532_F385, 0x532_F66A, 0x542_B9F3, 0x5BE_7405, 0x5D8_9B1D,
        ],
        unsure_or_none: &[0x40A_EDF2, 0x43C_02BF, 0x43C_034D, 0x522_919C, 0x528_A96E],
        noted: CallSite { rva: 0x208_E91D, target: 0x6_E9F0 },
        places: CallSite { rva: 0x50B_7751, target: 0x3_4860 },
    }),
    missing_part: Some(MissingPart {
        // push r15; push r14; push r12.
        hit: Function { rva: 0x2B8_31E0, entry: Code::new(6, 0xfe94_e844_7ef0_8eb7), rip_relative: &[] },
        // push r15; push r14; push rsi.
        put_off: Function { rva: 0x3BB_31A0, entry: Code::new(5, 0x32e7_a4b4_3d7f_319c), rip_relative: &[] },
        part: Function { rva: 0x504_9640, entry: Code::new(101, 0x7095_d7ef_7fa0_c13e), rip_relative: &[] },
        ask: Function { rva: 0x52_A0C0, entry: Code::new(19, 0x6b6b_f828_8b85_4d55), rip_relative: &[] },
        maker: Loaded { at: 0xAB5_6E30, by: 0x2B8_364F },
    }),
    script_rate: Some(CallSite { rva: 0x3E8_7E6E, target: 0x3EA_F5D0 }),
    script_end: Some(ScriptEnd {
        around: Function { rva: 0x29D_FB5A, entry: Code::new(36, 0x6640_fa8f_53d3_b460), rip_relative: &[] },
        once: CallSite { rva: 0x29D_FB69, target: 0x404_6C20 },
        collect: Function { rva: 0x404_6C20, entry: Code::new(31, 0x4a2b_6165_6a37_3ebe), rip_relative: &[] },
    }),
    cutscene_question: Some(CutsceneQuestion {
        // push r15, r14, rsi, rdi, rbp, rbx; sub rsp, 68h.
        asked: Function { rva: 0x1D7_B380, entry: Code::new(12, 0xc8b2_efc7_6f04_6a20), rip_relative: &[] },
        number: Function { rva: 0x4F6_1F00, entry: Code::new(12, 0xac31_8cd7_8474_3121), rip_relative: &[] },
        script: Function { rva: 0x4F6_1F30, entry: Code::new(15, 0x6161_b995_32fe_619b), rip_relative: &[] },
        there: 0xA9E_CAE0,
    }),
    record_sets: Some(RecordSets {
        // push r14, rsi, rdi, rbx; sub rsp, 28h.
        push: Function { rva: 0x4E4_E010, entry: Code::new(9, 0x1c97_65a5_486c_d103), rip_relative: &[] },
        push_code: Function { rva: 0x4E4_E010, entry: Code::new(29, 0x9fcd_9a71_6d93_8fb7), rip_relative: &[] },
        drop_record: Function { rva: 0x4E4_E790, entry: Code::new(36, 0x71b3_6451_034a_dd64), rip_relative: &[] },
        close_gaps: Function { rva: 0x529_6600, entry: Code::new(48, 0x3c18_5f2e_a2e7_da21), rip_relative: &[] },
        capacity_store: Function { rva: 0x4DA_2EAC, entry: Code::new(9, 0x6fd6_9534_947c_3379), rip_relative: &[] },
    }),
    water_order: Some(WaterOrder {
        pass: CallSite { rva: 0xA8_DE37, target: 0x262_3BD0 },
        after_pass: CallSite { rva: 0xA8_DE3C, target: 0xA7_4F40 },
        // push rsi, rdi; sub rsp, 28h.
        turn: Function { rva: 0x39_5990, entry: Code::new(6, 0x8f01_0f00_e3b4_ee83), rip_relative: &[] },
    }),
    occlusion: Some(Occlusion {
        // The registers saved and the frame's size, up to the call that probes the stack.
        bin_mesh: Function { rva: 0x4DE_9760, entry: Code::new(17, 0x2ad7_c028_80fa_121a), rip_relative: &[] },
        // Up to the first register stored in the frame.
        small: Function { rva: 0x528_36E0, entry: Code::new(17, 0xb864_8fe0_e90b_2264), rip_relative: &[] },
        // The registers saved and the frame's allocation.
        large: Function { rva: 0x528_3BF0, entry: Code::new(19, 0xf97b_bb3d_d92c_82e6), rip_relative: &[] },
    }),
    weather: Some(Weather {
        // push rsi; sub rsp, 50h.
        update: Function { rva: 0x237_0F50, entry: Code::new(5, 0xfd28_6b75_7895_92cc), rip_relative: &[] },
        state: WeatherState {
            types_count: 0xAB4_5E80,
            types: 0xAB4_5EB8,
            before: 0xAB4_6190,
            coming: 0xAB4_6194,
            blend: 0xAB4_6198,
            held: 0xAB4_61CC,
            instead: 0xAB4_6418,
            on_mission: 0x9E4_0E38,
            atmospheres: 0x856_E340,
        },
        rain: RainPlaces {
            asked: 0x9E6_FFD0,
            asked_kept: 0x9E6_FFE0,
            cycle: 0xAB4_A03C,
            from_clouds: 0xAB4_A050,
            stops: [0xAB4_A01C, 0xAB4_A020],
            clouds: 0x848_E070,
            level: 0xAB4_6204,
            camera: 0xA02_D000,
            camera_dry: 2,
        },
        ground: GroundPlaces {
            // sub rsp, 28h; lea rcx, [the values the frame is drawn with].
            handed_over: Function { rva: 0x22_9B00, entry: Code::new(11, 0xeb14_8653_a862_f703), rip_relative: &[7] },
            limits: [0xAB4_9F7C, 0xAB4_9F80, 0xAB4_9F84, 0xAB4_9F88],
            kept: [0xAB4_6220, 0xAB4_622C],
            asked: [0xAB4_6410, 0xAB4_6414],
            map: [0xAB4_9510, 0xAB4_9514, 0xAB4_9518, 0xAB4_9520, 0xAB4_9524],
        },
        schedule: WeatherSchedule {
            // push r14; push rsi; push rdi; push rbx.
            timed_step: Function { rva: 0x237_1B40, entry: Code::new(5, 0x46f5_a6ae_9142_c3da), rip_relative: &[] },
            // mov ecx, [the held type].
            let_go: Function { rva: 0x3EB_8510, entry: Code::new(6, 0x1164_aa11_deeb_93f9), rip_relative: &[2] },
            // push r15; push r14; push r13.
            look_up: Function { rva: 0x237_0A60, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
            // push rsi; push rdi; push rbx; sub rsp, 40h.
            hand_over: Function { rva: 0x237_0C10, entry: Code::new(7, 0xe38b_d9e4_3fe7_9752), rip_relative: &[] },
            // sub rsp, 38h; mov r8, rdx.
            ahead: Function { rva: 0x237_0E40, entry: Code::new(7, 0xc0f6_a314_7206_096a), rip_relative: &[] },
            // mov edx, [rcx]; mov rax, [the sets].
            day_before: Function { rva: 0x237_0F00, entry: Code::new(9, 0x9c8d_cd4c_f3ff_166f), rip_relative: &[5] },
            // push rsi; sub rsp, 20h.
            loaded: Function { rva: 0x288_0D50, entry: Code::new(5, 0xfd28_db75_7896_511c), rip_relative: &[] },
            // mov ecx, eax; mov r8b, 1; call.
            timed: Load {
                rva: 0x3E9_513F,
                old: Code::new(10, 0x2be4_9258_626e_4308),
                at: 2,
                to: &[0x41, 0x88, 0xD8],
                new: Code::new(10, 0xe29e_d42f_7fda_9701),
            },
            calls: WeatherCalls {
                lock: 0x000_4B40,
                unlock: 0x4D9_DAB0,
                story_has: 0x00F_CE80,
                set_season: 0x237_0890,
                clear: 0x237_0E70,
                seconds_since: 0x535_1DC0,
                days_since: 0x535_1DF0,
                add_days: 0x51A_D0A0,
                add_seconds: 0x51A_CFB0,
            },
            over: 0xAB4_61B0,
            over_length: 0xAB4_61B4,
            over_left: 0xAB4_61B8,
            over_held: 0xAB4_61C5,
            returning: 0xAB4_61C6,
            stopped: 0xAB4_61D0,
            mixed: [0xAB4_61E8, 0xAB4_61EC],
            wait_until: 0xAB4_61C8,
            moved_days: 0xAB4_6140,
            moved_time: 0xAB4_6144,
            clock: 0xAB5_CDC0,
            frame_time: 0xABB_EF4C,
            sets: 0xAB4_6538,
            sets_count: 0xAB4_6540,
            days: 0xAB4_6528,
            days_count: 0xAB4_6530,
            set: 0xAB4_6548,
            season: 0xAB4_654C,
            script_lock: 0xAAD_44E0,
            weather_lock: 0xAB4_5E60,
            story_slots: 0x9DF_7A28,
            story_table: 0x9DF_7A30,
            story: [
                (0x9817_5B29, 3, 0),
                (0x47B0_3A5C, 2, 0),
                (0x35C1_167E, 1, 1),
                (0x63F7_F2EB, 1, 0),
                (0x0161_2DBB, 0, 1),
            ],
        },
    }),
    // `cmp byte [flag], 0; je; mov cl, [flag]; ...; jmp +5`, 35 bytes to where its other way begins.
    hair_sun_shadows: Some(Load {
        rva: 0x3B_10A5,
        old: Code::new(35, 0x83b3_063f_e950_cfa6),
        at: 0,
        // mov eax, [rbp-10h]; mov ecx, 10000000h; jmp to title+0x3B10CD; nop.
        to: &[0x8B, 0x45, 0xF0, 0xB9, 0x00, 0x00, 0x00, 0x10, 0xEB, 0x1E, 0x0F, 0x1F, 0x44, 0x00, 0x00],
        new: Code::new(35, 0x56b8_28ad_8650_2670),
    }),
    job_pool: Some(JobPool {
        // `call sub_1450CEF40` at title+0x5ADA160 in `sub_145ADA140`.
        size_lookup: CallSite { rva: 0x5AD_A160, target: 0x50C_EF40 },
        lookup: 0x50C_EF40,
        hash: 0x2B86_8553,
        default: 1,
        pool: 0x99A_AD38,
        element_size_at: 0x8,
        count_at: 0xC,
        in_use_at: 0x10,
        element_size: 0x9660,
    }),
    capacities: Some(Capacities {
        wc_heap: [(0x618_6268, 0x4FD0_0000), (0x618_62B8, 0x8970_0000)],
        wc_heap_allocator: 0x71C_2808,
        // Four pushes and the frame's allocation.
        wc_heap_alloc: Function {
            rva: 0x221_A620,
            entry: Code::new(9, 0x1c97_65a5_486c_d103),
            rip_relative: &[],
        },
        // Three pushes and the frame's allocation.
        wc_heap_free: Function { rva: 0x53E_A000, entry: Code::new(7, 0xe38b_79e4_3fe6_f432), rip_relative: &[] },
        alias_pages: [(0x1D4_88AC, 0xB8, 0x1290), (0x1D4_88B1, 0xBE, 0x2C60)],
        alias_page_table: 0x75E_AEE0,
        alias_page_table_uses: [
            (0x247_3FA1, 11),
            (0x247_4079, 11),
            (0x247_40EC, 11),
            (0x5EB_278D, 8),
        ],
    }),
    // push rsi, rdi, rbp, rbx; sub rsp, 28h; mov ebp, [r8+4]; mov rdi, r8.
    range_allocator: Some(RangeAllocator {
        slot_ensure: Function {
            rva: 0xBC_0380,
            entry: Code::new(15, 0x0adb_d9cd_06d6_8ba9),
            rip_relative: &[],
        },
        lock_object: 0x76B_8E70,
        lock: 0x4B40,
        unlock: 0x4D9_DAB0,
        // cmp word [908F030h], cx; je short (the free node's head check).
        is_free_node_head: Load {
            rva: 0xAD_52DB,
            old: Code::new(9, 0x05fd_0083_04de_abc7),
            at: 7,
            to: &[0x76],
            new: Code::new(9, 0x0603_c083_04e4_5db5),
        },
        capacity: 0x908_F01C,
        watermark: 0x908_F02E,
        head_a: 0x908_F030,
        head_b: 0x908_F032,
    }),
    upscaler_mode: Some(UpscalerMode {
        pick: Function {
            rva: 0x7E_93F0,
            // The frame's allocation and the compare of the caps' guard
            // byte, RIP-relative (an 8-bit immediate after it).
            entry: Code::new(11, 0x6921_6f04_75c6_0d57),
            rip_relative: &[6],
        },
        caps: 0x7B9_846C,
        render_size: Function {
            rva: 0x28E_F680,
            // push r14, rsi, rdi, rbx.
            entry: Code::new(5, 0x46f5_a6ae_9142_c3da),
            rip_relative: &[],
        },
        reset_sizes: Function {
            rva: 0x261_92A0,
            // push rsi; sub rsp, 0x210.
            entry: Code::new(8, 0x42b3_afad_78a7_6468),
            rip_relative: &[],
        },
        reset_request: 0x75D_E420,
    }),
    // sub rsp, 28h; mov dl, 1.
    bvh_alloc: Some(Function { rva: 0x56A_BF90, entry: Code::new(6, 0xefc3_2673_1bef_3ddd), rip_relative: &[] }),
    // A push and the frame's allocation.
    bvh_free: Some(Function { rva: 0xBF_AFB0, entry: Code::new(5, 0xfd28_db75_7896_511c), rip_relative: &[] }),
    bvh_arena: Some(0x842_0808),
    bvh_alloc_fail: Some(0x840_DB20),
    // mov rax, rcx; sub rax, [the pool's base], RIP-relative.
    view_pool_free: Some(Function {
        rva: 0x4FB_0580,
        entry: Code::new(10, 0x718e_8906_fb15_67bc),
        rip_relative: &[6],
    }),
    // test r8d, r8d; jz short (compared only: the function is replaced, not
    // run).
    stream_band: Some(Function { rva: 0x4F5_0520, entry: Code::new(5, 0x193a_2efa_0ae2_de15), rip_relative: &[] }),
    stream_band_near: Some(Load {
        rva: 0x4F5_0211,
        old: Code::new(9, 0x08ff_566d_ec84_fcce),
        at: 0,
        // vmovaps xmm0, xmm1; jmp 4F502EDh.
        to: &[0xC5, 0xF8, 0x28, 0xC1, 0xE9, 0xD3, 0x00, 0x00, 0x00],
        new: Code::new(9, 0x9f2d_bf96_3a6f_8f6d),
    }),
    settings: Some(SettingsManager {
        apply: Function {
            rva: 0x1D7_0C40,
            // push r15, r14, r13, r12, rsi, rdi, rbp, rbx.
            entry: Code::new(12, 0x045a_a609_d2bd_b0de),
            rip_relative: &[],
        },
        // push rsi; sub rsp, 20h.
        update: Function { rva: 0xCA_B420, entry: Code::new(5, 0xfd28_db75_7896_511c), rip_relative: &[] },
        // mov edx, [rcx+840h]; mov al, 1.
        needs_update: Function { rva: 0x4F_6C90, entry: Code::new(8, 0xec2d_96a7_f3ba_748e), rip_relative: &[] },
        current_at: 0x848,
        pending_flag_at: 0x2488,
        restart_flag_at: 0x248B,
        set_slot: 0x40,
    }),
    // The world LOD scale (a f32, reset to 1.0 at +0x1df504d and zeroed at
    // +0x5c7c855) and the metres global it is made into. The latter is
    // never clobbered: the hold does not write it.
    lod_scale: Some(LodScale { scale: 0x0A15_E200, metres: 0x06B5_20B0 }),
    copy_back: Some(CopyBack {
        // push rsi, rdi, rbx; sub rsp, 20h.
        view_init: Function { rva: 0x1FE_2E30, entry: Code::new(7, 0xe38b_79e4_3fe6_f432), rip_relative: &[] },
        // push r15, r14, rsi, rdi, rbp, rbx.
        views_setup: Function { rva: 0x4F4_1850, entry: Code::new(8, 0x98a9_81f6_60ac_e64d), rip_relative: &[] },
        // push rsi, rdi; sub rsp, 38h.
        target_create: Function { rva: 0x291_3410, entry: Code::new(6, 0x8f00_ff00_e3b4_d353), rip_relative: &[] },
        // sub rsp, 28h; movsxd rax, [rip+disp] (never run again: its
        // displacement needs no fixing).
        targets_a_clear: Function {
            rva: 0x5EB_EA10,
            entry: Code::new(11, 0x4e13_4f77_7eb4_e810),
            rip_relative: &[],
        },
        // push rsi, rdi, rbx; sub rsp, 30h.
        copy_from_texture: Function { rva: 0x97_9650, entry: Code::new(7, 0xe38b_89e4_3fe7_0f62), rip_relative: &[] },
        // push rsi; sub rsp, 20h.
        free_copy_dest: Function { rva: 0x1F7_9130, entry: Code::new(5, 0xfd28_db75_7896_511c), rip_relative: &[] },
        // push rsi, rdi, rbx; sub rsp, 30h.
        query_item_create: Function { rva: 0x292_60E0, entry: Code::new(7, 0xe38b_89e4_3fe7_0f62), rip_relative: &[] },
        query_read: CallSite { rva: 0x149_1356, target: 0x4FD_2940 },
        linear_layout_inits: [
            CallSite { rva: 0x249_ABBA, target: 0x1F7_A220 },
            CallSite { rva: 0x249_C28C, target: 0x1F7_A220 },
            CallSite { rva: 0x249_C75B, target: 0x1F7_A220 },
        ],
        calls: CopyBackCalls {
            bits_per_element: 0x4D9_F3C0,
            thread_id: 0x63F0,
            uav_target_create: 0x291_34E0,
            uav_target_create_square: 0x291_34B0,
            query_item_buffer: 0x1FB_66C0,
            fill_watersystemheightmap: 0xB_4760,
            fill_heightmap_bc7: 0xB_46E0,
            fill_rgba8_256x128: 0xB_4670,
            gpu_address: 0x4EC_C8F0,
            cmdlist_begin: 0x18_8430,
            free: 0x4D9_C130,
            linear_layout_init: 0x1F7_A220,
        },
        globals: CopyBackGlobals {
            region_map_layout: 0x7EC_8940,
            views: [0x7ED_03D0, 0x7EC_8950, 0x7ED_0410],
            query_sampler: 0x7EC_8678,
            query_scale: 0xA91_D740,
            context_list: 0x1_27C8,
            context_begin: 0x1_2780,
            tls_thread_id: 0x1438,
            tls_thread_id_set: 0x1440,
        },
        // push r15, r14, r13, r12.
        region_sample: Function { rva: 0x51D_CFF0, entry: Code::new(8, 0x1d8c_6e68_bc55_19d1), rip_relative: &[] },
        // push r14, rsi, rdi, rbp, rbx.
        set_b_sample: Function { rva: 0x4_7640, entry: Code::new(6, 0xd61a_03a0_d462_0581), rip_relative: &[] },
        set_b: WaterSetB {
            slot: 0x7B9_9A38,
            kinds: [(0x7B9_96B0, 0x40, 1), (0x7B9_9770, 0x78, 2), (0x7B9_98D8, 0x40, 1)],
            record: 0x38,
            pointers: [0x10, 0x28],
            written: 0x30,
        },
        // push r15, r14, r13.
        set_a_sample: Function { rva: 0x124_E100, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        set_a_pointers: &[0x20, 0x38, 0x60, 0x78, 0xA0, 0xB8],
    }),
    mip_counts: Some(MipCounts {
        // push r15, r14, r13.
        add_entry: Function { rva: 0xF_CFB0, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        // push rsi; push rdi; and ecx, 0FFFh.
        eligible: Function { rva: 0xF_CF00, entry: Code::new(8, 0xfad0_80e8_0846_f5d6), rip_relative: &[] },
        // push r15, r14, r13.
        lower_caps: Function { rva: 0x3E4_5000, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        // push r15, r14, r13.
        expire: Function { rva: 0x4E4_63F0, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        // push rsi; sub rsp, 20h.
        release: Function { rva: 0x4E3_AF50, entry: Code::new(5, 0xfd28_db75_7896_511c), rip_relative: &[] },
        // push r14, rsi, rdi, rbp.
        record_init: Function { rva: 0x51A_C1F0, entry: Code::new(5, 0x46f5_a0ae_9142_b9a8), rip_relative: &[] },
        // push r15, r14, rsi, rdi.
        set_band: Function { rva: 0x4DA_C230, entry: Code::new(6, 0xfece_a944_7f21_9bf1), rip_relative: &[] },
        slots: 0x9C3_E108,
        classes: 0x9C3_E1D0,
        limits: 0x9C3_E1C0,
        starved: 0x98D_26D0,
        pressure: 0x98C_C2A6,
        reserve: 0x98C_C298,
        used: 0x98D_26D8,
        budget: 0x9C3_E060,
        step: 0xAB5_D020,
        view: 0x712_8818,
        scales: 0x712_8834,
        mip_bias: 0x75B_3120,
        motion: 0x98D_7800,
    }),
    video_planes: Some(VideoPlanes {
        // push rsi, rdi, rbx; sub rsp, 20h.
        writeback: Function { rva: 0x532_F140, entry: Code::new(7, 0xe38b_79e4_3fe6_f432), rip_relative: &[] },
        no_textures_at: 408,
        state_at: 452,
        playing: 9,
        set_at: 108,
        sets_at: 112,
        set_stride: 80,
        plane_stride: 16,
        sets: 3,
        planes: 5,
    }),
    heap_events: Some(HeapEvents {
        // lea rax, [rdx+rcx-1].
        writeback: Function { rva: 0x4E4_B670, entry: Code::new(5, 0x5ac8_5b11_a742_e979), rip_relative: &[] },
        // movzx eax, byte [rip+...] (a buffer index), RIP-relative.
        flip: Function { rva: 0x267_84B0, entry: Code::new(7, 0x8001_e840_3da3_8564), rip_relative: &[3] },
        // push r15, r14, r13.
        enqueue_lists: Function { rva: 0x2A_42D0, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        // push r15, r14, r13.
        enqueue_batch: Function { rva: 0x60_7530, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        // push r15, r14, r13.
        discard_batch: Function { rva: 0x1F_6130, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        // push r15, r14, rsi.
        kick: Function { rva: 0x5_7300, entry: Code::new(5, 0x32e7_a4b4_3d7f_319c), rip_relative: &[] },
        // push r15, r14, rsi.
        kick_async: Function { rva: 0x9_4460, entry: Code::new(5, 0x32e7_a4b4_3d7f_319c), rip_relative: &[] },
        // push rsi, rbx; sub rsp, 28h.
        end_phase_submit: Function { rva: 0x6_0780, entry: Code::new(6, 0x0441_9686_f252_4e8f), rip_relative: &[] },
        // push r15, r14, r13.
        material_create: Function { rva: 0x4F9_66A0, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        // push r15, r14, r13.
        material_set_param: Function { rva: 0x4F9_6890, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        // push r15, r14, r12.
        material_copy_param: Function { rva: 0x128_08C0, entry: Code::new(6, 0xfe94_e844_7ef0_8eb7), rip_relative: &[] },
        // push r15, r14, r12.
        material_set_texture: Function { rva: 0x4F6_69B0, entry: Code::new(6, 0xfe94_e844_7ef0_8eb7), rip_relative: &[] },
        // push rbp, r15, r14.
        material_rebuild_textures: Function { rva: 0x249_A790, entry: Code::new(5, 0xa554_a23d_bce8_a863), rip_relative: &[] },
        // push r15, r14, r13.
        material_bind: Function { rva: 0x4DA_8BD0, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        // push r15, r14, r13.
        hit_record: Function { rva: 0x4EE_0570, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        hit_table_at: 64,
        // push r14, rsi, rdi, rbx.
        record_rebuild: Function { rva: 0x4F3_F640, entry: Code::new(5, 0x46f5_a6ae_9142_c3da), rip_relative: &[] },
        // push r15, r14, r13.
        drawpacket_build: Function { rva: 0x35A_3B80, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        // push r15, r14, r13.
        view_finish: Function { rva: 0x3_1890, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        view_items: ViewItems {
            view_at: 0x184,
            lists: 0x856_3F08,
            list_stride: 16,
            count_at: 4,
            entries_at: 8,
            entry: 24,
            entry_entity_at: 8,
            skip_at: 0x33C,
            skip_bit: 4,
            item_count_at: 0x2B0,
            items_at: 0x160,
            items_most: 23,
            item_key_at: 0xA0,
            view_shift: 25,
            sub_shift: 23,
            sub_mask: 3,
            lod_lists_at: 0x28,
            lods: 4,
            list_entry: 4,
            record_count_at: 32,
            map: 0x876_FC48,
            map_group: 0x90,
            entry_object_at: 0,
            pool_at: 0x30,
            pools: 0xABB_E7C0,
            pool_stride_at: 8,
            pool_generations_at: 0x28,
        },
        frame_heaps: FrameHeapGlobals {
            base: 0x77A_E310,
            state: 0x77A_E340,
            buffers: 0x77A_E1D0,
            buffer_stride: 0x18,
            buffer_slots: 3,
            sizes: 0x77A_E260,
            counts: 0x77A_E280,
            written_back: [1, 2, 3],
            cards: [4],
            gpupool: 0x77A_E390,
            gpupool_size: 0x77A_E398,
        },
        transient: TransientPages {
            pool_base: 0x75D_F1B8,
            pool_size: 0x75D_F1D0,
            page_count: 0x75D_F1C8,
            page_size: 0x75D_F1CC,
            batch_entries_at: 0x58,
            entry_next_at: 0x70,
            entry_freed_at: 0x68,
            page_next_at: 0x38,
            page_memory_at: 0x10,
            entry_taken_at: 0x60,
            page_next_taken_at: 0x30,
            page_at: 0x88,
            cursor_at: 0x90,
            left_at: 0x98,
            trim: 0x80,
            context_cmdbuf_at: 0x1_2780,
            submit_flag_at: 0xC,
            submit_flag: 1,
        },
        materials: MaterialInstances {
            handles_at: 0x30,
            handle: 16,
            stamp_at: 8,
            block_count_at: 0,
            block_sizes_at: 24,
            params_at: 80,
            param_stride: 16,
            param_block_at: 8,
            param_kind_at: 12,
            param_constant: 3,
            table_slots_at: 3325,
            table_slot: 4,
            view_index_base: 0xA94_3AA8,
            bind_root_at: 0,
            bind_view_at: 1,
            bind_textures_at: 2,
            no_root_constant: 0xFF,
        },
        record_pool: RecordPool {
            rebuild_at: 16,
            index_mask: 0x3F_FFFF,
            pool: 0x8F2_37C8,
            records_at: 16,
            stride_at: 32,
            record: 48,
        },
        draw_record_at: 0x60,
        draw_record: 92,
        // The whole instructions a detour displaces.
        page_leaving: PageLeaving {
            page_full: Function { rva: 0x4D9_F450, entry: Code::new(5, 0x32e7_a4b4_3d7f_319c), rip_relative: &[] },
            page_full_aligned: Function { rva: 0x517_A480, entry: Code::new(6, 0xfe94_e844_7ef0_8eb7), rip_relative: &[] },
            async_page_full: Function { rva: 0x4E3_2460, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
            close: Function { rva: 0x4DA_A110, entry: Code::new(6, 0x0441_9686_f252_4e8f), rip_relative: &[] },
            async_close: Function { rva: 0x4FB_3B70, entry: Code::new(5, 0xfd28_cb75_7896_35ec), rip_relative: &[] },
        },
    }),
    // The append at title+0x25E6310 (push rsi; push rdi; push rbx; mov eax, 0x20) and its
    // array of 47,500 records of 32 bytes, followed by the next-record pointer.
    instance_list: Some(InstanceList {
        append: Function { rva: 0x25E_6310, entry: Code::new(8, 0x7c2f_bb71_ea54_ebd9), rip_relative: &[] },
        // push rsi; push rdi; push rbx; sub rsp, 20h.
        batch: Function { rva: 0x4F2_AAD0, entry: Code::new(7, 0xe38b_79e4_3fe6_f432), rip_relative: &[] },
        settings_next_at: 0x2_8578,
        first: 0x940_BFF0,
        next_at: 0x957_F170,
        batches: 0x93F_6820,
        batches_used: 0x940_BFE0,
    }),
    // The frame heaps' layout, called at title+0xCBA720, and the draw-record
    // pool's allocator: 20,000 records of 48 bytes at start. From VODKA's
    // `15449c1` (GPL-3.0-or-later, see docs/credits.md).
    draw_record_room: Some(DrawRecordRoom {
        laid_out: CallSite { rva: 0xCB_A720, target: 0xCC_8170 },
        records: 0x77A_E2F8,
        bytes: 0x77A_E300,
        region: 0x77A_EB08,
        region_size: 0x77A_EB18,
        record: 48,
        most: 40_000,
        // mov [rsi],eax; mov rax,rdi.
        taken: Function { rva: 0x4F3_FC06, entry: Code::new(5, 0xc2e1_1931_ed5c_46f3), rip_relative: &[] },
        none: 0x6BA_7C30,
    }),
    constant_room: Some(ConstantRoom {
        allocator: (0xF_9F00, Code::new(0x1B0, 0xbac6_e52e_40ef_44cb)),
        free: (0x4FB_0330, Code::new(0x50, 0x1819_86e7_8645_f48e)),
        heap: 0x760_E158,
        bytes: 0x760_E160,
        bitmap: 0x760_E170,
        words: 0x760_E178,
        units: 0x760_E17C,
        made: 0x760_E1E0,
        waiting: [0x760_E1A4, 0x760_E1B4, 0x760_E1C4],
        growth: ConstantGrowth {
            make: CallSite { rva: 0xCC_8863, target: 0x5AC_F0E0 },
            around: (0xCC_883F, Code::new(0x30, 0x73e3_d4cf_2a50_bf65)),
            maker: [
                (0x5AC_F0E0, Code::new(0x15, 0xef9b_c41f_1a07_68a9)),
                (0x5AC_F100, Code::new(0x58, 0x4360_25b7_b9bb_f67f)),
            ],
            laid_bytes: 0x77A_E388,
            no_run: (0xF_A018, Code::new(9, 0x0e2e_d979_c092_aa1c)),
            given: 0xF_A09A,
        },
    }),
    rain_height_range: Some(RainHeightRange {
        // push rsi, rdi; sub rsp, 38h.
        prepare: Function { rva: 0x200_E050, entry: Code::new(6, 0x8f00_ff00_e3b4_d353), rip_relative: &[] },
        reads: [
            CallSite { rva: 0x359_DEFD, target: 0x11A_9430 },
            CallSite { rva: 0x359_DF10, target: 0x11A_9430 },
        ],
        range_at: 0xF50,
    }),
    speech: Some(Speech {
        // push r15, r14, r13 / push r15, r14, r12 / push r14, rsi, rdi, rbp, rbx.
        line_play: Function { rva: 0x1AA_9BB0, entry: Code::new(6, 0xfe94_e744_7ef0_8d04), rip_relative: &[] },
        prepare_sound: Function { rva: 0x2A9_B810, entry: Code::new(6, 0xfe94_e844_7ef0_8eb7), rip_relative: &[] },
        prepare_with_dsp: Function { rva: 0x2A9_C100, entry: Code::new(6, 0xd61a_03a0_d462_0581), rip_relative: &[] },
    }),
    audio_mix_unlock: Some(AudioMixUnlock {
        // je title+0x526_7CFB (the epilogue and ret that skip the unlock).
        rva: 0x526_7747,
        plain: 0x526_7CFB,
        // mov rcx, rdi; add rsp, 468h; pop rbx, rbp, rdi, rsi, r12, r13,
        // r14, r15; vzeroupper; jmp title+0x4D9_DAB0 (the unlock).
        tail: 0x526_7C7F,
        tail_code: Code::new(30, 0x6661_8a8e_4ae4_dc31),
        // push rsi, rdi, rbx; sub rsp, 20h.
        no_output: Function { rva: 0x5A6_5430, entry: Code::new(7, 0xe38b_79e4_3fe6_f432), rip_relative: &[] },
        // push r15, r14, r13, r12, rsi, rdi, rbp, rbx.
        mix: Function { rva: 0x526_7720, entry: Code::new(12, 0x045a_a609_d2bd_b0de), rip_relative: &[] },
    }),
    spatial_audio_init: Some(SpatialAudioInit {
        // push rbp; push r15; push r14; push r13; push r12; push rsi; push rdi; push rbx.
        init: Function {
            rva: 0x1E7_F580,
            entry: Code::new(12, 0xb9ff_4fd4_94ba_b900),
            rip_relative: &[],
        },
        force_stereo_rva: 0x9AE_A534,
        changed: Function {
            rva: 0x43A_D600,
            entry: Code::new(28, 0x2949_16aa_912b_557b),
            rip_relative: &[],
        },
        manager_in_engine: 0x3_CED0,
        changed_note: 0x3_CEBA,
        engine: 0xA92_4088,
    }),
    first_person: Some(FirstPerson {
        // push r15, r14, rsi, rdi, rbx.
        select: Function { rva: 0x83_17A0, entry: Code::new(7, 0x1ac5_4164_061b_7446), rip_relative: &[] },
        view_state: 0x507_3C20,
        view_mode_at: 0x98,
    }),
    first_person_lens: Some(FirstPersonLens {
        hand_over: crate::mips::CallSite { rva: 0x0C6_CB20, target: 0x0F5_1CB0 },
        frame_at: 0x1D0,
        lens_at: 0x50,
        code: [
            (0x0C6_CB18, Code::new(13, 0x3d30_6556_4b0a_11b5)),
            (0x0F5_202A, Code::new(5, 0x397d_d5dd_60f1_0e8f)),
            (0x53A_FAC5, Code::new(5, 0xfc55_4a9b_6e28_fa5c)),
            (0x507_3C20, Code::new(9, 0x9b42_42d3_9980_1857)),
        ],
        gameplay: 0x99F_ECE8,
        director: 0x98C_14E8,
        directors: 0x98C_14F4,
        camera: 0x98C_1580,
        cameras: 0x98C_15B4,
        class: 0x98C_1590,
        classes: [0x1F13_C983, 0xA2E9_2989],
        director_table: 0x65B_6020,
        state_at: 0x258,
        blends_at: 0x25E,
        camera_at: [0x238, 0x910],
        frame_in_director: 0x180,
        view_state: 0x507_3C20,
        view_table: 0x65B_7D70,
        view_mode_at: 0x98,
    }),
    no_vignette: Some(NoVignette {
        skips: [
            // cmp byte [rip+...], 1; jne +27h; lea rcx, [profiles]; mov edx, joaat("spotmeter_aiming").
            ProfileSkip { jne: 0x49_6AB6, rel8: 0x27, hash_at: 0x49_6AC0, hash: 0x1791_BD90, blend: 0x49_6ADA },
            // test cl, 1; jne +43h; mov ecx, ...; xor edx, edx; call ...; test al, al; mov eax, ...;
            // mov edx, joaat("spotmeter_fast").
            ProfileSkip { jne: 0x49_6B51, rel8: 0x43, hash_at: 0x49_6B67, hash: 0xF2B6_FE6C, blend: 0x49_6B8B },
        ],
        blend: 0x52A_9890,
    }),
    picture_values: Some(PictureValues {
        build_call: 0x162_DDA4,
        builder: 0x162_DDB0,
        values: 0xAB4_8D40,
        table: 0x65D_9A20,
        vignette: 0x2E5,
        gradient: [(0x2AF, 9), (0x2BB, 6), (0x2C5, 9), (0x2D1, 6)],
        asked: [0x765_9A80, 0x765_9B90],
    }),
    letterbox: Some(Load {
        rva: 0x191_493A,
        // vmulps xmm1, xmm1, xmm3; vandps xmm0, xmm0, xmm1; vmulps xmm0, xmm2, xmm0; vmovlps [the height], xmm0
        old: Code::new(20, 0x7388_3157_0205_c4dd),
        at: 10,
        // vxorps xmm0, xmm2, xmm2, over the third.
        to: &[0x57, 0xC2],
        new: Code::new(20, 0xcc30_23dd_0f7b_c62d),
    }),
    turn_limit: Some(Load {
        rva: 0x87_52D4,
        // ja rel32
        old: Code::new(6, 0x657f_7d68_db7a_58ec),
        at: 0,
        to: &[0x90; 6],
        new: Code::of(&[0x90; 6]),
    }),
    gi_probe_latch: Some(Load {
        rva: 0x1EE_805E,
        // cmp r15d, esi; cmovae r15d, esi
        old: Code::new(7, 0x4b7f_7ae8_2846_b5b8),
        // mov r15d, esi; nop, after the cmp
        at: 3,
        to: &[0x41, 0x89, 0xF7, 0x90],
        new: Code::new(7, 0x8f56_40cc_65cb_2629),
    }),
    gi_levels: Some(GiLevels { table: 0x6B4_D760 }),
    reflection_lists: Some(ReflectionLists {
        // push rbp, r15, r14, r13.
        setup: Function { rva: 0x1EE_A9E0, entry: Code::new(7, 0x7649_8d36_de9c_bcc9), rip_relative: &[] },
        slots: [(0x876_E680, 0x876_E640), (0x876_E6A0, 0x876_E660)],
    }),
    world_light: Some(WorldLight {
        // push rbp, r15, r14, r13.
        make: Function { rva: 0xCD_3B40, entry: Code::new(7, 0x7649_8d36_de9c_bcc9), rip_relative: &[] },
        reads: Function { rva: 0xCD_3B72, entry: Code::new(18, 0xa258_3f30_ae32_3493), rip_relative: &[] },
        listed: 0x842_0A54,
        grids: 0x6B4_DD78,
        slots: [0x876_C7B0, 0x876_C6C0],
    }),
    no_rays: Some(NoRays {
        // mov edx, ecx; mov rcx, [the scenes]: up to that place.
        asked: Function { rva: 0x4FD_8550, entry: Code::new(7, 0x3099_e630_ecc5_f211), rip_relative: &[] },
        // Not 0x358_4193, that of the light at a few places (`no_rays.rs`): what reads it reads it all the same.
        calls: &[
            (
                "the light kept in the world's probes",
                &[
                    0x0AD_5717, 0x202_FA3F, 0x27F_D0C, 0x357_4686, 0x357_502F, 0x357_5D36, 0x357_995D, 0x357_9CCD,
                    0x357_A9A8, 0x357_AF80, 0x357_B9B2, 0x358_0E33, 0x358_192E, 0x358_20E7, 0x358_2BD0, 0x358_320F,
                ],
            ),
            ("the probes of the picture", &[0x356_7DD6, 0x356_8393, 0x356_B770, 0x356_B8D3, 0x356_C0C4, 0x356_F381]),
            ("the lamps by tile", &[0x16C_9518]),
            ("the traced shadows", &[0x06B_6EC3, 0x06B_6ED0, 0x537_5000]),
        ],
        around: &[
            // jne [each material] at the probes of the picture: never taken.
            Load {
                rva: 0x356_C296,
                old: Code::new(6, 0x4028_dddb_cd5e_092f),
                at: 0,
                to: &[0x66, 0x0F, 0x1F, 0x44, 0x00, 0x00],
                new: Code::new(6, 0x72a1_0a54_d20f_0021),
            },
            // je [past them] at the reflections: always taken.
            Load {
                rva: 0x359_4F13,
                old: Code::new(6, 0xbb77_b299_4365_a8fc),
                at: 0,
                to: &[0x90, 0xE9],
                new: Code::new(6, 0x5492_4f9a_ffce_d398),
            },
        ],
    }),
    glass_under_water: Some(Load {
        rva: 0x20_5046,
        old: Code::new(14, 0xdba7_ada7_27c1_f448),
        at: 0,
        // lea eax, [rsi-0Bh]; and al, 0DFh; or al, dil: 0 for kinds 0Bh and 2Bh with dil 0.
        to: &[0x8D, 0x46, 0xF5, 0x24, 0xDF, 0x40, 0x08, 0xF8],
        new: Code::new(14, 0xa8d8_12dd_d2f0_c78f),
    }),
    light_cache: Some(LightCache {
        asks: Load { rva: 0x570_97D1, old: Code::new(7, 0x2c37_9464_c069_6781), at: 2, to: &[0x01], new: Code::new(7, 0x7bb7_3532_1d9d_e0ea) },
        decides: Function { rva: 0x22_CCDE, entry: Code::new(6, 0x889c_87ab_40a7_9a60), rip_relative: &[] },
    }),
    trees: Some(Trees {
        factors: 0x620_34B8,
        stock: [1.0, 1.0, 1.5, 2.0],
    }),
    phone_exposure: Some(PhoneExposure {
        // sub rsp, 28h; mov edx, ecx.
        set: Function { rva: 0x3C2_3680, entry: Code::new(6, 0xefdb_b573_1c04_c2bb), rip_relative: &[] },
        set_code: Function { rva: 0x3C2_3680, entry: Code::new(48, 0x2ed4_31b6_379c_cea2), rip_relative: &[] },
        // movabs rax, [no modifier, at full strength].
        clear: Function { rva: 0x3C3_5F40, entry: Code::new(10, 0x8c71_a71c_420f_3054), rip_relative: &[] },
        clear_code: Function { rva: 0x3C3_5F40, entry: Code::new(44, 0xac2b_57c5_5cde_c7c1), rip_relative: &[] },
        request: Function { rva: 0x5B7_D8F0, entry: Code::new(7, 0x6479_7bed_5051_5227), rip_relative: &[] },
        reads: Function { rva: 0x555_30D8, entry: Code::new(7, 0x5df9_e1dd_e59b_798d), rip_relative: &[] },
        counts_down: Function { rva: 0x555_322F, entry: Code::new(10, 0xa51e_16b5_647b_2f19), rip_relative: &[] },
        counter: 0x765_9800,
        modifier: 0xAB4_BB04,
    }),
    view_corners: Some(ViewCorners {
        corner: Function { rva: 0x55C_A220, entry: Code::new(964, 0x50f0_f85c_1e64_7a6c), rip_relative: &[] },
        calls: [
            CallSite { rva: 0xA1_C6C9, target: 0x55C_A220 },
            CallSite { rva: 0xA1_C6E6, target: 0x55C_A220 },
            CallSite { rva: 0xA1_C703, target: 0x55C_A220 },
            CallSite { rva: 0xA1_C720, target: 0x55C_A220 },
            CallSite { rva: 0xA1_C8AB, target: 0x55C_A220 },
            CallSite { rva: 0xA1_C8CD, target: 0x55C_A220 },
            CallSite { rva: 0xA1_C8EF, target: 0x55C_A220 },
            CallSite { rva: 0xA1_C914, target: 0x55C_A220 },
        ],
    }),
    // push rsi; sub rsp, 20h; mov eax, [rdx+490h].
    hdr_settings: Some(Function { rva: 0x25F_3140, entry: Code::new(11, 0xc6b5_dbb1_ad86_1ca9), rip_relative: &[] }),
    // cmp cl, dl; ja +3; mov eax, ecx; ret; cmp byte [rip+...], 1: `mip_counts.motion` + 1Dh. (Replaced only: its
    // short branch lands inside.)
    stream_speed: Some(Function { rva: 0x4FC_AB50, entry: Code::new(14, 0xa2d5_9ae5_cd6b_ea7d), rip_relative: &[] }),
    population: Some(Population {
        // sub rsp, 48h; vmovaps [rsp+30h], xmm7.
        ped_desired_scale: Function { rva: 0x4_0580, entry: Code::new(10, 0xc9e9_5edb_8475_6634), rip_relative: &[] },
        // vmovss xmm0, [rip+disp32]: a leaf that returns the factor, as the three below.
        ped_density: Function { rva: 0x4ED_4F00, entry: Code::new(8, 0x107f_b64b_63c7_b0a5), rip_relative: &[4] },
        ped_scenario_density: Function { rva: 0xE_9F40, entry: Code::new(8, 0x3960_9512_0648_8552), rip_relative: &[4] },
        vehicle_density: Function { rva: 0x513_F300, entry: Code::new(8, 0x6694_3f9c_9d08_cc56), rip_relative: &[4] },
        vehicle_parked_density: Function { rva: 0x4F5_66A0, entry: Code::new(8, 0xb4b1_4d4b_c0ab_e27d), rip_relative: &[4] },
    }),
    pause_menu: Some(PauseMenu {
        // Eight pushes; sub rsp, 0A8h.
        read_list: Function { rva: 0x406_2610, entry: Code::new(19, 0x7635_6e66_3768_12cd), rip_relative: &[] },
        // Five pushes; sub rsp, 50h; cmp byte [rcx+17Eh], 0.
        attach: Function { rva: 0x57E_5AB0, entry: Code::new(18, 0xf85f_0e7b_b2c6_5d47), rip_relative: &[] },
        // Three pushes; sub rsp, 30h; mov rdi, rcx; mov rsi, rdx; mov ecx, [rcx+1Ch].
        route: Function { rva: 0x22B_EE30, entry: Code::new(16, 0xc879_18f4_aeb0_b0ef), rip_relative: &[] },
        // Three pushes; sub rsp, 40h.
        text: Function { rva: 0x375_D280, entry: Code::new(7, 0xe38b_d9e4_3fe7_9752), rip_relative: &[] },
        set_text: Function { rva: 0xB8_4D20, entry: Code::new(66, 0x50f4_fc7b_dc12_1395), rip_relative: &[] },
        set_words: Function { rva: 0xB8_5050, entry: Code::new(91, 0x4dc1_e6fc_c646_8d81), rip_relative: &[] },
        mark: Function { rva: 0x76_C100, entry: Code::new(163, 0x32b1_d3ee_b8e6_5bbb), rip_relative: &[] },
        // (Up to its first word of the thread's own, which the loader writes its own way before this is compared.)
        copy_node: Function { rva: 0x407_86E0, entry: Code::new(52, 0x0ee6_aa3a_ea27_8535), rip_relative: &[] },
        put_after: Function { rva: 0x4FB_59E0, entry: Code::new(80, 0x576c_c5bb_f0b1_7268), rip_relative: &[] },
        as_container: Function { rva: 0x59_3240, entry: Code::new(52, 0xf658_470e_00d2_8b96), rip_relative: &[] },
        attribute: Function { rva: 0x44_FDF0, entry: Code::new(5, 0x1cfb_35da_d2c0_003c), rip_relative: &[] },
        close_menus: Function { rva: 0x44F_8570, entry: Code::new(36, 0x0ad6_0b3f_6115_ad4e), rip_relative: &[] },
        ask_save: Function { rva: 0x446_1180, entry: Code::new(77, 0xcd69_93ee_1780_2ca8), rip_relative: &[] },
        is_saving: Function { rva: 0x446_00C0, entry: Code::new(77, 0x4c2e_7b10_5f0b_80ab), rip_relative: &[] },
        autosave_on: Function { rva: 0x446_1D20, entry: Code::new(77, 0xae85_267d_2f91_c515), rip_relative: &[] },
        // mov eax, [rip+...]; mov [rcx], eax; ret.
        reads_language: Function { rva: 0x221_7510, entry: Code::new(9, 0x3683_415c_4620_eb87), rip_relative: &[] },
        language: 0x71B_8C70,
        on_a_mission: 0x9E4_0E38,
        code_to: 0x5F4_1000,
        tables_to: 0x67E_2000,
        row: 0x631_0470,
        texts: [0x61A_2C90, 0x61A_38E0],
        picture: 0x619_DBA0,
        focusable: 0x61B_9AE0,
        confirm: 0x631_8160,
    }),
}];

/// The dark edges the title gives the picture while the player aims and
/// while moving fast. One function of the title (title+0x496970 in this
/// build) blends exposure ("spot meter") profiles, each looked up by the
/// `joaat` of its lower-case name: one for each camera state that is on,
/// the default last. `spotmeter_aiming` and `spotmeter_fast` bring the
/// vignette and move the spot the exposure is metered on. Each one's lookup
/// and blend sits behind a short `jne` that is taken when its state is off, and
/// ends with the blend: the profile looked up, its weight and a -1. With that one
/// call left out nothing of the profile reaches the picture, and the other
/// profiles stay as they are. The composite's own vignette, drawn
/// by a shader, is not this and is not changed.
#[derive(Debug, Clone, Copy)]
pub struct NoVignette {
    /// The aiming profile's block, then the fast one's.
    pub skips: [ProfileSkip; 2],
    /// Offset in the image of the function that blends a profile in:
    /// `fn(profile, weight: f32, -1)`, whose result is not read.
    pub blend: usize,
}

/// One exposure profile's block, left out by [`NoVignette`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileSkip {
    /// Offset in the image of the `jne rel8` over the block.
    pub jne: usize,
    /// Its displacement, past the end of the block.
    pub rel8: u8,
    /// Offset in the image of the `mov edx, imm32` immediate inside the
    /// block: the profile's name hash, which the code must hold.
    pub hash_at: usize,
    /// `joaat` of the profile's lower-case name.
    pub hash: u32,
    /// Offset in the image of the block's call of [`NoVignette::blend`].
    pub blend: usize,
}

impl ProfileSkip {
    /// The two bytes as the title has them: `jne rel8`.
    pub const fn stock(&self) -> [u8; 2] {
        [0x75, self.rel8]
    }

    /// The block's call of the blend at `blend`.
    pub const fn call(&self, blend: usize) -> [u8; 5] {
        let [a, b, c, d] = ((blend as i64 - self.blend as i64 - 5) as i32).to_le_bytes();
        [0xE8, a, b, c, d]
    }
}

impl NoVignette {
    /// Why the code `read(offset, len)` gives is not the one this table
    /// was made from (each jump and each profile's hash where it says),
    /// or `None` when every place is as expected. Nothing is written
    /// unless all of them are.
    pub fn mismatch(&self, read: impl Fn(usize, usize) -> Vec<u8>) -> Option<String> {
        for s in &self.skips {
            let jump = read(s.jne, 2);
            if jump != s.stock() {
                return Some(format!("title+{:#x} is {jump:02x?}, not the jne {:02x?}", s.jne, s.stock()));
            }
            let hash = read(s.hash_at, 4);
            if hash != s.hash.to_le_bytes() {
                return Some(format!("title+{:#x} is {hash:02x?}, not the profile hash {:#010x}", s.hash_at, s.hash));
            }
            let call = read(s.blend, 5);
            if call != s.call(self.blend) {
                return Some(format!("title+{:#x} is {call:02x?}, not the call of title+{:#x}", s.blend, self.blend));
            }
        }
        None
    }
}

/// The time-of-day values the title makes its post-processing settings from, once a frame: an array of
/// `f32`, one a variable, by the variable's index in a table of them (24 bytes a variable: its index,
/// the `joaat` of its name, its default, and more). Two shades of the whole picture are among them:
/// the permanent vignette (`postfx_vignette_intensity`) and the screen gradient (`postfx_grad_*`),
/// colours from top to bottom and from side to side that the picture is multiplied by.
#[derive(Debug, Clone, Copy)]
pub struct PictureValues {
    /// Offset in the image of the one call of the function that makes the settings.
    pub build_call: usize,
    pub builder: usize,
    /// Offset of the frame's values, and of the table of the variables.
    pub values: usize,
    pub table: usize,
    /// The index of the vignette's intensity.
    pub vignette: usize,
    /// The gradient's, as (first index, how many): the colours from top to bottom, their factors, the
    /// colours from left to right, their factors. All are 1 by default, which is no shade.
    pub gradient: [(usize, usize); 4],
    /// Offsets of the two tables of the vignettes the title is asked for, by its screen effects (which its
    /// scripts play too), and which the settings are made from: [`PictureValues::ASKED`] entries each, of
    /// 0x40 bytes, from +0x10. The strongest asked for has the place; the settings' function empties each
    /// as it takes it.
    pub asked: [usize; 2],
}

impl PictureValues {
    /// How many variables the gradient has.
    pub const EDGES: usize = 30;
    /// How many vignettes a table of those asked for holds.
    pub const ASKED: usize = 4;

    /// Where each vignette asked for has its picture (a u64; 0: none) and its strength (an f32; 0: not asked
    /// for), as offsets in the image.
    pub fn asked_for(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let entries = |table: usize| (0..Self::ASKED).map(move |n| table + 0x10 + n * 0x40);
        self.asked.iter().flat_map(move |&table| entries(table)).map(|entry| (entry + 0x18, entry + 0x30))
    }

    /// The gradient's indices, in order.
    pub fn edges(&self) -> impl Iterator<Item = usize> + '_ {
        self.gradient.iter().flat_map(|&(first, count)| first..first + count)
    }

    /// Why what `read(offset, len)` gives is not what this table was made from (the call, every variable's
    /// index and default, the names that are known, by `hash`), or `None` when all of it is as expected.
    pub fn mismatch(&self, read: impl Fn(usize, usize) -> Vec<u8>, hash: impl Fn(&str) -> u32) -> Option<String> {
        let call = read(self.build_call, 5);
        let to = i32::try_from(self.builder as i64 - self.build_call as i64 - 5).unwrap_or(0);
        if call[0] != 0xE8 || call[1..] != to.to_le_bytes() {
            return Some(format!("title+{:#x} is {call:02x?}, not the call of title+{:#x}", self.build_call, self.builder));
        }
        let entry = |index: usize| {
            let bytes = read(self.table + 24 * index, 12);
            let word = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
            (word(0) as usize, word(4), f32::from_bits(word(8)))
        };
        for index in self.edges().chain([self.vignette]) {
            let (own, _, default) = entry(index);
            if own != index || default != 1.0 {
                return Some(format!("variable {index:#x} is {own:#x} with the default {default}, not itself with 1"));
            }
        }
        let [vertical, _, horizontal, _] = self.gradient.map(|(first, _)| first);
        let named = [
            (self.vignette, "postfx_vignette_intensity"),
            (vertical, "postfx_grad_top_col_r"),
            (vertical + 8, "postfx_grad_bottom_col_b"),
            (horizontal, "postfx_grad_left_col_r"),
            (horizontal + 8, "postfx_grad_right_col_b"),
        ];
        named
            .into_iter()
            .find(|&(index, name)| entry(index).1 != hash(name))
            .map(|(index, name)| format!("variable {index:#x} is not {name}"))
    }
}

/// The title's first-person view, which no control of its reaches
/// (`leonida_hle::firstperson`). Seen working in this build on foot and in a
/// car (2026-12-04, under another layer, from the same hook). What did not
/// work there: asking for the camera's hash at the camera switch
/// (title+0x1DBBD50) or holding the director's phone flags (+0xBEB to
/// +0xBEE) leaves the camera at the hips; the class
/// `camFirstPersonOrFreeCam` (factory title+0x3236360) ships no metadata.
///
/// Its field of view stays the title's (issue #490): the hook holds a view
/// mode and reaches nothing of the camera picked. The one field of view
/// the layer knows is the drawn frame's in [`Viewports`] (`perspective`),
/// a copy the title has made by then: nothing is known to make a
/// projection from it, and a value there other than the upscaler
/// dispatch's has frame generation leave the frame out
/// (`leonida_gpu::dlssfg` `View::of`). Not found yet: where the picked camera,
/// or its metadata, holds the field of view its frame is made from, on the
/// camera thread; and whether on foot and at the wheel it is the same
/// field (`leonida_hle::vehicle` `seat` tells the two apart, while one of its
/// own options is on). Written there, the record and the dispatch follow
/// by the title's own path.
#[derive(Debug, Clone, Copy)]
pub struct FirstPerson {
    /// The camera selector, on the title's camera thread: it picks the
    /// first-person camera (metadata hash 0xE7F48565, the one the phone
    /// uses in a car) when the title's own test (title+0xB79480) finds the
    /// view mode 2. Its arguments are not known: the hook keeps every
    /// register.
    pub select: Function,
    /// Offset in the image of the accessor (no arguments) of the object
    /// that holds the view mode, a u32 at `view_mode_at` in it.
    pub view_state: usize,
    pub view_mode_at: usize,
}

/// Where the title's camera thread hands the frame's camera on, and what it picked before
/// (`apps/leonida` `first_person_fov.rs`). Offsets in the image, but for the `_at` and `_in` ones.
#[derive(Debug, Clone, Copy)]
pub struct FirstPersonLens {
    /// The one call of the function that takes the frame's camera, its argument on the caller's
    /// stack at `frame_at`. The lens (f32, vertical degrees) is at `lens_at` in it.
    pub hand_over: crate::mips::CallSite,
    pub frame_at: usize,
    pub lens_at: usize,
    /// Code that must be there: the argument's making, the frame's copy, the lens' in it and the
    /// accessor of the view object.
    pub code: [(usize, Code); 4],
    /// Pointers to the player's own director of cameras and to the one picked, and how many were
    /// (u32); the camera picked (pointer), how many (u32) and its class (u32).
    pub gameplay: usize,
    pub director: usize,
    pub directors: usize,
    pub camera: usize,
    pub cameras: usize,
    pub class: usize,
    /// The classes of the player's own cameras.
    pub classes: [u32; 2],
    /// The method table of the player's director; in it, its state (u32, 1 with one camera), whether
    /// it goes from one to another (u8), the camera it shows and the one it runs, and its own copy of
    /// the frame.
    pub director_table: usize,
    pub state_at: usize,
    pub blends_at: usize,
    pub camera_at: [usize; 2],
    pub frame_in_director: usize,
    /// The accessor of the object that holds the view mode (as [`FirstPerson::view_state`]), its
    /// method table and the mode the title is in (u32).
    pub view_state: usize,
    pub view_table: usize,
    pub view_mode_at: usize,
}

/// Population density getter functions in the title executable (`leonida_hle::population`),
/// scaled on return to adjust ambient pedestrian crowds and road/parked traffic live.
#[derive(Debug, Clone, Copy)]
pub struct Population {
    /// `CPedPopulation` desired active ped count fraction (`0..=1.0` returned in `xmm0`).
    pub ped_desired_scale: Function,
    /// `CPedPopulation` ambient/zone ped density multiplier (leaf returning `f32` in `xmm0`).
    pub ped_density: Function,
    /// `CPedPopulation` scenario cluster ped density multiplier (leaf returning `f32` in `xmm0`).
    pub ped_scenario_density: Function,
    /// `CVehiclePopulation` road vehicle density multiplier (leaf returning `f32` in `xmm0`).
    pub vehicle_density: Function,
    /// `CVehiclePopulation` parked/ambient vehicle density multiplier (leaf returning `f32` in `xmm0`).
    pub vehicle_parked_density: Function,
}

/// The hooks of the build with this BLAKE3 hash, if we have any for it.
pub fn hooks(blake3_hex: &str) -> Option<&'static Hooks> {
    HOOKS.iter().find(|h| h.blake3.eq_ignore_ascii_case(blake3_hex))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_photo_readers_call_one_initializer() {
        let copy = hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.copy_back)
            .unwrap();
        for site in copy.linear_layout_inits {
            assert_eq!(site.target, copy.calls.linear_layout_init);
        }
    }

    /// The GI probe latch keeps the `cmp` and turns only the `cmovae r15d, esi`
    /// into `mov r15d, esi; nop`, same length.
    #[test]
    fn the_gi_probe_latch_takes_the_selected_spacing() {
        let l = hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.gi_probe_latch)
            .expect("the build's entry");
        assert_eq!(l.rva, 0x1EE_805E);
        assert_eq!((l.old.length(), l.new.length()), (7, 7));
        assert_eq!(l.at, 3, "the cmp is kept");
        assert_eq!(l.to, [0x41, 0x89, 0xF7, 0x90], "mov r15d, esi; nop");
    }

    /// The cutscenes' bars: two bytes of one instruction, nothing else of the code around it.
    #[test]
    fn the_letterbox_is_one_instruction_for_another_of_its_length() {
        let l = hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.letterbox)
            .expect("the build's entry");
        assert_eq!((l.old.length(), l.new.length(), l.at + l.to.len()), (20, 20, 12));
        let Some(file) = leonida_core::title_code::player_copy() else {
            eprintln!("SKIP: no copy of the game (LEONIDA_GAME_DIR)");
            return;
        };
        let mut code = leonida_core::title_code::in_file(&file, l.rva, l.old.length()).expect("in the image").to_vec();
        assert!(l.old.is(&code));
        code[l.at..l.at + l.to.len()].copy_from_slice(l.to);
        assert!(l.new.is(&code));
    }

    /// The camera's turn limit is one jump made nops of its length, with nothing else of the
    /// function moved.
    #[test]
    fn the_turn_limit_is_a_jump_made_nops_of_its_length() {
        let l = hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.turn_limit)
            .expect("the build's entry");
        assert_eq!((l.rva, l.at), (0x87_52D4, 0));
        assert_eq!((l.old.length(), l.to.len(), l.new.length()), (6, 6, 6));
        assert!(l.to.iter().all(|&b| b == 0x90));
        assert!(l.new.is(l.to) && !l.old.is(l.to));
    }

    use super::*;

    /// The early return's `je` is retargeted from the plain epilogue to the
    /// unlocking exit, and nothing else about the instruction changes.
    #[test]
    fn the_audio_mix_early_return_goes_to_the_unlocking_exit() {
        for h in HOOKS {
            let Some(p) = h.audio_mix_unlock else { continue };
            let next = p.rva as i64 + 6;
            let stock = p.stock().expect("in reach");
            let old = i32::from_le_bytes(stock[2..].try_into().unwrap()) as i64;
            assert_eq!(stock[..2], [0x0F, 0x84], "a je rel32");
            assert_eq!(next + old, p.plain as i64);
            assert!(p.plain > p.tail, "the plain epilogue follows the unlocking exit");
            let new = p.patched().expect("in reach");
            assert_eq!(new[..2], [0x0F, 0x84]);
            let rel = i32::from_le_bytes(new[2..].try_into().unwrap()) as i64;
            assert_eq!(next + rel, p.tail as i64);
        }
        let p = hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.audio_mix_unlock)
            .expect("the build's entry");
        assert_eq!(p.patched(), Some([0x0F, 0x84, 0x32, 0x05, 0x00, 0x00]));
    }

    /// The places of the tables, by their `Debug` text, so that none is left out: where each is,
    /// and the code there (a call's made from what it calls).
    fn places(tables: &str) -> Vec<(usize, Code)> {
        let after = |text: &str, name: &str| -> Option<usize> {
            let digits = text.strip_prefix(name)?;
            digits[..digits.find(|c: char| !c.is_ascii_digit())?].parse().ok()
        };
        let code = |text: &str| -> Option<Code> {
            let text = text.strip_prefix("Code { ")?;
            let fnv = text.split_once("fnv: ")?.1;
            Some(Code::new(after(text, "len: ")?, fnv[..fnv.find(' ')?].parse().ok()?))
        };
        let named = ["entry: ", "old: ", "tail_code: "];
        tables
            .match_indices("rva: ")
            .chain(tables.match_indices("tail: "))
            .filter_map(|(at, name)| {
                let rva = after(&tables[at..], name)?;
                let next = tables[at..].split_once(", ")?.1;
                let there = named.iter().find_map(|n| code(next.strip_prefix(n)?));
                let call = || Some(Code::of(&leonida_core::title_code::call_bytes(rva, after(next, "target: ")?)));
                Some((rva, there.or_else(call)?))
            })
            .collect()
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR` (its folder or its executable); skipped
    /// without. It is only read, and no byte of it is said.
    #[test]
    fn every_place_of_the_tables_is_the_builds() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let there = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len);
        let build = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
        let h = hooks(build).expect("the build's hooks");
        let mips = crate::mips::mips(build).expect("the build's mips");
        let all = places(&format!("{h:?} {mips:?}"));
        for &(rva, code) in &all {
            assert!(there(rva, code.length()).is_some_and(|found| code.is(found)), "title+{rva:#x}");
        }
        assert_eq!(all.len(), 335);
        let menu = h.pause_menu.unwrap();
        for at in [menu.row, menu.texts[0], menu.texts[1], menu.picture, menu.focusable, menu.confirm] {
            let first = u64::from_le_bytes(there(at, 8).unwrap().try_into().unwrap());
            assert!((0x1_4000_1000..0x1_45F4_0000).contains(&first), "title+{at:#x}: a table of functions");
        }
        let p = h.audio_mix_unlock.unwrap();
        assert_eq!(there(p.rva, 6), p.stock().as_ref().map(|je| &je[..]), "the early return");
        for &rva in h.constant_alignments {
            assert_eq!(there(rva + 2, 4), Some(&0x10u32.to_le_bytes()[..]), "title+{rva:#x}: the alignment");
        }
        for pair in h.wait_pairs {
            assert_eq!(there(pair.monitorx, 3), Some(&[0x0F, 0x01, 0xFA][..]), "title+{:#x}", pair.monitorx);
            assert_eq!(there(pair.mwaitx, 3), Some(&[0x0F, 0x01, 0xFB][..]), "title+{:#x}", pair.mwaitx);
        }
        for (rva, register) in h.capacities.unwrap().alias_page_table_uses {
            let found = there(rva, 7).unwrap();
            assert_eq!(found[2], 0x05 | (register & 7) << 3, "title+{rva:#x}: the register");
        }
    }

    /// The change sets bit 28 alone and jumps to where the block's two ways meet, over whole
    /// instructions; with the player's own copy (skipped without), what it makes is what the
    /// table says, and the block's own jump lands at the same place.
    #[test]
    fn the_hair_flag_is_set_on_the_way_the_block_ends() {
        let build = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
        let p = hooks(build).and_then(|h| h.hair_sun_shadows).expect("the build's entry");
        let meet = 0x3B_10CD;
        assert_eq!((p.at, p.to.len()), (0, 15));
        assert_eq!((p.to[3], u32::from_le_bytes(p.to[4..8].try_into().unwrap())), (0xB9, 1 << 28), "mov ecx, bit 28");
        assert_eq!((p.to[8], p.rva + 10 + usize::from(p.to[9])), (0xEB, meet), "jmp");
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let mut block = leonida_core::title_code::in_file(&file, p.rva, p.old.length()).expect("in the file").to_vec();
        assert_eq!((block[33], p.rva + 35 + usize::from(block[34])), (0xEB, meet), "the block's own way there");
        // A compare with memory (7 bytes), a `je` (2) and a load of a byte (6) give way.
        assert_eq!((block[7], 7 + 2 + 6), (0x74, p.to.len()));
        block[..p.to.len()].copy_from_slice(p.to);
        assert!(p.new.is(&block));
    }

    /// The glass's test gives way to one of its length, and the jump after it stays; with the player's own copy (skipped
    /// without), what it makes is what the table says.
    #[test]
    fn the_glass_s_test_alone_changes() {
        let l = hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.glass_under_water)
            .expect("the build's entry");
        assert_eq!((l.old.length(), l.new.length(), l.at, l.to.len()), (14, 14, 0, 8));
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let mut code = leonida_core::title_code::in_file(&file, l.rva, l.old.length()).expect("in the file").to_vec();
        assert_eq!(code[8..10], [0x0F, 0x84], "the jump");
        code[..l.to.len()].copy_from_slice(l.to);
        assert!(l.new.is(&code));
    }

    /// The near way out goes where the others put the band's arguments together, which ends in the jump to the band's
    /// function (that with the player's own copy; skipped without).
    #[test]
    fn the_nearest_textures_ask_for_their_band_too() {
        let h = hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93").expect("the build's table");
        let (near, band) = (h.stream_band_near.expect("the build's entry"), h.stream_band.expect("the build's entry"));
        assert_eq!((near.old.length(), near.new.length(), near.at, near.to.len()), (9, 9, 0, 9));
        assert!(near.new.is(near.to));
        let to = |at: usize, jump: &[u8]| {
            assert_eq!(jump[0], 0xE9);
            (at + 5).wrapping_add_signed(i32::from_le_bytes(jump[1..5].try_into().unwrap()) as isize)
        };
        let asks = to(near.rva + 4, &near.to[4..]);
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        assert!(near.old.is(leonida_core::title_code::in_file(&file, near.rva, 9).expect("in the file")));
        let code = leonida_core::title_code::in_file(&file, asks, 39).expect("in the file");
        assert_eq!(to(asks + 34, &code[34..]), band.rva);
    }

    /// Jenkins' one-at-a-time hash, as the title names its profiles.
    fn joaat(name: &str) -> u32 {
        let mut h = 0u32;
        for b in name.bytes() {
            h = h.wrapping_add(u32::from(b.to_ascii_lowercase()));
            h = h.wrapping_add(h << 10);
            h ^= h >> 6;
        }
        h = h.wrapping_add(h << 3);
        h ^= h >> 11;
        h.wrapping_add(h << 15)
    }

    /// The two blocks are the aiming and the fast profiles, by their names'
    /// hashes; each jump goes forward past the hash, and past the call of the
    /// blend that ends the block.
    #[test]
    fn the_vignette_s_blocks_are_the_two_named_profiles_and_end_with_the_blend() {
        assert_eq!(joaat("a"), 0xCA2E_9442);
        let p = hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.no_vignette)
            .expect("the build's entry");
        for (s, name) in p.skips.iter().zip(["SPOTMETER_aiming", "SPOTMETER_fast"]) {
            assert_eq!(s.hash, joaat(name), "{name}");
            assert!(s.rel8 < 0x80, "{name}: a jump forward");
            assert!(s.jne + 2 + usize::from(s.rel8) >= s.hash_at + 4, "{name}: past the profile's lookup");
            assert!(s.hash_at > s.jne, "{name}");
            assert!(s.blend >= s.hash_at + 4, "{name}: once it is looked up");
            // (Behind it the block may read again what it kept, before the jump's end.)
            assert!(s.blend + 5 <= s.jne + 2 + usize::from(s.rel8), "{name}: inside the block");
        }
        let there = p.skips[0].call(p.blend);
        let to = i32::from_le_bytes([there[1], there[2], there[3], there[4]]);
        assert_eq!((there[0], p.skips[0].blend as i64 + 5 + i64::from(to)), (0xE8, p.blend as i64));
    }

    /// A made-up code image with both places as the table says is
    /// accepted; one changed byte anywhere the table names is refused.
    #[test]
    fn the_vignette_patch_checks_every_place_first() {
        let p = hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.no_vignette)
            .expect("the build's entry");
        let mut code = vec![0xCCu8; 0x49_6C00];
        for s in &p.skips {
            code[s.jne..s.jne + 2].copy_from_slice(&s.stock());
            code[s.hash_at..s.hash_at + 4].copy_from_slice(&s.hash.to_le_bytes());
            code[s.blend..s.blend + 5].copy_from_slice(&s.call(p.blend));
        }
        let read = |code: &[u8]| {
            let code = code.to_vec();
            move |at: usize, len: usize| code[at..at + len].to_vec()
        };
        assert_eq!(p.mismatch(read(&code)), None);
        for s in &p.skips {
            for at in [s.jne, s.jne + 1, s.hash_at, s.hash_at + 3, s.blend, s.blend + 1, s.blend + 4] {
                let mut other = code.clone();
                other[at] ^= 0x01;
                assert!(p.mismatch(read(&other)).is_some(), "title+{at:#x}");
            }
            // Already another's (a second run in the same process) is not the stock code either.
            let mut done = code.clone();
            done[s.blend..s.blend + 5].copy_from_slice(&s.call(0x1000));
            assert!(p.mismatch(read(&done)).is_some());
        }
    }

    /// A made-up image with the call and the variables as the table says is accepted; a change of any of
    /// them is refused, and nothing is then placed.
    #[test]
    fn the_picture_values_check_every_place_first() {
        let p = hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.picture_values)
            .expect("the build's entry");
        assert_eq!(p.edges().count(), PictureValues::EDGES);
        assert!(!p.edges().any(|index| index == p.vignette));
        // (the parts the check reads, by their offsets: the image itself would be 200 MB)
        let mut parts = std::collections::HashMap::new();
        let mut call = vec![0xE8];
        call.extend((p.builder as i32 - p.build_call as i32 - 5).to_le_bytes());
        parts.insert(p.build_call, call);
        let names = [
            (p.vignette, "postfx_vignette_intensity"),
            (p.gradient[0].0, "postfx_grad_top_col_r"),
            (p.gradient[0].0 + 8, "postfx_grad_bottom_col_b"),
            (p.gradient[2].0, "postfx_grad_left_col_r"),
            (p.gradient[2].0 + 8, "postfx_grad_right_col_b"),
        ];
        for index in p.edges().chain([p.vignette]) {
            let name = names.iter().find(|n| n.0 == index).map_or(0, |n| joaat(n.1));
            let entry = [index as u32, name, 1f32.to_bits()];
            parts.insert(p.table + 24 * index, entry.iter().flat_map(|w| w.to_le_bytes()).collect());
        }
        let check = |parts: &std::collections::HashMap<usize, Vec<u8>>| p.mismatch(|at, len| parts[&at][..len].to_vec(), joaat);
        assert_eq!(check(&parts), None);
        for (at, byte) in [(p.build_call, 0), (p.build_call, 3), (p.table + 24 * p.vignette, 4)] {
            let mut other = parts.clone();
            other.get_mut(&at).unwrap()[byte] ^= 1;
            assert!(check(&other).is_some(), "title+{at:#x}");
        }
        for index in p.edges() {
            for byte in [0, 11] {
                let mut other = parts.clone();
                other.get_mut(&(p.table + 24 * index)).unwrap()[byte] ^= 1;
                assert!(check(&other).is_some(), "variable {index:#x}");
            }
        }
    }

    /// The record pool's table agrees with the heap events' view of the same
    /// pool and with the title's limits.
    #[test]
    fn the_draw_record_room_matches_the_record_pool() {
        for h in HOOKS {
            let Some(room) = h.draw_record_room else {
                continue;
            };
            if let Some(events) = h.heap_events {
                assert_eq!(room.record, events.record_pool.record);
                // The allocator's exit lies after the rebuild's entry.
                assert!(
                    events.record_rebuild.rva + events.record_rebuild.entry.length() <= room.taken.rva
                );
            }
            assert_eq!(room.laid_out.target, 0xCC_8170);
            // The list of records given back in a frame: a count, then `most`
            // places (0x27108 bytes).
            assert_eq!(8 + room.most * 4, 0x2_7108);
            // An index has 17 bits; all set ends the free list.
            assert!(room.most < 0x1_FFFF);
            assert_eq!(room.taken.entry.length(), 5);
            assert!(room.records < room.bytes && room.region < room.region_size);
        }
    }

    #[test]
    fn spatial_audio_init_prologue_meets_detour_invariants() {
        for h in HOOKS {
            let Some(s) = h.spatial_audio_init else { continue };
            assert!(
                (5..=19).contains(&s.init.entry.length()),
                "detour prologue length must be in 5..=19, got {}",
                s.init.entry.length()
            );
            assert!(
                s.init.rip_relative.is_empty(),
                "spatial_audio_init prologue must have no RIP-relative operands"
            );
            assert_ne!(s.force_stereo_rva, 0, "force_stereo_rva must be non-zero");
        }
        let s = hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.spatial_audio_init)
            .expect("1.0.2.1 spatial_audio_init entry");
        assert_eq!(s.init.rva, 0x1E7_F580);
        assert_eq!(s.init.entry.length(), 12);
        assert_eq!(s.force_stereo_rva, 0x9AE_A534);
        // The note lies before the manager, in the same engine.
        assert!(s.changed_note < s.manager_in_engine);
    }
}
