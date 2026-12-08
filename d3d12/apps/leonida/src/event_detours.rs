//! Detours of the title placed by the application for `LEONIDA_EVENT_MEMORY`, after the image is loaded and before the
//! title runs: the write-combined heap's allocator entries for the GPU layer's books of that heap
//! (`leonida_gpu::wcdemand`, [`capacities`], with the heap's size and the alias pool's size and page table) and, in
//! diagnostics builds, mip streaming's decisions for the counts that follow each mip slot
//! (`leonida_gpu::texevents::mips`, [`mip_counts`]). The loader's own detours of the same entries
//! (`leonida_loader::wcdemand`, `leonida_loader::mip_counts`) and its enlarging of the pool (`leonida_loader::alias_pool`)
//! are not placed under the switch: one detour per entry, one owner of the pool. And the two functions that fill the
//! title's transient descriptor tables, with the place of its persistent tables, for the layer's lists of staged views
//! (`leonida_gpu::tablefill`, [`descriptor_tables`]), and the two functions that bind a global block's shared table, so
//! that one thread rewrites it while no other records from it ([`global_tables`]).
//! The tables are the build's (`crate::event_tables`), each entry's bytes compared before anything is written.

use std::sync::atomic::{AtomicUsize, Ordering};

/// the allocator's alloc entry and its free entry as they were.
static WC_HEAP_ALLOC: AtomicUsize = AtomicUsize::new(0);
static WC_HEAP_FREE: AtomicUsize = AtomicUsize::new(0);

/// In place of the allocator's alloc entry(allocator, size, align): the function as it was, then the pages of what it
/// handed out are committed if the allocator is the write-combined heap's (`leonida_gpu::wcdemand`).
extern "system" fn wc_heap_alloc(allocator: u64, size: u64, align: u64) -> u64 {
    // SAFETY: the function as it was, with its arguments.
    let original: extern "system" fn(u64, u64, u64) -> u64 = unsafe { std::mem::transmute(WC_HEAP_ALLOC.load(Ordering::Acquire)) };
    let at = original(allocator, size, align);
    leonida_gpu::wcdemand::allocated(allocator as usize, at as usize, size as usize);
    at
}

/// In place of the allocator's free entry(allocator, address): the pages only this allocation holds are given back,
/// then the function as it was.
extern "system" fn wc_heap_free(allocator: u64, at: u64) -> u64 {
    leonida_gpu::wcdemand::freeing(allocator as usize, at as usize);
    // SAFETY: the function as it was, with its arguments; its `rax` is passed back.
    let original: extern "system" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(WC_HEAP_FREE.load(Ordering::Acquire)) };
    original(allocator, at)
}

/// The write-combined heap's size given to the title in place of the console's: the most its allocator's u32 offsets
/// hold, on the heap's 2 MiB pages.
const WC_HEAP: u64 = 0xF000_0000;
/// The alias pool's pages given to the title in place of the console's (2 GiB): the title turns the count into bytes
/// in 32 bits.
const ALIAS_PAGES: u32 = 0x8000;

/// Gives the title's write-combined heap and its alias pool room past the console's (`crate::event_tables::Capacities`),
/// in the image at `base`, if it is a build we have them for. Both are sized for the console's memory, by the model the
/// title sees, and the title stops at a break when its render targets do not fit. Here neither size is memory: the heap
/// is a reservation committed as the title allocates from it (`leonida_gpu::wcdemand`; both entries hooked, or the heap
/// stays the title's own commit, at the size patched here), and the pool's pages are a section whose views are never
/// committed (`leonida-hle`'s `xmem`, told by `leonida_loader::alias_pool::given`). The heap's allocator is named for
/// the memory line (`leonida_gpu::title_wc_heap`).
///
/// The pool's page numbers lie in a table in the image with room for 1 GiB of pages, so the table moves to memory of
/// ours near the image and the four instructions that address it are aimed there; without that the pool keeps the
/// console's size. The loader's own enlarging of the pool (`leonida_loader::alias_pool`) is not placed under the
/// switch: one owner of the pool. Nothing without `LEONIDA_EVENT_MEMORY`. Call before the title runs.
pub fn capacities(blake3_hex: &str, base: usize) {
    if !leonida_loader::heap_events::asked() {
        return;
    }
    let Some(c) = crate::event_tables::capacities(blake3_hex) else {
        tracing::warn!("hook: none for this build (capacities): the write-combined heap and the alias pool are the console's");
        return;
    };
    leonida_gpu::title_wc_heap(base + c.wc_heap_allocator);
    // The heap committed as it is used: both entries hooked, or the heap stays the title's own commit.
    let entries = [
        ("the allocator's alloc entry", c.wc_heap_alloc, wc_heap_alloc as *const () as usize, &WC_HEAP_ALLOC),
        ("the allocator's free entry", c.wc_heap_free, wc_heap_free as *const () as usize, &WC_HEAP_FREE),
    ];
    // SAFETY: the image is mapped at `base`; each entry's bytes are read.
    let differs = entries
        .iter()
        .find(|(_, f, ..)| unsafe { std::slice::from_raw_parts((base + f.rva) as *const u8, f.entry.len()) } != f.entry);
    match differs {
        Some((name, f, ..)) => tracing::warn!("hook: {name} at title+{:#x} is not the code the table names", f.rva),
        None => {
            // SAFETY: the table is for this exact image (its hash), mapped at `base`, its entries compared above, and
            // no title code runs yet. The alloc's detour goes first: alone it commits pages that are committed already.
            let placed = entries.iter().all(|&(name, f, hook, original)| {
                match unsafe { leonida_loader::detour::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
                    Ok(()) => true,
                    Err(e) => {
                        tracing::warn!("hook: {name} at title+{:#x} not placed: {e}", f.rva);
                        false
                    }
                }
            });
            if placed {
                leonida_gpu::wcdemand::arm(base + c.wc_heap_allocator);
                tracing::debug!("hook: write-combined heap reserved, committed as the title allocates from it");
            }
        }
    }
    // SAFETY (every patch below): the table is for this exact image (its hash), mapped at `base`; each patch replaces
    // bytes it compares first with as many, and no title code runs yet.
    let heap = c
        .wc_heap
        .iter()
        .filter(|&&(rva, size)| match unsafe { leonida_loader::detour::patch(base + rva, &size.to_le_bytes(), &WC_HEAP.to_le_bytes()) } {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("hook: write-combined heap size at title+{rva:#x} not patched: {e}");
                false
            }
        })
        .count();
    tracing::debug!("hook: write-combined heap of {WC_HEAP:#x} bytes in {heap} of {} rows of the title's sizes", c.wc_heap.len());

    let table = match leonida_loader::detour::near_data(base + c.alias_page_table, ALIAS_PAGES as usize * 8) {
        Ok(table) => table,
        Err(e) => {
            tracing::warn!("hook: alias pool not enlarged: {e}");
            return;
        }
    };
    // An instruction that addresses the table, aimed at `to`.
    let lea = |rva: usize, head: [u8; 3], to: usize| -> Option<[u8; 7]> {
        let disp = i32::try_from(to as i64 - (base + rva + 7) as i64).ok()?;
        let mut code = [0u8; 7];
        code[..3].copy_from_slice(&head);
        code[3..].copy_from_slice(&disp.to_le_bytes());
        Some(code)
    };
    let image = base + c.alias_page_table;
    let mut moved = 0;
    for &(rva, head) in &c.alias_page_table_uses {
        let done = match (lea(rva, head, image), lea(rva, head, table)) {
            (Some(old), Some(new)) => unsafe { leonida_loader::detour::patch(base + rva, &old, &new) }.map_err(|e| e.to_string()),
            _ => Err("the table of ours is out of reach".to_owned()),
        };
        if let Err(e) = done {
            tracing::warn!("hook: alias pool not enlarged: its page table's use at title+{rva:#x}: {e}");
            break;
        }
        moved += 1;
    }
    if moved < c.alias_page_table_uses.len() {
        // All four or none: the page allocation fills the table the placer reads.
        for &(rva, head) in &c.alias_page_table_uses[..moved] {
            if let (Some(old), Some(new)) = (lea(rva, head, image), lea(rva, head, table)) {
                // SAFETY: as above; the bytes written a moment ago.
                let _ = unsafe { leonida_loader::detour::patch(base + rva, &new, &old) };
            }
        }
        return;
    }
    let pages = c
        .alias_pages
        .iter()
        .filter(|&&(rva, opcode, count)| {
            let code = |n: u32| {
                let mut code = [opcode; 5];
                code[1..].copy_from_slice(&n.to_le_bytes());
                code
            };
            match unsafe { leonida_loader::detour::patch(base + rva, &code(count), &code(ALIAS_PAGES)) } {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!("hook: alias pool page count at title+{rva:#x} not patched: {e}");
                    false
                }
            }
        })
        .count();
    if pages > 0 {
        leonida_loader::alias_pool::given(ALIAS_PAGES as usize);
    }
    tracing::debug!(
        "hook: alias pool of {ALIAS_PAGES:#x} pages ({} MiB) in {pages} of {} console models' counts, its page table moved to {table:#x}",
        ALIAS_PAGES as usize >> 4,
        c.alias_pages.len()
    );
}

