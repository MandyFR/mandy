//! The title's streaming pager, replaced whole (`LEONIDA_EVENT_MEMORY=1`): its init, its two resource map entries,
//! its span encoding and the read-back destination, for the 1.0.2.1 executable. The allocator that serves them is
//! the layer's (`leonida-gpu` `pager`), reached through the sink `leonida-hle` sets ([`set_sink`]): this crate does
//! not depend on `leonida-gpu`.
//!
//! The pager is placed with the texture block's two front ends, the pieces' and the mips' (`crate::event_textures`), in
//! the order pieces -> pager -> mips, all or none: the pager alone crashes the title at start (a read at address 0). Its
//! init also reserves the range of the pieces' addresses (below). `LEONIDA_EVENT_PAGER=0` places none of the three (a
//! diagnostic: the heap events and the buffer objects are heard without them).
//!
//! Only RVAs and the first bytes of five functions, in the hook format of the others here. All or none: every
//! entry is compared before the first is written, and a build whose entries are not the code the table names is
//! left with its own pager (a line says so, and nothing else of the event memory that needs the arena is placed).
//! With some replaced and not all, hand-outs and releases would go to two allocators, so a failure after the first
//! write panics.
//!
//! What the replacements do, and read of the title (all offsets as found in the 1.0.2.1 image):
//! - The init reserves the arena at the window's size (the pre-reserved window's, which overrides the argument as in
//!   the title's code), in the title's window range, and publishes it as both windows, with no pool, no pool view
//!   and no copy queue; 0 if the windows are set already or the arena cannot be reserved.
//! - The resource map entries hand the map's chunks out of the arena and back (`leonida-gpu` `pager`).
//! - The span encoding answers 0 for every read: a read then names its destination by address.
//! - The read-back destination sizes the item and says where the CPU reads the texture, as the title's does with
//!   three differences: the copy into a block of the general heap is made whenever the title's own test says so (the
//!   test that window A is not window B is gone: the card's memory is apart from the processor's here, always), the
//!   texture's address is taken as it is (the title moves one in window B into window A; the arena is both), and an
//!   item over a texture the card writes reads a block of the layer's when the copies back are placed
//!   (`crate::event_copyback`, which replaces the item's copy and free around it).

use std::sync::OnceLock;


/// A function of the build (1.0.2.1): its offset in the image and its first whole instructions.
#[derive(Clone, Copy)]
struct Function {
    rva: usize,
    entry: &'static [u8],
}

/// Where the title keeps what the replacements read: offsets in the image.
struct Table {
    /// The pager's init, the two resource map entries, the span encoding and the read-back destination.
    init: Function,
    alloc_map: Function,
    free_map: Function,
    span_encode: Function,
    readback_dest: Function,
    /// The functions the read-back destination calls.
    substitute: usize,
    blocks: usize,
    bits: usize,
    getter: usize,
    set_getter: usize,
    copy_wanted: usize,
    new16: usize,
    plain_size: usize,
    /// The pager's lock, and the functions that take and give it.
    lock: usize,
    lock_fn: usize,
    unlock_fn: usize,
    /// The pool's used count, budget, starved flag and peak; the ten category budgets.
    used: usize,
    budget: usize,
    starved: usize,
    peak: usize,
    categories: usize,
    /// The windows the boot reserved, and their size; the windows' bases and size.
    prereserved: usize,
    prereserved_size: usize,
    window_a: usize,
    window_size: usize,
    window_b: usize,
}

