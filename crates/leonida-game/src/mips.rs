//! Streamed textures' functions that name memory, by build: the title
//! functions `apps/leonida` `mips.rs` replaces whole (each with its first
//! instructions, compared before the replacement's jump is written), the
//! title functions the replacements call and the title's globals they
//! read. Offsets are for one exact executable. What each function does
//! is said at the replacements.

use leonida_core::title_code::{Code, Expected, call_bytes};

use crate::hooks::Function;

/// The replaced functions.
#[derive(Debug, Clone, Copy)]
pub struct Mips {
    /// BLAKE3 of the original executable, hex.
    pub blake3: &'static str,
    /// `tex_mip_residency_update_q(job) -> issued seq`, with what only it
    /// calls (`tex_mip_commit_levels_q`, `tex_mip_create_texture_fresh_range_q`,
    /// `tex_mip_drop_levels_q`, `tex_mip_free_fresh_range_q` from the drop).
    pub residency_update: Function,
    /// `tex_mip_release_levels_q(texinfo, entry)`.
    pub release_levels: Function,
    /// `tex_mip_release_ready_q(class key, levels, old memory) -> bool`.
    pub release_ready: Function,
    /// `tex_mip_drop_ready_q(texinfo, levels) -> bool`.
    pub drop_ready: Function,
    /// `tex_mip_swap_in_levels(texinfo, entry)`.
    pub swap_in: Function,
    /// `tex_mip_slot_free_memory_q(texinfo, &slot.texture) -> texture`, with
    /// `tex_mip_free_fresh_range_q`.
    pub slot_free_memory: Function,
    /// `tex_get_gpu_address(texture) -> address`.
    pub gpu_address: Function,
    /// `desc_write_texture_srv(view, texture, params) -> bool`.
    pub write_view: Function,
    /// `desc_rewrite_texture_srv_mip_range(view, first level, mode)`.
    pub rewrite_view: Function,
    /// `tex_hashed_texture_readback_once_q()`.
    pub readback_once: Function,
    /// `tex_init_loaded_q(texture, &map) -> texture`: a loaded texture's
    /// place constructor.
    pub init_loaded: Function,
    /// `tex_release(texture)`.
    pub release: Function,
    /// The eight CPU sampler views' fills `tex_cpu_view_fill_*_q()`.
    pub fills: [ViewFill; 8],
    /// `tex_bc_readback_sync_level0_q(texture) -> block cache`.
    pub bc_level0: Function,
    /// `tex_wind_entry_level_readbacks_create_q(entry)`.
    pub wind_levels: Function,
    /// `tex_rows_u32_read_from_memory_q(object)`: the rows of dwords an
    /// archetype extension object keeps, read from a texture's memory.
    pub rows_from_memory: Function,
    /// The two calls inside `tex_colour_ramp_sample_cpu_q` 0x140779DA0 that
    /// are made to call the layer (the function stands: 4.3 KB of vector
    /// math with these two in it): of `tex_cpu_address_of_q(memory,
    /// resource)` and of `tex_xg_layout_create_q(description block)`.
    pub ramp_address: CallSite,
    pub ramp_layout: CallSite,
    /// `tex_mip_job_add_entry_q(job, texinfo, target, prio)`: where it takes the end of the entry before from an entry's
    /// end, for a class laid out one entry behind another. `r14d` is the entry's index, `r15` the class, whose entries'
    /// ends are 16 bits each from +0x18, `r9w` the end. (Not a function: the instructions a stub stands in for.)
    pub add_entry: usize,
    pub first_range: Function,
    pub calls: Calls,
    pub globals: Globals,
    pub tick: Tick,
}

