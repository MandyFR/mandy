//! The title's functions, globals and offsets the texture block's two front ends use (`crate::event_pieces`,
//! `crate::event_mips`), for the 1.0.2.1 executable: each function with its first instructions, compared before the
//! replacement's jump is written over them, the loads rewritten in place, and the calls and globals the replacements
//! use. Offsets are for this one executable; what each does is said at the replacements, and each thing is named by
//! its role.

/// A title function to replace.
#[derive(Debug, Clone, Copy)]
pub struct Function {
    /// Its offset in the image.
    pub rva: usize,
    /// Its first whole instructions, five bytes or more.
    pub entry: &'static [u8],
    /// Offsets in `entry` of the 32-bit displacements of RIP-relative operands (the table's data: the replacement
    /// of a whole function needs none).
    #[allow(dead_code)]
    pub rip_relative: &'static [usize],
}

/// Streamed buffers on the card as pieces of the layer's buffers
/// (`leonida_gpu` `pieces`, `crate::event_pieces`): the title functions
/// that give a buffer object its GPU address or read one, replaced whole
/// (each with its first instructions, compared before the replacement's
/// jump is written over them), the loads of +0x18 as a GPU address
/// rewritten to read +0x38, and the title functions, globals and offsets the
/// replacements use.
#[derive(Debug, Clone, Copy)]
pub struct Pieces {
    /// the buffer's resource creation(buf, init) -> byte`: the buffer's memory (its
    /// own allocation when `init` is null or its +0x10 is 0, with `init`'s
    /// +0 source of +8 bytes copied in), a resource object at its GPU
    /// address for a buffer that wants one, +0x18 the memory, +0x38 the GPU
    /// address or, for bind & 4, a constant-view record made from it.
    pub create: Function,
    /// the title's lock of memory(lock) -> byte`: points the lock at a texture's or a
    /// buffer's memory (the title's lock: +0 the pointer, +8 and +0xC the
    /// pitches, +0x10 the resource to unmap, +0x18 the size, +0x30 the
    /// resource, +0x38 the subresource).
    pub lock: Function,
    /// the graphics root view setter(context, address, size) -> size` and
    /// the compute root view setter: store a root shader resource view's address and
    /// size in the recording context.
    pub graphics_root_view: Function,
    pub compute_root_view: Function,
    /// the ray-tracing geometry builder of a drawable(out, geometry, opaque,
    /// own_format)`: a 48-byte ray-tracing geometry from a drawable's.
    pub bvh_geometry: Function,
    /// the unordered-access alias slot's creation(slot, key, source) -> byte`: an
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

/// A load in title code rewritten in place: its bytes and what they become
/// (the same length).
#[derive(Debug, Clone, Copy)]
pub struct Load {
    pub rva: usize,
    pub old: &'static [u8],
    pub new: &'static [u8],
}

/// Title functions the pieces' replacements call, by offset in the image.
#[derive(Debug, Clone, Copy)]
pub struct PiecesCalls {
    /// the title's alloc gpu memory(gpu_kind, cpu_kind, size, align) -> memory`.
    pub alloc_gpu_memory: usize,
    /// the title's free gpu memory(cpu_kind, memory)`.
    pub free_gpu_memory: usize,
    /// the title's wants d3d resource(buf) -> byte`.
    pub wants_d3d_resource: usize,
    /// the title's fatal result check(hr)`.
    pub check_hresult: usize,
    /// the view pool's allocation(out)`: a slot of the view pool, its
    /// record's address at `out+0` (56 bytes of room).
    pub view_pool_alloc: usize,
    /// the title's transient page release ref(context, page) -> byte`.
    pub transient_page_release: usize,
    /// the title's get plane layout cached(out, desc, bind, swizzle, plane)`: a
    /// plane's layout (0x6C8 bytes): +0x10 an array slice's bytes; per mip
    /// from +0x38, 0x70 apart: +0 the size, +8 the offset, +0x10 the dword
    /// the lock takes at +0xC, +0x1C the one it takes at +8 (the pitches).
    pub plane_layout: usize,
    /// the title's format bits per element(format) -> bits`.
    pub bits_per_element: usize,
    /// the title's new rw(count, stride, cpu_kind, init, bind, gpu_kind, format,
    /// format2, owner) -> buffer`.
    pub new_rw: usize,
    /// the title's uav alias slot make views(views, buffer)`; the views' release
    /// `a title function(views)`; the title's release(buffer)`.
    pub alias_make_views: usize,
    pub alias_views_release: usize,
    pub buffer_release: usize,
}

/// Title globals the pieces' replacements read, by offset in the image.
#[derive(Debug, Clone, Copy)]
pub struct PiecesGlobals {
    /// the title's device (its method +0x428 makes a resource at an address)
    /// and the title's device main (byte +0x18: its method +0x88 writes a
    /// constant-view record; else the record is written inline).
    pub device: usize,
    pub device_main: usize,
    /// The resource interface's identifier the creation passes, and the
    /// qword of the buffer description's format, sample count, quality and
    /// layout (`a title global`).
    pub resource_iid: usize,
    pub buffer_desc: usize,
    /// The pager's windows: A's base, their size, B's base.
    pub window_a: usize,
    pub window_size: usize,
    pub window_b: usize,
    /// The vtables a buffer object has at its creation when placed in a
    /// streamed resource (the title's place from resource) and when a vertex
    /// buffer (the title's vertex buffer create, a vertex copy's in the arena).
    pub placed_vtable: usize,
    pub vertex_vtable: usize,
}


