//! Detours of the title placed by the application for `LEONIDA_EVENT_MEMORY`, after the image is loaded and before the
//! title runs: the write-combined heap's allocator entries for the GPU layer's books of that heap
//! (`leonida_gpu::wcdemand`, [`capacities`]) and, in diagnostics builds, mip streaming's decisions for the counts that
//! follow each mip slot (`leonida_gpu::texevents::mips`, [`mip_counts`]). The loader's own detours of the same entries
//! (`leonida_loader::wcdemand`, `leonida_loader::mip_counts`) are not placed under the switch: one detour per entry.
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

/// The title's write-combined heap committed as the title allocates from it (`leonida_gpu::wcdemand`), in the image at
/// `base`, if it is a build we have the allocator for: both entries hooked, or the heap stays the title's own commit.
/// The heap's allocator is named for the memory line (`leonida_gpu::title_wc_heap`). Nothing without
/// `LEONIDA_EVENT_MEMORY`. Call before the title runs.
pub fn capacities(blake3_hex: &str, base: usize) {
    if !leonida_loader::heap_events::asked() {
        return;
    }
    let Some(c) = crate::event_tables::capacities(blake3_hex) else {
        tracing::warn!("hook: none for this build (capacities): the write-combined heap is the title's own commit");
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
