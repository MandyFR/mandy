//! The title's functions that make its CPU's view of a texture the card writes, replaced whole at their boundary
//! (`LEONIDA_EVENT_MEMORY`), the title's lines in the title's order, with the texture's readback buffer of the GPU
//! layer's where the title took the texture's own memory (`leonida-gpu` `copyback::buffers`, whose comment says what a
//! buffer is, when it is filled and released). The loader does not know the GPU layer: its entries are given with
//! [`set_sink`], by the crate that knows both.
//!
//! On the console the card and the CPU share the texture's memory, and the title's readers read it in place two
//! frames or more after the card wrote it. Here the card writes a host texture: what reaches the CPU is a copy into a
//! readback buffer, so where the title asked its function that answers a texture's CPU address for the texture's
//! memory, the functions below ask for the buffer, and the readers stand as they are:
//! - the init of an ocean region map's CPU view;
//! - the water query's setup of its CPU views of the region maps (its fallbacks when a view has no address);
//! - the creation of a water set A or B target with its CPU pointer;
//! - set A's clear of its ten targets through their CPU pointers: replaced by nothing, a buffer is zeros until its
//!   first copy;
//! - the creation of a water query item, whose target has its buffer from its making (the query step reads it two
//!   calls after the first dispatch into it);
//! - the query step's one call of the CPU address function (its state 3), retargeted.
//!
//! A readback item over a texture the card writes gets a block of the layer's (`crate::event_pager`'s read-back
//! destination, through [`card_written`] and [`item_block`]), which these replace around:
//! - the copy of an item's texture memory into its destination: the copy into the item's block is recorded in the
//!   title's list where the title records its copy;
//! - the free of an item's copy destination: the block is given back.
//!
//! A buffer the layer cannot make is said and stops the process: there is no memory of the title's behind these
//! addresses to fall back on. In diagnostics builds the water's samplers and the query step judge the buffers they
//! read (`leonida-gpu` `copyback::check`); in a release build no reader is detoured.
//!
//! Placed for the 1.0.2.1 executable with `LEONIDA_EVENT_MEMORY`, all or none ([`place`]): every entry and the call
//! site are compared before the first is written; when one differs nothing is placed, a line at the info level says
//! which, the title keeps its own functions and `LEONIDA_TEXTURE_BACK` lands those textures into title memory as before.
//! A failure after the comparison panics, as the pager's does.

#[cfg(feature = "diagnostics")]
use std::sync::atomic::AtomicUsize;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::heap_layout::Function;

/// A direct call in title code: where it is and its five bytes.
#[derive(Clone, Copy)]
struct CallSite {
    rva: usize,
    bytes: [u8; 5],
}

/// Title functions the replacements call, by offset in the image.
struct Calls {
    /// The bits of a format's element `(format) -> bits`.
    bits_per_element: usize,
    /// The calling thread's id `() -> id` (the system's, zero-extended), which the title keeps in its thread-local
    /// block.
    thread_id: usize,
    /// The water target's creation `(object, format, width, height, lifetime, cpu, _)`.
    uav_target_create: usize,
    /// The square water target's creation `(object, format, size, lifetime, bind)`.
    uav_target_create_square: usize,
    /// One of a query item's two plain CPU buffers `(buffer, layout)`.
    query_item_buffer: usize,
    /// The three CPU sampler view fills the query setup calls first `()`.
    fills: [usize; 3],
    /// A texture's GPU address `(texture) -> address`.
    gpu_address: usize,
    /// The graphics context's list begin `(context + context_begin)`.
    cmdlist_begin: usize,
    /// The title's free of memory of any of its allocators `(memory)`.
    free: usize,
}

/// Title globals and offsets the replacements read.
struct Globals {
    /// The region views' layout object.
    region_map_layout: usize,
    /// The three sampler views the query setup needs filled (their first qword: the view's address field is tested).
    views: [usize; 3],
    /// What the setup puts at query+0xD0; and the float it puts at query+0xD8.
    query_sampler: usize,
    query_scale: usize,
    /// In the graphics context: its command list, and what its list begin takes.
    context_list: usize,
    context_begin: usize,
    /// In the calling thread's block of the title's: the thread id kept, and its flag.
    tls_thread_id: usize,
    tls_thread_id_set: usize,
}

/// Water set B as its CPU sampler reads it: a ring of three slots of records (+0x10 a CPU pointer, +0x28 a CPU
/// pointer, +0x30 the written flag); the GPU writes slot `[slot]`, the CPU reads `(slot + 1) % 3`.
#[cfg(feature = "diagnostics")]
struct WaterSetB {
    /// Offset in the image of the slot the GPU writes.
    slot: usize,
    /// Per kind (0, 1, 2; a kind past 1 reads as 2): offset in the image of slot 0's first record, the stride of the
    /// slots, and the records a slot has, `record` apart.
    kinds: [(usize, usize, usize); 3],
    record: usize,
    /// Offsets in a record of its targets' CPU pointers and of its written flag (1 once the slot's write is
    /// recorded).
    pointers: [usize; 2],
    written: usize,
}

/// The functions replaced whole (each with its first instructions, compared before the replacement's jump is written),
/// the query step's call retargeted, what the replacements call and read, and the diagnostics' read points.
struct Table {
    /// The init of a region map's CPU view `(view, target, _)`.
    view_init: Function,
    /// The water query's setup of its CPU views `(query, slots, f, f, f) -> byte` (its one caller drops the result).
    views_setup: Function,
    /// The creation of a water set target with its CPU pointer (+0x10) `(object, format, width, height, cpu)`.
    target_create: Function,
    /// Set A's ten targets zeroed through their pointers `()`.
    targets_a_clear: Function,
    /// A readback item's copy into its destination (+0x50) `(context, item)`.
    copy_from_texture: Function,
    /// The free of a readback item's copy destination (+0x50) `(item)`.
    free_copy_dest: Function,
    /// The creation of one of the 32 water query items `(item, layout)` (+0x278 its target object, +0x288 the target's
    /// texture).
    query_item_create: Function,
    /// The query step's call of the CPU address function `(memory, resource)` (its state 3): a query target's address,
    /// read right after.
    query_read: CallSite,
    calls: Calls,
    globals: Globals,
    /// The read points the check judges: the region map sampler `(query, out, xy)`, whose query holds the views' count
    /// at +12 and their CPU addresses at +24 and +120, 32 bytes apart.
    #[cfg(feature = "diagnostics")]
    region_sample: Function,
    /// The CPU water query's samplers: set B's `(kind, cells, count, out)` reads its slot `(slot + 1) % 3`
    /// ([`WaterSetB`]); set A's `(entry, xy, out, out)` reads it through the CPU pointers in `entry` at
    /// `set_a_pointers` (the current and the previous slot of each of its three samplers).
    #[cfg(feature = "diagnostics")]
    set_b_sample: Function,
    #[cfg(feature = "diagnostics")]
    set_b: WaterSetB,
    #[cfg(feature = "diagnostics")]
    set_a_sample: Function,
    #[cfg(feature = "diagnostics")]
    set_a_pointers: &'static [usize],
}

/// The build 1.0.2.1: RVAs, first bytes and offsets, as the other tables here keep them.
const TABLE: Table = Table {
    // push rsi, rdi, rbx; sub rsp, 20h.
    view_init: Function { rva: 0x1FE_2E30, entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20], rip_relative: &[] },
    // push r15, r14, rsi, rdi, rbp, rbx.
    views_setup: Function { rva: 0x4F4_1850, entry: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53], rip_relative: &[] },
    // push rsi, rdi; sub rsp, 38h.
    target_create: Function { rva: 0x291_3410, entry: &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x38], rip_relative: &[] },
    // sub rsp, 28h; movsxd rax, [rip+disp] (never run again: its displacement needs no fixing).
    targets_a_clear: Function {
        rva: 0x5EB_EA10,
        entry: &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x63, 0x05, 0xBD, 0x57, 0x7F, 0x01],
        rip_relative: &[],
    },
    // push rsi, rdi, rbx; sub rsp, 30h.
    copy_from_texture: Function { rva: 0x97_9650, entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30], rip_relative: &[] },
    // push rsi; sub rsp, 20h.
    free_copy_dest: Function { rva: 0x1F7_9130, entry: &[0x56, 0x48, 0x83, 0xEC, 0x20], rip_relative: &[] },
    // push rsi, rdi, rbx; sub rsp, 30h.
    query_item_create: Function { rva: 0x292_60E0, entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30], rip_relative: &[] },
    query_read: CallSite { rva: 0x149_1356, bytes: [0xE8, 0xE5, 0x15, 0xB4, 0x03] },
    calls: Calls {
        bits_per_element: 0x4D9_F3C0,
        thread_id: 0x63F0,
        uav_target_create: 0x291_34E0,
        uav_target_create_square: 0x291_34B0,
        query_item_buffer: 0x1FB_66C0,
        fills: [0xB_4760, 0xB_46E0, 0xB_4670],
        gpu_address: 0x4EC_C8F0,
        cmdlist_begin: 0x18_8430,
        free: 0x4D9_C130,
    },
    globals: Globals {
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
    #[cfg(feature = "diagnostics")]
    region_sample: Function { rva: 0x51D_CFF0, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], rip_relative: &[] },
    // push r14, rsi, rdi, rbp, rbx.
    #[cfg(feature = "diagnostics")]
    set_b_sample: Function { rva: 0x4_7640, entry: &[0x41, 0x56, 0x56, 0x57, 0x55, 0x53], rip_relative: &[] },
    #[cfg(feature = "diagnostics")]
    set_b: WaterSetB {
        slot: 0x7B9_9A38,
        kinds: [(0x7B9_96B0, 0x40, 1), (0x7B9_9770, 0x78, 2), (0x7B9_98D8, 0x40, 1)],
        record: 0x38,
        pointers: [0x10, 0x28],
        written: 0x30,
    },
    // push r15, r14, r13.
    #[cfg(feature = "diagnostics")]
    set_a_sample: Function { rva: 0x124_E100, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55], rip_relative: &[] },
    #[cfg(feature = "diagnostics")]
    set_a_pointers: &[0x20, 0x38, 0x60, 0x78, 0xA0, 0xB8],
};