    pub const PIECES: Pieces = Pieces {
        create: Function {
            rva: 0x006_DC20,
            // Three pushes.
            entry: &[0x41, 0x57, 0x41, 0x56, 0x56],
            rip_relative: &[],
        },
        lock: Function {
            rva: 0x512_1690,
            // Three pushes.
            entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
            rip_relative: &[],
        },
        graphics_root_view: Function {
            rva: 0x4F8_0240,
            // Three pushes and the frame's allocation.
            entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20],
            rip_relative: &[],
        },
        compute_root_view: Function {
            rva: 0x248_FF90,
            // The load of window A's base, RIP-relative.
            entry: &[0x4C, 0x8B, 0x0D, 0x29, 0xDB, 0x98, 0x07],
            rip_relative: &[3],
        },
        bvh_geometry: Function {
            rva: 0x4EE_0430,
            // Three pushes.
            entry: &[0x41, 0x57, 0x41, 0x56, 0x56],
            rip_relative: &[],
        },
        uav_alias: Function {
            rva: 0x06E_B570,
            // Four pushes.
            entry: &[0x41, 0x56, 0x56, 0x57, 0x53],
            rip_relative: &[],
        },
        loads: &[
            // a title function, twice.
            Load { rva: 0x003_3EF9, old: &[0x48, 0x8B, 0x50, 0x18], new: &[0x48, 0x8B, 0x50, 0x38] },
            Load { rva: 0x003_433E, old: &[0x49, 0x8B, 0x51, 0x18], new: &[0x49, 0x8B, 0x51, 0x38] },
            // a title function.
            Load { rva: 0x09D_3995, old: &[0x48, 0x8B, 0x50, 0x18], new: &[0x48, 0x8B, 0x50, 0x38] },
            // the title's vglass draw vertex copy.
            Load { rva: 0x0EF_5F6F, old: &[0x48, 0x8B, 0x50, 0x18], new: &[0x48, 0x8B, 0x50, 0x38] },
            // a title function.
            Load { rva: 0x142_01C5, old: &[0x48, 0x8B, 0x56, 0x18], new: &[0x48, 0x8B, 0x56, 0x38] },
            // a title function.
            Load { rva: 0x39D_B069, old: &[0x49, 0x8B, 0x57, 0x18], new: &[0x49, 0x8B, 0x57, 0x38] },
            // the title's vglass entry draw vertex copy.
            Load { rva: 0x39D_B2F6, old: &[0x48, 0x8B, 0x57, 0x18], new: &[0x48, 0x8B, 0x57, 0x38] },
            // the title's thread ring draw all.
            Load { rva: 0x3A0_0EFC, old: &[0x48, 0x8B, 0x50, 0x18], new: &[0x48, 0x8B, 0x50, 0x38] },
            // pass_geom_draw_vb_override_q (displacement at +4).
            Load { rva: 0x43C_5937, old: &[0x49, 0x8B, 0x54, 0x24, 0x18], new: &[0x49, 0x8B, 0x54, 0x24, 0x38] },
            // the title's bind vpull vb and ib.
            Load { rva: 0x4B9_5C27, old: &[0x48, 0x8B, 0x57, 0x18], new: &[0x48, 0x8B, 0x57, 0x38] },
            // pass_vfxvbuffer_draw_geom_cb.
            Load { rva: 0x4E9_6CBB, old: &[0x48, 0x8B, 0x50, 0x18], new: &[0x48, 0x8B, 0x50, 0x38] },
            // a title function.
            Load { rva: 0x4F8_01C6, old: &[0x48, 0x8B, 0x50, 0x18], new: &[0x48, 0x8B, 0x50, 0x38] },
            // The compute setter's one caller.
            Load { rva: 0x325_A33B, old: &[0x48, 0x8B, 0x50, 0x18], new: &[0x48, 0x8B, 0x50, 0x38] },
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
    };



/// The replaced functions.
#[derive(Debug, Clone, Copy)]
pub struct Mips {
    /// BLAKE3 of the original executable, hex.
    pub blake3: &'static str,
    /// the title's mip residency update(job) -> issued seq`, with what only it
    /// calls (the title's mip commit levels, the title's mip create texture fresh range,
    /// the title's mip drop levels, the title's mip free fresh range from the drop).
    pub residency_update: Function,
    /// the title's mip release levels(texinfo, entry)`.
    pub release_levels: Function,
    /// the title's mip release ready(class key, levels, old memory) -> bool`.
    pub release_ready: Function,
    /// the title's mip drop ready(texinfo, levels) -> bool`.
    pub drop_ready: Function,
    /// the title's mip swap in levels(texinfo, entry)`.
    pub swap_in: Function,
    /// the title's mip slot free memory(texinfo, &slot.texture) -> texture`, with
    /// the title's mip free fresh range.
    pub slot_free_memory: Function,
    /// the texture's GPU address getter(texture) -> address`.
    pub gpu_address: Function,
    /// the texture view writer(view, texture, params) -> bool`.
    pub write_view: Function,
    /// the texture view's first level rewriter(view, first level, mode)`.
    pub rewrite_view: Function,
    /// the hashed texture's one-time readback`.
    pub readback_once: Function,
    /// the loaded texture's place constructor(texture, &map) -> texture`: a loaded texture's
    /// place constructor.
    pub init_loaded: Function,
    /// the texture's release(texture)`.
    pub release: Function,
    /// The eight CPU sampler views' fills.
    pub fills: [ViewFill; 8],
    /// the block-compressed level 0 readback(texture) -> block cache`.
    pub bc_level0: Function,
    /// the wind entry's level readbacks(entry)`.
    pub wind_levels: Function,
    /// the reader of rows of dwords from a texture's memory(object)`: the rows of dwords an
    /// archetype extension object keeps, read from a texture's memory.
    pub rows_from_memory: Function,
    /// The two calls inside the colour ramp's CPU sampler  that
    /// are made to call the layer (the function stands: 4.3 KB of vector
    /// math with these two in it): of the title's cpu address of(memory,
    /// resource)` and of the title's xg layout create(description block)`.
    pub ramp_address: CallSite,
    pub ramp_layout: CallSite,
    pub calls: Calls,
    pub globals: Globals,
}

/// A direct call in title code: where it is and its five bytes.
#[derive(Debug, Clone, Copy)]
pub struct CallSite {
    pub rva: usize,
    pub bytes: [u8; 5],
}

/// A CPU sampler view's fill: the view (its address: +8 the texels'
/// address, +16 width | height << 32, +24 the layout object), where the fill
/// finds its texture, and which of the CPU sampler views' table of layouts it gives the
/// view.
#[derive(Debug, Clone, Copy)]
pub struct ViewFill {
    pub function: Function,
    pub view: usize,
    pub texture: ViewTexture,
    pub layout: ViewLayout,
}

/// Where a fill finds its texture.
#[derive(Debug, Clone, Copy)]
pub enum ViewTexture {
    /// The title's global that holds it.
    Global(usize),
    /// A getter of no argument; `thrice`: called to test, then for the
    /// texture, then for the texture whose swizzle picks the layout.
    Getter { call: usize, thrice: bool },
}

/// The fill's entry of the CPU sampler views' table of layouts (10 more for a texture of
/// swizzle mode 9).
#[derive(Debug, Clone, Copy)]
pub enum ViewLayout {
    Fixed(usize),
    /// Entry `at` for a texture `height` rows high (the view's height then
    /// the constant), else `otherwise`.
    ByHeight { height: u16, at: usize, otherwise: usize },
}

/// Title functions the replacements call, by offset in the image; each
/// signature as read in the database.
#[derive(Debug, Clone, Copy)]
pub struct Calls {
    /// the stream pool's release(bytes)`: the stream pool's used count -= bytes`
    /// under the pager's lock (a break when it would go negative).
    pub pool_release: usize,
    /// the title's mip round alloc size(bytes) -> bytes`.
    pub round_size: usize,
    /// the title's mip file offset(texinfo, level entry) -> file offset`.
    pub file_offset: usize,
    /// the title's mip file object(file index) -> file`.
    pub file_object: usize,
    /// the title's stream read to address(file, file offset, destination,
    /// destination offset, size)`.
    pub read: usize,
    /// the title's stream issued seq -> seq`.
    pub issued_seq: usize,
    /// the title's create thunk(owner, desc, cpu, mapping, placement, bind, gpu,
    /// clear, packed, existing) -> texture`.
    pub create_texture: usize,
    /// the title's mip texinfo name hash(texinfo) -> u64`.
    pub name_hash: usize,
    /// the title's take storage or release deferred(texture, from)`.
    pub take_storage: usize,
    /// the title's release ref(texture)`.
    pub release_ref: usize,
    /// the texture view's minimum level setter(texture, mode, first level)`.
    pub set_min_mip: usize,
    /// the title's mip slot srv set min mip(slot index, first level)`.
    pub slot_set_min_mip: usize,
    /// the title's mip class level bytes(class key, level entry) -> bytes`.
    pub level_bytes: usize,
    /// the title's mip slot requested bytes(class key, slot index) -> bytes`.
    pub requested_bytes: usize,
    /// the title's mip slot push free(texinfo)`.
    pub push_free: usize,
    /// the title's desc to d3d desc thunk(out, the title's texture description, bind, allow swizzle)`:
    /// the console's 56-byte resource description.
    pub d3d_desc: usize,
    /// the view pool's allocation(&slot)`.
    pub view_alloc: usize,
    /// the view creation of the device(resource, view desc, slot)`.
    pub create_srv: usize,
    /// `a title function(out, view desc)`: the view description (40 bytes)
    /// as the console's 16 dwords of device method 0x230.
    pub view_desc: usize,
    /// the placed view creation of the device(resource desc, view desc, slot)`: device
    /// method 0x230, then the view record's publication(slot, 0)`.
    pub create_placed_srv: usize,
    /// the view record's publication(slot, to the sampler heap)`.
    pub publish_record: usize,
    /// `a title function(dictionary) -> bool`: the dictionary is loaded.
    pub dict_ready: usize,
    /// the title's mip slot texture by hash in dict(dictionary, hash) -> texture`.
    pub texture_by_hash: usize,
    /// the title's readback item create level0(texture) -> item`.
    pub readback_item: usize,
    /// `a title function(item)`: frees the item's copy destination (+0x50).
    pub item_free_dest: usize,
    /// `a title function(item)`: the item's destructor (vt+8) with delete.
    pub item_free: usize,
    /// the title's format bits per element(format) -> bits`.
    pub bits_per_element: usize,
    /// the title's xg layout linear offset vfn: the layout object's vt+24 that
    /// a readback item's plain-image mode reads rows with.
    pub linear_offset: usize,
    /// `a title function`: the calling thread's static TLS block made, where
    /// its byte +8 is 0 (the title tests it before it uses a readback item).
    pub tls_init: usize,
    /// the title's resource place base(object, &map)`.
    pub place_base: usize,
    /// the title's needs state track(bind) -> bool`.
    pub needs_state_track: usize,
    /// the title's alloc state track(texture, levels, slices, bind)`.
    pub alloc_state_track: usize,
    /// the title's desc plain size(the title's texture description) -> bytes`: every level's bytes,
    /// times the slices.
    pub plain_size: usize,
    /// the title's create d3d resource(texture, placement) -> bool`.
    pub create_resource: usize,
    /// the title's view object init(view)`: the texture's view object's vtable.
    pub view_init: usize,
    /// the title's view params clamp(texture, packed out, params)`.
    pub view_params_clamp: usize,
    /// the title's cpu address of(memory, resource) -> address`.
    pub cpu_address_of: usize,
    /// the title's release parts(parts)`.
    pub release_parts: usize,
    /// the title's texture readback sync level(texture, level, copy out) -> item`.
    pub readback_sync_level: usize,
    /// the title's new16(bytes) -> memory`.
    pub new16: usize,
    /// the title's readback item free copied src(item)`: frees +0x18 when the
    /// item copied out (+0x49).
    pub item_free_source: usize,
    /// the title's ptr reserve(array, count)`: {+0 capacity, +4 count, +8 items}.
    pub array_reserve: usize,
    /// The plain image's measures at a level: the title's level row pitch(width,
    /// format, level)`, the title's level slice pitch(the title's texture description, level)`,
    /// the title's level extent aligned(extent, format, level)`,
    /// the title's level depth(depth, dimension, level)`.
    pub row_pitch: usize,
    pub slice_pitch: usize,
    pub level_extent: usize,
    pub level_depth: usize,
    /// the title's drawable(archetype) -> drawable`: by the archetype's
    /// kind (+132) and index (+88), from its store; 0 while not loaded.
    pub archetype_drawable: usize,
    /// The allocator of the calling thread: `a title function(alignment,
    /// bytes) -> memory` and `j_j_xmem_free_any_allocator_0(memory)`.
    pub alloc_aligned: usize,
    pub free: usize,
}

/// Title globals, by offset in the image.
#[derive(Debug, Clone, Copy)]
pub struct Globals {
    /// the mip classes' table (56-byte classes, the array itself) and
    /// the mip slots (a pointer to the 16-byte slots).
    pub classes: usize,
    pub slots: usize,
    /// the pending mip jobs and the mip jobs reading with its tail.
    pub jobs_pending: usize,
    pub jobs_reading: usize,
    pub jobs_reading_tail: usize,
    /// `word_14A943AB8`: a texture is tracked (has a resource object of
    /// its own) when its +0x12 minus 1 is below this u16.
    pub tracked: usize,
    /// The one mip texture the CPU reads: the done flag (byte), the
    /// dictionary (u32), the texture and the item (pointers), the table of
    /// 16-byte texels.
    pub readback_done: usize,
    pub readback_dict: usize,
    pub readback_texture: usize,
    pub readback_item: usize,
    pub readback_table: usize,
    /// The name hash the reader finds its texture by (an immediate in its
    /// code), and `TlsIndex`, the title's static TLS slot (u32).
    pub readback_hash: u64,
    pub tls_index: usize,
    /// The loaded texture's vtable (`off_1461E0370`), the view parameters'
    /// 16 bytes that show every level and slice (`xmmword_14615C120`), the
    /// import slot of `VirtualFree`, the CPU sampler views' table of layouts (20
    /// pointers) and the XG layout object's vtable (`off_1461ECEF0`).
    pub loaded_vtable: usize,
    pub view_params_all: usize,
    pub virtual_free: usize,
    pub view_layouts: usize,
    pub layout_vtable: usize,
    /// `a title global`: the view of the default texture that stands in
    /// where an object's texture is missing.
    pub default_view: usize,
    /// the mip files' table: the registered mip files' records (56 bytes; +0
    /// the file's texinfos, 8 bytes each; +36 the hash of the file's path),
    /// an array of pointers indexed by a texinfo's byte +4
    /// (the title's mip file object, the title's mip texinfo name hash).
    pub files: usize,
}

const MIPS: &[Mips] = &[Mips {
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    // push r15, r14, r13, r12.
    residency_update: Function { rva: 0x12_2CE0, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], rip_relative: &[] },
    // push r14, rsi, rdi, rbx; sub rsp, 28h.
    release_levels: Function { rva: 0x12_1C70, entry: &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28], rip_relative: &[] },
    // push rsi; sub rsp, 20h; mov rsi, r8.
    release_ready: Function { rva: 0x4FD_2620, entry: &[0x56, 0x48, 0x83, 0xEC, 0x20, 0x4C, 0x89, 0xC6], rip_relative: &[] },
    // push r15, r14, rsi, rdi, rbp, rbx.
    drop_ready: Function { rva: 0x4FD_26E0, entry: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53], rip_relative: &[] },
    // push rsi, rdi, rbp, rbx; movzx eax, word [rcx+6].
    swap_in: Function { rva: 0x43C_4BF0, entry: &[0x56, 0x57, 0x55, 0x53, 0x0F, 0xB7, 0x41, 0x06], rip_relative: &[] },
    // push r15, r14, rsi, rdi, rbx.
    slot_free_memory: Function { rva: 0x516_B5D0, entry: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53], rip_relative: &[] },
    // sub rsp, 28h; mov rax, rcx.
    gpu_address: Function { rva: 0x4EC_C8F0, entry: &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xC8], rip_relative: &[] },
    // push r14, rsi, rdi, rbp, rbx.
    write_view: Function { rva: 0x501_F530, entry: &[0x41, 0x56, 0x56, 0x57, 0x55, 0x53], rip_relative: &[] },
    // push r14, rsi, rdi, rbp, rbx.
    rewrite_view: Function { rva: 0x4EC_C510, entry: &[0x41, 0x56, 0x56, 0x57, 0x55, 0x53], rip_relative: &[] },
    // push r15, r14, r12, rsi, rdi, rbp, rbx.
    readback_once: Function { rva: 0x12_3730, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53], rip_relative: &[] },
    // push rsi, rdi, rbp, rbx; sub rsp, 78h.
    init_loaded: Function { rva: 0x32_5090, entry: &[0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x78], rip_relative: &[] },
    // push rsi; sub rsp, 40h.
    release: Function { rva: 0x4FB_0460, entry: &[0x56, 0x48, 0x83, 0xEC, 0x40], rip_relative: &[] },
    // Each: push rsi; sub rsp, 20h; or sub rsp, 28h and the test of the
    // view's address (cmp qword [rip+disp], 0: never run again, so its
    // displacement needs no fixing).
    fills: [
        ViewFill {
            // a CPU sampler view's fill (g)
            function: Function {
                rva: 0xB_4670,
                entry: &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x83, 0x3D, 0x94, 0xBD, 0xE1, 0x07, 0x00],
                rip_relative: &[],
            },
            view: 0x7ED_0408,
            texture: ViewTexture::Global(0x7C8_4470),
            layout: ViewLayout::Fixed(8),
        },
        ViewFill {
            // a CPU sampler view's fill (f)
            function: Function { rva: 0xB_46E0, entry: &[0x56, 0x48, 0x83, 0xEC, 0x20], rip_relative: &[] },
            view: 0x7EC_8948,
            texture: ViewTexture::Getter { call: 0x5CD_6EE0, thrice: true },
            layout: ViewLayout::Fixed(0),
        },
        ViewFill {
            // a CPU sampler view's fill (h)
            function: Function { rva: 0xB_4760, entry: &[0x56, 0x48, 0x83, 0xEC, 0x20], rip_relative: &[] },
            view: 0x7ED_03C8,
            texture: ViewTexture::Getter { call: 0x504_3E10, thrice: true },
            layout: ViewLayout::Fixed(2),
        },
        ViewFill {
            // a CPU sampler view's fill (d)
            function: Function { rva: 0x1F_2960, entry: &[0x56, 0x48, 0x83, 0xEC, 0x20], rip_relative: &[] },
            view: 0x7EC_EB48,
            texture: ViewTexture::Getter { call: 0x504_3D40, thrice: true },
            layout: ViewLayout::Fixed(3),
        },
        ViewFill {
            // a CPU sampler view's fill (c)
            function: Function {
                rva: 0x2D_EC90,
                entry: &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x83, 0x3D, 0x94, 0x17, 0xBF, 0x07, 0x00],
                rip_relative: &[],
            },
            view: 0x7ED_0428,
            texture: ViewTexture::Global(0x7C8_4480),
            layout: ViewLayout::Fixed(9),
        },
        ViewFill {
            // a CPU sampler view's fill (b)
            function: Function {
                rva: 0x2E7_8200,
                entry: &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x83, 0x3D, 0xC4, 0x1F, 0x05, 0x05, 0x00],
                rip_relative: &[],
            },
            view: 0x7EC_A1C8,
            texture: ViewTexture::Getter { call: 0x504_3D70, thrice: false },
            layout: ViewLayout::ByHeight { height: 2112, at: 0, otherwise: 5 },
        },
        ViewFill {
            // a CPU sampler view's fill (e)
            function: Function {
                rva: 0x2E7_82A0,
                entry: &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x83, 0x3D, 0xA4, 0x37, 0x05, 0x05, 0x00],
                rip_relative: &[],
            },
            view: 0x7EC_BA48,
            texture: ViewTexture::Getter { call: 0x504_3CE0, thrice: false },
            layout: ViewLayout::ByHeight { height: 2112, at: 1, otherwise: 6 },
        },
        ViewFill {
            // a CPU sampler view's fill (a)
            function: Function {
                rva: 0x2E7_8340,
                entry: &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x83, 0x3D, 0xA4, 0x80, 0x05, 0x05, 0x00],
                rip_relative: &[],
            },
            view: 0x7ED_03E8,
            texture: ViewTexture::Getter { call: 0x504_3D10, thrice: false },
            layout: ViewLayout::ByHeight { height: 1056, at: 4, otherwise: 7 },
        },
    ],
    // push rsi, rdi; sub rsp, 28h.
    bc_level0: Function { rva: 0x56E_1990, entry: &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28], rip_relative: &[] },
    // push r15, r14, rsi.
    wind_levels: Function { rva: 0x97_82F0, entry: &[0x41, 0x57, 0x41, 0x56, 0x56], rip_relative: &[] },
    // push rbp, r15, r14.
    rows_from_memory: Function { rva: 0x404_D770, entry: &[0x55, 0x41, 0x57, 0x41, 0x56], rip_relative: &[] },
    ramp_address: CallSite { rva: 0x77_A75D, bytes: [0xE8, 0xDE, 0x81, 0x85, 0x04] },
    ramp_layout: CallSite { rva: 0x77_A876, bytes: [0xE8, 0x45, 0xF3, 0x1F, 0x00] },
    calls: Calls {
        pool_release: 0x221_C130,
        round_size: 0x4FD_2840,
        file_offset: 0x4ED_31E0,
        file_object: 0x55C_4FE0,
        read: 0x19_41B0,
        issued_seq: 0x19_40C0,
        create_texture: 0x520_4E60,
        name_hash: 0x50E_2130,
        take_storage: 0x545_4CA0,
        release_ref: 0x4FB_0380,
        set_min_mip: 0x555_EB70,
        slot_set_min_mip: 0x4EC_C4F0,
        level_bytes: 0x3BD_D2C0,
        requested_bytes: 0x43C_5080,
        push_free: 0x516_B6B0,
        d3d_desc: 0x4EC_C7F0,
        view_alloc: 0x6_DE60,
        create_srv: 0x16_4EE0,
        view_desc: 0x4EC_C890,
        create_placed_srv: 0x4EC_C800,
        publish_record: 0x4EC_C830,
        dict_ready: 0x4E3_EE00,
        texture_by_hash: 0x2E_7220,
        readback_item: 0x5CA_C460,
        item_free_dest: 0x1F7_9130,
        item_free: 0x18E_F680,
        bits_per_element: 0x4D9_F3C0,
        linear_offset: 0x248_4B50,
        tls_init: 0x55D_B994,
        place_base: 0x4EC_5580,
        needs_state_track: 0x4EC_5500,
        alloc_state_track: 0x48_D790,
        plain_size: 0x97_9820,
        create_resource: 0x193_DE10,
        view_init: 0x4EC_5540,
        view_params_clamp: 0x54D_BDA0,
        cpu_address_of: 0x4FD_2940,
        release_parts: 0x4FB_0540,
        readback_sync_level: 0x97_9590,
        new16: 0x4F9_7130,
        item_free_source: 0x97_9E00,
        array_reserve: 0x579_1040,
        row_pitch: 0x16F_7250,
        slice_pitch: 0x16F_7280,
        level_extent: 0x515_1F10,
        level_depth: 0x97_9900,
        archetype_drawable: 0x4E9_1330,
        alloc_aligned: 0x4D9_C140,
        free: 0x4D9_C130,
    },
    globals: Globals {
        classes: 0x9C3_E1D0,
        slots: 0x9C3_E108,
        jobs_pending: 0x9C3_D808,
        jobs_reading: 0x9C3_D818,
        jobs_reading_tail: 0x9C3_D820,
        tracked: 0xA94_3AB8,
        readback_done: 0x8D4_2B44,
        readback_dict: 0x8D4_2B40,
        readback_texture: 0x8D4_2B48,
        readback_item: 0x8D4_2B50,
        readback_table: 0x8D4_2B60,
        readback_hash: 0xC4A9_C59F_29BB_24DD,
        tls_index: 0x6E0_8B2C,
        loaded_vtable: 0x61E_0370,
        view_params_all: 0x615_C120,
        virtual_free: 0x679_3A70,
        view_layouts: 0x7EC_88A0,
        layout_vtable: 0x61E_CEF0,
        default_view: 0x999_E9E0,
        files: 0x929_CF20,
    },
}];