/// The range allocator's slot ensure as it was.
static SLOT_ENSURE: AtomicUsize = AtomicUsize::new(0);
/// The allocator's recursive critical section in the image: its object, its lock entry and its unlock entry.
static ALLOCATOR_LOCK_OBJECT: AtomicUsize = AtomicUsize::new(0);
static ALLOCATOR_LOCK: AtomicUsize = AtomicUsize::new(0);
static ALLOCATOR_UNLOCK: AtomicUsize = AtomicUsize::new(0);
/// The allocator's capacity, watermark and two list heads in the image, and whether they were said.
static RANGE_GLOBALS: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static RANGE_SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

type SlotEnsureFn = unsafe extern "system" fn(usize, u32, usize) -> usize;
type LockFn = unsafe extern "system" fn(usize);

/// Says once what the allocator's globals hold, to see on the running image that the two list heads are the node
/// array's last two nodes, as the free-node patch assumes.
fn range_globals_once() {
    if RANGE_SAID.swap(true, Ordering::Relaxed) {
        return;
    }
    // SAFETY: the title's four globals in its mapped image (a u32 and three u16), read as the title writes them; a
    // diagnostic of values the allocator keeps for the run.
    let (capacity, watermark, head_a, head_b) = unsafe {
        (
            (RANGE_GLOBALS[0].load(Ordering::Relaxed) as *const u32).read_volatile(),
            (RANGE_GLOBALS[1].load(Ordering::Relaxed) as *const u16).read_volatile(),
            (RANGE_GLOBALS[2].load(Ordering::Relaxed) as *const u16).read_volatile(),
            (RANGE_GLOBALS[3].load(Ordering::Relaxed) as *const u16).read_volatile(),
        )
    };
    let top_pair = u32::from(head_a) + 2 == capacity && head_a.wrapping_add(1) == head_b;
    tracing::info!(
        capacity,
        watermark,
        head_a,
        head_b,
        "hook: the range allocator's nodes, watermark and list heads (the heads are the array's last two nodes: {top_pair})"
    );
}

/// In place of the range allocator's slot ensure(this, size, slot): the function as it was, its read of the slot's
/// sizes, its helpers and its tail call as one step under the allocator's own lock. The lock is recursive and the
/// helpers take the same object, so their own lock and unlock nest inside.
unsafe extern "system" fn slot_ensure_locked(this: usize, size: u32, slot: usize) -> usize {
    // SAFETY: all four are stored before the detour is placed and never change.
    let (lock, unlock, original) = unsafe {
        (
            std::mem::transmute::<usize, LockFn>(ALLOCATOR_LOCK.load(Ordering::Relaxed)),
            std::mem::transmute::<usize, LockFn>(ALLOCATOR_UNLOCK.load(Ordering::Relaxed)),
            std::mem::transmute::<usize, SlotEnsureFn>(SLOT_ENSURE.load(Ordering::Acquire)),
        )
    };
    let object = ALLOCATOR_LOCK_OBJECT.load(Ordering::Relaxed);
    range_globals_once();
    // SAFETY: the allocator's own object and entries, and the function as it was with its own arguments.
    unsafe {
        lock(object);
        let out = original(this, size, slot);
        unlock(object);
        out
    }
}