/// What a texture's readback buffer is asked for (`leonida-gpu` `copyback::buffers::Case`): counts only, the mechanism
/// is one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    /// An ocean region map's CPU view (its init, the query setup's fallbacks).
    RegionMap,
    /// A water query target (the query step).
    QueryTarget,
    /// A water set A or B target (its creation with a CPU pointer).
    WaterTarget,
}

/// Which water set a sampler reads (`leonida-gpu` `copyback::check::WaterSet`).
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaterSet {
    /// The shallow-water composite.
    A,
    /// The compressed height fields' ring.
    B,
}

/// The GPU layer's entries (`leonida-gpu` `copyback::buffers`, `copyback::check`).
#[derive(Clone, Copy)]
pub struct Sink {
    /// The readback buffer of the texture whose resource object is `resource`, made at the first ask; `Err` says why
    /// there is none.
    pub texture_buffer: fn(resource: usize, case: Case) -> Result<usize, &'static str>,
    /// Whether the texture whose resource object is `resource` is one the card writes, as an item's block needs it.
    pub card_written: fn(resource: usize) -> bool,
    /// A block for an item over a texture the card writes, of its level and slice, rows at `pitch`, at least `size`
    /// bytes; `Err` says why there is none.
    pub item_block: fn(resource: usize, level: u32, slice: u32, pitch: u32, size: u32) -> Result<usize, &'static str>,
    /// The copy of an item's level into its `block`, recorded in title list `list`; false if `block` is not the
    /// layer's.
    pub item_copy: fn(list: usize, block: usize) -> bool,
    /// The item's `block` given back; false if it is not the layer's.
    pub item_free: fn(block: usize) -> bool,
    /// The check: the title reads the buffer at `address` (the query step).
    #[cfg(feature = "diagnostics")]
    pub read_buffer: fn(address: usize),
    /// The check: the region map sampler begins with `query` (the title's query object, which the sampler reads).
    #[cfg(feature = "diagnostics")]
    pub read_views: unsafe fn(query: usize),
    /// The check: a water sampler reads the targets at `cpus`; `written` is set B's slot flag.
    #[cfg(feature = "diagnostics")]
    pub read_water: fn(set: WaterSet, cpus: &[usize], written: Option<bool>),
}

static SINK: OnceLock<Sink> = OnceLock::new();

/// Sets the GPU layer's entries (once; a later call is ignored). Before the title runs: the replacements take them at
/// their first call.
pub fn set_sink(sink: Sink) {
    let _ = SINK.set(sink);
}

fn sink() -> &'static Sink {
    SINK.get().expect("set before the title runs")
}

/// Whether the GPU layer's entries were given ([`set_sink`]).
pub fn sink_given() -> bool {
    SINK.get().is_some()
}

/// Where the image is.
static BASE: OnceLock<usize> = OnceLock::new();
/// Whether the replacements are in.
static PLACED: AtomicBool = AtomicBool::new(false);

/// Whether the copies back are placed: the title's CPU views of these textures are then the layer's readback buffers.
pub fn placed() -> bool {
    PLACED.load(Ordering::Acquire)
}

fn base() -> usize {
    *BASE.get().expect("set before the replacements are placed")
}

/// The address of title function or global `rva`.
fn at(rva: usize) -> usize {
    base() + rva
}

/// A value of `T` at `at` (title memory, any alignment).
///
/// # Safety
/// `at` is readable for `T`.
unsafe fn get<T: Copy>(at: usize) -> T {
    unsafe { (at as *const T).read_unaligned() }
}

/// # Safety
/// `at` is writable for `T`.
unsafe fn put<T>(at: usize, value: T) {
    unsafe { (at as *mut T).write_unaligned(value) }
}

/// The layer could not give a texture or an item what the title reads: said, then the process stops.
fn stop(what: &str, why: &str) -> ! {
    tracing::error!("copies back: {what}: {why}; stopping");
    std::process::abort()
}

/// # Safety
/// `rva` is a title function of no argument.
unsafe fn call0(rva: usize) -> u64 {
    // SAFETY: by the caller.
    let f: extern "system" fn() -> u64 = unsafe { std::mem::transmute(at(rva)) };
    f()
}

/// # Safety
/// `rva` is a title function of this argument.
unsafe fn call1(rva: usize, a: u64) -> u64 {
    // SAFETY: by the caller.
    let f: extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(at(rva)) };
    f(a)
}

/// The bits of a format's element, the title's answer.
fn bits(format: u8) -> u32 {
    // SAFETY: the title's function of one argument.
    unsafe { call1(TABLE.calls.bits_per_element, u64::from(format)) as u32 }
}

/// The calling thread's id as the title keeps it in its thread-local block (set when its flag is 1), made at the first
/// ask as the title makes it: the flag set, then the title's function that answers the thread id.
fn thread_id() -> u64 {
    let g = &TABLE.globals;
    // SAFETY: the thread's block of the title's and its fields; the title's function of no argument.
    unsafe {
        let block = crate::tls::title_tls_block();
        if get::<u8>(block + g.tls_thread_id_set) != 1 {
            put::<u8>(block + g.tls_thread_id_set, 1);
            let id = call0(TABLE.calls.thread_id);
            put::<u64>(block + g.tls_thread_id, id);
        }
        get::<u64>(block + g.tls_thread_id)
    }
}

/// The readback buffer of the texture whose resource object is `resource`, where the title asked its CPU address
/// function for the texture's memory.
fn buffer_of(resource: usize, case: Case) -> u64 {
    match (sink().texture_buffer)(resource, case) {
        Ok(address) => address as u64,
        Err(why) => stop(&format!("no readback buffer for a texture the CPU reads by address ({case:?})"), why),
    }
}

/// In place of the init of a region map's CPU view `(view, target, _)`: the view of an ocean region map (target +8 the
/// texture, +0x12 its level << 1) is +0 the target, +8 the texture's readback buffer, +0x10 bytes per texel, +0x14 and
/// +0x18 the level's width and height. Its only caller is the region map's creation.
extern "system" fn view_init(view: u64, target: u64, _c: u64) -> u64 {
    let (view, target) = (view as usize, target as usize);
    let id = thread_id();
    if target == 0 || id == u64::MAX {
        return id;
    }
    // SAFETY: the title's view, target and texture, as the title reads them.
    unsafe {
        let texture = get::<usize>(target + 8);
        put::<u64>(view, target as u64);
        put::<u32>(view + 0x10, bits(get::<u8>(texture + 0x3F)) >> 3);
        let level = (get::<u8>(target + 0x12) >> 1) & 0xF;
        put::<u32>(view + 0x14, (u32::from(get::<u16>(texture + 0x38)) >> level).max(1));
        put::<u32>(view + 0x18, (u32::from(get::<u16>(texture + 0x3A)) >> level).max(1));
        let address = buffer_of(get::<usize>(texture + 0x20), Case::RegionMap);
        put::<u64>(view + 8, address);
        address
    }
}