/// The table of this build.
pub fn mips() -> &'static Mips {
    &MIPS[0]
}

/// The title's two stores of render-target memory sized for the console it sees, each fixed at start and never grown,
/// each ending the title at a break when a set of targets does not fit: the write-combined heap (its size, and its
/// allocator for the heap committed as the title allocates from it, `leonida_gpu::wcdemand`) and the alias pool
/// (`LEONIDA_EVENT_MEMORY`; `crate::event_detours::capacities`). Offsets in the image.
#[derive(Debug, Clone, Copy)]
pub struct Capacities {
    pub blake3: &'static str,
    /// The write-combined heap's size (memtype 2) in the two rows of the title's memory-type size table, Series S then
    /// Series X: the u64 and its value. The title's memtype heap setup commits that much once and gives it to the
    /// heap's allocator, which keeps offsets and lengths as u32: under 4 GiB. Every dedicated render target, and every
    /// buffer and texture made with CPU kind 0 or 1, draws on it; the allocator breaks when no free range fits.
    pub wc_heap: [(usize, u64); 2],
    /// the heap's allocator object: +48 the heap's size, +88 the bytes handed out (what its entry +0x60 returns),
    /// +128 the largest allocation made.
    pub wc_heap_allocator: usize,
    /// the allocator's alloc entry(allocator, size, align) -> address` and its free entry(allocator, address)`: the
    /// two entries of the allocator's class (the heap's object and the ray-tracing structure arena's) that every
    /// allocation and every free of the heap ends in; the alloc returns 0 when no range fits, the free takes no size.
    pub wc_heap_alloc: Function,
    pub wc_heap_free: Function,
    /// The alias pool's count of 64 KiB pages, Series S then Series X: the instruction that loads it (`mov eax, imm32`,
    /// `mov esi, imm32`, in the pool's page allocation called from the graphics device's start), its opcode byte and
    /// the count. The count goes through a 32-bit `shl 16` to bytes: under 0x10000. The pool's placer breaks when the
    /// most bytes of aliased targets and buffers alive at one render step pass it.
    pub alias_pages: [(usize, u8, u32); 2],
    /// The pool's page numbers: a u64 a page, with room for 0x4000 before the next global.
    pub alias_page_table: usize,
    /// The four instructions that address that table, each `lea reg, [rip + disp32]` of seven bytes: its offset and
    /// its first three bytes (three in the placer, one in the page allocation). No other code names the table.
    pub alias_page_table_uses: [(usize, [u8; 3]); 4],
}

