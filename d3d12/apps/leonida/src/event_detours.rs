//! Detours of the title placed by the application for `LEONIDA_EVENT_MEMORY`, after the image is loaded and before the
//! title runs: the write-combined heap's allocator entries for the GPU layer's books of that heap
//! (`leonida_gpu::wcdemand`, [`capacities`], with the heap's size and the alias pool's size and page table) and, in
//! diagnostics builds, mip streaming's decisions for the counts that follow each mip slot
//! (`leonida_gpu::texevents::mips`, [`mip_counts`]). The loader's own detours of the same entries
//! (`leonida_loader::wcdemand`, `leonida_loader::mip_counts`) and its enlarging of the pool (`leonida_loader::alias_pool`)
//! are not placed under the switch: one detour per entry, one owner of the pool.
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