/// The tick of the textures' levels, for `apps/leonida` `mips/beside.rs`: where
/// the title's last render phase ends in it, what it calls that the
/// replacements do not, and the title's globals it goes by.
#[derive(Debug, Clone, Copy)]
pub struct Tick {
    /// The last instruction of the phase (`0x14011FD60`): a jump to `tick`.
    pub phase_end: usize,
    /// `tex_mip_tick_q(all) -> bool`: whether a list has a job left.
    pub tick: usize,
    /// The title's recursive lock and its release, `(lock)`.
    pub lock: usize,
    pub unlock: usize,
    /// `xmem_pager_guard_begin_q(guard, count, bytes, 0, wait)`: the guard's
    /// byte +4, taken. `xmem_pager_guard_end_q(guard)`: the batch goes.
    pub guard_begin: usize,
    pub guard_end: usize,
    /// `xmem_stream_completed_seq() -> seq`.
    pub completed: usize,
    /// The lock of the jobs' lists; the 64 locks of the texinfos dropped to
    /// none, 32 bytes each.
    pub lock_at: usize,
    pub slot_locks: usize,
    /// `g_tex_mip_jobs_releasing` with its tail, and the free jobs.
    pub releasing: usize,
    pub releasing_tail: usize,
    pub free: usize,
    /// The number of the frame (u32).
    pub frame: usize,
    /// The thread's allocator in its static TLS block, and the title's own,
    /// which its code gives a thread that has none there.
    pub tls_allocator: usize,
    pub allocator: usize,
}

/// A direct call (`call rel32`) in title code: where it is and what it calls.
#[derive(Debug, Clone, Copy)]
pub struct CallSite {
    pub rva: usize,
    pub target: usize,
}

impl CallSite {
    /// Its five bytes: a call that names its target from where it stands.
    pub const fn bytes(&self) -> [u8; 5] {
        call_bytes(self.rva, self.target)
    }

    /// The five bytes of a jump there in place of the call.
    pub const fn jump_bytes(&self) -> [u8; 5] {
        let [_, a, b, c, d] = self.bytes();
        [0xE9, a, b, c, d]
    }

    /// Whether that call is at its place in the image mapped at `base`.
    ///
    /// # Safety
    /// The image is mapped at `base` and the call lies inside it.
    pub unsafe fn stands(&self, base: usize) -> bool {
        // SAFETY: this function's contract.
        unsafe { self.bytes().read(base + self.rva) }.is_some()
    }
}

/// A CPU sampler view's fill: the view (its address: +8 the texels'
/// address, +16 width | height << 32, +24 the layout object), where the fill
/// finds its texture, and which of `g_tex_cpu_view_layouts_q` it gives the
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