const CAPACITIES: &[Capacities] = &[Capacities {
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    wc_heap: [(0x618_6268, 0x4FD0_0000), (0x618_62B8, 0x8970_0000)],
    wc_heap_allocator: 0x71C_2808,
    // Four pushes and the frame's allocation.
    wc_heap_alloc: Function { rva: 0x221_A620, entry: &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28], rip_relative: &[] },
    // Three pushes and the frame's allocation.
    wc_heap_free: Function { rva: 0x53E_A000, entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20], rip_relative: &[] },
    alias_pages: [(0x1D4_88AC, 0xB8, 0x1290), (0x1D4_88B1, 0xBE, 0x2C60)],
    alias_page_table: 0x75E_AEE0,
    alias_page_table_uses: [
        (0x247_3FA1, [0x4C, 0x8D, 0x1D]),
        (0x247_4079, [0x4C, 0x8D, 0x1D]),
        (0x247_40EC, [0x4C, 0x8D, 0x1D]),
        (0x5EB_278D, [0x4C, 0x8D, 0x05]),
    ],
}];

/// The table of the write-combined heap's allocator for the build whose BLAKE3 is `blake3_hex`.
pub fn capacities(blake3_hex: &str) -> Option<&'static Capacities> {
    CAPACITIES.iter().find(|c| c.blake3.eq_ignore_ascii_case(blake3_hex))
}