/// Wraps the title's range allocator's slot ensure in the allocator's own lock and makes its free-node check reject
/// the -1 link (`crate::event_tables::RangeAllocator`), in the image at `base`, if it is a build we have them for.
/// Without the first, two workers can both pass a slot's size test and overwrite a live node: a free list takes a
/// cycle a walker spins on for good, or a link becomes -1. Without the second, the free-node check takes -1 and the
/// merge writes far outside the node array. A fix of the title for every run, with or without `LEONIDA_EVENT_MEMORY`.
/// The model's (larpcity/larp 7c24b49, GPL-3.0-or-later), after Victory-xmem's `range_allocator.rs` (PR #466, by
/// vMohammad24, GPL-3.0-or-later). Call before the title runs.
pub fn range_allocator(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "the allocator's race between workers (a thread spinning for good, a write outside its array) is not fixed";
    let Some(r) = crate::event_tables::range_allocator(blake3_hex) else {
        tracing::warn!("hook: none for this build (range allocator): {WITHOUT}");
        return;
    };
    for (slot, rva) in RANGE_GLOBALS.iter().zip([r.capacity, r.watermark, r.head_a, r.head_b]) {
        slot.store(base + rva, Ordering::Relaxed);
    }
    ALLOCATOR_LOCK_OBJECT.store(base + r.lock_object, Ordering::Relaxed);
    ALLOCATOR_LOCK.store(base + r.lock, Ordering::Relaxed);
    ALLOCATOR_UNLOCK.store(base + r.unlock, Ordering::Relaxed);
    let f = &r.slot_ensure;
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; the entry bytes are whole instructions
    // with no RIP-relative operand and no branch into them (compared by the detour), and no title code runs yet.
    match unsafe { leonida_loader::detour::detour(base + f.rva, f.entry, f.rip_relative, slot_ensure_locked as *const () as usize, &SLOT_ENSURE) } {
        Ok(()) => tracing::info!("hook: the range allocator's slot ensure at title+{:#x} runs under the allocator's lock", f.rva),
        Err(e) => tracing::warn!("hook: the range allocator's slot ensure at title+{:#x} not placed: {e}; {WITHOUT}", f.rva),
    }
    let p = &r.is_free_node_head;
    // SAFETY: as above; the patch replaces bytes it compares first with as many.
    match unsafe { leonida_loader::detour::patch(base + p.rva, p.old, p.new) } {
        Ok(()) => tracing::info!("hook: the range allocator's free-node check at title+{:#x} rejects the -1 link", p.rva),
        Err(e) => tracing::warn!("hook: the range allocator's free-node check at title+{:#x} not patched: {e}; {WITHOUT}", p.rva),
    }
}

/// Mip streaming's decisions as they were, for the diagnostics counts (`leonida_gpu::texevents::mips`): add entry,
/// eligible, lower caps, records' expiry, handle release, record init, owner band (the swap-in's count is taken by its
/// replacement, `crate::event_mips`).
#[cfg(feature = "diagnostics")]
static MIP_COUNTS: [AtomicUsize; 7] = [const { AtomicUsize::new(0) }; 7];

/// # Safety
/// Slot `i` of [`MIP_COUNTS`] holds the function as it was, of type `F`.
#[cfg(feature = "diagnostics")]
unsafe fn mip_original<F: Copy>(i: usize) -> F {
    let at = MIP_COUNTS[i].load(Ordering::Acquire);
    // SAFETY: by the contract, a function pointer of type `F`.
    unsafe { std::mem::transmute_copy(&at) }
}

/// In place of the job's add entry(job, texinfo, target, prio): four register arguments, nothing read above its return
/// address; `rax` (0 added, 1 the job's pages, 2 its ring) passed back.
#[cfg(feature = "diagnostics")]
extern "system" fn mip_add_entry(job: u64, texinfo: u64, target: u64, prio: u64) -> u64 {
    use leonida_gpu::texevents::mips;
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 = unsafe { mip_original(0) };
    let queued = mips::queued(texinfo as usize);
    let outcome = original(job, texinfo, target, prio);
    mips::asked(texinfo as usize, target as u8, queued, outcome as u32);
    outcome
}

/// In place of the request's eligibility(class, slot, job, target, force): the fifth argument is on the stack and is
/// passed on there; the result is al.
#[cfg(feature = "diagnostics")]
extern "system" fn mip_eligible(class: u64, slot: u64, job: u64, target: u64, force: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64, u64, u64, u64, u64) -> u64 = unsafe { mip_original(1) };
    let result = original(class, slot, job, target, force);
    leonida_gpu::texevents::mips::eligible(class as u32, slot as u16, job as usize, target as u8, force as u8 != 0, result as u8 != 0);
    result
}

/// In place of the budget's lowering of caps(&saved, shortfall, lo, hi).
#[cfg(feature = "diagnostics")]
extern "system" fn mip_lower_caps(saved: u64, shortfall: u64, lo: u64, hi: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 = unsafe { mip_original(2) };
    let read = || {
        if saved == 0 {
            return 0;
        }
        // SAFETY: the title's i64 the function adds to, alive through its call.
        unsafe { (saved as *const i64).read_unaligned() }
    };
    let before = read();
    let result = original(saved, shortfall, lo, hi);
    leonida_gpu::texevents::mips::lowered(shortfall as i64, read().wrapping_sub(before));
    result
}

/// In place of the records' expiry(map): the thread marked while it runs.
#[cfg(feature = "diagnostics")]
extern "system" fn mip_expire(map: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64) -> u64 = unsafe { mip_original(3) };
    leonida_gpu::texevents::mips::expiring(true);
    let result = original(map);
    leonida_gpu::texevents::mips::expiring(false);
    result
}

/// In place of the stream handle's release(&handle): a live handle counted before the call (which clears it).
#[cfg(feature = "diagnostics")]
extern "system" fn mip_release(handle: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64) -> u64 = unsafe { mip_original(4) };
    // SAFETY: the title's handle dword, alive through its own call.
    if handle != 0 && unsafe { (handle as *const u32).read_unaligned() } & 0x1FFF_FFFF != 0 {
        leonida_gpu::texevents::mips::released();
    }
    original(handle)
}

/// In place of the stream record's making: seven arguments, the last three on the stack (the sixth a float, passed on
/// by its bits).
#[cfg(feature = "diagnostics")]
extern "system" fn mip_record_init(a: u64, b: u64, c: u64, d: u64, e: u64, f: u64, g: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64, u64, u64, u64, u64, u64, u64) -> u64 = unsafe { mip_original(5) };
    leonida_gpu::texevents::mips::record_made();
    original(a, b, c, d, e, f, g)
}

/// In place of the owner's band setting(owner, band): the owner's band (+13 bits 4-6) read before the call.
#[cfg(feature = "diagnostics")]
extern "system" fn mip_set_band(owner: u64, band: u64) -> u64 {
    // SAFETY: the function as it was (`mip_counts`).
    let original: extern "system" fn(u64, u64) -> u64 = unsafe { mip_original(6) };
    // SAFETY: the title's owner, alive through its own call.
    let old = if owner != 0 { (unsafe { (owner as *const u8).add(13).read() } >> 4) & 7 } else { 4 };
    leonida_gpu::texevents::mips::band_set(old, band as u8);
    original(owner, band)
}