/// In place of the water query's setup of its CPU views `(query, slots, a, b, c)`: the three sampler views filled,
/// then for each of the query's three views the current (slots +0x50) and previous (+0x68) region map views' addresses,
/// sizes and layout, while every view has an address. A view with no address takes its texture's readback buffer,
/// where the title took the texture's memory. Its one caller drops the result.
extern "system" fn views_setup(query: u64, slots: u64, a: f32, b: f32, c: f32) -> u64 {
    let (calls, g) = (&TABLE.calls, &TABLE.globals);
    let (query, slots) = (query as usize, slots as usize);
    // SAFETY: the title's functions of no argument, its globals, query and slot views, as the title reads and writes
    // them.
    unsafe {
        call0(calls.fills[0]);
        let first = get::<u64>(at(g.views[0])) != 0;
        call0(calls.fills[1]);
        let both = get::<u64>(at(g.views[1])) != 0 && first;
        call0(calls.fills[2]);
        put::<u32>(query + 0xC, 3);
        let mut ok = get::<u64>(at(g.views[2])) != 0 && both;
        let mut k = 0usize;
        loop {
            if !ok || get::<u32>(slots + 8 + 16 * k) == 0 {
                return 0;
            }
            let previous = get::<usize>(slots + 0x68 + 8 * k);
            let current = get::<usize>(slots + 0x50 + 8 * k);
            if current == 0 || previous == 0 {
                return 0;
            }
            let at_k = query + 32 * k;
            let texture = get::<usize>(get::<usize>(current + 0x10) + 8);
            if texture != 0 {
                put::<u64>(at_k + 0x28, get::<u64>(at(g.region_map_layout)));
                put::<u64>(at_k + 0x20, u64::from(get::<u16>(texture + 0x3A)) << 32 | u64::from(get::<u16>(texture + 0x38)));
                let mut address = get::<u64>(current + 0x18);
                if address == 0 {
                    address = buffer_of(get::<usize>(texture + 0x20), Case::RegionMap);
                }
                put::<u64>(at_k + 0x18, address);
            }
            let texture = get::<usize>(get::<usize>(previous + 0x10) + 8);
            let address = if texture == 0 {
                get::<u64>(at_k + 0x78)
            } else {
                put::<u64>(at_k + 0x88, get::<u64>(at(g.region_map_layout)));
                put::<u64>(at_k + 0x80, u64::from(get::<u16>(texture + 0x3A)) << 32 | u64::from(get::<u16>(texture + 0x38)));
                let mut address = get::<u64>(previous + 0x18);
                if address == 0 {
                    address = buffer_of(get::<usize>(texture + 0x20), Case::RegionMap);
                }
                put::<u64>(at_k + 0x78, address);
                address
            };
            ok = address != 0 && get::<u64>(at_k + 0x18) != 0;
            k += 1;
            if k >= get::<u32>(query + 0xC) as usize {
                break;
            }
        }
        if ok {
            put::<f32>(query + 4, a);
            put::<f32>(query + 8, b);
            put::<f32>(query, c);
            put::<u64>(query + 0xD0, at(g.query_sampler) as u64);
            put::<f32>(query + 0xD8, get::<f32>(at(g.query_scale)));
        }
        u64::from(ok)
    }
}

/// In place of the creation of a water set target with its CPU pointer `(object, format, width, height, cpu)`: the
/// target made (the water target's creation `(object, format, width, height, 0, cpu, 0)`), then, unless it has one,
/// its CPU pointer (+0x10) is the texture's readback buffer. Its callers are the creations of sets A and B; the result
/// is dropped.
extern "system" fn target_create(object: u64, format: u64, width: u64, height: u64, cpu: u64) -> u64 {
    // SAFETY: the title's function of seven arguments, the arguments as the title passes them on (the fifth a qword 0,
    // the sixth the byte, the seventh a dword 0).
    unsafe {
        let f: extern "system" fn(u64, u64, u64, u64, u64, u64, u64) -> u64 =
            std::mem::transmute(at(TABLE.calls.uav_target_create));
        f(object, format, width, height, 0, cpu & 0xFF, 0);
    }
    let object = object as usize;
    // SAFETY: the title's object and its texture, as the title reads them.
    unsafe {
        if get::<u64>(object + 0x10) != 0 {
            return 0;
        }
        if thread_id() == u64::MAX {
            return 0;
        }
        let texture = get::<usize>(get::<usize>(object) + 8);
        put::<u64>(object + 0x10, buffer_of(get::<usize>(texture + 0x20), Case::WaterTarget));
    }
    0
}

/// In place of set A's clear `()`: nothing. The title zeroes set A's ten targets through their CPU pointers once, when
/// it has made them; those pointers are readback buffers, zeros until their first copy. Its one caller tail-jumps to
/// it.
extern "system" fn targets_a_clear() -> u64 {
    0
}

/// In place of the creation of a water query item `(item, layout)`: the item's two fields and two plain buffers (+0,
/// +0x18), its target (the square water target's creation `(item + 0x278, 0x32, 64, 0, 0)`) and the target's texture
/// at +0x288, as the title makes them; and the texture's readback buffer, made here so that every dispatch into the
/// target is followed by its copy: made at the step's first read, the buffer would hold zeros for that read, the
/// dispatch it reads sent before the ask. Its only caller makes the 32 items.
extern "system" fn query_item_create(item: u64, layout: u64) -> u64 {
    let at_item = item as usize;
    // SAFETY: the title's item in its making; its functions of two and of five arguments (the fifth a dword 0).
    unsafe {
        put::<u32>(at_item + 0x38, 0);
        put::<u32>(at_item + 0x30, 2);
        let buffer: extern "system" fn(u64, u64) -> u64 = std::mem::transmute(at(TABLE.calls.query_item_buffer));
        buffer(item, layout);
        buffer(item + 0x18, layout);
        let create: extern "system" fn(u64, u64, u64, u64, u64) -> u64 =
            std::mem::transmute(at(TABLE.calls.uav_target_create_square));
        create(item + 0x278, 0x32, 0x40, 0, 0);
        let texture = get::<usize>(get::<usize>(at_item + 0x278) + 8);
        put::<u64>(at_item + 0x288, texture as u64);
        buffer_of(get::<usize>(texture + 0x20), Case::QueryTarget);
        texture as u64
    }
}

/// In place of the query step's call of the CPU address function `(memory, resource)` (its state 3): the query
/// target's readback buffer, which the step reads right after.
extern "system" fn query_target(_memory: u64, resource: u64) -> u64 {
    let address = buffer_of(resource as usize, Case::QueryTarget);
    #[cfg(feature = "diagnostics")]
    (sink().read_buffer)(address as usize);
    address
}

/// In place of a readback item's copy into its destination `(context, item)`: nothing when the item has no copy
/// destination (+0x50); else the context's list (begun if it has none), and in it the copy into the destination. A
/// block of the layer's (an item over a texture the card writes) gets the copy of the item's level, rows in order at
/// the item's pitch (the layer's `item_copy`); any other destination, the title's copy of the texture's memory (the
/// list's copy of memory to memory, its method at +0x1F0, of the texture's GPU address, item+0x24 bytes).
extern "system" fn copy_from_texture(context: u64, item: u64) -> u64 {
    let g = &TABLE.globals;
    let (context, item) = (context as usize, item as usize);
    // SAFETY: the title's context, item and list, as the title reads them; its functions of one argument and the
    // list's method of five.
    unsafe {
        let destination = get::<u64>(item + 0x50);
        if destination == 0 {
            return 0;
        }
        let mut list = get::<usize>(context + g.context_list);
        if list == 0 {
            call1(TABLE.calls.cmdlist_begin, (context + g.context_begin) as u64);
            list = get::<usize>(context + g.context_list);
        }
        if (sink().item_copy)(list, destination as usize) {
            return 0;
        }
        let size = u64::from(get::<u32>(item + 0x24));
        let source = call1(TABLE.calls.gpu_address, get::<u64>(item + 0x30));
        let destination = get::<u64>(item + 0x50);
        let method: extern "system" fn(usize, u64, u64, u64, u32) -> u64 =
            std::mem::transmute(get::<usize>(get::<usize>(list) + 0x1F0));
        method(list, destination, source, size, 0);
    }
    0
}

/// In place of the free of a readback item's copy destination `(item)`: the destination (+0x50), if any, freed and
/// cleared; a block of the layer's goes back to it (the layer's `item_free`), any other to the title's allocator.
extern "system" fn free_copy_dest(item: u64) -> u64 {
    let item = item as usize;
    // SAFETY: the title's item; the title's function of one argument.
    unsafe {
        let destination = get::<u64>(item + 0x50);
        if destination != 0 {
            if !(sink().item_free)(destination as usize) {
                call1(TABLE.calls.free, destination);
            }
            put::<u64>(item + 0x50, 0);
        }
    }
    0
}

/// Whether an item of a texture the card writes was said.
static ITEM_SAID: AtomicBool = AtomicBool::new(false);

/// For the pager's read-back destination (`crate::event_pager`): whether the item's texture (its resource object) is
/// one the card writes, which gets a block. False while the copies back are not placed (the layer is not asked): the
/// item's copy and free are then the title's, which know no block.
pub(crate) fn card_written(resource: usize) -> bool {
    placed() && (sink().card_written)(resource)
}