/// The fill's entry of `g_tex_cpu_view_layouts_q` (10 more for a texture of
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
    /// `xmem_stream_pool_release(bytes)`: `g_mem_stream_pool_used -= bytes`
    /// under the pager's lock (a break when it would go negative).
    pub pool_release: usize,
    /// `xmem_mip_round_alloc_size(bytes) -> bytes`.
    pub round_size: usize,
    /// `tex_mip_file_offset_q(texinfo, level entry) -> file offset`.
    pub file_offset: usize,
    /// `tex_mip_file_object_q(file index) -> file`.
    pub file_object: usize,
    /// `xmem_stream_read_to_address_q(file, file offset, destination,
    /// destination offset, size)`.
    pub read: usize,
    /// `xmem_stream_issued_seq() -> seq`.
    pub issued_seq: usize,
    /// `tex_create_thunk(owner, desc, cpu, mapping, placement, bind, gpu,
    /// clear, packed, existing) -> texture`.
    pub create_texture: usize,
    /// `tex_mip_texinfo_name_hash(texinfo) -> u64`.
    pub name_hash: usize,
    /// `tex_take_storage_or_release_deferred_q(texture, from)`.
    pub take_storage: usize,
    /// `tex_release_ref(texture)`.
    pub release_ref: usize,
    /// `desc_texture_srv_set_min_mip(texture, mode, first level)`.
    pub set_min_mip: usize,
    /// `tex_mip_slot_srv_set_min_mip(slot index, first level)`.
    pub slot_set_min_mip: usize,
    /// `tex_mip_class_level_bytes(class key, level entry) -> bytes`.
    pub level_bytes: usize,
    /// `tex_mip_slot_requested_bytes_q(class key, slot index) -> bytes`.
    pub requested_bytes: usize,
    /// `tex_mip_slot_push_free_q(texinfo)`.
    pub push_free: usize,
    /// `tex_desc_to_d3d_desc_thunk(out, rage_tex_desc, bind, allow swizzle)`:
    /// the console's 56-byte resource description.
    pub d3d_desc: usize,
    /// `desc_view_pool_alloc_thunk(&slot)`.
    pub view_alloc: usize,
    /// `desc_create_srv(resource, view desc, slot)`.
    pub create_srv: usize,
    /// `sub_144ECC890(out, view desc)`: the view description (40 bytes)
    /// as the console's 16 dwords of device method 0x230.
    pub view_desc: usize,
    /// `desc_create_placed_srv(resource desc, view desc, slot)`: device
    /// method 0x230, then `desc_publish_record(slot, 0)`.
    pub create_placed_srv: usize,
    /// `desc_publish_record(slot, to the sampler heap)`.
    pub publish_record: usize,
    /// `sub_144E3EE00(dictionary) -> bool`: the dictionary is loaded.
    pub dict_ready: usize,
    /// `tex_mip_slot_texture_by_hash_in_dict_q(dictionary, hash) -> texture`.
    pub texture_by_hash: usize,
    /// `tex_readback_item_create_level0_q(texture) -> item`.
    pub readback_item: usize,
    /// `sub_141F79130(item)`: frees the item's copy destination (+0x50).
    pub item_free_dest: usize,
    /// `sub_1418EF680(item)`: the item's destructor (vt+8) with delete.
    pub item_free: usize,
    /// `d3dx_format_bits_per_element_q(format) -> bits`.
    pub bits_per_element: usize,
    /// `tex_xg_layout_linear_offset_vfn_q`: the layout object's vt+24 that
    /// a readback item's plain-image mode reads rows with.
    pub linear_offset: usize,
    /// `sub_1455DB994()`: the calling thread's static TLS block made, where
    /// its byte +8 is 0 (the title tests it before it uses a readback item).
    pub tls_init: usize,
    /// `gbuf_resource_place_base(object, &map)`.
    pub place_base: usize,
    /// `tex_needs_state_track(bind) -> bool`.
    pub needs_state_track: usize,
    /// `tex_alloc_state_track(texture, levels, slices, bind)`.
    pub alloc_state_track: usize,
    /// `tex_desc_plain_size_q(rage_tex_desc) -> bytes`: every level's bytes,
    /// times the slices.
    pub plain_size: usize,
    /// `tex_create_d3d_resource(texture, placement) -> bool`.
    pub create_resource: usize,
    /// `tex_view_object_init_q(view)`: the texture's view object's vtable.
    pub view_init: usize,
    /// `tex_view_params_clamp(texture, packed out, params)`.
    pub view_params_clamp: usize,
    /// `tex_cpu_address_of_q(memory, resource) -> address`.
    pub cpu_address_of: usize,
    /// `tex_release_parts(parts)`.
    pub release_parts: usize,
    /// `gctx_texture_readback_sync_level_q(texture, level, copy out) -> item`.
    pub readback_sync_level: usize,
    /// `xmem_new16(bytes) -> memory`.
    pub new16: usize,
    /// `tex_readback_item_free_copied_src_q(item)`: frees +0x18 when the
    /// item copied out (+0x49).
    pub item_free_source: usize,
    /// `array_ptr_reserve_q(array, count)`: {+0 capacity, +4 count, +8 items}.
    pub array_reserve: usize,
    /// The plain image's measures at a level: `tex_level_row_pitch_q(width,
    /// format, level)`, `tex_level_slice_pitch_q(rage_tex_desc, level)`,
    /// `tex_level_extent_aligned_q(extent, format, level)`,
    /// `tex_level_depth_q(depth, dimension, level)`.
    pub row_pitch: usize,
    pub slice_pitch: usize,
    pub level_extent: usize,
    pub level_depth: usize,
    /// `archetype_drawable_q(archetype) -> drawable`: by the archetype's
    /// kind (+132) and index (+88), from its store; 0 while not loaded.
    pub archetype_drawable: usize,
    /// The allocator of the calling thread: `sub_144D9C140(alignment,
    /// bytes) -> memory` and `j_j_xmem_free_any_allocator_0(memory)`.
    pub alloc_aligned: usize,
    pub free: usize,
}

/// Title globals, by offset in the image.
#[derive(Debug, Clone, Copy)]
pub struct Globals {
    /// `g_tex_mip_class_table` (56-byte classes, the array itself) and
    /// `g_tex_mip_slots` (a pointer to the 16-byte slots).
    pub classes: usize,
    pub slots: usize,
    /// `g_tex_mip_jobs_pending` and `g_tex_mip_jobs_reading` with its tail.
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
    /// import slot of `VirtualFree`, `g_tex_cpu_view_layouts_q` (20
    /// pointers) and the XG layout object's vtable (`off_1461ECEF0`).
    pub loaded_vtable: usize,
    pub view_params_all: usize,
    pub virtual_free: usize,
    pub view_layouts: usize,
    pub layout_vtable: usize,
    /// `qword_14999E9E0`: the view of the default texture that stands in
    /// where an object's texture is missing.
    pub default_view: usize,
    /// `g_tex_mip_files`: the registered mip files' records (56 bytes; +0
    /// the file's texinfos, 8 bytes each; +36 the hash of the file's path),
    /// an array of pointers indexed by a texinfo's byte +4
    /// (`tex_mip_file_object_q`, `tex_mip_texinfo_name_hash`).
    pub files: usize,
}

