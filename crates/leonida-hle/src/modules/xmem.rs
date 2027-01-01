//! `xmem.dll`: console memory, served from host memory. The GPU side works
//! from CPU addresses (unified memory), so memory types and bandwidth
//! classes change nothing here; what constrains addresses (alignment,
//! 2 MiB pages, address-bit limits) is honoured.
#![allow(non_snake_case)]
// Title code calls these through its import table, passing pointers the real
// API would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::alloc::{Layout, alloc, dealloc};
use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_COMMITMENT_LIMIT, GetLastError, HANDLE, INVALID_HANDLE_VALUE, SetLastError,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MEM_ADDRESS_REQUIREMENTS, MEM_COMMIT, MEM_EXTENDED_PARAMETER,
    MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER, MEM_RESERVE,
    MEM_RESERVE_PLACEHOLDER, MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile3,
    MemExtendedParameterAddressRequirements, PAGE_NOACCESS, PAGE_READWRITE, SEC_COMMIT,
    SEC_RESERVE, UnmapViewOfFile2, VirtualAlloc, VirtualAlloc2, VirtualFree, VirtualQueryEx,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetPerformanceInfo, K32GetProcessMemoryInfo, PERFORMANCE_INFORMATION,
    PROCESS_MEMORY_COUNTERS,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::core::BOOL;

use crate::{HleModule, hle_export};

mod lowmap;

const MIB: usize = 1 << 20;

/// Standard memory the title has handed to the system.
static TRANSFERRED: AtomicUsize = AtomicUsize::new(0);

// The title's own memory, for `XMemGetWorkingSetStatistics`: what it got
// from this module, counted apart from the rest of the process (the
// layer's own memory and the card's copies of title memory).
// shortcut: memory the title gets from the host directly (its imports of
// `VirtualAlloc` and the heap functions) is not in it.

/// A reservation of the title's: its size, and a number of its own
/// ([`NEXT_RESERVATION`]), so the one at a base can be told from one made
/// there later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reservation {
    size: usize,
    id: u64,
}

/// Reservations made by `XMemVirtualAlloc` (not placeholders), by base.
/// Their committed private pages are the title's. Recorded only while the
/// title is told its own memory ([`tracking`]).
static RESERVATIONS: Mutex<BTreeMap<usize, Reservation>> = Mutex::new(BTreeMap::new());
static NEXT_RESERVATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn reservations() -> MutexGuard<'static, BTreeMap<usize, Reservation>> {
    RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Records a reservation of the title's at `base`.
fn record_reservation(base: usize, size: usize) {
    let id = NEXT_RESERVATION.fetch_add(1, Ordering::Relaxed);
    reservations().insert(base, Reservation { size, id });
}

/// Whether reservations are recorded and their releases watched: only when
/// the title is told its own memory (`LEONIDA_TITLE_MEMORY=title`), so the
/// default path takes no lock and no hook. Always in this crate's tests.
fn tracking() -> bool {
    cfg!(test) || report_title_memory()
}

/// Whether an `XMemVirtualAlloc` of `kind` (as made on the host) makes a
/// reservation to record: a new one, not a placeholder (a commit inside a
/// reservation is in it).
fn records(kind: u32) -> bool {
    kind & MEM_RESERVE != 0 && kind & MEM_RESERVE_PLACEHOLDER == 0
}
/// Bytes of `XMemAllocDefault` blocks not freed yet (outside 32-bit
/// memory, which is a reservation above).
static HEAP_BYTES: AtomicUsize = AtomicUsize::new(0);
/// Bytes of physical pages allocated and not freed yet.
static PHYSICAL_BYTES: AtomicUsize = AtomicUsize::new(0);

/// `current + by`, stopping at `usize::MAX`. Byte counters below are told
/// to the title and budget its streaming: wrapping would read as a huge
/// use (and panic on the plain `+` in debug), so a corrupt balance, from
/// a double free or a bad header, clamps instead.
fn saturating_add_bytes(current: usize, by: usize) -> usize {
    current.saturating_add(by)
}

/// `current - by`, stopping at 0.
fn saturating_sub_bytes(current: usize, by: usize) -> usize {
    current.saturating_sub(by)
}

/// Adds to a byte counter without wrapping.
fn counter_add(counter: &AtomicUsize, by: usize) {
    counter
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
            Some(saturating_add_bytes(v, by))
        })
        .ok();
}

/// Subtracts from a byte counter without wrapping.
fn counter_sub(counter: &AtomicUsize, by: usize) {
    counter
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
            Some(saturating_sub_bytes(v, by))
        })
        .ok();
}

/// The title's own memory: committed private bytes, heap blocks and
/// physical pages, summed without wrapping.
fn title_used_total(private: usize, heap: usize, physical: usize) -> usize {
    saturating_add_bytes(saturating_add_bytes(private, heap), physical)
}

/// The title's limit: its memory budgets minus what it transferred to
/// the system, without the sum wrapping or the subtraction underflowing
/// (the transferred figure can outlive a smaller `standard`).
fn title_limit_bytes(gpu_optimal: usize, standard: usize, transferred: usize) -> usize {
    saturating_sub_bytes(saturating_add_bytes(gpu_optimal, standard), transferred)
}

/// The committed private bytes of `reservations`; a reservation found
/// released is forgotten and counts nothing.
///
/// A live reservation is one allocation: every region in its span is
/// reserved or committed and has its base as `AllocationBase`. So a region
/// anywhere in the span that is free or belongs to another allocation means
/// it was released (and the span perhaps reused, in part, by memory that
/// is not the title's), checked on every region, not only the first.
///
/// `None` when a query failed partway (the host answered nothing, or a region
/// of no size): a partial total would under-count, so none is given; the
/// reservation is kept, to be walked again.
fn committed_private(reservations: &mut BTreeMap<usize, usize>) -> Option<usize> {
    committed_private_with(reservations, |at| {
        use windows_sys::Win32::System::Memory::VirtualQuery;
        let mut info = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: queries our own address space into `info`.
        let known = unsafe { VirtualQuery(at as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
        known.then_some(info)
    })
}

/// [`committed_private`] with the region at an address told by `query`.
fn committed_private_with(
    reservations: &mut BTreeMap<usize, usize>,
    mut query: impl FnMut(usize) -> Option<MEMORY_BASIC_INFORMATION>,
) -> Option<usize> {
    use windows_sys::Win32::System::Memory::{MEM_FREE, MEM_PRIVATE};
    let mut total = 0;
    let mut complete = true;
    reservations.retain(|&base, &mut size| {
        let end = base.saturating_add(size);
        let mut at = base;
        let mut committed = 0;
        while at < end {
            let Some(info) = query(at).filter(|info| info.RegionSize != 0) else {
                complete = false;
                break;
            };
            if info.State == MEM_FREE || info.AllocationBase as usize != base {
                return false;
            }
            let next = (info.BaseAddress as usize).saturating_add(info.RegionSize).min(end);
            if info.State == MEM_COMMIT && info.Type == MEM_PRIVATE {
                committed = saturating_add_bytes(committed, next.saturating_sub(at));
            }
            at = next;
        }
        total = saturating_add_bytes(total, committed);
        true
    });
    complete.then_some(total)
}

/// Releases the reservation at `base` with `free`, and if it succeeded
/// forgets it: from then on its addresses are not the title's, even if a
/// later allocation of the same base and size takes them, which the walk
/// could not tell apart. Only the entry read before the release is
/// forgotten: another thread can be given the same base between the
/// release and the forgetting, and its new reservation stays.
fn release_reservation(base: usize, free: impl FnOnce() -> bool) -> bool {
    let before = reservations().get(&base).copied();
    let freed = free();
    if freed && let Some(entry) = before {
        let mut map = reservations();
        if map.get(&base) == Some(&entry) {
            map.remove(&base);
        }
    }
    freed
}

/// The title's `VirtualFree` (kernel32 and the memory API set, listed only
/// while [`tracking`]): the host's, and a released reservation of the
/// title's is forgotten ([`release_reservation`]).
extern "system" fn title_virtual_free(address: *mut c_void, size: usize, kind: u32) -> BOOL {
    // SAFETY: the title's own arguments, to the host function of the same name.
    let free = || unsafe { VirtualFree(address, size, kind) };
    if kind & MEM_RELEASE == 0 {
        return free();
    }
    let mut freed = 0;
    release_reservation(address as usize, || {
        freed = free();
        freed != 0
    });
    freed
}

/// Forgets the reservations of `recorded` (a copy) that the walk dropped
/// from `walked`, each only if it is still the one copied: one recorded
/// since at the same base has another number and stays.
fn forget_walked_out(recorded: &[(usize, Reservation)], walked: &BTreeMap<usize, usize>) {
    let mut live = reservations();
    for (base, entry) in recorded {
        if !walked.contains_key(base) && live.get(base) == Some(entry) {
            live.remove(base);
        }
    }
}

/// The title's own memory in use: what it committed of its `XMemVirtualAlloc`
/// reservations, its `XMemAllocDefault` blocks and its physical pages. Walked
/// again at most every 250 ms (the title asks often). When a walk is not
/// complete ([`committed_private`]) the last complete figure stands, and is
/// walked for again at the next asking; `None` before there is one.
fn title_used() -> Option<usize> {
    use std::time::{Duration, Instant};
    static LAST: Mutex<Option<(Instant, usize)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, used)) = *last
        && at.elapsed() < Duration::from_millis(250)
    {
        return Some(used);
    }
    // A copy is walked, so recording a reservation (`XMemVirtualAlloc`)
    // never waits for the walk; the lock is taken again only to forget the
    // reservations found released.
    let recorded: Vec<(usize, Reservation)> = reservations().iter().map(|(&base, &entry)| (base, entry)).collect();
    let mut walked: BTreeMap<usize, usize> = recorded.iter().map(|&(base, entry)| (base, entry.size)).collect();
    let private = committed_private(&mut walked);
    // Those found released are released, complete walk or not.
    if walked.len() < recorded.len() {
        forget_walked_out(&recorded, &walked);
    }
    let Some(private) = private else {
        return last.map(|(_, used)| used);
    };
    // `PHYSICAL_BYTES` counts every physical page the title holds, those of
    // its alias pool too, which commit no memory of the process: so this
    // can exceed the process' own committed figure.
    let used = title_used_total(
        private,
        HEAP_BYTES.load(Ordering::Relaxed),
        PHYSICAL_BYTES.load(Ordering::Relaxed),
    );
    *last = Some((Instant::now(), used));
    Some(used)
}

/// `LEONIDA_TITLE_MEMORY=title`: tell the title its own memory as what it uses
/// ([`title_used`]). Otherwise (`process`, the default) all the process has
/// committed, as before.
pub(crate) fn report_title_memory() -> bool {
    static TITLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TITLE.get_or_init(|| {
        let value = std::env::var("LEONIDA_TITLE_MEMORY").ok();
        let title = title_mode(value.as_deref()).unwrap_or_else(|| {
            tracing::warn!(value = ?value, "LEONIDA_TITLE_MEMORY is neither `title` nor `process`: taken as `process`");
            false
        });
        tracing::info!(title, "title memory: what the title is told it uses (LEONIDA_TITLE_MEMORY=title|process)");
        title
    })
}

/// What a value of `LEONIDA_TITLE_MEMORY` asks: `Some(true)` for `title`,
/// `Some(false)` for `process` or none, `None` for anything else.
fn title_mode(value: Option<&str>) -> Option<bool> {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        None | Some("" | "process") => Some(false),
        Some("title") => Some(true),
        Some(_) => None,
    }
}

/// What the title is told it uses: its own memory (`own`) when it is told
/// that and there is a figure, otherwise what the process has committed.
fn told(own: Option<usize>, process: usize, title: bool) -> usize {
    own.filter(|_| title).unwrap_or(process)
}

// Console additions to the host's flags.
/// 2 MiB pages; the host reads this bit as large pages, which need a
/// privilege.
const PAGES_2M: u32 = 0x2000_0000;
/// With `PAGES_2M`: 64 KiB pages; the host reads it as AWE memory.
const PAGES_64K_BIT: u32 = 0x40_0000;
const PAGES_64K: u32 = PAGES_2M | PAGES_64K_BIT;
/// The host's protection constants and `PAGE_GUARD`. Above them the console
/// adds GPU access bits (0x800-0x40000). Write-combining and uncached are
/// dropped too: our GPU side reads this memory through the CPU.
const HOST_PROTECTION: u32 = 0x1ff;
/// XMem flags of memory both processors reach: all of ours.
const GRAPHICS: u64 = 3;
/// XMem flag bit of 32-bit graphics memory.
const ADDRESS_32BIT: u64 = 4;
/// The host's write watching (not in windows-sys' memory module).
const MEM_WRITE_WATCH: u32 = 0x20_0000;
/// With `MEM_RELEASE`: joins placeholders that lie side by side (not in
/// windows-sys' memory module).
const MEM_COALESCE_PLACEHOLDERS: u32 = 0x1;

/// The addresses XMem `flags` allow, first and last: the low 4 GiB for
/// 32-bit memory; else from 4 GiB (kept for 32-bit requests, which the
/// title's big pools would otherwise crowd out) up to 46 down to 40 bits
/// from the field at bit 12, or 40 bits without one: the console keeps
/// title memory there, and its ray-tracing structures must be (
/// the title's BVH builder refuses one above; the title asks for its GPU heap
/// with no field). Decision 0001.
fn address_range(flags: u64) -> (usize, usize) {
    let bits = match (flags & ADDRESS_32BIT, flags >> 12 & 7) {
        (0, 0) => 40,
        (0, field) => 47 - field,
        _ => return (0, u32::MAX as usize),
    };
    (1 << 32, (1 << bits) - 1)
}

/// The title's 32-bit graphics heap (`XMemVirtualAlloc` of this size).
const TITLE_LOW_HEAP: usize = 185 * MIB;

/// What the cushion tries to take, in MiB, the biggest first.
const CUSHION_MB: [usize; 4] = [512, 384, 256, 192];
// The heap may ask for 2 MiB alignment, and the cushion starts anywhere on a
// 64 KiB boundary: even the smallest must hold the heap after that.
const _: () = assert!(CUSHION_MB[CUSHION_MB.len() - 1] * MIB >= TITLE_LOW_HEAP + 2 * MIB);

/// Keep a contiguous range available for the title's 185 MiB graphics heap
/// during device creation. Mods, the title's image and driver cache mappings
/// can otherwise fragment the low 4 GiB even on a machine with ample RAM.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
static LOW4G_CUSHION: Mutex<Option<usize>> = Mutex::new(None);

/// Whether the log already says what takes the low addresses.
static LOW4G_REPORTED: AtomicBool = AtomicBool::new(false);

/// How [`reserve_low4g_cushion`] went. Logged apart from it: its first call
/// comes before there is a log.
#[must_use]
pub struct CushionResult(Cushion);

enum Cushion {
    /// An earlier call's is still there.
    Held,
    Reserved(usize),
    Failed(lowmap::LowMap),
}

impl CushionResult {
    /// `when`: "at the start" or "before device creation".
    pub fn log(&self, when: &str) {
        match &self.0 {
            Cushion::Held => {}
            Cushion::Reserved(mb) => {
                LOW4G_REPORTED.store(false, Ordering::Relaxed);
                tracing::info!(
                    mb,
                    "xmem: reserved low address space for 32-bit title allocations {when}"
                );
            }
            Cushion::Failed(map) => {
                LOW4G_REPORTED.store(true, Ordering::Relaxed);
                tracing::warn!("xmem: could not reserve low address space {when}");
                map.log();
            }
        }
    }
}

/// A private reservation only. It has no commit charge or GPU bookkeeping.
/// Called first of all when the title is to run, and once more before the
/// device is made, which does nothing while the first one's is there.
pub fn reserve_low4g_cushion() -> CushionResult {
    CushionResult(reserve_cushion(&LOW4G_CUSHION, |mb| {
        host_alloc(
            std::ptr::null_mut(),
            mb * MIB,
            MEM_RESERVE,
            PAGE_NOACCESS,
            ADDRESS_32BIT,
            0,
        )
    }))
}

fn reserve_cushion(
    cushion: &Mutex<Option<usize>>,
    mut allocate: impl FnMut(usize) -> Result<*mut c_void, u32>,
) -> Cushion {
    let mut held = cushion.lock().unwrap_or_else(|e| e.into_inner());
    if held.is_some() {
        return Cushion::Held;
    }
    for mb in CUSHION_MB {
        if let Ok(at) = allocate(mb) {
            *held = Some(at as usize);
            return Cushion::Reserved(mb);
        }
    }
    Cushion::Failed(lowmap::LowMap::take())
}