/// For the pager's read-back destination: the getter's block of an item over a texture the card writes, its
/// description (its level the first) in the plain layout: the item's description (its first 14 bytes) with swizzle
/// mode (byte 8) 0 and flags byte 0xC without 0x10, which would force a tiled mode; the texture's memory flags' low two
/// bits, its bind flags, the item's kind; the rest 0.
///
/// # Safety
/// `item` is the title's readback item and `texture` its texture, as the read-back destination reads them.
pub(crate) unsafe fn plain_block(item: *const u8, texture: *const u8) -> [u64; 4] {
    let mut block = [0u64; 4];
    let b = block.as_mut_ptr().cast::<u8>();
    // SAFETY: the item's and the texture's fields, by the caller; the block's 32 bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(item.add(8), b, 14);
        b.add(8).write(0);
        b.add(0xC).write(b.add(0xC).read() & !0x10);
        b.add(0xE).write(texture.add(0x10).read() & 3);
        b.add(0x18).cast::<u32>().write_unaligned(u32::from(texture.add(0xE).cast::<u16>().read_unaligned()));
        b.add(0x1C).write(item.add(0x48).read());
    }
    block
}

/// For the pager's read-back destination: an item over a texture the card writes (its resource object `resource`),
/// the title's `layout` object (the getter) made for the item's description in the plain layout. Its block (the
/// layer's `item_block`) of the item's level at the item's row pitch (+0x58), as large as the layout says the item is
/// (layout vt+56, what the item's copy out reads), is the copy's destination (+0x50) and the CPU's source (+0x18);
/// +0x24 the layout's size. The layout's offset of the element at (0, 1, 0) (vt+16, what the item's texel address
/// asks) must be the pitch: said once if not. Returns the size.
///
/// # Safety
/// `item` is the title's readback item in its making, `layout` the getter just made for it.
pub(crate) unsafe fn item_block(item: usize, resource: usize, layout: usize) -> u64 {
    if layout == 0 {
        stop("no block for a readback item of a texture the card writes", "the title made no layout for its description");
    }
    // SAFETY: by the caller: the item's fields and the layout's methods.
    unsafe {
        let methods = get::<usize>(layout);
        let size: extern "system" fn(usize) -> u64 = std::mem::transmute(get::<usize>(methods + 56));
        let offset: extern "system" fn(usize, u32, u32, u32, u32) -> u64 = std::mem::transmute(get::<usize>(methods + 16));
        let pitch = get::<u32>(item + 0x58);
        let layout_size = size(layout) & 0xFFFF_FFFF;
        let row = offset(layout, 0, 1, 0, 0);
        if row != u64::from(pitch) {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    "copies back: a readback item's plain layout has rows {row} bytes apart, its pitch is {pitch}; its \
                     reader finds texels where the block does not hold them"
                );
            }
        }
        let level = get::<u32>(item + 0x40);
        let slice = get::<u32>(item + 0x44);
        let rows = u64::from(get::<u32>(item + 0x24));
        let want = layout_size.max(rows) as u32;
        let block = match (sink().item_block)(resource, level, slice, pitch, want) {
            Ok(block) => block as u64,
            Err(why) => stop("no block for a readback item of a texture the card writes", why),
        };
        put::<u64>(item + 0x50, block);
        put::<u64>(item + 0x18, block);
        put::<u32>(item + 0x24, layout_size as u32);
        if !ITEM_SAID.swap(true, Ordering::Relaxed) {
            tracing::debug!(
                "copies back: the first readback item of a texture the card writes: {}x{} format {:#x} level {level}, \
                 pitch {pitch}, {layout_size} bytes, in a block of the layer's",
                get::<u16>(item + 8),
                get::<u16>(item + 0xA),
                get::<u8>(item + 0xF),
            );
        }
        layout_size
    }
}

// ----- The check's read points (diagnostics) -----

/// The read points as they were.
#[cfg(feature = "diagnostics")]
static REGION_SAMPLE: AtomicUsize = AtomicUsize::new(0);
#[cfg(feature = "diagnostics")]
static SET_B_SAMPLE: AtomicUsize = AtomicUsize::new(0);
#[cfg(feature = "diagnostics")]
static SET_A_SAMPLE: AtomicUsize = AtomicUsize::new(0);

/// In place of the region map sampler `(query, out, xy)`: the check judges the read of the views' buffers.
#[cfg(feature = "diagnostics")]
extern "system" fn region_sampled(query: u64, out: u64, xy: u64, d: u64) -> u64 {
    // SAFETY: the sampler's query object, as the sampler reads it.
    unsafe { (sink().read_views)(query as usize) };
    // SAFETY: the function as it was; the fourth register is passed as found.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(REGION_SAMPLE.load(Ordering::Acquire)) };
    original(query, out, xy, d)
}

/// In place of set B's CPU sampler `(kind, cells, count, out)`: the check judges the ring slot it reads,
/// `(slot + 1) % 3`, as the function picks it (kind 1, both records of the slot; a kind past 1 reads as 2).
#[cfg(feature = "diagnostics")]
extern "system" fn set_b_sampled(kind: u64, cells: u64, count: u64, out: u64) -> u64 {
    let b = &TABLE.set_b;
    // SAFETY: the title's globals in its mapped image; the records' pointers are 8-byte fields.
    unsafe {
        let slot = (get::<u32>(at(b.slot)) as usize + 1) % 3;
        let (first, stride, records) = b.kinds[(kind as u32).min(2) as usize];
        for r in 0..records {
            let record = at(first) + slot * stride + r * b.record;
            let cpus = b.pointers.map(|p| get::<usize>(record + p));
            (sink().read_water)(WaterSet::B, &cpus, Some(get::<u32>(record + b.written) == 1));
        }
    }
    // SAFETY: the function as it was, which takes the four arguments.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(SET_B_SAMPLE.load(Ordering::Acquire)) };
    original(kind, cells, count, out)
}

/// In place of set A's CPU sampler `(entry, xy, out, out)`: the check judges the set A targets whose CPU pointers the
/// entry holds.
#[cfg(feature = "diagnostics")]
extern "system" fn set_a_sampled(entry: u64, xy: u64, a: u64, b: u64) -> u64 {
    let pointers = TABLE.set_a_pointers;
    if entry != 0 {
        let mut cpus = [0usize; 8];
        for (cpu, &p) in cpus.iter_mut().zip(pointers.iter()) {
            // SAFETY: the title's query entry, which the function reads.
            *cpu = unsafe { get::<usize>(entry as usize + p) };
        }
        (sink().read_water)(WaterSet::A, &cpus[..pointers.len().min(8)], None);
    }
    // SAFETY: as above.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(SET_A_SAMPLE.load(Ordering::Acquire)) };
    original(entry, xy, a, b)
}

// ----- The placement -----