const TABLE: Table = Table {
    // Four pushes.
    init: Function { rva: 0x1E6_C110, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54] },
    // Four pushes.
    alloc_map: Function { rva: 0x14_C640, entry: &[0x41, 0x56, 0x56, 0x57, 0x53] },
    // Three pushes.
    free_map: Function { rva: 0x4F8_ED40, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55] },
    // Four pushes.
    span_encode: Function { rva: 0x4FF_D920, entry: &[0x41, 0x56, 0x56, 0x57, 0x53] },
    // Six pushes.
    readback_dest: Function { rva: 0x97_99E0, entry: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53] },
    substitute: 0x248_4B20,
    blocks: 0x515_1F10,
    bits: 0x4D9_F3C0,
    getter: 0x97_9BC0,
    set_getter: 0x19_C380,
    copy_wanted: 0x4F6_68F0,
    new16: 0x4F9_7130,
    plain_size: 0x97_9820,
    lock: 0x71B_FAD8,
    lock_fn: 0x4B40,
    unlock_fn: 0x4D9_DAB0,
    used: 0x98D_26D8,
    budget: 0x9C3_E060,
    starved: 0x98D_26D0,
    peak: 0x75D_DB98,
    categories: 0x98D_26E0,
    prereserved: 0x71B_F970,
    prereserved_size: 0x71B_F980,
    window_a: 0x9E1_DAC0,
    window_size: 0x9E1_DAC8,
    window_b: 0x9E1_DAD0,
};

/// Where the title keeps the allocator's lock and counters, as addresses in the mapped image.
#[derive(Clone, Copy, Debug)]
pub struct Locations {
    pub lock: usize,
    pub lock_fn: usize,
    pub unlock_fn: usize,
    pub used: usize,
    pub budget: usize,
    pub starved: usize,
    pub peak: usize,
    pub categories: usize,
}

/// What the runtime does for the replacements: the arena and the allocator (`leonida-hle` sets them from
/// `leonida-gpu`).
#[derive(Clone, Copy)]
pub struct Sink {
    /// Reserves `size` bytes in the title's window range (the title's reservation call, flags for 4 GiB to 2^40,
    /// read and write); 0 where it cannot.
    pub reserve: fn(size: usize) -> usize,
    /// The arena `[base, base + size)` is the allocator's from now on.
    pub open: fn(base: usize, size: usize),
    /// The arena could not be reserved (said).
    pub not_reserved: fn(size: usize),
    /// The range `[base, base + size)` reserved beside the arena (same size, never backed) is the pieces' addresses.
    pub open_pieces: fn(base: usize, size: usize),
    /// The pieces' range could not be reserved (said).
    pub pieces_not_reserved: fn(size: usize),
    /// Hands out the map's chunks, or none.
    pub alloc_map: unsafe fn(map: *mut u8) -> bool,
    /// Takes the map's chunks back.
    pub free_map: unsafe fn(map: *mut u8),
    /// Where the title keeps the allocator's lock and counters (called once, before any replacement is written).
    pub install: fn(Locations),
}

static SINK: OnceLock<Sink> = OnceLock::new();

/// Sets what the runtime does for the replacements (once; later calls are ignored). Before it is set nothing is
/// replaced.
pub fn set_sink(sink: Sink) {
    let _ = SINK.set(sink);
}

/// What the replacements need of the image: its base.
static BASE: OnceLock<usize> = OnceLock::new();
/// Where the allocator's lock and counters are, given to the runtime at the first init.
static LOCATIONS: OnceLock<Locations> = OnceLock::new();

fn base() -> usize {
    *BASE.get().expect("set before the replacements are placed")
}

fn sink() -> &'static Sink {
    SINK.get().expect("set before the replacements are placed")
}

/// The switch that keeps the pager's replacements out (`=0`; on otherwise, with `LEONIDA_EVENT_MEMORY`).
pub const EVENT_PAGER_ENV: &str = "LEONIDA_EVENT_PAGER";

/// Whether the pager's replacements are wanted with `LEONIDA_EVENT_MEMORY` on (read once at the start): on unless
/// `LEONIDA_EVENT_PAGER=0`. They are placed with the pieces' and the mips' front ends or not at all
/// (`crate::event_textures`): placed alone the pager crashes the title at start (a read at address 0), as the paths
/// that leave the windows A and B and the pool are not covered. With `=0` none of the three is placed, no sink is
/// set, and what needs the arena takes the path it takes when they are not placed.
pub fn pager_wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var_os(EVENT_PAGER_ENV).is_some_and(|v| v == "0"))
}