/// The title's shared tables of views, one per global shader block and frame half (the persistent tables of
/// [`DescriptorTables`]): the first bind of a block in a frame runs the block's setter and rewrites every entry of its
/// table, then sets the block's byte; a bind that finds the byte set binds the table's address alone. Nothing orders
/// the threads that record: each that binds a block before the first has set its byte rewrites the same table, while
/// one that has finished may be recording draws that name it. The console reads the entries when the card runs the
/// draws; the layer reads them when a draw is recorded (its lists of staged views, and with the event memory off its
/// tables made afresh: `crate::event_detours::global_tables`). The model's table. Offsets in the image.
#[derive(Debug, Clone, Copy)]
pub struct GlobalTables {
    pub blake3: &'static str,
    /// The graphics bind of a block's table `(context, block)` and the compute one, two integer arguments each.
    pub binds: [Function; 2],
    /// The title's bytes per block (bit 0: written this frame), and the number of blocks.
    pub written: usize,
    pub blocks: usize,
}

const GLOBAL_TABLES: &[GlobalTables] = &[GlobalTables {
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    // Each begins with four pushes (r15, r14, r13, r12).
    binds: [
        Function { rva: 0x4D_5880, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], rip_relative: &[] },
        Function { rva: 0x10_2830, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], rip_relative: &[] },
    ],
    written: 0x765_1190,
    blocks: 62,
}];