/// Diagnostics builds: detours mip streaming's decisions and the stream records' life in the image at `base`, if it is
/// a build we have them for, for the counts that follow each mip slot and the stream memory's state
/// (`leonida_gpu::texevents::mips`). Nothing without `LEONIDA_EVENT_MEMORY`. Call before the title runs.
#[cfg(feature = "diagnostics")]
pub fn mip_counts(blake3_hex: &str, base: usize) {
    if !leonida_loader::heap_events::asked() {
        return;
    }
    let Some(m) = crate::event_tables::mip_counts(blake3_hex) else {
        tracing::debug!("hook: none for this build (mip counts): mip slots are not followed");
        return;
    };
    leonida_gpu::texevents::mips::hooked(leonida_gpu::texevents::mips::Globals {
        slots: base + m.slots,
        classes: base + m.classes,
        limits: base + m.limits,
        starved: base + m.starved,
        pressure: base + m.pressure,
        reserve: base + m.reserve,
        used: base + m.used,
        budget: base + m.budget,
        step: base + m.step,
        view: base + m.view,
        scales: base + m.scales,
        mip_bias: base + m.mip_bias,
        motion: base + m.motion,
    });
    let detours: [(&str, &crate::event_tables::Function, usize); 7] = [
        ("the job's add entry", &m.add_entry, mip_add_entry as *const () as usize),
        ("the request's eligibility", &m.eligible, mip_eligible as *const () as usize),
        ("the budget's lowering of caps", &m.lower_caps, mip_lower_caps as *const () as usize),
        ("the records' expiry", &m.expire, mip_expire as *const () as usize),
        ("the stream handle's release", &m.release, mip_release as *const () as usize),
        ("the stream record's making", &m.record_init, mip_record_init as *const () as usize),
        ("the owner's band setting", &m.set_band, mip_set_band as *const () as usize),
    ];
    for (i, (name, f, hook)) in detours.into_iter().enumerate() {
        // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title code runs yet.
        match unsafe { leonida_loader::detour::detour(base + f.rva, f.entry, f.rip_relative, hook, &MIP_COUNTS[i]) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (mip counts)", f.rva),
            Err(e) => tracing::debug!("hook: {name} at title+{:#x} not placed: {e} (mip counts)", f.rva),
        }
    }
}

/// The two functions that bind a global block's shared table, as they were; where the title's byte per block is and how
/// many blocks there are; the lock one thread holds while a block's table is rewritten; first binds that took the lock,
/// and those of them that found another thread holding it. The model's.
static GLOBAL_TABLE_BINDS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static GLOBAL_TABLE_WRITTEN: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static GLOBAL_TABLE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static GLOBAL_TABLE_COUNTS: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];
thread_local! {
    /// This thread is inside a bind that holds the lock (a block's setter may bind another block). (Plain data: no
    /// destructor.)
    static GLOBAL_TABLE_INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// In place of the graphics and the compute bind of a block's table `(context, block)`: the function, with one thread
/// at a time in it while the block's byte says its table is not written this frame. The first thread rewrites the table
/// and sets the byte; the others wait, find the byte set and bind the address alone, so no thread rewrites a table that
/// another already records draws from (`crate::event_tables::GlobalTables`). A bind that finds the byte set takes no
/// lock: the byte is set after the last entry is written.
///
/// The title takes no lock here: two threads that find the byte clear both rewrite the table, and a rewrite first
/// writes the entry of the render slot's state as the null view and then puts a view of a fresh copy there. The
/// console's card reads the entries when the lists run, after every rewrite; the layer reads them as each draw is
/// recorded (`leonida_gpu`'s lists of staged views, `table_lists`; with the event memory off, its tables made afresh,
/// `State::tables`), where a draw on one thread met another thread's rewrite and read that entry as null for one
/// frame. The model's.
fn global_table_bound<const N: usize>(context: u64, block: u64) -> u64 {
    // SAFETY: the function as it was, two integer arguments.
    let original: extern "system" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(GLOBAL_TABLE_BINDS[N].load(Ordering::Acquire)) };
    let index = block as u32 as usize;
    let written = index < GLOBAL_TABLE_WRITTEN[1].load(Ordering::Relaxed)
        // SAFETY: the title's array of a byte per block, in its image.
        && unsafe { ((GLOBAL_TABLE_WRITTEN[0].load(Ordering::Relaxed) + index) as *const u8).read_volatile() } & 1 != 0;
    if written || GLOBAL_TABLE_INSIDE.get() {
        return original(context, block);
    }
    let held = match GLOBAL_TABLE_LOCK.try_lock() {
        Ok(held) => held,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            let waited = GLOBAL_TABLE_COUNTS[1].fetch_add(1, Ordering::Relaxed) + 1;
            if waited.is_power_of_two() {
                tracing::debug!(
                    "global tables: a frame's first bind found another thread in one {waited} times so far, of {} \
                     first binds",
                    GLOBAL_TABLE_COUNTS[0].load(Ordering::Relaxed) + 1
                );
            }
            GLOBAL_TABLE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
        }
    };
    GLOBAL_TABLE_COUNTS[0].fetch_add(1, Ordering::Relaxed);
    GLOBAL_TABLE_INSIDE.set(true);
    let result = original(context, block);
    GLOBAL_TABLE_INSIDE.set(false);
    drop(held);
    result
}

extern "system" fn global_table_bound_gfx(context: u64, block: u64) -> u64 {
    global_table_bound::<0>(context, block)
}

extern "system" fn global_table_bound_compute(context: u64, block: u64) -> u64 {
    global_table_bound::<1>(context, block)
}

/// The first of `functions` whose first bytes in the image at `base` are not the ones the table names, if any.
fn not_named(base: usize, functions: &[crate::event_tables::Function]) -> Option<usize> {
    // SAFETY: the image is mapped at `base`; each entry's bytes are read.
    functions
        .iter()
        .position(|f| unsafe { std::slice::from_raw_parts((base + f.rva) as *const u8, f.entry.len()) } != f.entry)
}