/// Whether `LEONIDA_EVENT_MEMORY` asks for the arena (the same switch the heap events read) and
/// `LEONIDA_EVENT_PAGER=1` asks for the replacement.
pub fn asked() -> bool {
    crate::heap_events::asked() && pager_wanted()
}

/// In place of the pager's init (window size, pool size): see the module comment.
extern "system" fn pager_init(window_size: u64, _pool_size: u64) -> u64 {
    let b = base();
    if let Some(l) = LOCATIONS.get() {
        static TOLD: std::sync::Once = std::sync::Once::new();
        TOLD.call_once(|| (sink().install)(*l));
    }
    // SAFETY: the title's globals, eight bytes each, in its mapped image.
    let read = |at: usize| unsafe { ((b + at) as *const u64).read_volatile() };
    if read(TABLE.window_a) != 0 {
        return 0;
    }
    let (pre, pre_size) = (read(TABLE.prereserved), read(TABLE.prereserved_size));
    let size = if pre != 0 && pre_size != 0 { pre_size } else { window_size } as usize;
    let arena = (sink().reserve)(size);
    if arena == 0 {
        (sink().not_reserved)(size);
        return 0;
    }
    (sink().open)(arena, size);
    // Beside it, by the same call, the range of the pieces' addresses (`leonida-gpu` `pieces`), of the same size:
    // reserved, never backed.
    let pieces = (sink().reserve)(size);
    if pieces == 0 {
        (sink().pieces_not_reserved)(size);
    } else {
        (sink().open_pieces)(pieces, size);
    }
    // SAFETY: the title's globals, as above; no title thread reads them before the init returns.
    unsafe {
        ((b + TABLE.window_size) as *mut u64).write_volatile(size as u64);
        ((b + TABLE.window_b) as *mut u64).write_volatile(arena as u64);
        ((b + TABLE.window_a) as *mut u64).write_volatile(arena as u64);
    }
    1
}

/// In place of the pager's resource map allocation (commands, map).
extern "system" fn pager_alloc_map(_cmds: usize, map: *mut u8) -> u64 {
    // SAFETY: the title's resource map, alive for the call.
    u64::from(unsafe { (sink().alloc_map)(map) })
}

/// In place of the pager's resource map release (commands, map).
extern "system" fn pager_free_map(_cmds: usize, map: *mut u8) {
    // SAFETY: as above.
    unsafe { (sink().free_map)(map) }
}

/// In place of the span encoding (address, size): no span of pool pages, so every read names its destination by
/// address.
extern "system" fn pager_span_encode(_address: u64, _size: u64) -> u64 {
    0
}