/// The table of the global blocks' binds for the build whose BLAKE3 is `blake3_hex`.
pub fn global_tables(blake3_hex: &str) -> Option<&'static GlobalTables> {
    GLOBAL_TABLES.iter().find(|t| t.blake3.eq_ignore_ascii_case(blake3_hex))
}

/// What describes the title's descriptor tables to the layer (`leonida_gpu::tablefill`, `LEONIDA_EVENT_MEMORY`;
/// `crate::event_detours::descriptor_tables`), the model's table. A transient table is filled whole by one of two
/// functions and bound right after, in the same call on the same thread; the persistent tables of the global blocks
/// are objects made once at the title's init. Offsets in the image.
#[derive(Debug, Clone, Copy)]
pub struct DescriptorTables {
    pub blake3: &'static str,
    /// The graphics table fill `(binding block, layout, table)` (graphics, and dispatches on a graphics context) and
    /// the async compute table fill, the same arguments; neither returns a value. Each is reached only through the
    /// jump of its thunk, and writes every entry the layout names into the table, which nothing writes after.
    pub fills: [Function; 2],
    /// The title's array of persistent table objects, `count` pointers (null until the title's init makes them, and
    /// for a block whose hash has no layout); the byte its maker sets when it has made them all; in an object, the
    /// layout pointer (its low two bits the root table index) and the table's address.
    pub objects: usize,
    pub count: usize,
    pub made: usize,
    pub layout_at: usize,
    pub table_at: usize,
}