fn host_alloc(
    base: *mut c_void,
    size: usize,
    kind: u32,
    protect: u32,
    flags: u64,
    alignment: usize,
) -> Result<*mut c_void, u32> {
    let (lowest, highest) = address_range(flags);
    let mut requirements = MEM_ADDRESS_REQUIREMENTS {
        LowestStartingAddress: lowest as *mut c_void,
        HighestEndingAddress: highest as *mut c_void,
        Alignment: alignment,
    };
    let mut parameter = MEM_EXTENDED_PARAMETER::default();
    parameter.Anonymous1._bitfield = MemExtendedParameterAddressRequirements as u64;
    parameter.Anonymous2.Pointer = (&raw mut requirements).cast();
    let constrained = base.is_null();
    // SAFETY: the address requirements live through the call and are only
    // passed when the host chooses the address.
    let at = unsafe {
        VirtualAlloc2(
            GetCurrentProcess(),
            base,
            size,
            kind,
            protect,
            if constrained {
                &mut parameter
            } else {
                std::ptr::null_mut()
            },
            constrained.into(),
        )
    };
    if at.is_null() {
        // SAFETY: read this thread's error before any logging or cleanup.
        Err(unsafe { GetLastError() })
    } else {
        Ok(at)
    }
}

fn allocate_with_cushion(
    cushion: &Mutex<Option<usize>>,
    base: *mut c_void,
    flags: u64,
    mut allocate: impl FnMut() -> Result<*mut c_void, u32>,
) -> Result<*mut c_void, u32> {
    if !base.is_null() || flags & ADDRESS_32BIT == 0 {
        return allocate();
    }
    // Serialize low-address requests through the retry so another title
    // allocation cannot take the freed span before this request uses it.
    let mut held = cushion.lock().unwrap_or_else(|e| e.into_inner());
    let first = allocate();
    // Whatever the error: the title does not start without this range, and
    // full low addresses need not be answered with "not enough memory".
    let (Err(first_error), Some(at)) = (first, *held) else {
        return first;
    };
    // SAFETY: only the base of our own private reservation is stored here.
    if unsafe { VirtualFree(at as *mut c_void, 0, MEM_RELEASE) } == 0 {
        // SAFETY: VirtualFree just failed on this thread.
        let error = unsafe { GetLastError() };
        tracing::warn!(first_error, error, "xmem: could not release low address space");
        return first;
    }
    *held = None;
    let result = allocate();
    drop(held);
    tracing::info!(
        first_error,
        recovered = result.is_ok(),
        "xmem: released low address space and retried 32-bit allocation"
    );
    result
}

pub extern "system" fn XMemVirtualAlloc(
    base: *mut c_void,
    size: usize,
    kind: u32,
    flags: u64,
    protect: u32,
) -> *mut c_void {
    let (asked_kind, asked_protect) = (kind, protect);
    let alignment = if kind & (PAGES_2M | PAGES_64K_BIT) == PAGES_2M {
        2 * MIB
    } else {
        0
    };
    let mut protect = match protect & HOST_PROTECTION {
        0 => PAGE_NOACCESS,
        p => p,
    };
    // A reservation of 64 KiB pages takes physical pages later
    // (`XMemMapPhysicalPages`); on the host only a placeholder can.
    // shortcut: committing part of such a reservation later would fail
    // (the title's 23 calls never do); replace that part of the
    // placeholder then.
    let placeholder = kind & PAGES_64K == PAGES_64K && kind & MEM_COMMIT == 0;
    if placeholder {
        if kind & MEM_REPLACE_PLACEHOLDER != 0 {
            // Part of a placeholder the title split: it stays one.
            leonida_gpu::regions::reserved(base as usize, size, asked_kind, flags, asked_protect, true);
            return base;
        }
        protect = PAGE_NOACCESS;
    }
    let mut kind = kind & !(PAGES_2M | PAGES_64K_BIT);
    // The write-combined heap is committed as the title allocates from it
    // (`leonida_gpu::wcdemand`), where its allocator's entries are hooked.
    let on_demand = base.is_null() && leonida_gpu::wcdemand::on_demand(asked_kind, flags, asked_protect);
    if on_demand {
        kind &= !MEM_COMMIT;
    }
    if placeholder {
        kind |= MEM_RESERVE | MEM_RESERVE_PLACEHOLDER;
    }
    // Address requirements apply to reservations at an address of our choice.
    let constrained = base.is_null();
    if constrained {
        kind |= MEM_RESERVE;
        // The GPU side copies only the pages the title wrote since its last
        // copy (`leonida_gpu`, decision 0007); placeholders cannot be
        // watched (their physical-page views are copied whole).
        if kind & MEM_RESERVE_PLACEHOLDER == 0 {
            kind |= MEM_WRITE_WATCH;
        }
    }
    let at = match allocate_with_cushion(&LOW4G_CUSHION, base, flags, || {
        host_alloc(base, size, kind, protect, flags, alignment)
    }) {
        Ok(at) => at,
        Err(error) => {
            tracing::warn!(
                size,
                kind = format_args!("{kind:#x}"),
                flags = format_args!("{flags:#x}"),
                constrained,
                error,
                "XMemVirtualAlloc: failed"
            );
            if constrained
                && flags & ADDRESS_32BIT != 0
                && !LOW4G_REPORTED.swap(true, Ordering::Relaxed)
            {
                lowmap::LowMap::take().log();
            }
            // SAFETY: restore the allocation error for the title after logging.
            unsafe { SetLastError(error) };
            return std::ptr::null_mut();
        }
    };
    if constrained && flags & ADDRESS_32BIT != 0 && kind & MEM_RESERVE_PLACEHOLDER != 0 {
        tracing::info!(size, "XMemVirtualAlloc: reserved 32-bit title placeholder");
    } else if constrained {
        tracing::debug!(
            size,
            kind = format_args!("{kind:#x}"),
            flags = format_args!("{flags:#x}"),
            at = format_args!("{at:p}"),
            "XMemVirtualAlloc: placed by the host"
        );
    }
    leonida_gpu::regions::reserved(at as usize, size, asked_kind, flags, asked_protect, !base.is_null());
    if tracking() && records(kind) {
        record_reservation(at as usize, size);
    }
    if on_demand {
        leonida_gpu::wcdemand::reserved(at as usize, size, protect);
    }
    // What physical pages are mapped into, for their places
    // (`Physical::wanted`).
    if kind & MEM_RESERVE_PLACEHOLDER != 0 {
        let mut physical = physical();
        physical.reservations.insert(at as usize, size);
        // The host just made one placeholder of exactly it: the first
        // mapping needs no split that fails, and a part split out leaves
        // both its sides known.
        if lean() && (at as usize).is_multiple_of(PAGE) && size.is_multiple_of(PAGE) {
            physical.placeholders.one(at as usize, size);
        }
    }
    at
}

/// `MEMORY_BASIC_INFORMATION` (the console's first 0x30 bytes are the
/// same), then the XMem flags and tag.
#[repr(C)]
pub struct BasicInformation {
    host: MEMORY_BASIC_INFORMATION,
    flags: u64,
    tag_code: u32,
    tag: [u8; 4],
}

// shortcut: every committed page reports graphics memory and no tag, since
// all of it is GPU-reachable here (the title's BVH builder, the
// only caller, wants graphics memory); remember the flags of
// `XMemVirtualAlloc` regions if a title tells CPU-only memory apart.
pub extern "system" fn XMemVirtualQuery(
    process: HANDLE,
    address: *const c_void,
    out: *mut BasicInformation,
) -> BOOL {
    let size = size_of::<MEMORY_BASIC_INFORMATION>();
    // SAFETY: the title passes room for the whole structure; the host
    // fails on a null one.
    unsafe {
        if VirtualQueryEx(process, address, out.cast(), size) == 0 {
            return 0;
        }
        let info = &mut *out;
        info.flags = if info.host.State == MEM_COMMIT {
            GRAPHICS
        } else {
            0
        };
        info.tag_code = 0;
        info.tag = [0; 4];
    }
    1
}

// `XMemAlloc` attributes: alignment as log2 (5 bits at 24, 4 bytes and up
// from 2), then the memory type, then bit 33: a 32-bit address.
const ALIGNMENT_SHIFT: u64 = 24;
const ALLOC_32BIT: u64 = 1 << 33;
/// Our block header: the block's size and alignment, just below the
/// pointer handed out.
const HEADER: usize = 2 * size_of::<usize>();

fn layout(size: usize, attributes: u64) -> Option<Layout> {
    // An alignment of at least 16 leaves room for the header.
    let align = 1usize << (attributes >> ALIGNMENT_SHIFT & 0x1f).max(4);
    Layout::from_size_align(size.checked_add(align)?, align).ok()
}

/// The layout a header `[size, align]` at a free must describe, if one
/// [`layout`] could have written: an alignment it can produce (a power
/// of two, 16 up to 2^31), a size holding that alignment (the requested
/// size plus the alignment), and a layout the allocator accepts. A
/// header failing this is not ours: its size and alignment are not
/// trusted for the accounting or the deallocation.
fn header_layout(size: usize, align: usize) -> Option<Layout> {
    if !align.is_power_of_two() || !(16..=(1usize << 31)).contains(&align) || size < align {
        return None;
    }
    Layout::from_size_align(size, align).ok()
}

type AllocRoutine = extern "system" fn(usize, u64) -> *mut c_void;
type FreeRoutine = extern "system" fn(*mut c_void, u64);

/// The allocation and free routines the title's exe exports as
/// `__XMemAllocationHooks__` (the title does): `XMemAlloc` and
/// `XMemFree` call them, for the title's own calls and its middleware's;
/// the `…Default` exports do not.
fn hooks() -> [usize; 2] {
    static AT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let at = match AT.get() {
        Some(&at) => at,
        // Looked up once the title is mapped, which is before it runs.
        None => match crate::runtime::main_image() {
            Some(base) => *AT.get_or_init(|| {
                use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
                // SAFETY: a mapped image and a NUL-terminated name.
                let at = unsafe {
                    GetProcAddress(base as _, c"__XMemAllocationHooks__".as_ptr().cast())
                }
                .map_or(0, |f| f as usize);
                tracing::debug!(found = at != 0, "xmem allocation hooks: looked up");
                at
            }),
            None => 0,
        },
    };
    if at == 0 {
        return [0; 2];
    }
    // SAFETY: the export is two routine pointers.
    unsafe { (at as *const [usize; 2]).read() }
}

/// The title's general allocator, for middleware too: its hook if it has
/// one, else [`XMemAllocDefault`].
pub extern "system" fn XMemAlloc(size: usize, attributes: u64) -> *mut c_void {
    match hooks()[0] {
        0 => XMemAllocDefault(size, attributes),
        hook => {
            // SAFETY: the title's own routine of this type.
            let alloc: AllocRoutine = unsafe { std::mem::transmute(hook) };
            alloc(size, attributes)
        }
    }
}

/// See [`XMemAlloc`].
pub extern "system" fn XMemFree(address: *mut c_void, attributes: u64) {
    match hooks()[1] {
        0 => XMemFreeDefault(address, attributes),
        hook => {
            // SAFETY: the title's own routine of this type.
            let free: FreeRoutine = unsafe { std::mem::transmute(hook) };
            free(address, attributes)
        }
    }
}

/// The system allocator behind [`XMemAlloc`].
pub extern "system" fn XMemAllocDefault(size: usize, attributes: u64) -> *mut c_void {
    if attributes & ALLOC_32BIT != 0 {
        return XMemVirtualAlloc(
            std::ptr::null_mut(),
            size,
            MEM_RESERVE | MEM_COMMIT,
            GRAPHICS | ADDRESS_32BIT,
            PAGE_READWRITE,
        );
    }
    let Some(layout) = layout(size, attributes) else {
        return std::ptr::null_mut();
    };
    // shortcut: the host heap's addresses lie above 2^40, unlike the
    // console's; nothing seen builds ray-tracing structures in this memory
    // (the title uses its GPU heap). Sub-allocate from a
    // reservation below 2^40 if one does.
    // SAFETY: the layout has a non-zero size.
    let block = unsafe { alloc(layout) };
    if block.is_null() {
        return block.cast();
    }
    counter_add(&HEAP_BYTES, layout.size());
    // SAFETY: the block holds the alignment (at least the header) and then
    // `size` bytes.
    unsafe {
        let user = block.add(layout.align());
        user.sub(HEADER)
            .cast::<[usize; 2]>()
            .write([layout.size(), layout.align()]);
        user.cast()
    }
}

/// Frees what [`XMemAllocDefault`] returned, given the same attributes.
pub extern "system" fn XMemFreeDefault(address: *mut c_void, attributes: u64) {
    if address.is_null() {
        return;
    }
    // SAFETY: the address came from `XMemAlloc` with these attributes: a
    // whole reservation, or a header-prefixed block.
    unsafe {
        if attributes & ALLOC_32BIT != 0 {
            let free = || VirtualFree(address, 0, MEM_RELEASE) != 0;
            if tracking() {
                release_reservation(address as usize, free);
            } else {
                free();
            }
            return;
        }
        let user = address.cast::<u8>();
        let [size, align] = user.sub(HEADER).cast::<[usize; 2]>().read();
        // A header no allocation of ours wrote (a mismatched or foreign
        // free) describes no layout to account or deallocate with. As
        // with a null address above and a physical page not held, such a
        // free counts nothing and frees nothing: the block leaks rather
        // than a deallocation with an invented layout.
        let Some(layout) = header_layout(size, align) else {
            tracing::warn!(
                address = format_args!("{address:p}"),
                size,
                align,
                "XMemFreeDefault: block header is not one an allocation wrote, not freed"
            );
            return;
        };
        counter_sub(&HEAP_BYTES, size);
        dealloc(user.sub(align), layout);
    }
}

/// A retail console has no tools memory.
pub extern "system" fn XMemIsToolsMemAvailable() -> BOOL {
    0
}

// Physical pages: on the console, 64 KiB frames a title maps into its own
// reservations, at more than one address if it likes. Here each allocation
// is a pagefile-backed section, its pages are 64 KiB slices of it, and a
// mapping is a view of consecutive slices in place of a host placeholder.

const PAGE: usize = 64 << 10;

/// A section, and which of its pages are committed (a bit each, in order;
/// `commit`; all of them from the start in a section committed whole): once
/// committed through any view, a page is committed for all.
/// Then its bytes, which of its places hold a page, and whether it is the
/// alias pool's ([`alias_pool_pages`]): a view of such a section is not
/// committed when it is mapped.
struct Section(HANDLE, Box<[std::sync::atomic::AtomicU64]>, usize, Mutex<Places>, bool);