/// In place of the read-back destination (item). The item: +8 its descriptor (width +8, height +0xA, depth +0xC,
/// dimension +0xE, format +0xF), +0x18 the CPU's source, +0x24 the size, +0x30 the texture, +0x38 the getter, +0x40
/// the mip (eight bytes copied), +0x48 the kind, +0x50 the copy's destination, +0x58 the row pitch. The texture: +8
/// the count, +0xC the stride (low 12 bits), +0xE the bind flags, +0x10 the memory flags, +0x18 the memory, +0x20
/// the resource, +0x30 the attribute list, +0x38 its descriptor, whose byte +0xC (+0x44) holds the flags.
extern "system" fn readback_dest(item: *mut u8) -> u64 {
    let b = base();
    let at = |rva: usize| b + rva;
    // SAFETY: the title's functions at their offsets in this build, with the signatures read in their code.
    let (substitute, blocks, bits, getter, set_getter, copy_wanted, new16, plain_size) = unsafe {
        (
            std::mem::transmute::<usize, extern "system" fn(u32) -> u32>(at(TABLE.substitute)),
            std::mem::transmute::<usize, extern "system" fn(u32, u32, u32) -> u32>(at(TABLE.blocks)),
            std::mem::transmute::<usize, extern "system" fn(u32) -> u32>(at(TABLE.bits)),
            std::mem::transmute::<usize, extern "system" fn(*mut u8) -> usize>(at(TABLE.getter)),
            std::mem::transmute::<usize, extern "system" fn(*mut u8, usize)>(at(TABLE.set_getter)),
            std::mem::transmute::<usize, extern "system" fn(usize, u8) -> u64>(at(TABLE.copy_wanted)),
            std::mem::transmute::<usize, extern "system" fn(u64) -> u64>(at(TABLE.new16)),
            std::mem::transmute::<usize, extern "system" fn(*mut u8) -> u32>(at(TABLE.plain_size)),
        )
    };
    // SAFETY: the item the title passed and its texture, alive for the call, at the offsets above.
    unsafe {
        let mut format = u32::from(item.add(0xF).read());
        if (format <= 0x37 && (0x0080_0100_0010_0000u64 >> format) & 1 != 0) || format == 0x76 {
            format = substitute(format);
            item.add(0xF).write(format as u8);
        }
        let texture = item.add(0x30).cast::<*mut u8>().read_unaligned();
        // Block-compressed formats (BC1 to BC5, BC6H and BC7, and 121 to 124): a row of blocks is four rows of
        // pixels.
        let bc = (format.wrapping_sub(0x46) as u8) < 0xF
            || (format.wrapping_sub(0x5E) as u8) < 6
            || (format.wrapping_sub(0x79) as u8) < 4;
        let shift = u32::from(bc) * 2;
        let width = blocks(u32::from(item.add(8).cast::<u16>().read_unaligned()), format, 0);
        let height = blocks(u32::from(item.add(0xA).cast::<u16>().read_unaligned()), format, 0);
        // Bits times width, in bytes (per row of blocks for a compressed format), on 256 bytes, at least 256.
        let row = (bits(format).wrapping_mul(width) >> ((shift ^ 3) & 31)).wrapping_add(0xFF) & 0xFFFF_FF00;
        let pitch = if row >= 0x101 { row } else { 0x100 };
        item.add(0x58).cast::<u32>().write_unaligned(pitch);
        let depth = if item.add(0xE).read() == 3 { u32::from(item.add(0xC).cast::<u16>().read_unaligned()) } else { 1 };
        item.add(0x24).cast::<u32>().write_unaligned(depth.wrapping_mul(height).wrapping_mul(pitch >> shift));
        item.add(0x50).cast::<u64>().write_unaligned(0);
        // A texture the card writes: the console's reader read its memory in place, through a layout of the
        // texture's. Here the item reads a block of the layer's holding the item's level, rows in order at the item's
        // pitch (`crate::event_copyback::item_block`), through the layout of the item's description (its level the
        // first) in the plain layout (`crate::event_copyback::plain_block`). Only with the copies back placed: the
        // item's copy and free are the title's otherwise, which know no block (`crate::event_copyback::card_written`).
        let resource = texture.add(0x20).cast::<usize>().read_unaligned();
        if crate::event_copyback::card_written(resource) {
            let mut block = crate::event_copyback::plain_block(item, texture);
            let layout = getter(block.as_mut_ptr().cast::<u8>());
            set_getter(item, layout);
            return crate::event_copyback::item_block(item as usize, resource, layout);
        }
        // The getter's block: the texture's descriptor (its first 14 bytes), the memory flags' low two bits, the
        // item's mip (eight bytes), the bind flags, the kind. The title leaves byte 15 and the last three as its
        // stack held them; here they are 0.
        let mut block = [0u64; 4];
        let blk = block.as_mut_ptr().cast::<u8>();
        blk.cast::<u64>().write_unaligned(texture.add(0x38).cast::<u64>().read_unaligned());
        blk.add(6).cast::<u64>().write_unaligned(texture.add(0x3E).cast::<u64>().read_unaligned());
        blk.add(0xE).write(texture.add(0x10).read() & 3);
        blk.add(0x10).cast::<u64>().write_unaligned(item.add(0x40).cast::<u64>().read_unaligned());
        blk.add(0x18).cast::<u32>().write_unaligned(u32::from(texture.add(0xE).cast::<u16>().read_unaligned()));
        blk.add(0x1C).write(item.add(0x48).read());
        set_getter(item, getter(blk));
        let mut memory = texture.add(0x18).cast::<u64>().read_unaligned();
        if memory == 0 {
            // The resource's GPU address (its vtable's +88).
            let resource = texture.add(0x20).cast::<*mut usize>().read_unaligned();
            let vtable = resource.read() as *const usize;
            let gpu_address: extern "system" fn(*mut usize) -> u64 = std::mem::transmute(vtable.add(11).read());
            memory = gpu_address(resource);
        }
        let bytes = u32::from(texture.add(0xC).cast::<u16>().read_unaligned() & 0xFFF)
            .wrapping_mul(texture.add(8).cast::<u32>().read_unaligned());
        if copy_wanted(texture.add(0x30).cast::<usize>().read_unaligned(), texture.add(0x44).read()) != 0 {
            memory = new16(u64::from(bytes));
            item.add(0x50).cast::<u64>().write_unaligned(memory);
        }
        item.add(0x18).cast::<u64>().write_unaligned(memory);
        let size = if bytes != 0 { bytes } else { plain_size(item.add(8)) };
        item.add(0x24).cast::<u32>().write_unaligned(size);
        u64::from(size)
    }
}