const DESCRIPTOR_TABLES: &[DescriptorTables] = &[DescriptorTables {
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    // Each begins with eight pushes and the frame's allocation; the first four pushes (r15, r14, r13, r12) are
    // displaced.
    fills: [
        Function { rva: 0x4D9_EFD0, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], rip_relative: &[] },
        Function { rva: 0x4EE_C8E0, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], rip_relative: &[] },
    ],
    objects: 0x765_0D90,
    count: 124,
    made: 0x765_118C,
    layout_at: 8,
    table_at: 0x10,
}];

/// The table of the descriptor tables' fills and objects for the build whose BLAKE3 is `blake3_hex`.
pub fn descriptor_tables(blake3_hex: &str) -> Option<&'static DescriptorTables> {
    DESCRIPTOR_TABLES.iter().find(|t| t.blake3.eq_ignore_ascii_case(blake3_hex))
}

/// The title's 16-bit range allocator (`crate::event_detours::range_allocator`), and its two defects. Its slot ensure
/// reads a slot's two sizes outside the allocator's lock, then calls helpers that each take the lock only around
/// themselves: two workers can both pass the size test on one slot and overwrite a live node, so a free list takes a
/// cycle a walker then spins on (a title thread busy for good while another waits for the allocator's lock: the 4070
/// freeze of 2026-12-07 with `LEONIDA_EVENT_STREAM_BUDGET_MB=2500`, a thread in the slot ensure's helper and our pager
/// hook waiting for the lock at title+0x4B40), or a link becomes -1. And its free-node check takes -1 as an index,
/// which the merge scales by the node's 20 bytes into a write far outside the array. Both fixes are the model's
/// (larpcity/larp 7c24b49, GPL-3.0-or-later), itself after Victory-xmem's `range_allocator.rs` (PR #466, by
/// vMohammad24, GPL-3.0-or-later): same sites, same mechanism. Offsets in the image.
#[derive(Debug, Clone, Copy)]
pub struct RangeAllocator {
    pub blake3: &'static str,
    /// The slot ensure, `(this, size, slot) -> usize` (`.pdata` 0xBC0380..0xBC0442, one caller at +0x82CD41): reads slot
    /// A's and slot B's sizes, frees and allocates on whichever is short, and ends in a tail call that reads the slot
    /// again. Wrapped whole, so the read, the helpers and the tail call are one step under the allocator's lock.
    pub slot_ensure: Function,
    /// The allocator's recursive critical section: its object, its lock entry (which counts its owner's re-entries)
    /// and its unlock entry. The helpers the slot ensure calls take the same object, so the wrapper's lock nests.
    pub lock_object: usize,
    pub lock: usize,
    pub unlock: usize,
    /// The free-node check's compare with the lower list head, `je` made `jbe`: the two heads are the node array's
    /// last two nodes (capacity-2, capacity-1), so "the lower head and up" is exactly the out-of-range half, -1
    /// included, and every legal index means what it did.
    pub is_free_node_head: Load,
    /// The allocator's globals: the node array's capacity (u32), the free-range watermark (u16) and the two reserved
    /// list heads (u16), which the allocator's init sets to the capacity's last two nodes. Said once at the first slot
    /// ensure, to see on the running image that they are what the patch assumes.
    pub capacity: usize,
    pub watermark: usize,
    pub head_a: usize,
    pub head_b: usize,
}

const RANGE_ALLOCATORS: &[RangeAllocator] = &[RangeAllocator {
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    // push rsi, rdi, rbp, rbx; sub rsp, 28h; mov ebp, [r8+4]; mov rdi, r8.
    slot_ensure: Function {
        rva: 0xBC_0380,
        entry: &[0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x41, 0x8B, 0x68, 0x04, 0x4C, 0x89, 0xC7],
        rip_relative: &[],
    },
    lock_object: 0x76B_8E70,
    lock: 0x4B40,
    unlock: 0x4D9_DAB0,
    // cmp word [rip+disp32], cx; je short +0x0A.
    is_free_node_head: Load {
        rva: 0xAD_52DB,
        old: &[0x66, 0x39, 0x0D, 0x4E, 0x9D, 0x5B, 0x08, 0x74, 0x0A],
        new: &[0x66, 0x39, 0x0D, 0x4E, 0x9D, 0x5B, 0x08, 0x76, 0x0A],
    },
    capacity: 0x908_F01C,
    watermark: 0x908_F02E,
    head_a: 0x908_F030,
    head_b: 0x908_F032,
}];