/// The seven replacements (name, entry, hook), in the order they are compared and placed.
fn replacements() -> [(&'static str, Function, usize); 7] {
    [
        ("the water query item's creation", TABLE.query_item_create, query_item_create as *const () as usize),
        ("the init of a region map's CPU view", TABLE.view_init, view_init as *const () as usize),
        ("the water query's setup of its CPU views", TABLE.views_setup, views_setup as *const () as usize),
        ("the creation of a water target with its CPU pointer", TABLE.target_create, target_create as *const () as usize),
        ("set A's clear of its targets", TABLE.targets_a_clear, targets_a_clear as *const () as usize),
        ("the item's copy into its destination", TABLE.copy_from_texture, copy_from_texture as *const () as usize),
        ("the free of the item's destination", TABLE.free_copy_dest, free_copy_dest as *const () as usize),
    ]
}

/// The query step's call, by its name in the lines.
const QUERY_READ: &str = "the water query step's call of the CPU address function";

/// Every entry compared before anything is written (name, RVA, bytes): the seven functions, then the call site.
fn entries() -> Vec<(&'static str, usize, &'static [u8])> {
    let mut rows: Vec<(&'static str, usize, &'static [u8])> =
        replacements().iter().map(|(name, f, _)| (*name, f.rva, f.entry)).collect();
    rows.push((QUERY_READ, TABLE.query_read.rva, &TABLE.query_read.bytes));
    rows
}

/// The first row whose bytes are not the image's (its name and RVA), or none: nothing is written.
///
/// # Safety
/// Every row's bytes lie in the image mapped at `base`.
unsafe fn first_differing(base: usize, rows: &[(&'static str, usize, &[u8])]) -> Option<(&'static str, usize)> {
    rows.iter()
        .find(|(_, rva, bytes)| {
            // SAFETY: by the caller.
            let found = unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) };
            found != *bytes
        })
        .map(|(name, rva, _)| (*name, *rva))
}

/// Replaces the functions above in the image at `base`, when `LEONIDA_EVENT_MEMORY` asks and the build is 1.0.2.1. All
/// or none: every entry and the call site are compared before the first is written, and when one differs nothing is
/// placed and a line at the info level says which (the title keeps its own, and the textures the CPU reads by address
/// keep `LEONIDA_TEXTURE_BACK`). In diagnostics builds the check's read points are detoured too, each optional. Returns
/// whether the replacements are in.
///
/// # Safety
/// `base` is the mapped title executable whose original BLAKE3 is `hash`, and no title code runs yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !crate::heap_events::asked() || !crate::hooks::is_build_1_0_2_1(hash) {
        return false;
    }
    // SAFETY: the table's entries lie in the image of this build, mapped at `base`; nothing is written.
    if let Some((name, rva)) = unsafe { first_differing(base, &entries()) } {
        tracing::info!(
            "event memory: the copies back are not placed ({name} at title+{rva:#x} is not the code the table names); \
             the textures the card writes and the CPU reads by address stay the title's (LEONIDA_TEXTURE_BACK)"
        );
        crate::event_hooks::record(crate::event_hooks::Group::CopyBack, 0, vec![name]);
        return false;
    }
    let _ = BASE.set(base);
    let site = TABLE.query_read;
    // SAFETY: a direct call of this exact image, compared above; the hook has the called function's signature; no
    // title code runs yet.
    match unsafe { crate::detour::call_site(base + site.rva, &site.bytes, query_target as *const () as usize) } {
        Ok(()) => tracing::debug!("hook: {QUERY_READ} at title+{:#x} calls the layer (copies back)", site.rva),
        Err(e) => panic!("{QUERY_READ} at title+{:#x} not changed after it was compared: {e}", site.rva),
    }
    for (name, f, hook) in replacements() {
        // SAFETY: the table is for this exact image (its hash), mapped at `base`, its entries compared above, and no
        // title code runs yet.
        match unsafe { crate::detour::replace(base + f.rva, f.entry, hook) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} replaced (copies back)", f.rva),
            Err(e) => panic!(
                "{name} at title+{:#x} not replaced after its entry was compared: {e}; the copies back would be half \
                 replaced",
                f.rva
            ),
        }
    }
    // Diagnostics builds: the check's read points.
    #[cfg(feature = "diagnostics")]
    {
        let detours = [
            ("the region map sampler", TABLE.region_sample, region_sampled as *const () as usize, &REGION_SAMPLE),
            ("set B's CPU sampler", TABLE.set_b_sample, set_b_sampled as *const () as usize, &SET_B_SAMPLE),
            ("set A's CPU sampler", TABLE.set_a_sample, set_a_sampled as *const () as usize, &SET_A_SAMPLE),
        ];
        for (name, f, hook, original) in detours {
            // SAFETY: as above.
            match unsafe { crate::detour::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
                Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (copies back checked)", f.rva),
                Err(e) => tracing::debug!("hook: {name} at title+{:#x} not placed: {e} (copies back checked)", f.rva),
            }
        }
    }
    PLACED.store(true, Ordering::Release);
    crate::event_hooks::record(crate::event_hooks::Group::CopyBack, 8, Vec::new());
    tracing::info!(
        "event memory: the title's CPU views of the textures the card writes are its readback buffers (copies back, \
         LEONIDA_EVENT_MEMORY)"
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    /// What the fake GPU layer was asked, in order.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Asked {
        Buffer(usize, Case),
        CardWritten(usize),
        ItemBlock(usize, u32, u32, u32, u32),
        ItemCopy(usize, usize),
        ItemFree(usize),
        #[cfg(feature = "diagnostics")]
        ReadBuffer(usize),
    }

    static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());
    /// The tests that use the sink run one at a time (it records what it is asked).
    static SERIAL: Mutex<()> = Mutex::new(());

    /// The fake layer's block for an item.
    const BLOCK: usize = 0x7000_0000;

    fn note(a: Asked) {
        ASKED.lock().unwrap_or_else(|e| e.into_inner()).push(a);
    }

    fn asked() -> Vec<Asked> {
        std::mem::take(&mut *ASKED.lock().unwrap_or_else(|e| e.into_inner()))
    }

    const FAKE: Sink = Sink {
        texture_buffer: |resource, case| {
            note(Asked::Buffer(resource, case));
            Ok(0x5000_0000 + resource)
        },
        card_written: |resource| {
            note(Asked::CardWritten(resource));
            true
        },
        item_block: |resource, level, slice, pitch, size| {
            note(Asked::ItemBlock(resource, level, slice, pitch, size));
            Ok(BLOCK)
        },
        item_copy: |list, block| {
            note(Asked::ItemCopy(list, block));
            block == BLOCK
        },
        item_free: |block| {
            note(Asked::ItemFree(block));
            block == BLOCK
        },
        #[cfg(feature = "diagnostics")]
        read_buffer: |address| note(Asked::ReadBuffer(address)),
        #[cfg(feature = "diagnostics")]
        read_views: |_| {},
        #[cfg(feature = "diagnostics")]
        read_water: |_, _, _| {},
    };

    /// The fake sink set, the record emptied, the tests serialized.
    fn with_fake() -> std::sync::MutexGuard<'static, ()> {
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        set_sink(FAKE);
        asked();
        serial
    }

    /// Each entry is what a replacement may displace (five bytes up to the detour's most, so that none is refused
    /// after the call site was written); the call site is a direct call. That the bytes are whole instructions rests
    /// on the table's comments.
    #[test]
    fn every_entry_is_five_bytes_to_the_detours_most_and_the_call_site_is_a_call() {
        let rows = entries();
        assert_eq!(rows.len(), 8, "seven functions and the call site");
        for (name, _, bytes) in &rows {
            assert!((5..=crate::detour::MAX_DISPLACED).contains(&bytes.len()), "{name}: {} bytes", bytes.len());
        }
        let (_, _, site) = rows.last().expect("the call site last");
        assert_eq!((site.len(), site[0]), (5, 0xE8), "a direct call");
    }

    /// The comparison names the first row whose bytes differ, and only reads: a synthetic image (no game file).
    #[test]
    fn the_first_entry_that_differs_is_named_and_nothing_is_written() {
        let mut image = vec![0u8; 0x100];
        image[0x10..0x15].copy_from_slice(&[1, 2, 3, 4, 5]);
        image[0x40..0x46].copy_from_slice(&[6, 7, 8, 9, 10, 11]);
        image[0x80..0x85].copy_from_slice(&[0xE8, 1, 2, 3, 4]);
        let before = image.clone();
        let base = image.as_ptr() as usize;
        let rows: [(&str, usize, &[u8]); 3] =
            [("a", 0x10, &[1, 2, 3, 4, 5]), ("b", 0x40, &[6, 7, 8, 9, 10, 11]), ("c", 0x80, &[0xE8, 1, 2, 3, 4])];
        // SAFETY: the rows lie inside `image`.
        assert_eq!(unsafe { first_differing(base, &rows) }, None);
        let rows_b: [(&str, usize, &[u8]); 3] =
            [("a", 0x10, &[1, 2, 3, 4, 5]), ("b", 0x40, &[6, 7, 8, 9, 10, 12]), ("c", 0x80, &[0xE8, 1, 2, 3, 5])];
        // SAFETY: as above.
        assert_eq!(unsafe { first_differing(base, &rows_b) }, Some(("b", 0x40)));
        let rows_a: [(&str, usize, &[u8]); 3] =
            [("a", 0x11, &[1, 2, 3, 4, 5]), ("b", 0x40, &[6, 7, 8, 9, 10, 12]), ("c", 0x80, &[0xE8, 1, 2, 3, 4])];
        // SAFETY: as above.
        assert_eq!(unsafe { first_differing(base, &rows_a) }, Some(("a", 0x11)));
        assert_eq!(image, before);
    }

    /// The pager's read-back destination gives a block only with the copies back placed: the item's copy and free are
    /// the title's otherwise, which know no block. The layer is not even asked.
    #[test]
    fn no_item_is_card_written_while_the_copies_back_are_not_placed() {
        let _serial = with_fake();
        assert!(!placed());
        assert!(!card_written(0x1234));
        assert_eq!(asked(), vec![], "the layer is not asked");
    }

    extern "system" fn layout_size(_layout: usize) -> u64 {
        // A high dword the item's size leaves out.
        0x1_0000_4000
    }

    extern "system" fn layout_offset(_layout: usize, x: u32, y: u32, z: u32, w: u32) -> u64 {
        if (x, y, z, w) == (0, 1, 0, 0) { 0x200 } else { 0 }
    }

    /// An item over a texture the card writes: its block of the layer's, of its level and slice, at its row pitch, as
    /// large as the larger of the layout's size and the item's own; the block is the copy's destination and the CPU's
    /// source, and the item's size the layout's.
    #[test]
    fn an_item_gets_a_block_of_its_level_at_its_pitch_as_its_destination_and_source() {
        let _serial = with_fake();
        let mut methods = [0usize; 8];
        methods[16 / 8] = layout_offset as *const () as usize;
        methods[56 / 8] = layout_size as *const () as usize;
        let layout = [methods.as_ptr() as usize];
        let mut item = [0u8; 0x60];
        item[0x24..0x28].copy_from_slice(&0x6000u32.to_le_bytes());
        item[0x40..0x44].copy_from_slice(&2u32.to_le_bytes());
        item[0x44..0x48].copy_from_slice(&1u32.to_le_bytes());
        item[0x58..0x5C].copy_from_slice(&0x200u32.to_le_bytes());
        // SAFETY: an item of 0x60 bytes and a layout whose methods are the two above.
        let size = unsafe { item_block(item.as_mut_ptr() as usize, 0xABC, layout.as_ptr() as usize) };
        assert_eq!(size, 0x4000);
        assert_eq!(asked(), vec![Asked::ItemBlock(0xABC, 2, 1, 0x200, 0x6000)]);
        let q = |at: usize| u64::from_le_bytes(item[at..at + 8].try_into().expect("8 bytes"));
        assert_eq!((q(0x50), q(0x18)), (BLOCK as u64, BLOCK as u64));
        assert_eq!(u32::from_le_bytes(item[0x24..0x28].try_into().expect("4 bytes")), 0x4000);
    }

    /// The title's copy of an item into a block of the layer's is the layer's copy, in the title's list; no title code
    /// runs. An item with no destination copies nothing.
    #[test]
    fn an_items_copy_into_a_block_is_recorded_by_the_layer_in_the_titles_list() {
        let _serial = with_fake();
        let list_at = TABLE.globals.context_list;
        let mut context = vec![0u8; list_at + 8];
        context[list_at..].copy_from_slice(&0x1111u64.to_le_bytes());
        let mut item = [0u8; 0x60];
        assert_eq!(copy_from_texture(context.as_ptr() as u64, item.as_ptr() as u64), 0);
        assert_eq!(asked(), vec![], "no destination, no copy");
        item[0x50..0x58].copy_from_slice(&(BLOCK as u64).to_le_bytes());
        assert_eq!(copy_from_texture(context.as_ptr() as u64, item.as_mut_ptr() as u64), 0);
        assert_eq!(asked(), vec![Asked::ItemCopy(0x1111, BLOCK)]);
    }

    /// The free of an item's destination gives a block back to the layer and clears the field; none, nothing.
    #[test]
    fn an_items_block_goes_back_to_the_layer_and_its_destination_is_cleared() {
        let _serial = with_fake();
        let mut item = [0u8; 0x60];
        assert_eq!(free_copy_dest(item.as_mut_ptr() as u64), 0);
        assert_eq!(asked(), vec![]);
        item[0x50..0x58].copy_from_slice(&(BLOCK as u64).to_le_bytes());
        assert_eq!(free_copy_dest(item.as_mut_ptr() as u64), 0);
        assert_eq!(asked(), vec![Asked::ItemFree(BLOCK)]);
        assert_eq!(&item[0x50..0x58], &[0; 8]);
    }

    /// The query step's read is its target's buffer; set A's clear does nothing.
    #[test]
    fn the_query_steps_read_is_its_targets_buffer_and_set_as_clear_is_nothing() {
        let _serial = with_fake();
        assert_eq!(query_target(0x9999, 0x42), 0x5000_0042);
        let expected = [
            Asked::Buffer(0x42, Case::QueryTarget),
            #[cfg(feature = "diagnostics")]
            Asked::ReadBuffer(0x5000_0042),
        ];
        assert_eq!(asked(), expected);
        assert_eq!(targets_a_clear(), 0);
        assert_eq!(asked(), vec![]);
    }

    /// The getter's block of an item over a texture the card writes: the item's description (its first 14 bytes) with
    /// the plain layout's swizzle mode (byte 8, 0) and no forced tiling (byte 0xC without 0x10), the texture's memory
    /// flags' low two bits, its bind flags and the item's kind; the rest 0.
    #[test]
    fn the_getters_block_is_the_items_description_in_the_plain_layout() {
        let mut item = [0u8; 0x60];
        for (i, b) in item[8..0x18].iter_mut().enumerate() {
            *b = 0x80 | i as u8;
        }
        item[8 + 0xC] = 0x13;
        item[0x48] = 0x5A;
        let mut texture = [0u8; 0x40];
        texture[0xE..0x10].copy_from_slice(&0x0123u16.to_le_bytes());
        texture[0x10] = 0xFE;
        // SAFETY: an item of 0x60 bytes and a texture of 0x40.
        let block = unsafe { plain_block(item.as_ptr(), texture.as_ptr()) };
        let mut bytes = [0u8; 32];
        for (chunk, q) in bytes.chunks_exact_mut(8).zip(block) {
            chunk.copy_from_slice(&q.to_le_bytes());
        }
        let mut expected = [0u8; 32];
        expected[..14].copy_from_slice(&item[8..8 + 14]);
        expected[8] = 0;
        expected[0xC] = 0x03;
        expected[0xE] = 0x02;
        expected[0x18..0x1C].copy_from_slice(&0x0123u32.to_le_bytes());
        expected[0x1C] = 0x5A;
        assert_eq!(bytes, expected);
    }

    /// Runs test `name` of this module (ignored in a plain run) in a child process of this test binary, with
    /// `LEONIDA_EVENT_MEMORY` set or unset: the switch is read once per process, the image's base once per process,
    /// and the other tests of the crate must not see either.
    fn in_child(name: &str, switch: bool) {
        let me = std::env::current_exe().expect("this test binary");
        let mut child = std::process::Command::new(me);
        child.args(["--exact", &format!("event_copyback::tests::{name}"), "--ignored", "--test-threads=1"]);
        if switch {
            child.env(crate::heap_events::EVENT_MEMORY_ENV, "1");
        } else {
            child.env_remove(crate::heap_events::EVENT_MEMORY_ENV);
        }
        let out = child.output().expect("the child process runs");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("1 passed"),
            "the child process did not run exactly 1 test:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success(),
            "the checks failed:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// The build's hash as far as the code reads it (its first eight bytes); the rest is arbitrary.
    fn build_hash() -> blake3::Hash {
        let mut bytes = [0u8; 32];
        bytes[..8].copy_from_slice(&[0xb9, 0x9f, 0x87, 0x6b, 0x74, 0xd4, 0xa7, 0x7f]);
        blake3::Hash::from_bytes(bytes)
    }

    /// The title functions the four replacements by address call, by offset in the image.
    fn calls() -> [usize; 8] {
        let c = &TABLE.calls;
        [c.bits_per_element, c.thread_id, c.fills[0], c.fills[1], c.fills[2], c.uav_target_create,
            c.uav_target_create_square, c.query_item_buffer]
    }

    /// The title globals the query setup reads (offset in the image, bytes).
    fn globals() -> [(usize, usize); 5] {
        let g = &TABLE.globals;
        [(g.views[0], 8), (g.views[1], 8), (g.views[2], 8), (g.region_map_layout, 8), (g.query_scale, 4)]
    }

    /// A synthetic image standing for the title's (no game file): zeros as long as the table's addresses, with the
    /// table's own bytes written at the seven functions' entries and at the call site when asked.
    fn image(functions: bool, call_site: bool) -> Vec<u8> {
        // The check's read points, which the placement compares in diagnostics builds.
        #[cfg(feature = "diagnostics")]
        let read_points = [TABLE.region_sample, TABLE.set_b_sample, TABLE.set_a_sample];
        #[cfg(not(feature = "diagnostics"))]
        let read_points: [Function; 0] = [];
        let end = entries()
            .iter()
            .map(|(_, rva, bytes)| rva + bytes.len())
            .chain(calls().iter().map(|rva| rva + 14))
            .chain(globals().iter().map(|(rva, len)| rva + len))
            .chain(read_points.iter().map(|f| f.rva + f.entry.len()))
            .max()
            .expect("rows");
        let mut image = vec![0u8; end + 16];
        for (name, rva, bytes) in entries() {
            if (name == QUERY_READ && call_site) || (name != QUERY_READ && functions) {
                image[rva..rva + bytes.len()].copy_from_slice(bytes);
            }
        }
        image
    }

    /// Where the jump or call at `at` (E9 or E8 and a 32-bit displacement) lands: through the detour's relay
    /// (`jmp [rip+0]` and the address) when it has one.
    ///
    /// # Safety
    /// `at` holds such an instruction, and what it reaches is readable.
    unsafe fn lands(at: usize) -> usize {
        // SAFETY: by the caller.
        unsafe {
            let to = (at as i64 + 5 + i64::from(get::<i32>(at + 1))) as usize;
            if get::<[u8; 6]>(to) == [0xFF, 0x25, 0, 0, 0, 0] { get::<usize>(to + 6) } else { to }
        }
    }

    /// Nothing is placed for another build, nor when every entry differs (an image of zeros); the line's group names
    /// the first entry. In a child process ([`in_child`]).
    #[test]
    fn nothing_is_placed_for_another_build_or_when_every_entry_differs() {
        in_child("inner_every_entry_differs", true);
    }

    #[test]
    #[ignore = "runs in a child process of nothing_is_placed_for_another_build_or_when_every_entry_differs"]
    fn inner_every_entry_differs() {
        assert!(crate::heap_events::asked(), "the switch is set in the child process");
        let image = image(false, false);
        let base = image.as_ptr() as usize;
        // Another build: nothing, and the group not recorded.
        // SAFETY: `base` is a readable image as long as the table's addresses; no title code runs.
        assert!(!unsafe { place(base, &blake3::Hash::from_bytes([0; 32])) });
        assert_eq!(crate::event_hooks::recorded(crate::event_hooks::Group::CopyBack), None);
        // The build, with entries that differ (all zeros): none placed, the first named.
        // SAFETY: as above.
        assert!(!unsafe { place(base, &build_hash()) });
        assert!(!placed());
        let first = entries()[0].0;
        assert_eq!(crate::event_hooks::recorded(crate::event_hooks::Group::CopyBack), Some((0, vec![first])));
        assert!(image.iter().all(|&b| b == 0), "nothing written");
    }

    /// All or none: the seven functions' entries are the table's and only the call site differs; nothing is written,
    /// nothing placed, and the line's group names the call site. In a child process ([`in_child`]).
    #[test]
    fn nothing_is_placed_when_only_the_call_site_differs() {
        in_child("inner_call_site_differs", true);
    }

    #[test]
    #[ignore = "runs in a child process of nothing_is_placed_when_only_the_call_site_differs"]
    fn inner_call_site_differs() {
        assert!(crate::heap_events::asked(), "the switch is set in the child process");
        let image = image(true, false);
        let before = image.clone();
        // SAFETY: a readable image as long as the table's addresses; no title code runs.
        assert!(!unsafe { place(image.as_ptr() as usize, &build_hash()) });
        assert!(!placed());
        assert_eq!(crate::event_hooks::recorded(crate::event_hooks::Group::CopyBack), Some((0, vec![QUERY_READ])));
        assert!(image == before, "nothing written");
    }

    /// Every entry is the table's: the eight are placed (each function's entry a jump to its replacement, the call
    /// site a call of the query step's read), the copies back say they are placed and the line's group counts 8. In a
    /// child process ([`in_child`]).
    #[test]
    fn every_hook_is_placed_when_all_eight_entries_match() {
        in_child("inner_all_match", true);
    }

    #[test]
    #[ignore = "runs in a child process of every_hook_is_placed_when_all_eight_entries_match"]
    fn inner_all_match() {
        assert!(crate::heap_events::asked(), "the switch is set in the child process");
        let image = image(true, true);
        let base = image.as_ptr() as usize;
        // SAFETY: a readable image as long as the table's addresses, writable by the detours; no title code runs.
        assert!(unsafe { place(base, &build_hash()) });
        assert!(placed());
        assert_eq!(crate::event_hooks::recorded(crate::event_hooks::Group::CopyBack), Some((8, vec![])));
        // Each function and its replacement, listed apart from the placement's own list.
        let expected: [(Function, usize); 7] = [
            (TABLE.view_init, view_init as *const () as usize),
            (TABLE.views_setup, views_setup as *const () as usize),
            (TABLE.target_create, target_create as *const () as usize),
            (TABLE.targets_a_clear, targets_a_clear as *const () as usize),
            (TABLE.query_item_create, query_item_create as *const () as usize),
            (TABLE.copy_from_texture, copy_from_texture as *const () as usize),
            (TABLE.free_copy_dest, free_copy_dest as *const () as usize),
        ];
        for (f, hook) in expected {
            let rva = f.rva;
            assert_eq!(image[rva], 0xE9, "title+{rva:#x}: a jump");
            assert!(image[rva + 5..rva + f.entry.len()].iter().all(|&b| b == 0xCC), "title+{rva:#x}: the rest int3");
            // SAFETY: the jump just checked, to the hook or the detour's relay.
            assert_eq!(unsafe { lands(base + rva) }, hook, "title+{rva:#x}: to its replacement");
        }
        let site = TABLE.query_read.rva;
        assert_eq!(image[site], 0xE8, "the call site is still a call");
        // SAFETY: the call just checked.
        assert_eq!(unsafe { lands(base + site) }, query_target as *const () as usize, "the call site calls the read");
    }

    /// With `LEONIDA_EVENT_MEMORY` unset nothing is placed, even in an image of this build whose every entry is the
    /// table's: nothing written, the group not recorded. In a child process with the switch removed ([`in_child`]).
    #[test]
    fn nothing_is_placed_with_the_switch_unset() {
        in_child("inner_switch_unset", false);
    }

    #[test]
    #[ignore = "runs in a child process of nothing_is_placed_with_the_switch_unset"]
    fn inner_switch_unset() {
        assert!(!crate::heap_events::asked(), "the switch is unset in the child process");
        let image = image(true, true);
        let before = image.clone();
        // SAFETY: a readable image as long as the table's addresses; no title code runs.
        assert!(!unsafe { place(image.as_ptr() as usize, &build_hash()) });
        assert!(!placed());
        assert_eq!(crate::event_hooks::recorded(crate::event_hooks::Group::CopyBack), None);
        assert!(image == before, "nothing written");
        // The sink's gate on the switch is leonida-hle's (xmem's test of `set_copyback_sink`).
    }

    // ----- The four replacements by address, on the synthetic image -----

    static BITS_OF: AtomicUsize = AtomicUsize::new(usize::MAX);
    static FILLED: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
    static CALLED: Mutex<Vec<(&str, Vec<u64>)>> = Mutex::new(Vec::new());
    const THREAD: u64 = 0x77;

    fn called(name: &'static str, args: &[u64]) {
        CALLED.lock().unwrap_or_else(|e| e.into_inner()).push((name, args.to_vec()));
    }

    fn calls_made() -> Vec<(&'static str, Vec<u64>)> {
        std::mem::take(&mut *CALLED.lock().unwrap_or_else(|e| e.into_inner()))
    }

    extern "system" fn bits_of(format: u64) -> u64 {
        BITS_OF.store(format as usize, Ordering::SeqCst);
        32
    }
    extern "system" fn thread_of() -> u64 {
        THREAD
    }
    extern "system" fn fill_0() -> u64 {
        FILLED[0].fetch_add(1, Ordering::SeqCst);
        0
    }
    extern "system" fn fill_1() -> u64 {
        FILLED[1].fetch_add(1, Ordering::SeqCst);
        0
    }
    extern "system" fn fill_2() -> u64 {
        FILLED[2].fetch_add(1, Ordering::SeqCst);
        0
    }
    extern "system" fn target_made(a: u64, b: u64, c: u64, d: u64, e: u64, f: u64, g: u64) -> u64 {
        called("target", &[a, b, c, d, e, f, g]);
        0
    }
    extern "system" fn square_made(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64 {
        called("square", &[a, b, c, d, e]);
        0
    }
    extern "system" fn item_buffer_made(a: u64, b: u64) -> u64 {
        called("item buffer", &[a, b]);
        0
    }

    /// Writes at `at` a jump to `to` (`jmp [rip+0]` and the address), executable: the title function of the
    /// synthetic image a replacement calls.
    ///
    /// # Safety
    /// `at..at + 14` lies in the image, out of every other row.
    unsafe fn stub(at: usize, to: usize) {
        use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
        let mut code = [0u8; 14];
        code[..6].copy_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
        code[6..].copy_from_slice(&(to as u64).to_le_bytes());
        let mut old = 0u32;
        // SAFETY: by the caller; the page stays writable for the globals the test writes next.
        unsafe {
            assert_ne!(VirtualProtect(at as *const _, code.len(), PAGE_EXECUTE_READWRITE, &mut old), 0);
            std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len());
        }
    }

    /// Runs `f` with the calling thread's TLS array swapped for one whose slot 0 is `block`: where no title is mapped
    /// the title's TLS index is none and its block is read from slot 0 (`crate::tls::title_tls_block`). Nothing in
    /// `f` may use a thread-local of ours, nor panic.
    ///
    /// # Safety
    /// `block` is as large as the title's thread-local fields the replacements use.
    unsafe fn with_title_block<R>(block: usize, f: impl FnOnce() -> R) -> R {
        let teb: usize;
        // SAFETY: reads the TEB's own address.
        unsafe { std::arch::asm!("mov {}, gs:[0x30]", out(reg) teb, options(nostack, readonly, preserves_flags)) };
        let array = [block];
        let slot = (teb + 0x58) as *mut usize;
        // SAFETY: the TEB's pointer to the thread's TLS array, given back before anything else reads it.
        unsafe {
            let old = slot.read();
            slot.write(array.as_ptr() as usize);
            let r = f();
            slot.write(old);
            r
        }
    }

    fn q(bytes: &[u8], at: usize) -> u64 {
        u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
    }

    fn d(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
    }

    /// A title texture of the region maps' and water targets' kind: its resource object at +0x20, its width and
    /// height at +0x38 and +0x3A, its format at +0x3F.
    fn texture(resource: u64, width: u16, height: u16, format: u8) -> Vec<u8> {
        let mut t = vec![0u8; 0x40];
        t[0x20..0x28].copy_from_slice(&resource.to_le_bytes());
        t[0x38..0x3A].copy_from_slice(&width.to_le_bytes());
        t[0x3A..0x3C].copy_from_slice(&height.to_le_bytes());
        t[0x3F] = format;
        t
    }

    /// A title target: its texture at +8, its level << 1 at +0x12.
    fn target(texture: &[u8], level: u8) -> Vec<u8> {
        let mut t = vec![0u8; 0x20];
        t[8..16].copy_from_slice(&(texture.as_ptr() as u64).to_le_bytes());
        t[0x12] = level << 1;
        t
    }

    /// Each of the four replacements by address writes the title's fields as the title's function did, with the
    /// texture's readback buffer where the title took the texture's memory: a region map's view, the query's views
    /// (one current and one previous view with no address take their buffers), a water target's CPU pointer and a
    /// query item. On a synthetic image whose called title functions are this test's, in a child process
    /// ([`in_child`]).
    #[test]
    fn the_four_replacements_by_address_write_the_titles_fields() {
        in_child("inner_by_address", true);
    }

    #[test]
    #[ignore = "runs in a child process of the_four_replacements_by_address_write_the_titles_fields"]
    fn inner_by_address() {
        let _serial = with_fake();
        let mut image = image(true, true);
        let base = image.as_mut_ptr() as usize;
        // SAFETY: as in `inner_all_match`.
        assert!(unsafe { place(base, &build_hash()) });
        // The called functions and the globals lie apart from each other and from the entries.
        let mut rows: Vec<(usize, usize)> = entries().iter().map(|(_, rva, bytes)| (*rva, bytes.len())).collect();
        rows.extend(calls().iter().map(|&rva| (rva, 14)));
        rows.extend(globals());
        rows.sort();
        assert!(rows.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0), "the synthetic image's rows overlap");
        let hooks: [usize; 8] = [
            bits_of as *const () as usize,
            thread_of as *const () as usize,
            fill_0 as *const () as usize,
            fill_1 as *const () as usize,
            fill_2 as *const () as usize,
            target_made as *const () as usize,
            square_made as *const () as usize,
            item_buffer_made as *const () as usize,
        ];
        for (rva, hook) in calls().into_iter().zip(hooks) {
            // SAFETY: inside the image, apart from every other row (checked above).
            unsafe { stub(base + rva, hook) };
        }
        let g = &TABLE.globals;
        for (i, view) in g.views.iter().enumerate() {
            image[*view..view + 8].copy_from_slice(&(0x100 + i as u64).to_le_bytes());
        }
        image[g.region_map_layout..g.region_map_layout + 8].copy_from_slice(&0xABCDu64.to_le_bytes());
        image[g.query_scale..g.query_scale + 4].copy_from_slice(&2.5f32.to_le_bytes());
        let block_len = g.tls_thread_id.max(g.tls_thread_id_set) + 16;
        let mut block = vec![0u8; block_len];

        // A region map's view: the target, the buffer, bytes per texel, the level's width and height; the thread's id
        // made as the title makes it.
        let t = texture(0x31, 256, 128, 0x1A);
        let tg = target(&t, 1);
        let mut view = [0u8; 0x20];
        // SAFETY: the block is as large as the fields; `view_init` uses no thread-local of ours and the fake sink
        // does not panic.
        let address = unsafe {
            with_title_block(block.as_mut_ptr() as usize, || {
                view_init(view.as_mut_ptr() as u64, tg.as_ptr() as u64, 0)
            })
        };
        assert_eq!(address, 0x5000_0031);
        assert_eq!(asked(), vec![Asked::Buffer(0x31, Case::RegionMap)]);
        assert_eq!(BITS_OF.load(Ordering::SeqCst), 0x1A);
        assert_eq!(
            (q(&view, 0), q(&view, 8), d(&view, 0x10), d(&view, 0x14), d(&view, 0x18)),
            (tg.as_ptr() as u64, 0x5000_0031, 4, 128, 64)
        );
        assert_eq!((block[g.tls_thread_id_set], q(&block, g.tls_thread_id)), (1, THREAD), "the thread's id made");

        // A water target: made by the title's function, then its CPU pointer the buffer; one that has a pointer keeps
        // it.
        let t = texture(0x32, 64, 32, 0x1A);
        let tg = target(&t, 0);
        let mut object = [0u8; 0x18];
        object[..8].copy_from_slice(&(tg.as_ptr() as u64).to_le_bytes());
        let o = object.as_mut_ptr() as u64;
        // SAFETY: as above.
        unsafe { with_title_block(block.as_mut_ptr() as usize, || target_create(o, 0x1A, 64, 32, 0x1FF)) };
        assert_eq!(calls_made(), vec![("target", vec![o, 0x1A, 64, 32, 0, 0xFF, 0])]);
        assert_eq!(asked(), vec![Asked::Buffer(0x32, Case::WaterTarget)]);
        assert_eq!(q(&object, 0x10), 0x5000_0032);
        object[0x10..0x18].copy_from_slice(&0x1234u64.to_le_bytes());
        // SAFETY: as above.
        unsafe { with_title_block(block.as_mut_ptr() as usize, || target_create(o, 0x1A, 64, 32, 0)) };
        assert_eq!(calls_made().len(), 1);
        assert_eq!((asked(), q(&object, 0x10)), (vec![], 0x1234), "a pointer of its own kept");

        // A query item: its fields, its two plain buffers, its square target, the target's texture and its buffer.
        let t = texture(0x33, 64, 64, 0x32);
        let tg = target(&t, 0);
        let mut item = vec![0u8; 0x290];
        item[0x38..0x3C].copy_from_slice(&7u32.to_le_bytes());
        item[0x278..0x280].copy_from_slice(&(tg.as_ptr() as u64).to_le_bytes());
        let i = item.as_mut_ptr() as u64;
        assert_eq!(query_item_create(i, 0x4444), t.as_ptr() as u64);
        assert_eq!(
            calls_made(),
            vec![
                ("item buffer", vec![i, 0x4444]),
                ("item buffer", vec![i + 0x18, 0x4444]),
                ("square", vec![i + 0x278, 0x32, 0x40, 0, 0]),
            ]
        );
        assert_eq!(asked(), vec![Asked::Buffer(0x33, Case::QueryTarget)]);
        assert_eq!((d(&item, 0x38), d(&item, 0x30), q(&item, 0x288)), (0, 2, t.as_ptr() as u64));

        // The query's views: three, each with its current and previous region map views; the current view of the
        // first and the previous view of the third have no address and take their textures' buffers.
        let textures: Vec<Vec<u8>> = (0..6u16).map(|n| texture(0x40 + u64::from(n), 0x100 + n, 0x80 + n, 0)).collect();
        let targets: Vec<Vec<u8>> = textures.iter().map(|t| target(t, 0)).collect();
        let views: Vec<Vec<u8>> = (0..6)
            .map(|n| {
                let mut v = vec![0u8; 0x20];
                v[0x10..0x18].copy_from_slice(&(targets[n].as_ptr() as u64).to_le_bytes());
                let address: u64 = if n == 0 || n == 5 { 0 } else { 0x1000 + n as u64 };
                v[0x18..0x20].copy_from_slice(&address.to_le_bytes());
                v
            })
            .collect();
        let mut slots = [0u8; 0x80];
        for k in 0..3 {
            slots[8 + 16 * k..12 + 16 * k].copy_from_slice(&1u32.to_le_bytes());
            slots[0x50 + 8 * k..0x58 + 8 * k].copy_from_slice(&(views[k].as_ptr() as u64).to_le_bytes());
            slots[0x68 + 8 * k..0x70 + 8 * k].copy_from_slice(&(views[3 + k].as_ptr() as u64).to_le_bytes());
        }
        let mut query = [0u8; 0xE0];
        let ok = views_setup(query.as_mut_ptr() as u64, slots.as_ptr() as u64, 1.0, 2.0, 3.0);
        assert_eq!(ok, 1);
        assert!(FILLED.iter().all(|n| n.load(Ordering::SeqCst) == 1), "each sampler view filled once");
        assert_eq!(asked(), vec![Asked::Buffer(0x40, Case::RegionMap), Asked::Buffer(0x45, Case::RegionMap)]);
        let size = |n: usize| (0x80 + n as u64) << 32 | (0x100 + n as u64);
        for k in 0..3 {
            let at = 32 * k;
            let current = if k == 0 { 0x5000_0040 } else { 0x1000 + k as u64 };
            let previous = if k == 2 { 0x5000_0045 } else { 0x1000 + 3 + k as u64 };
            assert_eq!(
                (q(&query, at + 0x18), q(&query, at + 0x20), q(&query, at + 0x28)),
                (current, size(k), 0xABCD),
                "view {k}, current"
            );
            assert_eq!(
                (q(&query, at + 0x78), q(&query, at + 0x80), q(&query, at + 0x88)),
                (previous, size(3 + k), 0xABCD),
                "view {k}, previous"
            );
        }
        let f = |at: usize| f32::from_le_bytes(query[at..at + 4].try_into().expect("4 bytes"));
        assert_eq!((f(0), f(4), f(8), d(&query, 0xC)), (3.0, 1.0, 2.0, 3));
        assert_eq!((q(&query, 0xD0), f(0xD8)), ((base + g.query_sampler) as u64, 2.5));
    }
}