const MIPS: &[Mips] = &[Mips {
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    // push r15, r14, r13, r12.
    residency_update: Function { rva: 0x12_2CE0, entry: Code::new(8, 0x1d8c_6e68_bc55_19d1), rip_relative: &[] },
    // push r14, rsi, rdi, rbx; sub rsp, 28h.
    release_levels: Function { rva: 0x12_1C70, entry: Code::new(9, 0x1c97_65a5_486c_d103), rip_relative: &[] },
    // push rsi; sub rsp, 20h; mov rsi, r8.
    release_ready: Function { rva: 0x4FD_2620, entry: Code::new(8, 0xe638_1605_4eed_af07), rip_relative: &[] },
    // push r15, r14, rsi, rdi, rbp, rbx.
    drop_ready: Function { rva: 0x4FD_26E0, entry: Code::new(8, 0x98a9_81f6_60ac_e64d), rip_relative: &[] },
    // push rsi, rdi, rbp, rbx; movzx eax, word [rcx+6].
    swap_in: Function { rva: 0x43C_4BF0, entry: Code::new(8, 0x447d_c683_66ef_1e47), rip_relative: &[] },
    // push r15, r14, rsi, rdi, rbx.
    slot_free_memory: Function { rva: 0x516_B5D0, entry: Code::new(7, 0x1ac5_4164_061b_7446), rip_relative: &[] },
    // sub rsp, 28h; mov rax, rcx.
    gpu_address: Function { rva: 0x4EC_C8F0, entry: Code::new(7, 0x0955_3c9c_419a_2139), rip_relative: &[] },
    // push r14, rsi, rdi, rbp, rbx.
    write_view: Function { rva: 0x501_F530, entry: Code::new(6, 0xd61a_03a0_d462_0581), rip_relative: &[] },
    // push r14, rsi, rdi, rbp, rbx.
    rewrite_view: Function { rva: 0x4EC_C510, entry: Code::new(6, 0xd61a_03a0_d462_0581), rip_relative: &[] },
    // push r15, r14, r12, rsi, rdi, rbp, rbx.
    readback_once: Function { rva: 0x12_3730, entry: Code::new(10, 0xd6ff_fcd8_3597_c478), rip_relative: &[] },
    // push rsi, rdi, rbp, rbx; sub rsp, 78h.
    init_loaded: Function { rva: 0x32_5090, entry: Code::new(8, 0x0c00_ee7f_c02a_ffc3), rip_relative: &[] },
    // push rsi; sub rsp, 40h.
    release: Function { rva: 0x4FB_0460, entry: Code::new(5, 0xfd28_7b75_7895_adfc), rip_relative: &[] },
    // Each: push rsi; sub rsp, 20h; or sub rsp, 28h and the test of the
    // view's address (cmp qword [rip+disp], 0: never run again, so its
    // displacement needs no fixing).
    fills: [
        ViewFill {
            // tex_cpu_view_fill_rgba8_256x128_q
            function: Function {
                rva: 0xB_4670,
                entry: Code::new(12, 0x45f6_4e4c_32a7_6035),
                rip_relative: &[],
            },
            view: 0x7ED_0408,
            texture: ViewTexture::Global(0x7C8_4470),
            layout: ViewLayout::Fixed(8),
        },
        ViewFill {
            // tex_cpu_view_fill_heightmap_bc7_q
            function: Function { rva: 0xB_46E0, entry: Code::new(5, 0xfd28_db75_7896_511c), rip_relative: &[] },
            view: 0x7EC_8948,
            texture: ViewTexture::Getter { call: 0x5CD_6EE0, thrice: true },
            layout: ViewLayout::Fixed(0),
        },
        ViewFill {
            // tex_cpu_view_fill_watersystemheightmap_q
            function: Function { rva: 0xB_4760, entry: Code::new(5, 0xfd28_db75_7896_511c), rip_relative: &[] },
            view: 0x7ED_03C8,
            texture: ViewTexture::Getter { call: 0x504_3E10, thrice: true },
            layout: ViewLayout::Fixed(2),
        },
        ViewFill {
            // tex_cpu_view_fill_efc05bbf_q
            function: Function { rva: 0x1F_2960, entry: Code::new(5, 0xfd28_db75_7896_511c), rip_relative: &[] },
            view: 0x7EC_EB48,
            texture: ViewTexture::Getter { call: 0x504_3D40, thrice: true },
            layout: ViewLayout::Fixed(3),
        },
        ViewFill {
            // tex_cpu_view_fill_9eaefcc6_q
            function: Function {
                rva: 0x2D_EC90,
                entry: Code::new(12, 0xb79f_3bc0_0240_52f9),
                rip_relative: &[],
            },
            view: 0x7ED_0428,
            texture: ViewTexture::Global(0x7C8_4480),
            layout: ViewLayout::Fixed(9),
        },
        ViewFill {
            // tex_cpu_view_fill_98d5b7cd_q
            function: Function {
                rva: 0x2E7_8200,
                entry: Code::new(12, 0x2caf_006c_e8ca_e6ad),
                rip_relative: &[],
            },
            view: 0x7EC_A1C8,
            texture: ViewTexture::Getter { call: 0x504_3D70, thrice: false },
            layout: ViewLayout::ByHeight { height: 2112, at: 0, otherwise: 5 },
        },
        ViewFill {
            // tex_cpu_view_fill_f8abfe2d_q
            function: Function {
                rva: 0x2E7_82A0,
                entry: Code::new(12, 0x9752_7a55_29d3_ecb5),
                rip_relative: &[],
            },
            view: 0x7EC_BA48,
            texture: ViewTexture::Getter { call: 0x504_3CE0, thrice: false },
            layout: ViewLayout::ByHeight { height: 2112, at: 1, otherwise: 6 },
        },
        ViewFill {
            // tex_cpu_view_fill_230beef4_q
            function: Function {
                rva: 0x2E7_8340,
                entry: Code::new(12, 0x8f9e_d580_0e83_ea82),
                rip_relative: &[],
            },
            view: 0x7ED_03E8,
            texture: ViewTexture::Getter { call: 0x504_3D10, thrice: false },
            layout: ViewLayout::ByHeight { height: 1056, at: 4, otherwise: 7 },
        },
    ],
    // push rsi, rdi; sub rsp, 28h.
    bc_level0: Function { rva: 0x56E_1990, entry: Code::new(6, 0x8f01_0f00_e3b4_ee83), rip_relative: &[] },
    // push r15, r14, rsi.
    wind_levels: Function { rva: 0x97_82F0, entry: Code::new(5, 0x32e7_a4b4_3d7f_319c), rip_relative: &[] },
    // push rbp, r15, r14.
    rows_from_memory: Function { rva: 0x404_D770, entry: Code::new(5, 0xa554_a23d_bce8_a863), rip_relative: &[] },
    ramp_address: CallSite { rva: 0x77_A75D, target: 0x4FD_2940 },
    ramp_layout: CallSite { rva: 0x77_A876, target: 0x97_9BC0 },
    add_entry: 0xF_CFB0,
    first_range: Function { rva: 0xF_D188, entry: Code::new(17, 0xb305_8b4b_6d8c_99d5), rip_relative: &[] },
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
    tick: Tick {
        phase_end: 0x11_FDC3,
        tick: 0x4FD_22D0,
        lock: 0x4B40,
        unlock: 0x4D9_DAB0,
        guard_begin: 0x5_4DF0,
        guard_end: 0x504_98A0,
        completed: 0x4DA_86D0,
        lock_at: 0x9C3_E040,
        slot_locks: 0x9C3_D840,
        releasing: 0x9C3_D828,
        releasing_tail: 0x9C3_D830,
        free: 0x9C3_E110,
        frame: 0xA94_37AC,
        tls_allocator: 0x13A8,
        allocator: 0xAAD_45B0,
    },
}];

/// The table of the build with this BLAKE3 hash, if we have one for it.
pub fn mips(blake3_hex: &str) -> Option<&'static Mips> {
    MIPS.iter().find(|m| m.blake3.eq_ignore_ascii_case(blake3_hex))
}