/// The table of the title's range allocator for the build whose BLAKE3 is `blake3_hex`.
pub fn range_allocator(blake3_hex: &str) -> Option<&'static RangeAllocator> {
    RANGE_ALLOCATORS.iter().find(|r| r.blake3.eq_ignore_ascii_case(blake3_hex))
}

#[cfg(test)]
mod range_allocator_tests {
    use super::range_allocator;

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    /// The free-node patch changes one byte of the check, `je` to `jbe`: same length, same compare, same target, so
    /// the set of free nodes only ever narrows.
    #[test]
    fn the_free_node_check_rejects_the_negative_index() {
        let p = range_allocator(BUILD).expect("the build's entry").is_free_node_head;
        assert_eq!(p.old.len(), p.new.len());
        assert_eq!(p.old[7], 0x74, "je short");
        assert_eq!(p.new[7], 0x76, "jbe short");
        assert_eq!(&p.old[..7], &p.new[..7], "the compare is as it was");
        assert_eq!(p.old[8], p.new[8], "the same target");
        assert_eq!(p.old.iter().zip(p.new).filter(|(old, new)| old != new).count(), 1);
    }

    /// The slot ensure's first instructions are whole, fit a detour's displacement and hold no RIP-relative operand,
    /// so the detour can move them to its copy (`leonida_loader::detour`).
    #[test]
    fn the_slot_ensure_prologue_fits_a_detour() {
        let f = range_allocator(BUILD).expect("the build's entry").slot_ensure;
        assert_eq!(f.entry.len(), 15);
        assert!((5..=19).contains(&f.entry.len()));
        assert!(f.rip_relative.is_empty());
    }

    /// The allocator's globals where the build has them: the u32 capacity, the u16 watermark 0x12 bytes on, then the
    /// two u16 list heads right after it, as the free-node patch and its one-shot line read them; and the slot ensure's
    /// entry is its four pushes and the frame's allocation.
    #[test]
    fn the_globals_and_the_entry_are_the_builds() {
        let r = range_allocator(BUILD).expect("the build's entry");
        assert_eq!(r.capacity, 0x908_F01C);
        assert_eq!(r.watermark, r.capacity + 0x12);
        assert_eq!(r.head_a, r.watermark + 2);
        assert_eq!(r.head_b, r.head_a + 2);
        assert_eq!(&r.slot_ensure.entry[..8], &[0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28]);
        assert_eq!((r.lock_object, r.lock, r.unlock), (0x76B_8E70, 0x4B40, 0x4D9_DAB0));
        assert!(range_allocator("00").is_none());
    }
}

/// Mip streaming's decisions, for the diagnostics counts that follow each mip slot (`leonida_gpu` `texevents` `mips`;
/// `crate::event_detours::mip_counts`). Read in the title's code; a mip slot is named by the u16 at texinfo+6, the
/// index into the slot array.
#[cfg(feature = "diagnostics")]
#[derive(Debug, Clone, Copy)]
pub struct MipCounts {
    pub blake3: &'static str,
    /// the job's add entry(job, texinfo, target, prio) -> u32`: adds one entry to the job (target a level count; more
    /// is a load). Returns 0 added, 1 the job's page budget passed, 2 its ring full. Four register arguments.
    pub add_entry: Function,
    /// the request's eligibility(class, slot, job, target, force) -> u8`: the fifth argument on the stack.
    pub eligible: Function,
    /// the budget's lowering of caps(&saved, shortfall, lo, hi) -> u32`: lowers the lowest-priority owners' caps one
    /// band until the shortfall is covered, adding what it saves to the i64 at rcx.
    pub lower_caps: Function,
    /// the records' expiry(map)`: ages every record and releases the handle of each whose age reached its timeout.
    pub expire: Function,
    /// the stream handle's release(&handle)`: a live handle (low 29 bits nonzero) leaves its owner's band.
    pub release: Function,
    /// the stream record's making(record, handle, band, ...)`: seven arguments, three on the stack, the sixth a float.
    pub record_init: Function,
    /// the owner's band setting(owner, band)`: the owner's band (byte +13 bits 4-6) moves to dl.
    pub set_band: Function,
    /// Offsets in the image: the mip slot table, the mip class table, the three job limits, the stream's starved
    /// flag, its pressure state, its pressure reserve, the stream pool's used bytes and budget, the frame step time,
    /// the streaming tick's viewport, its four scales, the samplers' global mip bias and the streaming motion state
    /// (as `leonida_gpu::texevents::mips::Globals` names them).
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

#[cfg(feature = "diagnostics")]
const MIP_COUNTS: &[MipCounts] = &[MipCounts {
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    // push r15, r14, r13.
    add_entry: Function { rva: 0xF_CFB0, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55], rip_relative: &[] },
    // push rsi; push rdi; and ecx, 0FFFh.
    eligible: Function { rva: 0xF_CF00, entry: &[0x56, 0x57, 0x81, 0xE1, 0xFF, 0x0F, 0x00, 0x00], rip_relative: &[] },
    // push r15, r14, r13.
    lower_caps: Function { rva: 0x3E4_5000, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55], rip_relative: &[] },
    // push r15, r14, r13.
    expire: Function { rva: 0x4E4_63F0, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55], rip_relative: &[] },
    // push rsi; sub rsp, 20h.
    release: Function { rva: 0x4E3_AF50, entry: &[0x56, 0x48, 0x83, 0xEC, 0x20], rip_relative: &[] },
    // push r14, rsi, rdi, rbp.
    record_init: Function { rva: 0x51A_C1F0, entry: &[0x41, 0x56, 0x56, 0x57, 0x55], rip_relative: &[] },
    // push r15, r14, rsi, rdi.
    set_band: Function { rva: 0x4DA_C230, entry: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57], rip_relative: &[] },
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
}];

/// The table of mip streaming's decisions for the build whose BLAKE3 is `blake3_hex`.
#[cfg(feature = "diagnostics")]
pub fn mip_counts(blake3_hex: &str) -> Option<&'static MipCounts> {
    MIP_COUNTS.iter().find(|m| m.blake3.eq_ignore_ascii_case(blake3_hex))
}