/// Detours the two functions that bind a global block's shared table in the image at `base`, if it is a build we have
/// them for, so that one thread rewrites a block's table in a frame and no other thread records from it meanwhile. The
/// model's, which places it in every mode; ours with `LEONIDA_EVENT_MEMORY` only. Without the switch the layer reads a
/// table's entries at record time too (`leonida_gpu`'s tables made afresh for a draw, `State::tables`: every table that
/// holds a constant view), so the race is there as well: the lock without the switch is a change of its own, to
/// measure (`docs/event-memory-gaps.md`). Ours places both or neither: both entries are compared first, as for the
/// capacities' entries (a lock taken by one of the two binds would leave the other's rewrites unordered), and a bind
/// placed before the other's detour failed is undone. Call before the title runs.
pub fn global_tables(blake3_hex: &str, base: usize) {
    if !leonida_loader::heap_events::asked() {
        return;
    }
    let Some(tables) = crate::event_tables::global_tables(blake3_hex) else {
        tracing::warn!("hook: none for this build (global tables): {GLOBAL_WITHOUT}");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title code runs yet.
    unsafe { place_global_tables(tables, base) };
}

/// What a run without the global tables' lock risks, for its warnings.
const GLOBAL_WITHOUT: &str = "threads that record may rewrite a shared table of views while another reads it";

/// [`global_tables`]' placing of the binds `tables` names in the image at `base`: both entries compared, then each
/// detoured, and the first undone if the second's detour fails. Whether both were placed (else neither is).
///
/// # Safety
/// `tables` names two functions of the image mapped at `base` whose entries, where they are the bytes it names, are
/// whole instructions that no branch targets; no thread runs them yet.
unsafe fn place_global_tables(tables: &crate::event_tables::GlobalTables, base: usize) -> bool {
    let names = ["the graphics bind of a global table", "the compute bind of a global table"];
    if let Some(i) = not_named(base, &tables.binds) {
        tracing::warn!(
            "hook: {} at title+{:#x} is not the code the table names: {GLOBAL_WITHOUT} (global tables)",
            names[i],
            tables.binds[i].rva
        );
        return false;
    }
    GLOBAL_TABLE_WRITTEN[0].store(base + tables.written, Ordering::Relaxed);
    GLOBAL_TABLE_WRITTEN[1].store(tables.blocks, Ordering::Relaxed);
    let binds = [global_table_bound_gfx as *const () as usize, global_table_bound_compute as *const () as usize];
    let hooked = names.into_iter().zip(binds).zip(&tables.binds).zip(&GLOBAL_TABLE_BINDS);
    for (k, (((name, hook), f), original)) in hooked.enumerate() {
        // SAFETY: by this function's contract, the entries compared above.
        match unsafe { leonida_loader::detour::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (global tables)", f.rva),
            Err(e) => {
                tracing::warn!("hook: {name} at title+{:#x} not placed: {e}; {GLOBAL_WITHOUT} (global tables)", f.rva);
                // Both or neither (ours): a bind placed before this one is given its bytes back, so that one bind
                // alone does not take the lock while the other's rewrites go unordered.
                for (name, f) in names.into_iter().zip(&tables.binds).take(k) {
                    // SAFETY: detoured above over `f.entry`, and no title code runs yet.
                    if unsafe { undo_detour(base + f.rva, f.entry) } {
                        tracing::warn!("hook: {name} at title+{:#x} taken out again (global tables)", f.rva);
                    } else {
                        tracing::warn!(
                            "hook: {name} at title+{:#x} could not be taken out again: it alone takes the lock (global \
                             tables)",
                            f.rva
                        );
                    }
                }
                return false;
            }
        }
    }
    true
}

/// Gives the function at `at` back its first bytes `entry`, over the jump and the traps its detour wrote there
/// (`leonida_loader::detour::detour`); the detour's relay and copy stay, unused. Whether it could.
///
/// # Safety
/// A detour was placed at `at` over the bytes `entry`, and no thread runs them.
unsafe fn undo_detour(at: usize, entry: &[u8]) -> bool {
    // SAFETY: by the contract, `entry.len()` bytes of mapped code.
    let now = unsafe { std::slice::from_raw_parts(at as *const u8, entry.len()) }.to_vec();
    // SAFETY: by the contract: the jump and traps are written over with the whole instructions they stood for.
    unsafe { leonida_loader::detour::patch(at, &now, entry) }.is_ok()
}

/// The two fill functions as they were (graphics, async compute).
static TABLE_FILLS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// In place of a descriptor table fill `fn(binding block, layout, table)`: the function fills the table, then the
/// layer is told the table and its layout, for the bind that follows on this thread (`leonida_gpu::tablefill`). The
/// model's.
fn table_filled<const N: usize>(block: u64, layout: u64, table: u64) -> u64 {
    // SAFETY: the function as it was, three integer arguments; it returns nothing, and `rax` is passed back as it
    // comes.
    let original: extern "system" fn(u64, u64, u64) -> u64 = unsafe { std::mem::transmute(TABLE_FILLS[N].load(Ordering::Acquire)) };
    let result = original(block, layout, table);
    leonida_gpu::tablefill::filled(table, layout);
    result
}

extern "system" fn table_filled_gfx(block: u64, layout: u64, table: u64) -> u64 {
    table_filled::<0>(block, layout, table)
}

extern "system" fn table_filled_compute(block: u64, layout: u64, table: u64) -> u64 {
    table_filled::<1>(block, layout, table)
}

/// Detours the two functions that fill a transient descriptor table in the image at `base`, and places the title's
/// array of persistent tables, so that the layer is told what each table a draw binds holds. Without them (another
/// build, or a detour not placed) no transient table is described and every draw or dispatch that reads one through
/// the lists of staged views is dropped: the layer has no other way to a table's contents. The model's; placed with
/// `LEONIDA_EVENT_MEMORY` only (nothing without it). Call before the title runs.
pub fn descriptor_tables(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "every draw or dispatch that reads a transient descriptor table through the lists is dropped";
    if !leonida_loader::heap_events::asked() {
        return;
    }
    let Some(tables) = crate::event_tables::descriptor_tables(blake3_hex) else {
        tracing::error!("hook: none for this build (descriptor table fills): {WITHOUT}");
        return;
    };
    leonida_gpu::tablefill::persistent_tables(
        base + tables.objects,
        tables.count,
        base + tables.made,
        tables.layout_at,
        tables.table_at,
    );
    let fills = [
        ("the graphics table fill", table_filled_gfx as *const () as usize),
        ("the async compute table fill", table_filled_compute as *const () as usize),
    ];
    for (((name, hook), f), original) in fills.into_iter().zip(&tables.fills).zip(&TABLE_FILLS) {
        // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title code runs yet.
        match unsafe { leonida_loader::detour::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (descriptor tables)", f.rva),
            Err(e) => tracing::error!("hook: {name} at title+{:#x} not placed: {e}; {WITHOUT}", f.rva),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    /// What the stand-in for a fill function was called with.
    static CALLED: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

    extern "system" fn fill(block: u64, layout: u64, table: u64) -> u64 {
        for (c, v) in CALLED.iter().zip([block, layout, table]) {
            c.store(v, Ordering::Relaxed);
        }
        0x1234
    }

    /// A fill's detour calls the function as it was with its three arguments, passes its `rax` back, and leaves
    /// the layer a note of the table and layout for the bind that follows on the thread; the two detours call their
    /// own function each.
    #[test]
    fn a_fill_is_the_titles_then_told_to_the_layer() {
        // A layout of the title's shape, of no entry: the note keeps its address, and only +10 and +12 are read.
        let layout = Box::leak(vec![0u8; 24].into_boxed_slice()).as_ptr() as u64;
        for (n, hook) in [(0, super::table_filled_gfx as extern "system" fn(u64, u64, u64) -> u64), (1, super::table_filled_compute)] {
            super::TABLE_FILLS[1 - n].store(0, Ordering::Release);
            super::TABLE_FILLS[n].store(fill as *const () as usize, Ordering::Release);
            let table = 0x10_0000 + n as u64 * 0x100;
            assert_eq!(hook(7, layout, table), 0x1234);
            assert_eq!(CALLED.each_ref().map(|c| c.load(Ordering::Relaxed)), [7, layout, table]);
            assert_eq!(leonida_gpu::tablefill::noted(table), Some(layout), "fill {n}");
        }
    }

    /// Held by the tests of the global tables' binds, which set the detour's statics: one at a time.
    static GLOBAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// How long the tests of the global tables' binds wait for a result they expect: long, so that a machine starved
    /// at the idle priority does not fail them (the wait ends when the result comes). For one they do not expect, the
    /// wait is short.
    const EXPECTED: std::time::Duration = std::time::Duration::from_secs(60);
    const NOT_EXPECTED: std::time::Duration = std::time::Duration::from_millis(100);

    /// The title's bytes per block in memory of the test's (`blocks` of them, none written), told to the detour; and
    /// the stand-in `bind` as both functions as they were.
    fn global_blocks(blocks: usize, bind: extern "system" fn(u64, u64) -> u64) -> &'static [std::sync::atomic::AtomicU8] {
        let bytes: &'static [std::sync::atomic::AtomicU8] =
            Box::leak((0..blocks).map(|_| std::sync::atomic::AtomicU8::new(0)).collect::<Vec<_>>().into_boxed_slice());
        super::GLOBAL_TABLE_WRITTEN[0].store(bytes.as_ptr() as usize, Ordering::Relaxed);
        super::GLOBAL_TABLE_WRITTEN[1].store(blocks, Ordering::Relaxed);
        for original in &super::GLOBAL_TABLE_BINDS {
            original.store(bind as *const () as usize, Ordering::Release);
        }
        bytes
    }

    /// The byte of `block` the stand-in binds read and set (`global_blocks`); none past the count.
    fn written(block: u64) -> Option<&'static std::sync::atomic::AtomicU8> {
        let at = super::GLOBAL_TABLE_WRITTEN[0].load(Ordering::Relaxed) as *const std::sync::atomic::AtomicU8;
        // SAFETY: the test's bytes, kept for the process, `block` among them.
        ((block as usize) < super::GLOBAL_TABLE_WRITTEN[1].load(Ordering::Relaxed)).then(|| unsafe { &*at.add(block as usize) })
    }

    /// Threads in a stand-in's rewrite now, the most at once, and the rewrites.
    static REWRITING: [std::sync::atomic::AtomicU32; 3] = [const { std::sync::atomic::AtomicU32::new(0) }; 3];

    /// A bind as the title's: one that finds its block's byte clear rewrites the block's table (a while, here), then
    /// sets the byte; one that finds it set binds the table alone. Returns `context ^ block`.
    extern "system" fn bind_rewrites(context: u64, block: u64) -> u64 {
        if written(block).is_none_or(|w| w.load(Ordering::Acquire) & 1 == 0) {
            let now = REWRITING[0].fetch_add(1, Ordering::AcqRel) + 1;
            REWRITING[1].fetch_max(now, Ordering::AcqRel);
            std::thread::sleep(std::time::Duration::from_millis(20));
            REWRITING[2].fetch_add(1, Ordering::AcqRel);
            REWRITING[0].fetch_sub(1, Ordering::AcqRel);
            if let Some(w) = written(block) {
                w.store(1, Ordering::Release);
            }
        }
        context ^ block
    }

    /// Threads that bind a block before its byte is set go into the title's bind one at a time: the first rewrites
    /// the block's table and sets the byte, the others find it set and rewrite nothing. Each gets the bind's `rax`;
    /// both detours (graphics, compute) take the same turn.
    #[test]
    fn a_blocks_table_is_rewritten_by_one_thread_at_a_time() {
        let _held = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        global_blocks(4, bind_rewrites);
        REWRITING.iter().for_each(|c| c.store(0, Ordering::Relaxed));
        let start = std::sync::Arc::new(std::sync::Barrier::new(8));
        let threads: Vec<_> = (0..8u64)
            .map(|i| {
                let start = start.clone();
                std::thread::spawn(move || {
                    start.wait();
                    let hook = if i % 2 == 0 { super::global_table_bound_gfx } else { super::global_table_bound_compute };
                    hook(0x100 + i, 1)
                })
            })
            .collect();
        for (i, t) in threads.into_iter().enumerate() {
            assert_eq!(t.join().expect("a binding thread"), (0x100 + i as u64) ^ 1, "the bind's rax");
        }
        assert_eq!(REWRITING[1].load(Ordering::Relaxed), 1, "one thread rewriting at a time");
        assert_eq!(REWRITING[2].load(Ordering::Relaxed), 1, "the table rewritten once");
    }

    /// A bind that finds its block's byte set takes no turn: it runs while another thread holds one; a bind of a
    /// block not written waits for it, as does one of a block past the title's count.
    #[test]
    fn a_written_blocks_bind_takes_no_turn() {
        let _held = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        global_blocks(4, bind_rewrites);
        written(2).expect("a block").store(1, Ordering::Release);
        let turn = super::GLOBAL_TABLE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let bind = |block: u64| {
            let (done, wait) = std::sync::mpsc::channel();
            std::thread::spawn(move || done.send(super::global_table_bound_gfx(7, block)).expect("the test waits"));
            wait
        };
        assert_eq!(bind(2).recv_timeout(EXPECTED), Ok(7 ^ 2), "a written block: no turn");
        let unwritten = bind(3);
        let past = bind(9);
        assert!(unwritten.recv_timeout(NOT_EXPECTED).is_err(), "a block not written waits");
        assert!(past.try_recv().is_err(), "a block past the count waits");
        drop(turn);
        assert_eq!(unwritten.recv_timeout(EXPECTED), Ok(7 ^ 3));
        assert_eq!(past.recv_timeout(EXPECTED), Ok(7 ^ 9));
    }

    /// A stand-in bind whose setter binds another block not written, on the same thread.
    extern "system" fn bind_binds_another(context: u64, block: u64) -> u64 {
        if block == 0 {
            return super::global_table_bound_compute(context, 3) ^ block;
        }
        context ^ block
    }

    /// A block's setter that binds another block on the same thread, inside its turn, goes in without a second turn.
    #[test]
    fn a_bind_inside_a_turn_takes_no_other() {
        let _held = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        global_blocks(4, bind_binds_another);
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(super::global_table_bound_gfx(5, 0)).expect("the test waits"));
        assert_eq!(wait.recv_timeout(EXPECTED), Ok(5 ^ 3), "no wait for its own turn");
    }

    /// A thread's turn ends with its bind: its next bind of a block not written takes a turn again, and waits while
    /// another thread holds one (the flag that says it is inside a turn is cleared).
    #[test]
    fn a_threads_next_bind_after_its_turn_takes_a_turn_again() {
        let _held = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        global_blocks(4, bind_rewrites);
        let (go, wait_go) = std::sync::mpsc::channel::<()>();
        let (done, results) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            done.send(super::global_table_bound_gfx(1, 0)).expect("the test waits");
            wait_go.recv().expect("the test says go");
            done.send(super::global_table_bound_compute(2, 1)).expect("the test waits");
        });
        assert_eq!(results.recv_timeout(EXPECTED), Ok(1), "the first bind, in its turn");
        let turn = super::GLOBAL_TABLE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        go.send(()).expect("the thread waits");
        assert!(results.recv_timeout(NOT_EXPECTED).is_err(), "its next bind waits for a turn");
        drop(turn);
        assert_eq!(results.recv_timeout(EXPECTED), Ok(2 ^ 1));
        thread.join().expect("the binding thread");
    }

    /// Stand-ins of the title's two binds of a global block's table (graphics, compute): `(context, block)` gives
    /// `context ^ block ^ tag`, and each begins with the four pushes the build's table names (r15, r14, r13, r12), so
    /// that a test detours code of its own. A pair for each test that places detours, which stay.
    macro_rules! bind_stand_in {
        ($name:ident, $tag:literal) => {
            #[unsafe(naked)]
            extern "system" fn $name(_context: u64, _block: u64) -> u64 {
                core::arch::naked_asm!(
                    "push r15",
                    "push r14",
                    "push r13",
                    "push r12",
                    "mov rax, rcx",
                    "xor rax, rdx",
                    concat!("xor rax, ", $tag),
                    "pop r12",
                    "pop r13",
                    "pop r14",
                    "pop r15",
                    "ret",
                )
            }
        };
    }
    bind_stand_in!(placed_gfx, 0xA0);
    bind_stand_in!(placed_compute, 0xB0);
    bind_stand_in!(refused_gfx, 0xA1);
    bind_stand_in!(refused_compute, 0xB1);
    bind_stand_in!(undone_gfx, 0xA2);
    bind_stand_in!(undone_compute, 0xB2);

    /// The four pushes the build's table names at the entry of each bind.
    fn pushes() -> &'static [u8] {
        crate::event_tables::global_tables(BUILD).expect("the build's").binds[0].entry
    }

    /// A table naming the stand-ins `gfx` and `compute` in the image at 0 (their addresses), with the bytes `entries`
    /// at their entries and their displacements `rip_relative`, and four blocks of the test's (none written).
    fn stand_in_tables(
        gfx: extern "system" fn(u64, u64) -> u64,
        compute: extern "system" fn(u64, u64) -> u64,
        entries: [&'static [u8]; 2],
        rip_relative: [&'static [usize]; 2],
    ) -> crate::event_tables::GlobalTables {
        let written: &'static [std::sync::atomic::AtomicU8] =
            Box::leak((0..4).map(|_| std::sync::atomic::AtomicU8::new(0)).collect::<Vec<_>>().into_boxed_slice());
        let function = |f: extern "system" fn(u64, u64) -> u64, k: usize| crate::event_tables::Function {
            rva: f as *const () as usize,
            entry: entries[k],
            rip_relative: rip_relative[k],
        };
        crate::event_tables::GlobalTables {
            blake3: "",
            binds: [function(gfx, 0), function(compute, 1)],
            written: written.as_ptr() as usize,
            blocks: written.len(),
        }
    }

    /// The first bytes of the function `f`, as many as the entry the table names.
    fn entry_of(f: extern "system" fn(u64, u64) -> u64) -> Vec<u8> {
        // SAFETY: code of the test binary's, at least as long as the pushes.
        unsafe { std::slice::from_raw_parts(f as *const () as *const u8, pushes().len()) }.to_vec()
    }

    /// The build's hash (the build its tables are for).
    const BUILD: &str = "B99F876B74D4A77F03AF5F878223B27BD647B5C35A79D5DECD9F716504239E93";

    /// The binds are placed each with its own hook: the graphics bind runs the graphics function as it was through the
    /// graphics detour, the compute bind the compute one, and a bind of a block not written takes a turn there.
    #[test]
    fn each_bind_is_placed_with_its_own_hook() {
        let _held = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        let tables = stand_in_tables(placed_gfx, placed_compute, [pushes(); 2], [&[]; 2]);
        // SAFETY: the stand-ins, whole instructions at their entries; no thread runs them.
        assert!(unsafe { super::place_global_tables(&tables, 0) }, "both placed");
        assert_eq!((entry_of(placed_gfx)[0], entry_of(placed_compute)[0]), (0xE9, 0xE9), "a jump at each entry");
        // A written block: each bind runs its own function, as it was.
        // SAFETY: the test's bytes per block.
        let block = unsafe { (tables.written as *const std::sync::atomic::AtomicU8).as_ref() }.expect("block 0");
        block.store(1, Ordering::Release);
        assert_eq!(placed_gfx(5, 0), 5 ^ 0xA0, "the graphics bind runs the graphics function");
        assert_eq!(placed_compute(5, 0), 5 ^ 0xB0, "the compute bind runs the compute function");
        // A block not written: a turn taken, through the placed entry.
        let turn = super::GLOBAL_TABLE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(placed_gfx(7, 1)).expect("the test waits"));
        assert!(wait.recv_timeout(NOT_EXPECTED).is_err(), "the placed bind waits for a turn");
        drop(turn);
        assert_eq!(wait.recv_timeout(EXPECTED), Ok(7 ^ 1 ^ 0xA0));
    }

    /// Both entries are compared before anything is placed: if either is not the code the table names, neither bind
    /// is detoured, nor begun to be (no function as it was is kept).
    #[test]
    fn neither_bind_is_placed_unless_both_are_the_code_named() {
        let _held = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        let other: &'static [u8] = Box::leak(pushes().iter().map(|b| b ^ 1).collect::<Vec<_>>().into_boxed_slice());
        for entries in [[other, pushes()], [pushes(), other]] {
            super::GLOBAL_TABLE_BINDS.iter().for_each(|b| b.store(0, Ordering::Release));
            let tables = stand_in_tables(refused_gfx, refused_compute, entries, [&[]; 2]);
            // SAFETY: as in `each_bind_is_placed_with_its_own_hook`.
            assert!(!unsafe { super::place_global_tables(&tables, 0) }, "{entries:x?}: refused");
            let entries = (entry_of(refused_gfx), entry_of(refused_compute));
            assert_eq!(entries, (pushes().to_vec(), pushes().to_vec()), "nothing written");
            assert!(super::GLOBAL_TABLE_BINDS.iter().all(|b| b.load(Ordering::Acquire) == 0), "no detour begun");
        }
        assert_eq!(refused_gfx(5, 0), 5 ^ 0xA1);
    }

    /// Both or neither: when the second detour fails after the first was placed, the first is undone (its bytes
    /// given back), and the graphics bind runs as it was, with no turn.
    #[test]
    fn a_bind_placed_before_the_other_failed_is_undone() {
        let _held = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        // A displacement past the compute entry's bytes: its detour is refused, after the graphics one is placed.
        let tables = stand_in_tables(undone_gfx, undone_compute, [pushes(); 2], [&[], &[100]]);
        // SAFETY: as in `each_bind_is_placed_with_its_own_hook`.
        assert!(!unsafe { super::place_global_tables(&tables, 0) }, "not placed");
        let entries = (entry_of(undone_gfx), entry_of(undone_compute));
        assert_eq!(entries, (pushes().to_vec(), pushes().to_vec()), "the bytes as they were");
        let turn = super::GLOBAL_TABLE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(undone_gfx(7, 1)).expect("the test waits"));
        assert_eq!(wait.recv_timeout(EXPECTED), Ok(7 ^ 1 ^ 0xA2), "no turn: the function as it was");
        drop(turn);
    }

    /// With `LEONIDA_EVENT_MEMORY` off nothing is looked at or placed, even in an image whose entries are the code the
    /// build's table names; with it on, both are placed there. Each in a child process (the switch is read once per
    /// process), in memory of the test's with the two entries at the build's offsets.
    #[test]
    fn the_binds_are_placed_with_the_event_memory_only() {
        const NAME: &str = "event_detours::tests::the_binds_are_placed_with_the_event_memory_only";
        const CHILD: &str = "EVENT_DETOURS_TEST_CHILD";
        let t = crate::event_tables::global_tables(BUILD).expect("the build's");
        if let Ok(expected) = std::env::var(CHILD) {
            let image: &'static mut [u8] = vec![0xCCu8; t.binds[0].rva.max(t.binds[1].rva) + 64].leak();
            for f in &t.binds {
                image[f.rva..f.rva + f.entry.len()].copy_from_slice(f.entry);
            }
            let base = image.as_ptr() as usize;
            super::global_tables(BUILD, base);
            let at = |f: &crate::event_tables::Function| {
                // SAFETY: the image above, the entry's bytes inside it.
                unsafe { std::slice::from_raw_parts((base + f.rva) as *const u8, f.entry.len()) }.to_vec()
            };
            let placed = t.binds.iter().map(|f| at(f) != f.entry).collect::<Vec<_>>();
            assert_eq!(placed, [expected == "on"; 2], "placed, the event memory {expected}");
            return;
        }
        for (memory, expected) in [(None, "off"), (Some("1"), "on")] {
            let mut child = std::process::Command::new(std::env::current_exe().expect("the test binary"));
            child.args(["--exact", NAME, "--nocapture"]).env(CHILD, expected);
            match memory {
                Some(v) => child.env(leonida_loader::heap_events::EVENT_MEMORY_ENV, v),
                None => child.env_remove(leonida_loader::heap_events::EVENT_MEMORY_ENV),
            };
            let out = child.output().expect("the child ran");
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success() && stdout.contains("1 passed"), "event memory {expected}: {stdout}{stderr}");
        }
    }

    /// The build's table names the two binds and the bytes per block; another build has none. The binds are placed
    /// only if both are the code the table names (none is placed otherwise).
    #[test]
    fn the_global_tables_are_the_builds_and_placed_whole() {
        let t = crate::event_tables::global_tables(BUILD).expect("the build's");
        assert!(t.binds.iter().all(|f| f.entry.len() >= 5));
        assert!(t.blocks > 0);
        assert!(crate::event_tables::global_tables("00").is_none());
        // An image of the test's with the two entries at their offsets: both as named, then one not.
        let entry = t.binds[0].entry;
        let image = vec![0xCCu8; 0x40];
        let named = [
            crate::event_tables::Function { rva: 0x10, entry, rip_relative: &[] },
            crate::event_tables::Function { rva: 0x20, entry, rip_relative: &[] },
        ];
        let mut image = image;
        image[0x10..0x10 + entry.len()].copy_from_slice(entry);
        assert_eq!(super::not_named(image.as_ptr() as usize, &named), Some(1), "the second is not the code named");
        image[0x20..0x20 + entry.len()].copy_from_slice(entry);
        assert_eq!(super::not_named(image.as_ptr() as usize, &named), None);
    }

    /// The build's table names the fills and the persistent tables; another build has none.
    #[test]
    fn the_builds_table_is_found_by_its_hash() {
        let t = crate::event_tables::descriptor_tables("B99F876B74D4A77F03AF5F878223B27BD647B5C35A79D5DECD9F716504239E93")
            .expect("the build's");
        assert!(t.fills.iter().all(|f| f.entry.len() >= 5));
        assert_eq!((t.layout_at, t.table_at), (8, 0x10));
        assert!(crate::event_tables::descriptor_tables("00").is_none());
    }
}