/// The count of pages the title asks for its alias pool, 0 when not known
/// ([`alias_pool_pages`]).
static ALIAS_POOL_PAGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Pages of the alias pool committed for an access of title memory there.
static ALIAS_POOL_TOUCHED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The title's alias pool is the allocation of `count` physical pages (the
/// count the build's hooks gave the title in place of the console's). The
/// pool's targets and buffers live on the card only and neither the title
/// nor the layer reads or writes their bytes in title memory
/// (`leonida_gpu::regions`), so its pages are a reserved section whose
/// views stay uncommitted: addresses for the title to place resources at,
/// and no memory. An access there all the same commits its page, with a
/// warning that counts them. Call before the title runs.
pub fn alias_pool_pages(count: usize) {
    ALIAS_POOL_PAGES.store(count, std::sync::atomic::Ordering::Relaxed);
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn touched(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != EXCEPTION_ACCESS_VIOLATION as NTSTATUS || r.NumberParameters < 2 || r.ExceptionInformation[0] > 1 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        // A read of the online engine's down a pointer that may be dead: it is answered « nothing there », and takes no page.
        if r.ExceptionInformation[0] == 0 && leonida_core::watched::answers_for_itself(r.ExceptionAddress as usize) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let at = r.ExceptionInformation[1];
        // Whether the page is the pool's is read from the host's own record
        // of it, with no lock: the mapping table is held across a whole
        // change of mapping, a wait for readers included, and a fault passed
        // on while it is held is one no later handler serves: the process
        // dies. A reserved page of a mapped view, outside a change of
        // mapping, is a page of the pool:
        // - only this module of the layer makes sections
        //   (`XMemAllocatePhysicalPages`), so a mapped view of ours is a
        //   view of physical pages (a reserved page of a mapped view made
        //   by another library in the process is committed as well, and
        //   warned of below as the pool's: the address it names tells);
        // - a section committed whole has no reserved page;
        // - a section made reserved because it could not be committed whole
        //   has every page of a view committed (`commit`) before the change
        //   that maps it ends, or the view is taken away again;
        // - during a change, a fault inside it is waited out by
        //   `leonida_gpu::title_memory_remapping`'s handler, which is registered
        //   after this one (at the first change; this one before the title
        //   runs) and so is called first.
        // The state test also keeps a committed page, whatever protection
        // another part of the layer set on it, from being committed again
        // read-write: its fault is not this handler's.
        use windows_sys::Win32::System::Memory::{MEM_MAPPED, VirtualQuery};
        let page = at & !0xFFF;
        // SAFETY: MEMORY_BASIC_INFORMATION is plain data.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: queries the process's own address space into `info`.
        let known = unsafe { VirtualQuery(page as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
        if !known || info.Type != MEM_MAPPED || info.State != MEM_RESERVE {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        // SAFETY: a reserved page of a view of the pool's reserved section.
        // The pool's pages are never marked in `Section`'s committed bits
        // (`commit` returns at once for the pool), so none is left unset here
        // for a later `commit` to trust.
        if unsafe { VirtualAlloc(page as *const c_void, 0x1000, MEM_COMMIT, PAGE_READWRITE) }.is_null() {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let n = ALIAS_POOL_TOUCHED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if n <= 8 || n.is_power_of_two() {
            tracing::warn!(
                n,
                at = format_args!("{at:#x}"),
                code = format_args!("{:#x}", r.ExceptionAddress as usize),
                write = r.ExceptionInformation[0] == 1,
                "alias pool: the title accessed its memory, the page committed"
            );
        }
        EXCEPTION_CONTINUE_EXECUTION
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: a handler that reads the record it is given and commits
    // memory of a view of ours.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(touched));
    });
}


/// Which places of a section (64 KiB each, in order) hold a page, a bit
/// each, and where the search for a free one starts.
#[derive(Default)]
struct Places {
    taken: Vec<u64>,
    next: usize,
}

impl Section {
    /// Takes a place for a page: `wanted` if it is in the section and
    /// free, else the first free one. There is one for every page of the
    /// allocation, and none is given back.
    fn take(&self, wanted: Option<usize>) -> usize {
        let n = self.2 / PAGE;
        let mut places = self.3.lock().unwrap_or_else(|e| e.into_inner());
        if places.taken.is_empty() {
            places.taken = vec![0; n.div_ceil(64)];
        }
        let free = |places: &Places, i: usize| places.taken[i / 64] >> (i % 64) & 1 == 0;
        let at = match wanted.filter(|&i| i < n && free(&places, i)) {
            Some(i) => i,
            None => {
                while places.next < n && !free(&places, places.next) {
                    places.next += 1;
                }
                places.next.min(n.saturating_sub(1))
            }
        };
        places.taken[at / 64] |= 1 << (at % 64);
        at
    }
}

// SAFETY: a section handle may be used from any thread.
unsafe impl Send for Section {}
// SAFETY: as above.
unsafe impl Sync for Section {}

impl Drop for Section {
    fn drop(&mut self) {
        // SAFETY: our handle; views keep the section alive on their own.
        unsafe { CloseHandle(self.0) };
    }
}

/// Where a page lives, or what a view starts with: a section and a page
/// index in it.
#[derive(Clone)]
struct Slice {
    section: Arc<Section>,
    index: usize,
}

/// A page the title holds: its section, and its place in it once it has
/// one ([`Physical::place`]).
struct Page {
    section: Arc<Section>,
    place: Option<usize>,
}

#[derive(Default)]
struct Physical {
    next_page: usize,
    pages: HashMap<usize, Page>,
    /// The title's reservations that take physical pages, by base: their
    /// length ([`Physical::wanted`]).
    reservations: BTreeMap<usize, usize>,
    /// Mapped views by address: their length and what they show.
    views: BTreeMap<usize, (usize, Slice)>,
    /// The placeholders known to cover exactly a range (`map` needs no
    /// split there).
    placeholders: Placeholders,
}

/// Placeholders known to cover exactly `[start, start + len)`, by start:
/// what our own calls left behind. A view taken away with its placeholder
/// kept leaves one of exactly its range, and a split one of exactly the
/// range split out (and, if the placeholder split was known, one of exactly
/// each part left over on either side). The system never joins
/// placeholders on its own, and we never ask it to. A mapping, or anything
/// that makes a belief doubtful, forgets every placeholder it touches.
/// Belief is never trusted: a view mapped where a placeholder is believed
/// to be, and failing, is mapped again after the split the belief spared.
#[derive(Default)]
struct Placeholders(BTreeMap<usize, usize>);

impl Placeholders {
    /// Whether `[base, base + len)` is known to be exactly one placeholder.
    fn exact(&self, base: usize, len: usize) -> bool {
        self.0.get(&base) == Some(&len)
    }

    /// Whether a placeholder is known to start at `at`.
    fn starts(&self, at: usize) -> bool {
        self.0.contains_key(&at)
    }

    /// Whether a placeholder is known to end at `at`.
    fn ends(&self, at: usize) -> bool {
        self.0.range(..at).next_back().is_some_and(|(&start, &len)| start + len == at)
    }

    /// Forgets the placeholders known to meet `[base, base + len)`.
    fn forget(&mut self, base: usize, len: usize) {
        let end = base + len;
        if let Some((&at, &size)) = self.0.range(..base).next_back()
            && at + size > base
        {
            self.0.remove(&at);
        }
        let inside: Vec<usize> = self.0.range(base..end).map(|(&at, _)| at).collect();
        for at in inside {
            self.0.remove(&at);
        }
    }

    /// `[base, base + len)` is now exactly one placeholder: a view of it
    /// taken away with its placeholder kept.
    fn one(&mut self, base: usize, len: usize) {
        self.forget(base, len);
        self.0.insert(base, len);
    }

    /// `[base, base + len)` was split out of the placeholder holding it.
    fn split(&mut self, base: usize, len: usize) {
        let end = base + len;
        let holder = self
            .0
            .range(..=base)
            .next_back()
            .map(|(&at, &size)| (at, at + size))
            .filter(|&(_, past)| past >= end);
        self.one(base, len);
        if let Some((at, past)) = holder {
            if at < base {
                self.0.insert(at, base - at);
            }
            if past > end {
                self.0.insert(end, past - end);
            }
        }
    }
}

impl Physical {
    /// Gives `page` its place in its section, the first time it is mapped:
    /// `wanted` if that place is free, else the first free one. The title chooses which of an allocation's pages go
    /// where, and maps one allocation over a whole reservation in an order
    /// of its own (its graphics heap: the fourth region first); with the
    /// place taken from the address ([`Physical::wanted`]) the section
    /// follows the addresses, and memory that is consecutive for the
    /// title is consecutive in the section.
    fn place(&mut self, page: usize, wanted: Option<usize>) {
        if let Some(p) = self.pages.get_mut(&page) {
            p.place.get_or_insert_with(|| p.section.take(wanted));
        }
    }

    /// Where `page` lives, if it has a place yet: its section, lent, and its
    /// place there.
    fn placed(&self, page: usize) -> Option<(&Arc<Section>, usize)> {
        let p = self.pages.get(&page)?;
        Some((&p.section, p.place?))
    }

    /// The place that keeps a page mapped at `address` in the order of
    /// the addresses: its distance in pages from the start of the
    /// reservation it is mapped into.
    fn wanted(&self, address: usize) -> Option<usize> {
        let (&base, &len) = self.reservations.range(..=address).next_back()?;
        (address < base + len).then(|| (address - base) / PAGE)
    }
}

static PHYSICAL: LazyLock<Mutex<Physical>> = LazyLock::new(|| {
    Mutex::new(Physical {
        // Page numbers are opaque to titles; 0 stays unused.
        next_page: 0x10_0000,
        ..Default::default()
    })
});

fn physical() -> MutexGuard<'static, Physical> {
    PHYSICAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_XMEM_LEAN`: the table of physical pages is held for less, on by
/// default, read once: the pages of one view are found by one search of the
/// views and not one each ([`Shown`]), a new reservation is known to be one
/// placeholder, and the numbers of new pages are written into the title's
/// memory once the table is let go. Source: `docs/credits.md`.
fn lean() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_XMEM_LEAN");
        tracing::info!(on, "xmem: the table of physical pages held for less (LEONIDA_XMEM_LEAN)");
        on
    })
}

/// `LEONIDA_XMEM_RESERVE=1` (off by default, read once): the title's large allocations of physical pages are not
/// charged to Windows' commit limit at once: each page is as it is first mapped ([`commit`]), as in an allocation the
/// limit refused. For PCs whose physical memory and page files together are short; what it spares is not measured, and
/// a refusal can then come while the title plays, where whole sections are refused as it starts.
fn reserve_large() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_XMEM_RESERVE");
        if on {
            tracing::info!("physical pages: large allocations are charged page by page, as they are mapped (LEONIDA_XMEM_RESERVE)");
        }
        on
    })
}

/// Whether an allocation of `size` bytes is made reserved, with `on` ([`reserve_large`]): from 64 MiB on; what is
/// smaller is charged whole, as without.
fn reserved_from_the_start(size: usize, on: bool) -> bool {
    on && size >= 64 * MIB
}

/// Physical pages of [`reserve_large`]'s allocations: asked for, and charged so far.
static RESERVED_PAGES: AtomicUsize = AtomicUsize::new(0);
static CHARGED_PAGES: AtomicUsize = AtomicUsize::new(0);

/// Says how much of [`RESERVED_PAGES`] is charged, once `more` pages passed another 256 MiB.
fn say_charged(more: usize) {
    const STEP: usize = 256 * MIB / PAGE;
    let before = CHARGED_PAGES.fetch_add(more, Ordering::Relaxed);
    if before / STEP != (before + more) / STEP {
        let asked = RESERVED_PAGES.load(Ordering::Relaxed);
        tracing::info!(
            "physical pages: {} MiB charged of the {} MiB the title asked for in large allocations (LEONIDA_XMEM_RESERVE)",
            (before + more) * PAGE / MIB,
            asked * PAGE / MIB
        );
    }
}

/// `count` is in and out (pages wanted, pages given); all or nothing here.
pub extern "system" fn XMemAllocatePhysicalPages(
    flags: u64,
    count: *mut usize,
    pages: *mut usize,
) -> BOOL {
    if count.is_null() || pages.is_null() {
        return 0;
    }
    // SAFETY: checked non-null.
    let n = unsafe { *count };
    let Some(size) = n.checked_mul(PAGE).filter(|&s| s > 0) else {
        return 0;
    };
    // A pagefile-backed section of `size` bytes, committed whole. Under
    // Wine it is a sparse file, free until touched; on Windows it is
    // charged to the commit limit at once, and the title asks for 6.1 GiB
    // at a time, which a busy host may not have (errors 1450, 1455): then a
    // reserved section, its pages committed when first mapped or written
    // (`commit`). Under Wine reserved from the start, for another reason:
    // `late_commit`.
    let make = |kind| {
        // SAFETY: plain section creation.
        unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE | kind,
                (size as u64 >> 32) as u32,
                size as u32,
                std::ptr::null(),
            )
        }
    };
    let pool = n == ALIAS_POOL_PAGES.load(std::sync::atomic::Ordering::Relaxed);
    let reserved = pool || reserved_from_the_start(size, reserve_large()) || late_commit();
    let mut handle = if reserved { make(SEC_RESERVE) } else { make(SEC_COMMIT) };
    let whole = !reserved && !handle.is_null();
    if !whole && !reserved {
        let error = std::io::Error::last_os_error();
        tracing::warn!(
            n,
            %error,
            "physical pages: a section could not be committed whole, made reserved with its pages committed as they are mapped"
        );
        handle = make(SEC_RESERVE);
    }
    if handle.is_null() {
        let error = std::io::Error::last_os_error();
        tracing::warn!(n, %error, "XMemAllocatePhysicalPages: failed");
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
        return 0;
    }
    tracing::debug!(
        n,
        flags = format_args!("{flags:#x}"),
        "XMemAllocatePhysicalPages: allocated"
    );
    if reserved && !pool {
        RESERVED_PAGES.fetch_add(n, Ordering::Relaxed);
    }
    // Every page of a section committed whole is committed.
    let committed = (0..n.div_ceil(64)).map(|_| std::sync::atomic::AtomicU64::new(if whole { u64::MAX } else { 0 })).collect();
    let section = Arc::new(Section(handle, committed, size, Mutex::default(), pool));
    counter_add(&PHYSICAL_BYTES, size);
    let mut physical = physical();
    let first = physical.next_page;
    physical.next_page += n * FRAMES;
    // (Once: a table of 100,000 pages grows by moving all it holds.)
    physical.pages.reserve(n);
    for index in 0..n {
        physical.pages.insert(first + index * FRAMES, Page { section: section.clone(), place: None });
    }
    // The title's memory may fault in as it is written: nobody waits for it.
    let held = (!lean()).then_some(physical);
    for index in 0..n {
        // SAFETY: the title passes room for `n` page numbers.
        unsafe { pages.add(index).write(first + index * FRAMES) };
    }
    drop(held);
    1
}

/// Page numbers count 4 KiB frames, so a 64 KiB page's is a multiple of
/// 16: the title keeps them as 21-bit `number >> 4` and rebuilds
/// them with `<< 4` (128 GiB of pages at most).
const FRAMES: usize = PAGE >> 12;

/// Pages still mapped stay readable through their views until unmapped.
pub extern "system" fn XMemFreePhysicalPages(n: usize, pages: *const usize) -> BOOL {
    if pages.is_null() {
        return 0;
    }
    let mut physical = physical();
    for i in 0..n {
        // SAFETY: the title passes `n` page numbers.
        if physical.pages.remove(&unsafe { *pages.add(i) }).is_some() {
            counter_sub(&PHYSICAL_BYTES, PAGE);
        }
    }
    1
}

/// `LEONIDA_XMEM_EMPTY_CLEAR`: an unmapping of a range that shows no page
/// returns at once, without the wait for reads in place; on by default,
/// read once.
fn empty_clears() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_XMEM_EMPTY_CLEAR");
        if on {
            tracing::info!("xmem: unmappings of ranges that show no page return at once (LEONIDA_XMEM_EMPTY_CLEAR)");
        }
        on
    })
}

/// Whether a mapping joins its view to its neighbours ([`map_joined`]):
/// `LEONIDA_XMEM_JOIN_VIEWS`, read once; unset, only under Wine, which walks
/// all of a process's views at every change of one. Windows finds a view in a
/// tree, and a join costs it four calls in place of one or two: the neighbour
/// taken away, placeholders split and joined, and one view mapped over both.
/// And every page of the neighbour the title had touched (up to 4 MiB) is
/// gone from its page tables, so the title's threads fault it in again, 4 KiB
/// at a time.
fn join_views() -> bool {
    #[cfg(test)]
    match tests::JOIN.load(Ordering::Relaxed) {
        0 => {}
        join => return join == 1,
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        const NAME: &str = "LEONIDA_XMEM_JOIN_VIEWS";
        let (on, set) = under_wine_unless_set(NAME);
        tracing::info!(on, set, "xmem: a mapping joins its view to its neighbours ({NAME})");
        on
    })
}

/// A switch that is on under Wine and off elsewhere, unless `name` says which: whether it is on, and whether it was said.
fn under_wine_unless_set(name: &str) -> (bool, bool) {
    match std::env::var_os(name).filter(|v| !v.to_string_lossy().trim().is_empty()) {
        Some(value) => (leonida_core::switch::value_on(name, Some(&value)), true),
        None => (crate::host::function("ntdll.dll", "wine_get_version").is_some(), false),
    }
}

/// Whether every section is made reserved, and its pages committed as each is first mapped ([`commit`]):
/// `LEONIDA_XMEM_LATE_COMMIT`, read once; unset, only under Wine.
///
/// A change of one page takes the whole view around it away and maps the rest again, pages the title's threads use all
/// the while. On Windows an access in that moment faults, waits for the change to end and is run again
/// (`leonida_gpu::title_memory_remapping`). Wine puts empty memory with the view's protection there before the section's
/// pages. For a section committed whole that memory can be read and written: nothing faults, the thread reads zeros, and
/// what it writes is lost. The title then ends sooner or later in whatever it had written there. For a reserved section
/// that memory has no access until the section's pages are there, whether they are committed or not, so the access faults
/// and waits as on Windows.
fn late_commit() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        const NAME: &str = "LEONIDA_XMEM_LATE_COMMIT";
        let (on, set) = under_wine_unless_set(NAME);
        tracing::info!(on, set, "xmem: physical pages are committed as each is first mapped ({NAME})");
        on
    })
}

/// Whether no view of `views` meets the `n` pages at `base`. Views do not
/// overlap, so only the last one that starts below the range's end can reach
/// into it. `false` for any range or view that is not whole pages: those take
/// the usual path. Source: `docs/credits.md`.
fn empty_clear<T>(views: &BTreeMap<usize, (usize, T)>, base: usize, n: usize) -> bool {
    if n == 0 {
        return true;
    }
    let Some(end) = n.checked_mul(PAGE).and_then(|len| base.checked_add(len)) else {
        return false;
    };
    if base == 0 || !base.is_multiple_of(PAGE) {
        return false;
    }
    views.range(..end).next_back().is_none_or(|(&at, &(size, _))| {
        size != 0
            && at.is_multiple_of(PAGE)
            && size.is_multiple_of(PAGE)
            && at.checked_add(size).is_some_and(|to| to <= base)
    })
}

/// Maps `n` pages at `address`, in place of what is mapped there; null
/// `pages` unmaps. Returns `address`, or null if a page or the host fails.
pub extern "system" fn XMemMapPhysicalPages(
    address: *mut c_void,
    n: usize,
    pages: *const usize,
) -> *mut c_void {
    let base = address as usize;
    #[cfg(feature = "diagnostics")]
    count_change(n, !pages.is_null());
    let mut physical = physical();
    if pages.is_null() && empty_clears() && empty_clear(&physical.views, base, n) {
        return address;
    }
    // Pages already shown where the title maps them are left as they are.
    // Each change of mapping takes whole views away and maps them again,
    // and under Wine each of those holds the lock over the process's memory
    // map across wineserver requests, which every write-watch asking and
    // protection change of ours waits for. Pages that stay where they are
    // show the same bytes: nothing is told to the GPU side either.
    if !pages.is_null() && n > 0 {
        // SAFETY: the title passes `n` page numbers.
        let wanted = unsafe { std::slice::from_raw_parts(pages, n) };
        if shown_already(&mut Shown::new(&physical, lean()), base, wanted) {
            leonida_gpu::mapping_note(3, n as u64);
            return address;
        }
    }
    // Until the pages are mapped again: `unmap` takes whole views away and
    // maps what stays of them again, and a mapped view is a reservation
    // until it is committed. A read of title memory in place must not fall
    // into that gap (`leonida_gpu::title_memory_remapping`); reads of other
    // bytes go on.
    //
    // The table is held across that wait, so a change that waits for a
    // reader in place stops every other mapping call (and `mapped_pages`
    // gives nothing) until the read ends. What that costs is the log's
    // "ms of them waiting for reads in place" on the line of changes of
    // title memory's mapping. No exception handler needs the table
    // (`alias_pool_pages`), so a fault never waits on it. When
    // that figure is no longer zero, the steps that lift it: under the table,
    // compute the range and whether it is shown already; let the table go;
    // wait for the readers holding nothing; take the table again and compute
    // the range again; go on if it lies inside the range waited for, else
    // wait again over the union of the two. The lock order is then the
    // spans' wait before the table, never the table and then the wait.
    let join = join_views();
    let (from, to) = reach(&physical, base, n * PAGE);
    let (from, to) = if pages.is_null() || !join { (from, to) } else { joins(&physical, from, to) };
    let _changing = leonida_gpu::title_memory_remapping(from, to - from);
    unmap(&mut physical, base, n * PAGE);
    if pages.is_null() {
        return address;
    }
    // SAFETY: the title passes `n` page numbers.
    let pages = unsafe { std::slice::from_raw_parts(pages, n) };
    // Pages mapped for the first time take their places by their
    // addresses (`Physical::place`).
    let wanted = physical.wanted(base);
    for (k, page) in pages.iter().enumerate() {
        physical.place(*page, wanted.map(|w| w + k));
    }
    let mut i = 0;
    while i < n {
        let Some((section, index)) = physical.placed(pages[i]) else {
            tracing::warn!(page = pages[i], "XMemMapPhysicalPages: unknown page");
            return std::ptr::null_mut();
        };
        // One view per run of consecutive slices of one section.
        let run = 1 + pages[i + 1..]
            .iter()
            .zip(1..)
            .take_while(|&(page, k)| {
                physical.placed(*page).is_some_and(|(other, place)| Arc::ptr_eq(other, section) && place == index + k)
            })
            .count();
        if let Some((next, _)) = pages.get(i + run).and_then(|page| physical.placed(*page)) {
            let why = if Arc::ptr_eq(next, section) {
                leonida_gpu::ViewShort::Place
            } else {
                leonida_gpu::ViewShort::Section
            };
            leonida_gpu::title_memory_view_short(why, 1);
        }
        let first = Slice { section: section.clone(), index };
        let (at, len) = (base + i * PAGE, run * PAGE);
        let mapped = if join {
            map_joined(&mut physical, at, len, first)
        } else {
            map(&mut physical, at, len, first, (at, at + len))
        };
        if !mapped {
            return std::ptr::null_mut();
        }
        i += run;
    }
    address
}

#[cfg(feature = "diagnostics")]
thread_local! {
    /// Whether the thread is in `XMemMapPhysicalPagesScatter`.
    static IN_SCATTER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Diagnostics: an `XMemMapPhysicalPages` call of `n` pages, mapping them
/// (`map`) or clearing them, counted by who called: the scattered mapping,
/// or the title from where it returns to (taken from the stack; first frame
/// skipped is this function, the second `XMemMapPhysicalPages`).
#[cfg(feature = "diagnostics")]
#[inline(never)]
fn count_change(n: usize, map: bool) {
    let origin = if IN_SCATTER.get() {
        leonida_gpu::MappingOrigin::Scatter
    } else {
        use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
        let mut frame = std::ptr::null_mut();
        // SAFETY: room for one frame.
        let found = unsafe { RtlCaptureStackBackTrace(2, 1, &mut frame, std::ptr::null_mut()) } == 1;
        leonida_gpu::MappingOrigin::Title {
            at: if found { frame as usize } else { 0 },
            image: crate::runtime::main_image().unwrap_or(0),
        }
    };
    leonida_gpu::mapping_change(origin, map, n as u64);
}

/// For the alias pool's layout on the host and its diagnostics line
/// (`leonida_gpu::regions::pool_pages`, `log_pool`): each 64 KiB page of `[from, to)` a view shows now, as its address and
/// the physical page it shows, named by its section and its place there
/// ([`Physical::place`]: one place for each page, kept while the page
/// lives). The views are what is mapped, so nothing more is kept for it.
/// `false`, with nothing listed, while a mapping call holds the table: the
/// askers hold locks of `leonida_gpu`'s and do not wait for one (a mapping
/// call waits for the title memory's readers under the table's lock).
fn mapped_pages(from: usize, to: usize, out: &mut Vec<(usize, [usize; 2])>) -> bool {
    let physical = match PHYSICAL.try_lock() {
        Ok(physical) => physical,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return false,
    };
    let first = physical
        .views
        .range(..=from)
        .next_back()
        .filter(|(base, (len, _))| **base + len > from)
        .map_or(from, |(&base, _)| base);
    for (&base, (len, slice)) in physical.views.range(first..to) {
        let section = Arc::as_ptr(&slice.section) as usize;
        let mut at = if base < from { base + (from - base).next_multiple_of(PAGE) } else { base };
        while at < (base + len).min(to) {
            out.push((at, [section, slice.index + (at - base) / PAGE]));
            at += PAGE;
        }
    }
    true
}

/// Whether every page of `pages` is shown at `base` on, page after page, by
/// the views mapped now: mapping them there again changes nothing.
fn shown_already(shown: &mut Shown, base: usize, pages: &[usize]) -> bool {
    pages.iter().enumerate().all(|(k, page)| shown.shows(base + k * PAGE, *page))
}

/// What the views mapped now show, asked address after address: the view the
/// last answer came from is asked first, so a run of pages in one view costs
/// one search of the views. (Views do not overlap: one that holds an address
/// is the one a search would find.)
struct Shown<'a> {
    physical: &'a Physical,
    /// The view found last: where it starts and ends, and what it shows.
    last: Option<(usize, usize, &'a Slice)>,
    /// Whether it is asked first ([`lean`]).
    kept: bool,
}

impl<'a> Shown<'a> {
    fn new(physical: &'a Physical, kept: bool) -> Self {
        Shown { physical, last: None, kept }
    }

    /// Whether `page` is shown at `at`.
    fn shows(&mut self, at: usize, page: usize) -> bool {
        let Some((section, index)) = self.physical.placed(page) else {
            return false;
        };
        if !self.kept || self.last.is_none_or(|(start, end, _)| at < start || at >= end) {
            self.last = self.physical.views.range(..=at).next_back().map(|(&start, (size, slice))| (start, start + size, slice));
        }
        self.last.is_some_and(|(start, end, slice)| {
            at < end && Arc::ptr_eq(&slice.section, section) && slice.index + (at - start) / PAGE == index
        })
    }
}

/// One page at each address; null `pages`, or a page number 0, unmaps
/// (the title passes 0 for addresses to clear).
pub extern "system" fn XMemMapPhysicalPagesScatter(
    addresses: *const *mut c_void,
    n: usize,
    pages: *const usize,
) -> BOOL {
    if addresses.is_null() {
        return 0;
    }
    // Addresses that follow one another and are all mapped or all cleared
    // go to `XMemMapPhysicalPages` as one run: one view for the pages that
    // also follow one another in their section, one call to take a run
    // away. A view per page made tens of thousands of views, and under
    // Wine every view mapped or taken away costs a walk of the server's
    // list of them all, under the lock over the process's memory map (0.3
    // to 0.4 ms each with the world loaded). Windows cannot cut
    // a mapped view, so a later change of one page of a run takes its view
    // away whole and maps the rest again; a title thread touching the rest
    // in that moment faults, waits and goes on
    // (`leonida_gpu::title_memory_remapping`'s handler).
    #[cfg(feature = "diagnostics")]
    {
        // SAFETY: the title passes `n` addresses and, unless null, `n` pages.
        let (addresses, pages) = unsafe {
            (std::slice::from_raw_parts(addresses, n), (!pages.is_null()).then(|| std::slice::from_raw_parts(pages, n)))
        };
        let clear = |i: usize| pages.is_none_or(|p| p[i] == 0);
        let runs = (0..n)
            .filter(|&i| i == 0 || addresses[i] as usize != addresses[i - 1] as usize + PAGE || clear(i) != clear(i - 1))
            .count();
        leonida_gpu::mapping_note(0, 1);
        leonida_gpu::mapping_note(1, n as u64);
        leonida_gpu::mapping_note(2, runs as u64);
    }
    // The runs' calls below are counted as the scattered mapping's.
    #[cfg(feature = "diagnostics")]
    let _scattering = {
        struct Scattering;
        impl Drop for Scattering {
            fn drop(&mut self) {
                IN_SCATTER.set(false);
            }
        }
        IN_SCATTER.set(true);
        Scattering
    };
    // SAFETY: the title passes `n` addresses and, unless null, `n` pages.
    let address = |i: usize| unsafe { *addresses.add(i) };
    // SAFETY: as above.
    let clear = |i: usize| pages.is_null() || unsafe { *pages.add(i) } == 0;
    // Pages shown already where the title maps them stay out of the runs
    // (a run with one of them inside would be taken away and mapped again
    // whole, a gap over a page that does not change).
    let shown: Vec<bool> = {
        let physical = physical();
        let mut shown = Shown::new(&physical, lean());
        (0..n)
            .map(|i| {
                // SAFETY: inside the title's `n` pages.
                !clear(i) && shown.shows(address(i) as usize, unsafe { *pages.add(i) })
            })
            .collect()
    };
    let mut i = 0;
    while i < n {
        if shown[i] {
            leonida_gpu::mapping_note(3, 1);
            i += 1;
            continue;
        }
        let mut run = 1;
        while i + run < n
            && !shown[i + run]
            && address(i + run) as usize == address(i) as usize + run * PAGE
            && clear(i + run) == clear(i)
        {
            run += 1;
        }
        // SAFETY: inside the title's `n` pages.
        let page = if clear(i) { std::ptr::null() } else { unsafe { pages.add(i) } };
        if XMemMapPhysicalPages(address(i), run, page).is_null() {
            return 0;
        }
        i += run;
    }
    1
}

/// The most a view grows to by joining its neighbours ([`map_joined`]). A
/// view is taken away and mapped again whole for every page that joins it
/// and for every page of it the title changes, and for that moment none of
/// it is mapped.
const VIEW_MOST: usize = 64 * PAGE;

/// [`map`], after joining the view to its neighbours: where the view that
/// ends at `base` shows the places just before `slice`'s in the same
/// section, or the view that starts at the range's end those just after,
/// that view is taken away and one view is mapped over both, up to
/// [`VIEW_MOST`] (only with [`join_views`]). So the views follow the places whatever the order the
/// title maps its pages in: its pool at start-up goes page by page, 47,380
/// calls, and one view a page left as many views for the system to keep,
/// which under Wine every later change of mapping walks (the server's list
/// of a process's views: 0.3 to 0.4 ms a call with 50,000 of them,
/// in two runs). The caller's change of mapping holds the neighbours
/// too ([`joins`]).
fn map_joined(physical: &mut Physical, mut base: usize, mut len: usize, mut slice: Slice) -> bool {
    let fresh = (base, base + len);
    let mut joined = 0;
    if let Some((&at, (size, s))) = physical.views.range(..base).next_back()
        && at + size == base
        && size + len <= VIEW_MOST
        && Arc::ptr_eq(&s.section, &slice.section)
        && s.index + size / PAGE == slice.index
    {
        let (size, s) = (*size, s.clone());
        lift(physical, at);
        (base, len, slice) = (at, len + size, s);
        joined += 1;
    }
    if let Some((size, s)) = physical.views.get(&(base + len))
        && size + len <= VIEW_MOST
        && Arc::ptr_eq(&s.section, &slice.section)
        && s.index == slice.index + len / PAGE
    {
        let size = *size;
        lift(physical, base + len);
        len += size;
        joined += 1;
    }
    if joined > 0 {
        leonida_gpu::title_memory_view_short(leonida_gpu::ViewShort::Joined, joined);
        // One placeholder under the view to be: `map` then maps at once.
        join(physical, base, len);
    }
    map(physical, base, len, slice, fresh)
}

/// The bytes a mapping of `[from, to)` changes with the neighbours
/// [`map_joined`] may join: the view ending at `from` and the one starting
/// at `to`, where they could still grow.
fn joins(physical: &Physical, from: usize, to: usize) -> (usize, usize) {
    let mut reach = (from, to);
    if let Some((&at, &(size, _))) = physical.views.range(..from).next_back()
        && at + size == from
        && size < VIEW_MOST
    {
        reach.0 = at;
    }
    if let Some(&(size, _)) = physical.views.get(&to)
        && size < VIEW_MOST
    {
        reach.1 = to + size;
    }
    reach
}

/// Takes the whole view at `at` away, to be mapped again at once as part
/// of a longer one: what it shows does not change, and the GPU side is
/// told so (`leonida_gpu::title_memory_view_again`: as for what stays of a
/// view `unmap` cuts).
fn lift(physical: &mut Physical, at: usize) {
    let Some((size, _)) = physical.views.remove(&at) else {
        return;
    };
    leonida_gpu::title_memory_view_again(at, size);
    // SAFETY: a view we mapped; it becomes a placeholder again.
    let unmapped = leonida_gpu::mapping_call(true, || unsafe {
        UnmapViewOfFile2(GetCurrentProcess(), MEMORY_MAPPED_VIEW_ADDRESS { Value: at as *mut c_void }, MEM_PRESERVE_PLACEHOLDER)
    });
    if unmapped != 0 {
        physical.placeholders.one(at, size);
    }
    leonida_gpu::title_memory_view_call(false, size / PAGE, physical.views.len());
}

/// Joins the placeholders `[base, base + len)` lies over into one of
/// exactly that range: its first and last page are split out of the
/// placeholders that hold them, which makes the range's ends placeholder
/// ends, and those between are joined. Whether it is one now. None of that
/// asks the server anything under Wine.
///
/// An end of the range known to be a placeholder's end already is not split
/// out first. A view lifted to be joined leaves a placeholder of exactly its
/// range ([`lift`]), so a page that joins the view before it finds the
/// range's start known: at one frame reset the title mapped 28,700 pages one
/// by one, each joining the view before it, and each join split a first page
/// out that the joining put back. If the join fails without a split the
/// belief was wrong, and the range is joined with both, as it was before.
fn join(physical: &mut Physical, base: usize, len: usize) -> bool {
    if physical.placeholders.exact(base, len) {
        return true;
    }
    let known = [physical.placeholders.starts(base), physical.placeholders.ends(base + len)];
    join_split(physical, base, len, known) || (known != [false; 2] && join_split(physical, base, len, [false; 2]))
}

/// [`join`] with the range's first and last page split out, but for the
/// ends `spared` (the start, the end).
fn join_split(physical: &mut Physical, base: usize, len: usize, spared: [bool; 2]) -> bool {
    for (edge, spared) in [base, base + len - PAGE].into_iter().zip(spared) {
        if spared {
            continue;
        }
        // SAFETY: splits a placeholder around one page (failing harmlessly
        // when the page is the whole placeholder); acts only on
        // placeholders.
        let split = leonida_gpu::mapping_call_of(
            leonida_gpu::MappingCall::Split,
            || unsafe { VirtualFree(edge as *mut c_void, PAGE, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) != 0 },
            |&split| split,
        );
        if split {
            physical.placeholders.split(edge, PAGE);
        }
    }
    // SAFETY: joins placeholders that lie side by side over exactly the
    // range; fails and changes nothing otherwise.
    let joined = leonida_gpu::mapping_call_of(
        leonida_gpu::MappingCall::Split,
        || unsafe { VirtualFree(base as *mut c_void, len, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS) != 0 },
        |&joined| joined,
    );
    if joined {
        physical.placeholders.one(base, len);
    }
    joined
}

/// Maps `slice` and the slices after it over `[base, base + len)`, which
/// must lie in one placeholder. `fresh` (start, end) is the part of the
/// range that shows the title something new; the rest showed the same
/// pages a moment ago in a view taken away for this one (what stays of a
/// view cut, a neighbour joined), and the GPU side is told nothing of it
/// but the view.
fn map(physical: &mut Physical, base: usize, len: usize, slice: Slice, fresh: (usize, usize)) -> bool {
    // SAFETY: maps the section in place of the placeholder that is exactly
    // the range; changes nothing where there is none.
    // (Timed with leonida_gpu's memory-map calls in diagnostics builds.)
    let replace = || {
        leonida_gpu::mapping_call(false, || unsafe {
            MapViewOfFile3(
                slice.section.0,
                GetCurrentProcess(),
                base as *const c_void,
                (slice.index * PAGE) as u64,
                len,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            )
        })
    };
    // Where the range is known to be exactly one placeholder (a page mapped
    // before and taken away since: every mapping of it after the first), a
    // split would fail and change nothing: the view is mapped without one.
    // If that fails the belief was wrong; it is forgotten and the mapping
    // goes on as it would have: split, map.
    let mut view = MEMORY_MAPPED_VIEW_ADDRESS { Value: std::ptr::null_mut() };
    if physical.placeholders.exact(base, len) {
        leonida_gpu::mapping_note(4, 1);
        view = replace();
        if view.Value as usize != base {
            leonida_gpu::mapping_note(5, 1);
            physical.placeholders.forget(base, len);
        }
    }
    if view.Value as usize != base {
        // SAFETY: splits the placeholder around the range (failing
        // harmlessly when the range is the whole placeholder or lies over
        // several); acts only on placeholders.
        let split = leonida_gpu::mapping_call_of(
            leonida_gpu::MappingCall::Split,
            || unsafe { VirtualFree(base as *mut c_void, len, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) != 0 },
            |&split| split,
        );
        if split {
            physical.placeholders.split(base, len);
        }
        view = replace();
    }
    // A range of several pages may lie over several placeholders (pages
    // taken away one by one leave one each, and the split above only works
    // inside one): they are joined into one, which the view replaces.
    if view.Value as usize != base && len > PAGE && join(physical, base, len) {
        view = replace();
    }
    // Still not: page by page, each inside the placeholder that holds it.
    if view.Value as usize != base && len > PAGE {
        leonida_gpu::title_memory_view_short(leonida_gpu::ViewShort::Placeholders, len / PAGE);
        return (0..len / PAGE).all(|k| {
            let slice = Slice { index: slice.index + k, section: slice.section.clone() };
            map(physical, base + k * PAGE, PAGE, slice, fresh)
        });
    }
    if view.Value as usize != base {
        tracing::warn!(
            address = format_args!("{base:#x}"),
            len,
            error = %std::io::Error::last_os_error(),
            "physical pages: mapping failed"
        );
        return false;
    }
    // A view now: no placeholder there.
    physical.placeholders.forget(base, len);
    if !commit(base, len, &slice) {
        // SAFETY: the view just mapped, back to a placeholder.
        if unsafe { UnmapViewOfFile2(GetCurrentProcess(), view, MEM_PRESERVE_PLACEHOLDER) } != 0 {
            physical.placeholders.one(base, len);
        }
        return false;
    }
    // New contents, read-write: the GPU side's copies no longer guard it.
    let (from, to) = (fresh.0.clamp(base, base + len), fresh.1.clamp(base, base + len));
    if from < to {
        leonida_gpu::title_memory_remapped(from, to - from);
    }
    // What the range shows now: what the GPU side reads in place, and the
    // addresses that show the same bytes (`leonida_gpu` `titleviews`).
    leonida_gpu::title_memory_view(base, len, slice.section.0 as usize, (slice.index * PAGE) as u64);
    physical.views.insert(base, (len, slice));
    leonida_gpu::title_memory_view_call(true, len / PAGE, physical.views.len());
    true
}

/// The words of a bitmap that the `count` bits from bit `first` on lie in,
/// each with the mask of those bits.
fn words_of(first: usize, count: usize) -> impl Iterator<Item = (usize, u64)> + Clone {
    let end = first + count;
    let words = if count == 0 { 0..0 } else { first / 64..end.div_ceil(64) };
    words.map(move |word| {
        let (from, to) = (first.max(word * 64) - word * 64, end.min(word * 64 + 64) - word * 64);
        (word, u64::MAX >> (64 - (to - from)) << from)
    })
}

/// Commits the section pages a view shows, `slice` and those after it (once
/// per page, whichever view: a page committed through one view is committed
/// in the section, for all).
fn commit(base: usize, len: usize, slice: &Slice) -> bool {
    use std::sync::atomic::Ordering::{Acquire, Release};
    if slice.section.4 {
        return true;
    }
    let words = words_of(slice.index, len.div_ceil(PAGE));
    let committed = &slice.section.1;
    if words.clone().all(|(word, mask)| committed[word].load(Acquire) & mask == mask) {
        return true;
    }
    // SAFETY: `[base, base + len)` is a view of a reserved section.
    if !unsafe { VirtualAlloc(base as *const c_void, len, MEM_COMMIT, PAGE_READWRITE) }.is_null() {
        let fresh = |(word, mask): (usize, u64)| (mask & !committed[word].fetch_or(mask, Release)).count_ones() as usize;
        let fresh = words.map(fresh).sum();
        if reserve_large() {
            say_charged(fresh);
        }
        return true;
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_COMMITMENT_LIMIT as i32) {
        let mut info = PERFORMANCE_INFORMATION {
            cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
            ..Default::default()
        };
        // SAFETY: the buffer and size describe a writable PERFORMANCE_INFORMATION.
        let queried = unsafe { K32GetPerformanceInfo(&mut info, info.cb) } != 0;
        leonida_loader::log_crash(&commit_limit_message(len, &error, queried.then_some(&info)));
    } else {
        tracing::warn!(len, %error, "physical pages: committing failed");
    }
    false
}

fn commit_limit_message(
    len: usize,
    error: &std::io::Error,
    info: Option<&PERFORMANCE_INFORMATION>,
) -> String {
    let mut message = format!(
        "leonida: Windows commit limit reached while committing {len} bytes of physical pages: {error}.\n"
    );
    if let Some(info) = info {
        use std::fmt::Write;

        let committed = info.CommitTotal * info.PageSize / MIB;
        let limit = info.CommitLimit * info.PageSize / MIB;
        let _ = writeln!(
            message,
            "System commit: {committed} MiB of {limit} MiB in use."
        );
    }
    message.push_str(
        "Close other applications or increase the Windows paging file size, then retry.\n",
    );
    message
}

/// Start and end of the bytes whose mapping `unmap(physical, base, len)`
/// and mapping `[base, base + len)` again change: the range, and the whole
/// of the views reaching out of it (`unmap` takes them away and maps what
/// stays of them again).
fn reach(physical: &Physical, base: usize, len: usize) -> (usize, usize) {
    let end = base.saturating_add(len);
    if len == 0 {
        return (base, end); // `unmap` changes nothing
    }
    let mut reach = (base, end);
    // As `unmap` finds them: the view holding `base`, the last starting
    // inside (views do not overlap).
    if let Some((&at, &(size, _))) = physical.views.range(..=base).next_back()
        && at + size > base
    {
        reach = (at, end.max(at + size));
    }
    if let Some((&at, &(size, _))) = physical.views.range(base + 1..end).next_back() {
        reach.1 = reach.1.max(at + size);
    }
    reach
}

/// Returns `[base, base + len)` to placeholders; views reaching past it
/// are mapped again outside it.
fn unmap(physical: &mut Physical, base: usize, len: usize) {
    // No bytes: no view to return. The search below would still find the
    // view holding `base` and cut it in two there, and its range of views
    // starting inside would run backwards (which `BTreeMap` panics on).
    if len == 0 {
        return;
    }
    let end = base + len;
    // Views do not overlap: the one holding `base`, then those starting
    // inside.
    let first = physical
        .views
        .range(..=base)
        .next_back()
        .filter(|(at, (size, _))| *at + size > base)
        .map(|(at, _)| *at);
    // (No list is made where there is none of the latter.)
    let inside: Vec<usize> = physical.views.range(base + 1..end).map(|(at, _)| *at).collect();
    for at in first.into_iter().chain(inside) {
        let Some((size, slice)) = physical.views.remove(&at) else {
            continue;
        };
        // The part that goes shows nothing from here on; the rest is mapped
        // again below at the same addresses and shows what it showed: the
        // GPU side gives up its guards there (the new views are read-write)
        // and is told nothing else, so that no page the title still uses
        // reads as gone for a moment (a placed texture looked at again).
        let (gone, gone_end) = (at.max(base), (at + size).min(end));
        leonida_gpu::title_memory_remapped(gone, gone_end - gone);
        if at < gone {
            leonida_gpu::title_memory_view_again(at, gone - at);
        }
        if gone_end < at + size {
            leonida_gpu::title_memory_view_again(gone_end, at + size - gone_end);
        }
        // SAFETY: a view we mapped; it becomes a placeholder again.
        let unmapped = leonida_gpu::mapping_call(true, || unsafe {
            UnmapViewOfFile2(
                GetCurrentProcess(),
                MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: at as *mut c_void,
                },
                MEM_PRESERVE_PLACEHOLDER,
            )
        });
        // A placeholder of exactly the view's range (what is mapped again
        // of it below splits it).
        if unmapped != 0 {
            physical.placeholders.one(at, size);
        }
        leonida_gpu::title_memory_view_call(false, size / PAGE, physical.views.len());
        let again = base.saturating_sub(at) + (at + size).saturating_sub(end);
        if again > 0 {
            leonida_gpu::title_memory_view_cut(again / PAGE);
        }
        if at < base {
            map(physical, at, base - at, slice.clone(), (at, at));
        }
        if at + size > end {
            let index = slice.index + (end - at) / PAGE;
            map(physical, end, at + size - end, Slice { index, ..slice }, (end, end));
        }
    }
}

/// The oldest layout we know; newer titles pass other flag values (Minecraft
/// 0x20000001) and read the same leading fields.
#[repr(C)]
#[derive(Debug, Default)]
pub struct WorkingSet {
    pub title_limit: usize,
    pub title_used: usize,
    pub tools_limit: usize,
    pub tools_used: usize,
    pub stack_used: u32,
    pub physical_pages: u32,
    pub gpu_optimal_limit: usize,
    pub gpu_optimal_used: usize,
    pub tools_gpu_optimal_limit: usize,
    pub tools_gpu_optimal_used: usize,
    pub kernel_pool_used: u32,
    pub kernel_pool_limit: u32,
}

/// The title's budget and what it uses (see below). No tools memory: a
/// retail console.
// shortcut: all fields are filled whatever the flags ask for, and use is
// not split by bandwidth class (GPU-optimal use reads 0); track
// allocations per class if a title budgets from that field.
pub extern "system" fn XMemGetWorkingSetStatistics(_which: u32, out: *mut WorkingSet) -> BOOL {
    if out.is_null() {
        return 0;
    }
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    let (gpu_optimal, standard) = leonida_gpu::console::current().title_memory();
    // "Used" was all the process has committed, the layer's own memory and
    // the card's included (27 GB in one run's gameplay against a limit of
    // 13.5 GB): a title that budgets its streaming from these two figures
    // believes it is far over its limit. The title's own memory
    // ([`title_used`]) is told with `LEONIDA_TITLE_MEMORY=title`, and then
    // both are logged, to compare.
    // What the title is told, logged at the first asking and at every 1,024th.
    static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let asked = ASKED.fetch_add(1, Ordering::Relaxed);
    let logged = asked.is_multiple_of(1024);
    // The title's own figure only when it is told it: nothing of it is
    // recorded otherwise ([`tracking`]).
    let title = report_title_memory();
    let own = title.then(title_used).flatten();
    // (Not what is only held for the title: it is told what is used.)
    let process = leonida_gpu::page_file::used(counters.PagefileUsage as u64) as usize;
    let stats = WorkingSet {
        title_limit: title_limit_bytes(gpu_optimal, standard, TRANSFERRED.load(Ordering::Relaxed)),
        title_used: told(own, process, title),
        gpu_optimal_limit: gpu_optimal,
        ..Default::default()
    };
    if logged {
        tracing::info!(
            asked = asked + 1,
            which = _which,
            limit_mb = stats.title_limit >> 20,
            told_mb = stats.title_used >> 20,
            title_mb = ?own.map(|own| own >> 20),
            process_mb = process >> 20,
            "title memory: the title asked how much it uses"
        );
    }
    // SAFETY: checked non-null; the title passes room for the structure.
    unsafe { out.write(stats) };
    1
}

/// Hands title memory (standard, in 2 MiB pages) to the system. The other
/// transfers involve tools memory, which a retail console has none of.
pub extern "system" fn XMemTransferMemory(kind: u32, size: usize) -> BOOL {
    const TITLE_TO_SYSTEM: u32 = 0;
    tracing::debug!(kind, size, "XMemTransferMemory: called");
    if size == 0 {
        return 1;
    }
    let Some(size) = size.checked_next_multiple_of(2 * MIB) else {
        return 0;
    };
    let standard = leonida_gpu::console::current().title_memory().1;
    let moved = kind == TITLE_TO_SYSTEM
        && TRANSFERRED
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |t| {
                t.checked_add(size).filter(|&t| t <= standard)
            })
            .is_ok();
    moved.into()
}

pub(crate) fn module() -> HleModule {
    leonida_gpu::regions::mapped_pages_from(mapped_pages);
    HleModule {
        name: "xmem",
        dlls: &["xmem.dll"],
        exports: vec![
            hle_export!(XMemAlloc),
            hle_export!(XMemFree),
            hle_export!(XMemAllocDefault),
            hle_export!(XMemFreeDefault),
            hle_export!(XMemIsToolsMemAvailable),
            hle_export!(XMemAllocatePhysicalPages),
            hle_export!(XMemFreePhysicalPages),
            hle_export!(XMemMapPhysicalPages),
            hle_export!(XMemMapPhysicalPagesScatter),
            hle_export!(XMemVirtualAlloc),
            hle_export!(XMemVirtualQuery),
            hle_export!(XMemGetWorkingSetStatistics),
            hle_export!(XMemTransferMemory),
        ],
    }
}

/// The title's releases of memory, to forget its reservations as they go
/// (see [`title_virtual_free`]).
pub(crate) fn release_module() -> HleModule {
    HleModule {
        name: "xmem release",
        dlls: &["kernel32.dll", "kernelbase.dll", "api-ms-win-core-memory-*"],
        exports: vec![crate::HleExport {
            name: "VirtualFree",
            address: title_virtual_free as *const () as usize,
        }],
    }
}

#[cfg(test)]
mod low4g_tests {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{
        ERROR_INVALID_ADDRESS, ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY, ERROR_OUTOFMEMORY,
    };

    const LOW: u64 = GRAPHICS | ADDRESS_32BIT;

    // One private 64 KiB reservation per test. Never touch the process-wide
    // slot or fill the address space to force a failure.
    fn reserve() -> *mut c_void {
        let at = host_alloc(null_mut(), PAGE, MEM_RESERVE, PAGE_NOACCESS, LOW, 0).unwrap();
        assert!((at as usize) + PAGE <= 1 << 32);
        at
    }

    #[test]
    fn a_failed_low_request_releases_once_and_retries_as_a_placeholder() {
        let held = Mutex::new(Some(reserve() as usize));
        let mut calls = 0;
        let placed = allocate_with_cushion(&held, null_mut(), LOW, || {
            calls += 1;
            if calls == 1 {
                return Err(ERROR_NOT_ENOUGH_MEMORY);
            }
            host_alloc(
                null_mut(),
                PAGE,
                MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                PAGE_NOACCESS,
                LOW,
                0,
            )
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert!(held.lock().unwrap().is_none());
        assert!((placed as usize) + PAGE <= 1 << 32);
        // SAFETY: release the test's new placeholder at its original base.
        assert_ne!(unsafe { VirtualFree(placed, 0, MEM_RELEASE) }, 0);
    }

    #[test]
    fn any_failure_of_a_low_request_frees_the_place_and_tries_again() {
        for error in [
            ERROR_NOT_ENOUGH_MEMORY,
            ERROR_OUTOFMEMORY,
            ERROR_COMMITMENT_LIMIT,
            ERROR_INVALID_PARAMETER,
            ERROR_INVALID_ADDRESS,
        ] {
            let held = Mutex::new(Some(reserve() as usize));
            let mut calls = 0;
            let result = allocate_with_cushion(&held, null_mut(), LOW, || {
                calls += 1;
                if calls == 1 {
                    return Err(error);
                }
                host_alloc(null_mut(), PAGE, MEM_RESERVE, PAGE_NOACCESS, LOW, 0)
            });
            assert_eq!(calls, 2, "error {error}");
            assert!(held.lock().unwrap().is_none(), "error {error}");
            let placed = result.unwrap_or_else(|e| panic!("error {error}, then {e}"));
            // SAFETY: release the test's own reservation at its base.
            assert_ne!(unsafe { VirtualFree(placed, 0, MEM_RELEASE) }, 0);
        }
    }

    #[test]
    fn fixed_high_and_successful_requests_keep_the_reservation() {
        let at = reserve();
        let held = Mutex::new(Some(at as usize));
        for (base, flags, answer) in [
            (at, LOW, Err(ERROR_NOT_ENOUGH_MEMORY)),
            (null_mut(), GRAPHICS, Err(ERROR_NOT_ENOUGH_MEMORY)),
            (null_mut(), LOW, Ok(at)),
        ] {
            let mut calls = 0;
            let result = allocate_with_cushion(&held, base, flags, || {
                calls += 1;
                answer
            });
            assert_eq!(calls, 1);
            assert_eq!(result, answer);
            assert_eq!(*held.lock().unwrap(), Some(at as usize));
        }
        // SAFETY: all three cases left our reservation intact.
        assert_ne!(unsafe { VirtualFree(at, 0, MEM_RELEASE) }, 0);
    }

    #[test]
    fn retry_failure_surfaces_the_last_error_and_cannot_retry_again() {
        let held = Mutex::new(Some(reserve() as usize));
        let mut errors = [ERROR_OUTOFMEMORY, ERROR_COMMITMENT_LIMIT, ERROR_OUTOFMEMORY].into_iter();
        for expected in [ERROR_COMMITMENT_LIMIT, ERROR_OUTOFMEMORY] {
            let result =
                allocate_with_cushion(&held, null_mut(), LOW, || Err(errors.next().unwrap()));
            assert_eq!(result, Err(expected));
            assert!(held.lock().unwrap().is_none());
        }
        assert_eq!(errors.next(), None);
    }

    #[test]
    fn the_cushion_takes_the_biggest_that_fits_and_only_once() {
        for (room, expected) in [(4096, 512), (512, 512), (511, 384), (383, 256), (255, 192), (192, 192)] {
            let slot = Mutex::new(None);
            let mut asked = Vec::new();
            let mut allocate = |mb: usize| {
                asked.push(mb);
                if mb <= room { Ok((mb * MIB) as *mut c_void) } else { Err(ERROR_NOT_ENOUGH_MEMORY) }
            };
            assert!(matches!(reserve_cushion(&slot, &mut allocate), Cushion::Reserved(mb) if mb == expected));
            assert_eq!(*slot.lock().unwrap(), Some(expected * MIB));
            // The second try leaves the first one's alone.
            let first = asked.len();
            let mut allocate = |mb: usize| {
                asked.push(mb);
                Err(ERROR_NOT_ENOUGH_MEMORY)
            };
            assert!(matches!(reserve_cushion(&slot, &mut allocate), Cushion::Held));
            assert_eq!(asked.len(), first);
        }
        // Less than the title's heap needs is not worth holding.
        let slot = Mutex::new(None);
        let full = reserve_cushion(&slot, |mb| if mb < 192 { Ok(null_mut()) } else { Err(ERROR_NOT_ENOUGH_MEMORY) });
        assert!(matches!(full, Cushion::Failed(_)));
        assert!(slot.lock().unwrap().is_none());
        // A failed first try leaves the second one free to succeed.
        assert!(matches!(reserve_cushion(&slot, |mb| Ok((mb * MIB) as *mut c_void)), Cushion::Reserved(512)));
    }

    /// Reserves everything below 4 GiB but for one gap of at most `leave` MiB.
    fn fill(leave: usize) {
        let gap = (leave > 0).then(|| host_alloc(null_mut(), leave * MIB, MEM_RESERVE, PAGE_NOACCESS, LOW, 0).unwrap());
        let mut size = 1 << 30;
        while size >= PAGE {
            if host_alloc(null_mut(), size, MEM_RESERVE, PAGE_NOACCESS, LOW, 0).is_err() {
                size /= 2;
            }
        }
        if let Some(gap) = gap {
            // SAFETY: releases the reservation made above.
            assert_ne!(unsafe { VirtualFree(gap, 0, MEM_RELEASE) }, 0);
        }
    }

    /// The title's own request, with the biggest alignment it can ask for.
    fn title_heap() -> *mut c_void {
        XMemVirtualAlloc(null_mut(), TITLE_LOW_HEAP, MEM_RESERVE | PAGES_2M, LOW, PAGE_READWRITE)
    }

    /// Runs only as a process of its own ([`in_a_process_of_its_own`]).
    #[test]
    fn low4g_child() {
        match std::env::var("LEONIDA_TEST_LOW4G").as_deref() {
            Ok("early") => {
                let first = reserve_low4g_cushion();
                assert!(matches!(first.0, Cushion::Reserved(_)));
                // Mods, images and drivers take all the rest.
                fill(0);
                assert!(matches!(reserve_low4g_cushion().0, Cushion::Held));
                let heap = title_heap() as usize;
                assert!(heap != 0 && heap % (2 * MIB) == 0 && heap + TITLE_LOW_HEAP <= 1 << 32);
            }
            Ok("smallest") => {
                fill(192);
                assert!(matches!(reserve_low4g_cushion().0, Cushion::Reserved(192)));
                let heap = title_heap() as usize;
                assert!(heap != 0 && heap % (2 * MIB) == 0 && heap + TITLE_LOW_HEAP <= 1 << 32);
            }
            Ok("late") => {
                fill(150);
                let Cushion::Failed(map) = reserve_low4g_cushion().0 else { panic!("there was room") };
                let lines = map.lines();
                assert!(lines[0].contains("biggest free gap 150.0 MB"), "{lines:?}");
                assert!(lines[1].contains("Bottom-up ASLR "), "{lines:?}");
                assert!(lines[2].contains(" MB private at 0x"), "{lines:?}");
                assert!(title_heap().is_null());
                // SAFETY: plain query; the title sees the reason, not the report's.
                assert_eq!(unsafe { GetLastError() }, ERROR_NOT_ENOUGH_MEMORY);
                println!("{}", lines.join("\n"));
            }
            _ => return,
        }
        println!("low4g child done");
    }

    #[test]
    fn in_a_process_of_its_own() {
        for case in ["early", "smallest", "late"] {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "modules::xmem::low4g_tests::low4g_child", "--nocapture"])
                .env("LEONIDA_TEST_LOW4G", case)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            let errors = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success() && text.contains("low4g child done"), "{case}: {text}{errors}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a test asks of [`join_views`] in place of the environment: 0
    /// nothing, 1 joined, 2 not. (What is shown is the same either way.)
    pub(super) static JOIN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    /// A complete walk's total.
    fn walk(reservations: &mut BTreeMap<usize, usize>) -> usize {
        committed_private(reservations).expect("a complete walk")
    }

    /// A query that fails partway gives no total, and the reservation is
    /// kept to be walked again; one that answers every region gives one.
    #[test]
    fn empty_clears_exclude_adjacent_views_but_never_skip_an_intersection() {
        let mut views: std::collections::BTreeMap<usize, (usize, ())> = Default::default();
        views.insert(3 * PAGE, (3 * PAGE, ()));
        views.insert(9 * PAGE, (PAGE, ()));
        for base in 1..=12 {
            for count in 0..=10 {
                let overlaps = (base..base + count).any(|p| (3..6).contains(&p) || p == 9);
                assert_eq!(super::empty_clear(&views, base * PAGE, count), !overlaps, "{base} {count}");
            }
        }
        assert!(super::empty_clear(&views, usize::MAX, 0));
        assert!(!super::empty_clear(&views, PAGE, usize::MAX / PAGE + 1));
        let last = usize::MAX - (PAGE - 1);
        assert!(!super::empty_clear(&views, last, 1));
        assert!(!super::empty_clear(&views, PAGE + 1, 1));
        assert!(!super::empty_clear(&views, 0, 1));
        for size in [0, PAGE - 1, last] {
            views.insert(12 * PAGE, (size, ()));
            assert!(!super::empty_clear(&views, 14 * PAGE, 1));
        }
    }

    #[test]
    fn title_memory_walk_with_a_failed_query_gives_no_total() {
        use windows_sys::Win32::System::Memory::MEM_PRIVATE;
        const BASE: usize = 0x10_0000_0000;
        let region = |at: usize, size: usize| {
            MEMORY_BASIC_INFORMATION {
                BaseAddress: at as *mut c_void,
                AllocationBase: BASE as *mut c_void,
                RegionSize: size,
                State: MEM_COMMIT,
                Type: MEM_PRIVATE,
                ..Default::default()
            }
        };
        let mut reservations = BTreeMap::from([(BASE, 4 * MIB)]);
        // The first 1 MiB answered, then nothing.
        let mut asked = 0;
        let total = committed_private_with(&mut reservations, |at| {
            asked += 1;
            (at == BASE).then(|| region(at, MIB))
        });
        assert_eq!(total, None, "a partial total is not given");
        assert_eq!(asked, 2);
        assert!(reservations.contains_key(&BASE), "kept, to be walked again");
        // A region of no size is no answer either.
        let total = committed_private_with(&mut reservations, |at| Some(region(at, if at == BASE { MIB } else { 0 })));
        assert_eq!(total, None);
        // Every region answered: the whole.
        let total = committed_private_with(&mut reservations, |at| Some(region(at, MIB)));
        assert_eq!(total, Some(4 * MIB));
    }

    /// A reservation counts what is committed of it.
    #[test]
    fn title_memory_counts_committed_pages_of_its_reservations() {
        const SIZE: usize = 4 * MIB;
        // SAFETY: a fresh reservation of our own.
        let base = unsafe { VirtualAlloc(std::ptr::null(), SIZE, MEM_RESERVE, PAGE_NOACCESS) } as usize;
        assert_ne!(base, 0);
        let mut reservations = BTreeMap::from([(base, SIZE)]);
        assert_eq!(walk(&mut reservations), 0, "reserved only");
        // Two separate committed ranges: 64 KiB at the start, 1 MiB at 2 MiB.
        for (at, len) in [(base, 64 << 10), (base + 2 * MIB, MIB)] {
            // SAFETY: inside the reservation.
            assert!(!unsafe { VirtualAlloc(at as *const c_void, len, MEM_COMMIT, PAGE_READWRITE) }.is_null());
        }
        assert_eq!(walk(&mut reservations), (64 << 10) + MIB);
        assert_eq!(reservations.len(), 1);
        // SAFETY: our reservation, released whole.
        assert_ne!(unsafe { VirtualFree(base as *mut c_void, 0, MEM_RELEASE) }, 0);
    }

    /// A reservation whose base was reused by a smaller allocation, with
    /// another allocation right after it, is forgotten: the walk never
    /// counts memory of another allocation. (Told by a fake query, so no
    /// test depends on the system giving an address back.)
    #[test]
    fn title_memory_forgets_a_reservation_whose_base_is_reused_smaller() {
        use windows_sys::Win32::System::Memory::MEM_PRIVATE;
        const BASE: usize = 0x11_0000_0000;
        const SIZE: usize = 4 * MIB;
        const SMALL: usize = 64 << 10;
        let mut reservations = BTreeMap::from([(BASE, SIZE)]);
        // At the base, a committed 64 KiB allocation of its own base; after
        // it, another allocation's.
        let total = committed_private_with(&mut reservations, |at| {
            Some(MEMORY_BASIC_INFORMATION {
                BaseAddress: at as *mut c_void,
                AllocationBase: (if at < BASE + SMALL { BASE } else { BASE + SMALL }) as *mut c_void,
                RegionSize: SMALL,
                State: MEM_COMMIT,
                Type: MEM_PRIVATE,
                ..Default::default()
            })
        });
        assert_eq!(total, Some(0), "nothing of another allocation is counted");
        assert!(reservations.is_empty(), "the stale reservation is forgotten");
    }

    /// A reservation the title releases is counted until then and forgotten
    /// at the release, so a later allocation of exactly the same base and
    /// size (which the walk alone could not tell apart) is never counted.
    #[test]
    fn title_memory_forgets_a_reservation_at_its_release() {
        const SIZE: usize = 4 * MIB;
        // SAFETY: a fresh reservation of our own, committed in full.
        let base = unsafe { VirtualAlloc(std::ptr::null(), SIZE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        record_reservation(base, SIZE);
        assert_eq!(walk(&mut BTreeMap::from([(base, SIZE)])), SIZE, "counted before the release");
        assert_ne!(title_virtual_free(base as *mut c_void, 0, MEM_RELEASE), 0);
        assert!(!reservations().contains_key(&base), "forgotten at the release");
    }

    /// A release forgets only the entry it found: one recorded at the same
    /// base by another thread between the release and the forgetting stays.
    /// A failed release forgets nothing.
    #[test]
    fn a_release_forgets_only_the_reservation_it_released() {
        const SIZE: usize = 4 * MIB;
        // Addresses no test allocates; `free` stands in for the host.
        let (raced, plain, failed) = (0x7d_0000_0000, 0x7d_1000_0000, 0x7d_2000_0000);
        record_reservation(raced, SIZE);
        let first = reservations()[&raced];
        assert!(release_reservation(raced, || {
            record_reservation(raced, SIZE);
            true
        }));
        let after = reservations().get(&raced).copied();
        assert!(after.is_some_and(|r| r != first), "the new reservation stays: {after:?}");
        record_reservation(plain, SIZE);
        assert!(release_reservation(plain, || true));
        assert!(!reservations().contains_key(&plain));
        record_reservation(failed, SIZE);
        assert!(!release_reservation(failed, || false));
        assert!(reservations().contains_key(&failed), "not released, not forgotten");
        reservations().retain(|&at, _| at != raced && at != failed);
    }

    /// `XMemVirtualAlloc` records a reservation of its own but not a
    /// placeholder for 64 KiB pages, and the 32-bit default allocator's
    /// block is a reservation forgotten at `XMemFreeDefault`.
    #[test]
    fn xmem_records_its_reservations_but_not_placeholders() {
        const SIZE: usize = 4 * MIB;
        let at = XMemVirtualAlloc(std::ptr::null_mut(), SIZE, MEM_RESERVE | MEM_COMMIT, 0, PAGE_READWRITE) as usize;
        assert_ne!(at, 0);
        assert_eq!(reservations().get(&at).map(|r| r.size), Some(SIZE));
        assert_ne!(title_virtual_free(at as *mut c_void, 0, MEM_RELEASE), 0);
        assert!(!reservations().contains_key(&at));
        assert!(records(MEM_RESERVE) && records(MEM_RESERVE | MEM_COMMIT));
        assert!(!records(MEM_COMMIT) && !records(MEM_RESERVE | MEM_RESERVE_PLACEHOLDER));
        let placeholder = XMemVirtualAlloc(std::ptr::null_mut(), SIZE, MEM_RESERVE | PAGES_64K, 0, PAGE_READWRITE) as usize;
        assert_ne!(placeholder, 0);
        assert!(!reservations().contains_key(&placeholder), "a placeholder is not recorded");
        let block = XMemAllocDefault(SIZE, ALLOC_32BIT);
        assert!(!block.is_null());
        assert!(reservations().contains_key(&(block as usize)), "a 32-bit block is a reservation");
        XMemFreeDefault(block, ALLOC_32BIT);
        assert!(!reservations().contains_key(&(block as usize)), "forgotten at its free");
    }

    /// `LEONIDA_TITLE_MEMORY` and what the title is told.
    #[test]
    fn the_title_is_told_its_own_memory_only_when_asked_and_known() {
        assert_eq!(title_mode(None), Some(false));
        assert_eq!(title_mode(Some("process")), Some(false));
        assert_eq!(title_mode(Some(" Title ")), Some(true));
        for unknown in ["1", "on", "titel"] {
            assert_eq!(title_mode(Some(unknown)), None, "{unknown}");
        }
        assert_eq!(told(Some(5), 9, true), 5);
        assert_eq!(told(Some(5), 9, false), 9);
        assert_eq!(told(None, 9, true), 9, "no figure yet: the process'");
    }

    /// The release hook serves the title's `VirtualFree` from kernel32,
    /// kernelbase and the memory API set, and is listed only when asked.
    #[test]
    fn the_release_hook_is_listed_only_with_title_memory() {
        let hook = release_module();
        assert_eq!(hook.dlls, ["kernel32.dll", "kernelbase.dll", "api-ms-win-core-memory-*"]);
        assert_eq!(hook.exports[0].address, title_virtual_free as *const () as usize);
        let listed = |title| super::super::all_with(title).iter().any(|m| m.name == hook.name);
        assert!(listed(true) && !listed(false));
    }

    /// The walk of a copy forgets a reservation found released, but not a
    /// new one recorded at the same base meanwhile (another number).
    #[test]
    fn title_memory_walk_forgets_released_but_keeps_one_recorded_since() {
        use windows_sys::Win32::System::Memory::MEM_FREE;
        const SIZE: usize = 4 * MIB;
        // An address no test allocates; the walk is told it is free.
        let base = 0x7e_0000_0000;
        record_reservation(base, SIZE);
        let first = reservations()[&base];
        // The walk's copy, and its finding: released.
        let recorded = [(base, first)];
        let mut walked = BTreeMap::from([(base, SIZE)]);
        let free = |at: usize| {
            Some(MEMORY_BASIC_INFORMATION {
                BaseAddress: at as *mut c_void,
                RegionSize: SIZE,
                State: MEM_FREE,
                ..Default::default()
            })
        };
        assert_eq!(committed_private_with(&mut walked, free), Some(0));
        assert!(walked.is_empty(), "found released");
        // Meanwhile the title made it again.
        record_reservation(base, SIZE);
        let second = reservations()[&base];
        assert_ne!(first, second);
        forget_walked_out(&recorded, &walked);
        assert_eq!(reservations().get(&base), Some(&second), "the newer one stays");
        // Without one made since, the released one is forgotten.
        forget_walked_out(&[(base, second)], &walked);
        assert!(!reservations().contains_key(&base));
    }

    /// Physical pages count from their allocation to their release, a page
    /// at a time, and a page released twice counts once.
    #[test]
    fn title_memory_counts_physical_pages_while_they_are_held() {
        let before = PHYSICAL_BYTES.load(Ordering::Relaxed);
        let mut count = 3usize;
        let mut pages = [0usize; 3];
        assert_eq!(XMemAllocatePhysicalPages(0, &mut count, pages.as_mut_ptr()), 1);
        assert_eq!(count, 3);
        assert_eq!(PHYSICAL_BYTES.load(Ordering::Relaxed), before + 3 * PAGE);
        assert_eq!(XMemFreePhysicalPages(2, pages.as_ptr()), 1);
        assert_eq!(PHYSICAL_BYTES.load(Ordering::Relaxed), before + PAGE);
        // The first again (already released) and the last: only the last counts.
        let again = [pages[0], pages[2]];
        assert_eq!(XMemFreePhysicalPages(2, again.as_ptr()), 1);
        assert_eq!(PHYSICAL_BYTES.load(Ordering::Relaxed), before);
        // A failed allocation counts nothing.
        let mut none = 0usize;
        assert_eq!(XMemAllocatePhysicalPages(0, &mut none, pages.as_mut_ptr()), 0);
        assert_eq!(PHYSICAL_BYTES.load(Ordering::Relaxed), before);
    }

    #[test]
    fn a_runs_words_hold_its_bits_and_no_other() {
        for first in 0..130 {
            for count in 0..=200 {
                let mut bits = [0u64; 6];
                for (word, mask) in words_of(first, count) {
                    assert!(mask != 0 && bits[word] == 0, "{first} {count}: each word once");
                    bits[word] = mask;
                }
                for bit in 0..384 {
                    assert_eq!(bits[bit / 64] >> (bit % 64) & 1 == 1, (first..first + count).contains(&bit), "{first} {count} {bit}");
                }
            }
        }
    }

    /// Two sections of 64 pages, their pages numbered 1 to 128 and shown by
    /// views of the lengths `views` gives, a page apart where it gives 0.
    fn shown_by(views: &[usize]) -> Physical {
        let section = || Arc::new(Section(std::ptr::null_mut(), Box::default(), 64 * PAGE, Mutex::default(), true));
        let sections = [section(), section()];
        let mut physical = Physical::default();
        for (s, section) in sections.iter().enumerate() {
            for k in 0..64 {
                physical.pages.insert(s * 64 + k + 1, Page { section: section.clone(), place: Some(k) });
            }
        }
        let (mut at, mut page) = (0x10 * PAGE, 0);
        for &len in views {
            let len = len.min(64 - page % 64);
            if len > 0 {
                physical.views.insert(at, (len * PAGE, Slice { section: sections[page / 64].clone(), index: page % 64 }));
            }
            at += len.max(1) * PAGE;
            page = (page + len) % 128;
        }
        physical
    }

    /// `LEONIDA_XMEM_RESERVE`: only large allocations are charged page by page, and none with the switch off.
    #[test]
    fn large_allocations_are_reserved_only_where_asked() {
        assert!(reserved_from_the_start(6 << 30, true) && reserved_from_the_start(64 * MIB, true));
        assert!(!reserved_from_the_start(64 * MIB - 1, true));
        assert!(!reserved_from_the_start(6 << 30, false));
    }

    /// The view kept between two asks changes no answer, whatever the order
    /// of the asks, with gaps between the views and pages that are not known.
    #[test]
    fn a_page_is_shown_or_not_whether_the_last_view_is_kept() {
        let physical = shown_by(&[5, 1, 0, 7, 64, 0, 0, 3, 40, 1, 1, 1, 9]);
        let (mut kept, mut searched) = (Shown::new(&physical, true), Shown::new(&physical, false));
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |most: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 9) as usize % most
        };
        let mut shown = 0;
        // Every address and page, then runs, forwards and backwards, and the wrong page now and then.
        let all = (0..0xc0).flat_map(|at| (0..=130).map(move |page| (at, page)));
        let runs: Vec<(usize, usize)> = (0..4000)
            .flat_map(|_| {
                let (at, page, back, off) = (next(0xc0), next(131), next(2) == 1, next(9));
                (0..12).map(move |k| {
                    let k = if back { 12 - k } else { k };
                    (at + k, if off == k { page } else { page + k })
                })
            })
            .collect();
        for (at, page) in all.chain(runs) {
            let answer = searched.shows(at * PAGE, page);
            assert_eq!(kept.shows(at * PAGE, page), answer, "page {page} at {at:#x}");
            shown += usize::from(answer);
        }
        assert!(shown > 100, "{shown} of them were shown");
    }

    /// Pages mapped, moved and cleared at random in a real reservation: what
    /// each address shows is read back through the memory itself.
    #[test]
    fn pages_mapped_moved_and_cleared_show_what_the_title_asked() {
        const N: usize = 48;
        let at = XMemVirtualAlloc(std::ptr::null_mut(), N * PAGE, MEM_RESERVE | PAGES_64K, GRAPHICS, PAGE_NOACCESS) as usize;
        assert_ne!(at, 0);
        assert_eq!(physical().placeholders.exact(at, N * PAGE), lean(), "one placeholder, and known to be");
        // Two allocations, each page marked with its number.
        let mut pages = [0usize; 2 * N];
        for half in pages.chunks_mut(N) {
            let mut count = N;
            assert_eq!(XMemAllocatePhysicalPages(0, &mut count, half.as_mut_ptr()), 1);
            assert_eq!(XMemMapPhysicalPages(at as *mut c_void, N, half.as_ptr()) as usize, at);
            for (k, &page) in half.iter().enumerate() {
                // SAFETY: the page just mapped there, read-write.
                unsafe { ((at + k * PAGE) as *mut usize).write(page) };
            }
        }
        let mut now: Vec<usize> = pages[N..].to_vec();
        let mut state = 0x1234_5678_9abc_def1u64;
        let mut next = |most: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 9) as usize % most
        };
        for round in 0..300 {
            // (Views joined for a while, then not, over what the others left.)
            JOIN.store(1 + (round / 40 % 2) as u8, Ordering::Relaxed);
            let first = next(N);
            let run = 1 + next(N - first);
            let from = next(2 * N - run);
            let given: Vec<usize> = (0..run).map(|k| if next(8) == 0 { pages[next(2 * N)] } else { pages[from + k] }).collect();
            let done = match next(3) {
                0 => XMemMapPhysicalPages((at + first * PAGE) as *mut c_void, run, std::ptr::null()) as usize != 0 && {
                    now[first..first + run].fill(0);
                    true
                },
                1 => XMemMapPhysicalPages((at + first * PAGE) as *mut c_void, run, given.as_ptr()) as usize != 0 && {
                    now[first..first + run].copy_from_slice(&given);
                    true
                },
                _ => {
                    let addresses: Vec<*mut c_void> = (0..run).map(|k| (at + (first + k) * PAGE) as *mut c_void).collect();
                    let given: Vec<usize> = given.iter().map(|&page| if next(5) == 0 { 0 } else { page }).collect();
                    XMemMapPhysicalPagesScatter(addresses.as_ptr(), run, given.as_ptr()) == 1 && {
                        now[first..first + run].copy_from_slice(&given);
                        true
                    }
                }
            };
            assert!(done, "round {round}");
            for (k, &page) in now.iter().enumerate() {
                let here = at + k * PAGE;
                let mut info = MEMORY_BASIC_INFORMATION::default();
                // SAFETY: a query of our own address space, then a read of a committed page.
                unsafe {
                    VirtualQueryEx(GetCurrentProcess(), here as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>());
                    if page == 0 {
                        assert_eq!(info.State, MEM_RESERVE, "round {round}: page {k} shows nothing");
                    } else {
                        assert_eq!(info.State, MEM_COMMIT, "round {round}: page {k} shows something");
                        assert_eq!((here as *const usize).read(), page, "round {round}: page {k}");
                    }
                }
            }
        }
        JOIN.store(0, Ordering::Relaxed);
        assert_ne!(XMemMapPhysicalPages(at as *mut c_void, N, std::ptr::null()) as usize, 0);
        assert_eq!(XMemFreePhysicalPages(2 * N, pages.as_ptr()), 1);
        // SAFETY: the reservation made here, all placeholders again.
        unsafe { VirtualFree(at as *mut c_void, 0, MEM_RELEASE) };
    }

    /// `cargo test --release -p leonida-hle --lib bench_pages_shown_already -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench"]
    fn bench_pages_shown_already() {
        // As many views as the title's world leaves, of 1 to 64 pages.
        for (what, len) in [("one page a view", 1), ("8 pages a view", 8), ("64 pages a view", 64)] {
            let physical = shown_by(&vec![len; 12_800 / len]);
            let asks: Vec<(usize, usize)> = physical
                .views
                .iter()
                .flat_map(|(&at, (size, slice))| {
                    let first = physical.pages.iter().find(|(_, p)| Arc::ptr_eq(&p.section, &slice.section) && p.place == Some(slice.index));
                    let first = *first.expect("a page there").0;
                    (0..size / PAGE).map(move |k| (at + k * PAGE, first + k))
                })
                .collect();
            let mut best = [f64::MAX; 2];
            for _ in 0..60 {
                for (kept, best) in [false, true].into_iter().zip(&mut best) {
                    let began = std::time::Instant::now();
                    let mut shown = Shown::new(&physical, kept);
                    assert!(asks.iter().all(|&(at, page)| shown.shows(at, page)));
                    *best = best.min(began.elapsed().as_nanos() as f64 / asks.len() as f64);
                }
            }
            println!("{what}: {:.1} -> {:.1} ns a page", best[0], best[1]);
        }
        // The whole call, one thread and the host's own part in it: 64 pages taken away and mapped again.
        const N: usize = 64;
        let at = XMemVirtualAlloc(std::ptr::null_mut(), N * PAGE, MEM_RESERVE | PAGES_64K, GRAPHICS, PAGE_NOACCESS);
        let mut pages = [0usize; N];
        let mut count = N;
        assert_eq!(XMemAllocatePhysicalPages(0, &mut count, pages.as_mut_ptr()), 1);
        let mut best = f64::MAX;
        for _ in 0..400 {
            let began = std::time::Instant::now();
            assert!(!XMemMapPhysicalPages(at, N, pages.as_ptr()).is_null());
            assert!(!XMemMapPhysicalPages(at, N, std::ptr::null()).is_null());
            best = best.min(began.elapsed().as_nanos() as f64);
        }
        println!("{N} pages mapped and taken away: {best:.0} ns the two calls");
        XMemFreePhysicalPages(N, pages.as_ptr());
        // SAFETY: the reservation made here, all placeholders again.
        unsafe { VirtualFree(at, 0, MEM_RELEASE) };
    }

    /// The title's pool mapped page after page, then runs of it exchanged:
    /// what the calls cost, and what the title pays to touch its memory again
    /// after them, with the views joined and not.
    /// `cargo test --release -p leonida-hle --lib bench_views_joined -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench; run alone"]
    fn bench_views_joined_and_not() {
        use std::time::Instant;
        const N: usize = 2048;
        let mut pages = vec![0usize; 2 * N];
        for half in pages.chunks_mut(N) {
            let mut count = N;
            assert_eq!(XMemAllocatePhysicalPages(0, &mut count, half.as_mut_ptr()), 1);
        }
        let at = XMemVirtualAlloc(std::ptr::null_mut(), N * PAGE, MEM_RESERVE | PAGES_64K, GRAPHICS, PAGE_NOACCESS) as usize;
        // Every 4 KiB page of `n` pages from `first` on, as a thread that reads them all.
        let touch = |first: usize, n: usize| {
            for page in (at + first * PAGE..at + (first + n) * PAGE).step_by(4096) {
                // SAFETY: committed pages of the test's own.
                unsafe { (page as *mut u64).write_volatile((page as *const u64).read_volatile() + 1) };
            }
        };
        for round in 0..3 {
            for (what, join) in [("joined", 1), ("not joined", 2)] {
                JOIN.store(join, Ordering::Relaxed);
                let (mut calls, mut touched) = (0.0, 0.0);
                for k in 0..N {
                    let began = Instant::now();
                    assert!(!XMemMapPhysicalPages((at + k * PAGE) as *mut c_void, 1, &pages[k]).is_null());
                    calls += began.elapsed().as_nanos() as f64;
                    touch(k, 1);
                }
                let began = Instant::now();
                touch(0, N);
                touched += began.elapsed().as_nanos() as f64;
                println!(
                    "{what}, round {round}: {N} pages mapped one by one, {:.1} us a call; all touched again, {:.1} us a page",
                    calls / N as f64 / 1e3,
                    touched / N as f64 / 1e3
                );
                // Runs of 4 pages cleared, then given other pages, in a pool in use.
                let (mut calls, mut touched, mut n) = (0.0, 0.0, 0);
                let mut other = N;
                for k in 0..400 {
                    let first = k * 613 % (N - 16);
                    let run = (at + first * PAGE) as *mut c_void;
                    let began = Instant::now();
                    assert!(!XMemMapPhysicalPages(run, 4, std::ptr::null()).is_null());
                    assert!(!XMemMapPhysicalPages(run, 4, &pages[other]).is_null());
                    calls += began.elapsed().as_nanos() as f64;
                    other = N + (other - N + 4) % (N - 4);
                    // What lies around it, which nobody asked to change.
                    let began = Instant::now();
                    touch(first.saturating_sub(32), 32.min(first));
                    touch(first + 4, 12);
                    touched += began.elapsed().as_nanos() as f64;
                    n += 1;
                }
                println!(
                    "{what}, round {round}: 4 pages exchanged, {:.1} us the two calls; the memory around them touched, {:.1} us",
                    calls / f64::from(n) / 1e3,
                    touched / f64::from(n) / 1e3
                );
                assert!(!XMemMapPhysicalPages(at as *mut c_void, N, std::ptr::null()).is_null());
            }
        }
        JOIN.store(0, Ordering::Relaxed);
        XMemFreePhysicalPages(2 * N, pages.as_ptr());
        // SAFETY: the reservation made here, all placeholders again.
        unsafe { VirtualFree(at as *mut c_void, 0, MEM_RELEASE) };
    }

    /// `XMemAllocDefault` blocks count while they live.
    #[test]
    fn title_memory_counts_default_allocator_blocks() {
        let before = HEAP_BYTES.load(Ordering::Relaxed);
        let block = XMemAllocDefault(1000, 0);
        assert!(!block.is_null());
        assert!(HEAP_BYTES.load(Ordering::Relaxed) >= before + 1000);
        XMemFreeDefault(block, 0);
        assert_eq!(HEAP_BYTES.load(Ordering::Relaxed), before);
    }

    /// Byte counters saturate instead of wrapping: adding past the top
    /// stays there, and subtracting past zero (a second free of a block
    /// already accounted) stops at zero, so usage is never read as a
    /// huge figure from a wrapped counter.
    #[test]
    fn byte_counters_saturate_instead_of_wrapping() {
        assert_eq!(saturating_add_bytes(5, 3), 8);
        assert_eq!(saturating_add_bytes(usize::MAX - 1, 1), usize::MAX);
        assert_eq!(saturating_add_bytes(usize::MAX, 1), usize::MAX);
        assert_eq!(saturating_sub_bytes(5, 3), 2);
        assert_eq!(saturating_sub_bytes(3, 5), 0);
        assert_eq!(saturating_sub_bytes(0, 1), 0);

        let full = AtomicUsize::new(usize::MAX);
        counter_add(&full, 1);
        assert_eq!(full.load(Ordering::Relaxed), usize::MAX);

        let counter = AtomicUsize::new(1000);
        counter_sub(&counter, 1000);
        assert_eq!(counter.load(Ordering::Relaxed), 0);
        // The second free counts nothing more: the balance stays at zero.
        counter_sub(&counter, 1000);
        assert_eq!(counter.load(Ordering::Relaxed), 0);
    }

    /// The figures told to the title saturate in both directions: the
    /// used sum stops at the top, and a transferred figure larger than
    /// the budgets (a `standard` since shrunk) leaves a limit of zero.
    #[test]
    fn title_figures_saturate_instead_of_wrapping() {
        assert_eq!(title_used_total(1, 2, 3), 6);
        assert_eq!(title_used_total(usize::MAX - 1, 1, 1), usize::MAX);
        assert_eq!(title_used_total(usize::MAX, 1, 1), usize::MAX);
        assert_eq!(title_limit_bytes(10, 5, 3), 12);
        assert_eq!(title_limit_bytes(10, 5, 15), 0);
        assert_eq!(title_limit_bytes(10, 5, 20), 0);
        assert_eq!(title_limit_bytes(usize::MAX, 1, 0), usize::MAX);
        assert_eq!(title_limit_bytes(usize::MAX, usize::MAX, usize::MAX), 0);
    }

    /// Only a header [`layout`] could have written is accepted at a
    /// free: its alignments and sizes, and no other.
    #[test]
    fn only_headers_an_allocation_writes_are_accepted_at_a_free() {
        assert!(header_layout(16, 16).is_some(), "a zero-size request at the least alignment");
        assert!(header_layout(1016, 16).is_some(), "1000 requested, plus the alignment");
        assert!(header_layout(1 << 31, 1 << 31).is_some(), "the greatest alignment");
        for (size, align) in [
            (16, 0),
            (16, 3),
            (24, 8),
            (16, 1 << 32),
            (8, 16),
            (16, 32),
            (usize::MAX, 16),
        ] {
            assert!(header_layout(size, align).is_none(), "size {size}, align {align}");
        }
    }

    /// A reservation of `PAGES` placeholder pages cut at `cuts` (pages from
    /// its start), with the placeholders `known` (start and length in
    /// pages) believed, and a view mapped in place of the placeholder that
    /// starts at page `view`: its base and the beliefs.
    fn placeholders_cut(cuts: &[usize], known: &[(usize, usize)], view: Option<usize>) -> (usize, Physical) {
        // SAFETY: reserves a placeholder of our own.
        let base = unsafe {
            VirtualAlloc2(
                std::ptr::null_mut(),
                std::ptr::null(),
                PAGES * PAGE,
                MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                PAGE_NOACCESS,
                std::ptr::null_mut(),
                0,
            )
        } as usize;
        assert_ne!(base, 0);
        let mut from = 0;
        for &cut in cuts {
            // SAFETY: splits `[from, cut)` out of the placeholder that is the reservation's rest.
            let split = unsafe {
                VirtualFree((base + from * PAGE) as *mut c_void, (cut - from) * PAGE, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER)
            };
            assert_ne!(split, 0);
            if view == Some(from) {
                let len = (cut - from) * PAGE;
                // SAFETY: a section of our own, mapped in place of the
                // placeholder just split out; the view keeps the section.
                let mapped = unsafe {
                    let section =
                        CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE | SEC_RESERVE, 0, len as u32, std::ptr::null());
                    assert!(!section.is_null());
                    let mapped = MapViewOfFile3(
                        section,
                        GetCurrentProcess(),
                        (base + from * PAGE) as *const c_void,
                        0,
                        len,
                        MEM_REPLACE_PLACEHOLDER,
                        PAGE_READWRITE,
                        std::ptr::null_mut(),
                        0,
                    );
                    CloseHandle(section);
                    mapped
                };
                assert_eq!(mapped.Value as usize, base + from * PAGE);
            }
            from = cut;
        }
        let mut physical = Physical::default();
        for &(at, len) in known {
            physical.placeholders.0.insert(base + at * PAGE, len * PAGE);
        }
        (base, physical)
    }
    const PAGES: usize = 16;

    /// The placeholders (and a view in place of one) the system has over the
    /// reservation at `base` (start and length in pages), which are then
    /// released.
    fn placeholders_there(base: usize) -> Vec<(usize, usize)> {
        let (mut there, mut at) = (Vec::new(), base);
        while at < base + PAGES * PAGE {
            // SAFETY: a plain query of our own reservation.
            let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
            let got = unsafe { VirtualQueryEx(GetCurrentProcess(), at as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
            assert_ne!(got, 0);
            assert_eq!(info.AllocationBase as usize, at, "a placeholder starts where the one before ends");
            there.push(((at - base) / PAGE, info.RegionSize / PAGE));
            // SAFETY: releases a placeholder of our own, or takes our view away.
            let released = unsafe {
                if info.Type == windows_sys::Win32::System::Memory::MEM_MAPPED {
                    UnmapViewOfFile2(GetCurrentProcess(), MEMORY_MAPPED_VIEW_ADDRESS { Value: at as *mut c_void }, 0)
                } else {
                    VirtualFree(at as *mut c_void, 0, MEM_RELEASE)
                }
            };
            assert_ne!(released, 0);
            at += info.RegionSize;
        }
        there
    }

    /// `join` leaves what it left when it split both ends out every time
    /// (`join_split` with nothing spared, which is the body it had): the same
    /// answer, the same placeholders in the system and the same beliefs,
    /// whether the ends are known, unknown or wrongly believed, and where
    /// the range cannot be joined (it lies over a mapped view).
    #[test]
    fn a_join_that_spares_known_ends_leaves_what_both_splits_left() {
        type Case = (&'static str, &'static [usize], &'static [(usize, usize)], (usize, usize), Option<usize>);
        let cases: [Case; 10] = [
            ("a page joins the view lifted before it", &[2, 6], &[(2, 4)], (2, 5), None),
            ("a page joins the view lifted after it", &[7, 11], &[(7, 4)], (6, 5), None),
            ("a page between two views lifted", &[2, 6, 7, 10], &[(2, 4), (7, 3)], (2, 8), None),
            ("nothing known", &[], &[], (3, 5), None),
            ("pages taken away one by one", &[4, 5, 6, 7, 8], &[(4, 1), (5, 1), (6, 1), (7, 1)], (4, 4), None),
            ("a start wrongly believed", &[], &[(3, 2)], (3, 5), None),
            ("an end wrongly believed", &[2], &[(2, 6)], (2, 5), None),
            ("both ends wrongly believed", &[], &[(3, 2), (6, 2)], (3, 5), None),
            ("a view after the view lifted", &[2, 6, 8], &[(2, 4)], (2, 5), Some(6)),
            ("a view in a range with nothing known", &[4, 6], &[], (3, 5), Some(4)),
        ];
        for (what, cuts, known, (at, len), view) in cases {
            let after = |spare: bool| {
                let (base, mut physical) = placeholders_cut(cuts, known, view);
                let joined = if spare {
                    join(&mut physical, base + at * PAGE, len * PAGE)
                } else {
                    join_split(&mut physical, base + at * PAGE, len * PAGE, [false; 2])
                };
                let believed: Vec<(usize, usize)> =
                    physical.placeholders.0.iter().map(|(&start, &len)| ((start - base) / PAGE, len / PAGE)).collect();
                (joined, placeholders_there(base), believed)
            };
            let (spared, both) = (after(true), after(false));
            assert_eq!(spared, both, "{what}");
            assert_eq!(spared.0, view.is_none(), "{what}");
            // Joined: one placeholder of exactly the range, and known to be.
            assert_eq!(spared.1.contains(&(at, len)), spared.0, "{what}: the system's, {:?}", spared.1);
            assert_eq!(spared.2.contains(&(at, len)), spared.0, "{what}: believed, {:?}", spared.2);
        }
    }

    /// What `Placeholders::starts` and `ends` say of the placeholders known.
    #[test]
    fn placeholders_known_to_start_and_end() {
        let mut known = Placeholders::default();
        known.one(4 * PAGE, 2 * PAGE);
        assert!(known.starts(4 * PAGE) && known.ends(6 * PAGE));
        assert!(!known.starts(5 * PAGE) && !known.starts(6 * PAGE));
        assert!(!known.ends(4 * PAGE) && !known.ends(5 * PAGE) && !known.ends(7 * PAGE));
        known.one(6 * PAGE, PAGE);
        assert!(known.starts(6 * PAGE) && known.ends(6 * PAGE) && known.ends(7 * PAGE));
    }
}

/// The online engine's reads of title memory (`leonida_coop`, `reads.rs`) take their own faults, and handlers of this layer
/// serve the same faults for the title. Windows asks the one that was registered last first: each case is a process of its
/// own, with the two registered in one order or in the other.
#[cfg(test)]
mod watched_reads_tests {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::time::{Duration, Instant};

    use super::*;

    const CASE: &str = "LEONIDA_TEST_WATCHED_READS";
    const DONE: &str = "watched reads child done";
    const VIEW: usize = 8;

    fn reads(at: usize) -> Option<u64> {
        let mut bytes = [0; 8];
        leonida_coop::trainer::leonida_reads_watched(at, &mut bytes).then(|| u64::from_ne_bytes(bytes))
    }

    /// A change that takes `ms`: a read meanwhile waits until it is over, and finds what is there. One that seems to have no
    /// end is not waited for by a thousand reads one after another, and once it is over what they did not find is there at once.
    fn a_read_during_a_change_of(ms: u64) {
        let ends = ms < 250;
        // SAFETY: new address space, with nothing in it as yet: so it is while a view is away.
        let at = unsafe { VirtualAlloc(std::ptr::null(), PAGE, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(at, 0);
        let [away, over] = [(); 2].map(|()| std::sync::Barrier::new(2));
        std::thread::scope(|on| {
            on.spawn(|| {
                let change = leonida_gpu::title_memory_remapping(at, PAGE);
                away.wait();
                std::thread::sleep(Duration::from_millis(ms));
                // SAFETY: the page reserved above; it is back before the change is over.
                unsafe {
                    assert!(!VirtualAlloc(at as *const c_void, PAGE, MEM_COMMIT, PAGE_READWRITE).is_null());
                    (at as *mut u64).write(77);
                }
                drop(change);
                over.wait();
            });
            away.wait();
            let began = Instant::now();
            if ends {
                assert_eq!(reads(at), Some(77));
                assert!(began.elapsed() >= Duration::from_millis(ms / 2), "{:?}", began.elapsed());
            } else {
                assert!((0..1_000).all(|_| reads(at).is_none()));
                assert!(began.elapsed() < Duration::from_millis(ms), "{:?}", began.elapsed());
            }
            over.wait();
            assert_eq!(reads(at), Some(77));
        });
    }

    /// Registers the engine's handler.
    fn engine_reads() {
        let ours = 0x5EA5_u64;
        assert_eq!(reads(&raw const ours as usize), Some(ours));
    }

    fn state(at: usize) -> u32 {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: a query of our own address space into a value of ours.
        unsafe { VirtualQueryEx(GetCurrentProcess(), at as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
        info.State
    }

    /// A view of some pages in one, each marked with its place; and pages to put in the place of the first.
    fn a_view() -> (usize, [usize; VIEW], usize) {
        let at = XMemVirtualAlloc(std::ptr::null_mut(), VIEW * PAGE, MEM_RESERVE | PAGES_64K, GRAPHICS, PAGE_NOACCESS) as usize;
        assert_ne!(at, 0);
        let (mut pages, mut other, mut count, mut one) = ([0; VIEW], [0; 1], VIEW, 1);
        assert_eq!(XMemAllocatePhysicalPages(0, &mut count, pages.as_mut_ptr()), 1);
        assert_eq!(XMemAllocatePhysicalPages(0, &mut one, other.as_mut_ptr()), 1);
        assert!(!XMemMapPhysicalPages(at as *mut c_void, VIEW, pages.as_ptr()).is_null());
        (at, pages, other[0])
    }

    /// One thread changes the first page of a view, which takes the whole view away and maps it again, all the time; this one
    /// reads the others, which do not change. How often it found nothing, and how often it read.
    fn reads_beside_changes(nothing_is_enough: bool) -> (u32, u32) {
        let (at, pages, other) = a_view();
        for k in 1..VIEW {
            // SAFETY: a page just mapped there, read-write.
            unsafe { ((at + k * PAGE) as *mut u64).write(0x1000 + k as u64) };
        }
        let over = AtomicBool::new(false);
        let (mut nothing, mut read) = (0, 0);
        std::thread::scope(|on| {
            on.spawn(|| {
                while !over.load(Relaxed) {
                    assert!(!XMemMapPhysicalPages(at as *mut c_void, 1, &other).is_null());
                    assert!(!XMemMapPhysicalPages(at as *mut c_void, VIEW, pages.as_ptr()).is_null());
                }
            });
            let began = Instant::now();
            while began.elapsed() < Duration::from_millis(1_500) && !(nothing_is_enough && nothing > 0) {
                for k in 1..VIEW {
                    match reads(at + k * PAGE) {
                        Some(is) => assert_eq!(is, 0x1000 + k as u64),
                        None => nothing += 1,
                    }
                    read += 1;
                }
            }
            over.store(true, Relaxed);
        });
        (nothing, read)
    }

    /// The first page of a view changes all the time, which takes the whole view away and maps it again. Threads that write in
    /// its other pages meanwhile find there what they wrote last, every time.
    #[test]
    fn no_write_beside_a_change_is_lost() {
        /// Threads in each page, every one with a word of its own.
        const EACH: usize = 4;
        let (at, pages, other) = a_view();
        let over = AtomicBool::new(false);
        let wrong = std::thread::scope(|on| {
            let writers: Vec<_> = (EACH..VIEW * EACH)
                .map(|k| {
                    let over = &over;
                    on.spawn(move || {
                        let word = (at + k / EACH * PAGE + k % EACH * 64) as *mut u64;
                        let (mut wrong, mut n) = (0, 0);
                        // SAFETY: here and below, this thread's own word, in a page that stays the title's; a fault in a
                        // change is waited out by the layer's handler.
                        unsafe { word.write_volatile(n) };
                        while !over.load(Relaxed) {
                            // Asleep in between: the threads come at any moment of a change, and do not all wait in the
                            // handler from its start on. (And they leave the processors to the tests beside this one.)
                            std::thread::sleep(Duration::from_micros((n * 37 + k as u64 * 101) % 128));
                            // Read a round later, not at once: a write that went to the empty memory is still there until
                            // the section's page is back.
                            wrong += u32::from(unsafe { word.read_volatile() } != n);
                            n += 1;
                            unsafe { word.write_volatile(n) };
                        }
                        wrong
                    })
                })
                .collect();
            let began = Instant::now();
            while began.elapsed() < Duration::from_millis(1_500) {
                assert!(!XMemMapPhysicalPages(at as *mut c_void, 1, &other).is_null());
                assert!(!XMemMapPhysicalPages(at as *mut c_void, VIEW, pages.as_ptr()).is_null());
            }
            over.store(true, Relaxed);
            writers.into_iter().map(|w| w.join().unwrap()).sum::<u32>()
        });
        assert_eq!(wrong, 0, "reads that did not find what was written last");
    }

    /// Runs only as a process of its own ([`the_engines_reads_and_the_layers_handlers`]).
    #[test]
    fn watched_reads_child() {
        let Ok(case) = std::env::var(CASE) else { return };
        let (what, engine_first) = case.split_once(", ").map(|(what, order)| (what, order == "the engine first")).unwrap();
        if matches!(what, "a view that changes" | "a long change") {
            leonida_coop::trainer::leonida_memory_comes_back(leonida_gpu::title_memory_comes_back);
        }
        if engine_first {
            engine_reads();
        }
        match what {
            "a long change" => {
                a_view();
                engine_reads();
                a_read_during_a_change_of(100);
                a_read_during_a_change_of(1_500);
            }
            "a view that changes" | "a view that changes and nobody says so" => {
                // (The first change registers the runtime's handler.)
                a_view();
                engine_reads();
                let told = what == "a view that changes";
                let (nothing, read) = reads_beside_changes(!told);
                println!("{case}: nothing {nothing} times of {read}");
                assert_eq!(nothing == 0, told || engine_first, "{nothing} of {read}");
            }
            "the alias pool" => {
                const POOL: usize = 3;
                alias_pool_pages(POOL);
                engine_reads();
                let at = XMemVirtualAlloc(std::ptr::null_mut(), POOL * PAGE, MEM_RESERVE | PAGES_64K, GRAPHICS, PAGE_NOACCESS) as usize;
                let (mut pages, mut count) = ([0; POOL], POOL);
                assert_eq!(XMemAllocatePhysicalPages(0, &mut count, pages.as_mut_ptr()), 1);
                assert!(!XMemMapPhysicalPages(at as *mut c_void, POOL, pages.as_ptr()).is_null());
                assert_eq!(state(at), MEM_RESERVE, "the pool has no memory");
                assert_eq!((reads(at + 8), state(at)), (None, MEM_RESERVE), "and takes none for a pointer that leads there");
                // SAFETY: the pool's handler commits the page for whoever else touches it.
                assert_eq!((unsafe { (at as *const u64).read_volatile() }, state(at)), (0, MEM_COMMIT));
            }
            "the heap on demand" => {
                // SAFETY: new address space.
                let at = unsafe { VirtualAlloc(std::ptr::null(), 4 * PAGE, MEM_RESERVE, PAGE_READWRITE) } as usize;
                assert_ne!(at, 0);
                leonida_gpu::wcdemand::reserved(at, 4 * PAGE, PAGE_READWRITE);
                engine_reads();
                assert_eq!((reads(at + 8), state(at)), (None, MEM_RESERVE));
                // SAFETY: the heap's handler commits the page for whoever else touches it.
                assert_eq!((unsafe { (at as *const u64).read_volatile() }, state(at)), (0, MEM_COMMIT));
            }
            _ => panic!("{case}"),
        }
        println!("{DONE}");
    }

    #[test]
    fn the_engines_reads_and_the_layers_handlers() {
        let mut failed = Vec::new();
        for what in ["a view that changes", "a view that changes and nobody says so", "a long change", "the alias pool", "the heap on demand"] {
            for order in ["the engine first", "the layer first"] {
                // (The layer's own handler waits for as long as it takes, whatever that is.)
                if (what, order) == ("a long change", "the engine first") {
                    continue;
                }
                let out = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "modules::xmem::watched_reads_tests::watched_reads_child", "--nocapture"])
                    .env(CASE, format!("{what}, {order}"))
                    .output()
                    .unwrap();
                let (text, errors) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
                if !out.status.success() || !text.contains(DONE) {
                    failed.push(format!("{what}, {order}: {text}{errors}"));
                }
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }
}