/// The five replacements (name, entry, hook).
fn replacements() -> [(&'static str, Function, usize); 5] {
    [
        ("the pager's init", TABLE.init, pager_init as *const () as usize),
        ("the pager's resource map allocation", TABLE.alloc_map, pager_alloc_map as *const () as usize),
        ("the pager's resource map release", TABLE.free_map, pager_free_map as *const () as usize),
        ("the pager's span encoding", TABLE.span_encode, pager_span_encode as *const () as usize),
        ("the read-back destination", TABLE.readback_dest, readback_dest as *const () as usize),
    ]
}

/// Whether the five prologues of the image mapped at `base` are the ones the table names (nothing is written):
/// `LEONIDA_EVENT_MEMORY` asks, the pager is wanted ([`pager_wanted`]) and the build is 1.0.2.1.
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`.
pub(crate) unsafe fn postable(base: usize, hash: &blake3::Hash) -> bool {
    if !asked() {
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("event memory: not the 1.0.2.1 executable; the pager is the title's");
        return false;
    }
    // All five prologues are compared before anything is written.
    for (what, f, _) in &replacements() {
        // SAFETY: the function's first bytes, in the image mapped at `base`.
        let same = unsafe { std::slice::from_raw_parts((base + f.rva) as *const u8, f.entry.len()) } == f.entry;
        if !same {
            tracing::warn!(
                what,
                rva = format_args!("{:#x}", f.rva),
                "event memory: the bytes are not the expected ones; the pager is the title's"
            );
            return false;
        }
    }
    true
}

/// Replaces the pager's entry points of the image mapped at `base` (checked by [`postable`]), after the pieces'
/// front end and before the mips' (`crate::event_textures`). The sink is set later, by the runtime, before the title
/// calls the init.
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, [`postable`] answered true, and no title code is
/// running yet.
pub(crate) unsafe fn place(base: usize) {
    let _ = BASE.set(base);
    let _ = LOCATIONS.set(Locations {
        lock: base + TABLE.lock,
        lock_fn: base + TABLE.lock_fn,
        unlock_fn: base + TABLE.unlock_fn,
        used: base + TABLE.used,
        budget: base + TABLE.budget,
        starved: base + TABLE.starved,
        peak: base + TABLE.peak,
        categories: base + TABLE.categories,
    });
    for (what, f, hook) in replacements() {
        // SAFETY: the table is for this image (its hash), mapped at `base`, its entries compared by `postable`, and no
        // title code runs yet.
        match unsafe { crate::detour::replace(base + f.rva, f.entry, hook) } {
            Ok(()) => tracing::debug!(what, rva = format_args!("{:#x}", f.rva), "hook: replaced (event memory pager)"),
            Err(e) => panic!(
                "{what} at title+{:#x} not replaced after its entry was compared: {e}; the pager would be half replaced",
                f.rva
            ),
        }
    }
    tracing::info!("event memory: the streaming pager is replaced by the layer's allocator (LEONIDA_EVENT_MEMORY)");
}
