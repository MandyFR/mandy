//! The title's write-combined heap, committed as it is used (`LEONIDA_WC_ON_DEMAND=1`, off by default).
//!
//! Ported from CNF-Larp `crates/larp-gpu/src/wcdemand.rs` and the hooks of `apps/larp/src/hooks.rs`
//! (`wc_heap_alloc`, `wc_heap_free`, `capacities`; GPL-3.0-or-later, ported with Moon's leave).
//!
//! The title commits the whole heap at start (the console's size for it) and its allocator hands out ranges of
//! it. On a PC that is commit charge the process never touches: on a card of 32 GB the system's commit left
//! fell to 4.8 GB (`docs/windows-memory.md`). Here the heap is only reserved ([`on_demand`], asked by
//! `XMemVirtualAlloc`, which leaves out `MEM_COMMIT`), and two entries of the title's allocator class are
//! detoured ([`place`], `detour.rs`: the build's hash and the entries' first bytes are compared before
//! anything is written): the pages of an allocation are committed when the allocator hands it out
//! ([`allocated`]), and when it is freed the pages no live neighbour shares are given back ([`freeing`]).
//! The process then holds what the title has allocated, not the console's worst case. The size the title is
//! given is not changed (CNF's larger heap is not ported here).
//!
//! The pages are given back before the allocator hears of the free: until then no other allocation can be
//! handed their range.
//!
//! On the console a freed range stays readable. An access of the heap outside a live allocation (the title's
//! after a free, or the host's copy of title memory that reads a range just freed) faults; the handler commits
//! the page and has the instruction run again, and the count is in the journal line. A page committed that way
//! stays until the heap's range is allocated and freed again.
//!
//! Untested in a run: the switch is off. A tester watches `committed`, `peak` and `faults` in the line
//! `write-combined heap` (every 10 s), and the process's commit (`Game RAM`) against the same run without it.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_DECOMMIT, VirtualAlloc, VirtualFree};

/// `LEONIDA_WC_ON_DEMAND=1`: the write-combined heap committed as the title allocates from it.
pub const WC_ON_DEMAND_ENV: &str = "LEONIDA_WC_ON_DEMAND";

/// The host's page.
const PAGE: usize = 4096;

/// The arguments of the title's `XMemVirtualAlloc` for that heap: its kind, flags and protection.
const WC_HEAP: (u32, u64, u32) = (0x2000_3000, 0x283, 0x2404);

/// The build's places (1.0.2.1), from CNF-Larp's table for the same executable (BLAKE3 `b99f876b74d4a77f...`),
/// RVAs and first bytes only: `g_mem_wc_heap_allocator`, the allocator object of that heap, and the two
/// entries of its class, `xmem_extheap_alloc_vfn(allocator, size, align) -> address` (0 when no range fits) and
/// `xmem_extheap_free_vfn(allocator, address)`. The entries are the heap's and the ray-tracing structure arena's
/// alike, so the hooks check the allocator object.
const ALLOCATOR_RVA: usize = 0x71C_2808;
/// Four pushes and the frame's allocation.
const ALLOC: (usize, &[u8]) = (0x221_A620, &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28]);
/// Three pushes and the frame's allocation.
const FREE: (usize, &[u8]) = (0x53E_A000, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20]);

/// The title's allocator object for the heap, 0 until armed.
static ALLOCATOR: AtomicUsize = AtomicUsize::new(0);
/// The heap's reservation `[base, end)` and the protection its pages are committed with, zeros until
/// [`reserved`].
static RANGE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static PROTECT: AtomicUsize = AtomicUsize::new(0);
/// Live allocations by address: their lengths.
static LIVE: Mutex<BTreeMap<usize, usize>> = Mutex::new(BTreeMap::new());
/// Bytes committed now, the most, pages the handler committed, commits the host refused.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// When the line was last said, in milliseconds since the first call.
static SAID_AT: AtomicU64 = AtomicU64::new(0);

/// `xmem_extheap_alloc_vfn` and `xmem_extheap_free_vfn` as they were.
static ALLOC_AS_WAS: AtomicUsize = AtomicUsize::new(0);
static FREE_AS_WAS: AtomicUsize = AtomicUsize::new(0);

/// Whether the switch asks for the heap on demand.
fn asked() -> bool {
    std::env::var_os(WC_ON_DEMAND_ENV).is_some_and(|v| v != "0")
}

/// The pages `[from, to)` an allocation of `len` bytes at `at` takes (a page two allocations share is in both).
fn pages_of(at: usize, len: usize) -> (usize, usize) {
    let len = len.max(1);
    (at & !(PAGE - 1), (at + len).next_multiple_of(PAGE))
}

/// The pages `[from, to)` that freeing the allocation at `at` of `len` bytes gives back: those of it no live
/// neighbour (`live`, without it) shares. `None` if there are none.
fn release_span(live: &BTreeMap<usize, usize>, at: usize, len: usize) -> Option<(usize, usize)> {
    let below = live.range(..at).next_back().map_or(0, |(&a, &n)| a + n);
    let above = live.range(at..).next().map_or(usize::MAX, |(&a, _)| a);
    let (page_from, page_to) = pages_of(at, len);
    let from = page_from.max(below.next_multiple_of(PAGE));
    let to = page_to.min(above & !(PAGE - 1));
    (from < to).then_some((from, to))
}

/// In place of `xmem_extheap_alloc_vfn(allocator, size, align)`: the function as it was, then the pages of
/// what it handed out are committed if the allocator is the heap's.
extern "system" fn alloc_hook(allocator: u64, size: u64, align: u64) -> u64 {
    // SAFETY: the function as it was, set before the detour was written.
    let original: extern "system" fn(u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ALLOC_AS_WAS.load(Relaxed)) };
    let at = original(allocator, size, align);
    allocated(allocator as usize, at as usize, size as usize);
    at
}

/// In place of `xmem_extheap_free_vfn(allocator, address)`: the pages only this allocation holds are given
/// back, then the function as it was.
extern "system" fn free_hook(allocator: u64, at: u64) -> u64 {
    freeing(allocator as usize, at as usize);
    // SAFETY: the function as it was, set before the detour was written.
    let original: extern "system" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(FREE_AS_WAS.load(Relaxed)) };
    original(allocator, at)
}

/// Places the detours for the image mapped at `base` whose original BLAKE3 is `hash`, when
/// [`WC_ON_DEMAND_ENV`] asks and the build is 1.0.2.1: both entries or none (the alloc's goes first: alone
/// it commits pages that are committed already). Returns whether the heap is now on demand.
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title code is running yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !asked() {
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("{WC_ON_DEMAND_ENV}: not the 1.0.2.1 executable; the heap stays the title's own commit");
        return false;
    }
    let mut placed = true;
    for (what, (rva, entry), hook, as_was) in [
        ("xmem_extheap_alloc_vfn", ALLOC, alloc_hook as *const () as usize, &ALLOC_AS_WAS),
        ("xmem_extheap_free_vfn", FREE, free_hook as *const () as usize, &FREE_AS_WAS),
    ] {
        if !placed {
            break;
        }
        // SAFETY: the table is for this image (its hash), mapped at `base`; the entry's bytes are compared
        // by `detour` before it writes; no title code runs yet.
        if let Err(e) = unsafe { crate::detour::detour(base + rva, entry, &[], hook, as_was) } {
            tracing::warn!(what, rva = format_args!("{rva:#x}"), "{WC_ON_DEMAND_ENV}: hook not placed: {e}");
            placed = false;
        }
    }
    if placed {
        ALLOCATOR.store(base + ALLOCATOR_RVA, Relaxed);
        tracing::info!("{WC_ON_DEMAND_ENV}: write-combined heap reserved, committed as the title allocates from it");
    } else if ALLOC_AS_WAS.load(Relaxed) != 0 {
        // The alloc's detour went in and the free's did not: committing and never giving back is the
        // title's own commit growing, which is harmless; say it.
        tracing::warn!("{WC_ON_DEMAND_ENV}: only the allocation's hook is in: pages are committed and never given back");
        ALLOCATOR.store(base + ALLOCATOR_RVA, Relaxed);
        placed = true;
    }
    placed
}

/// Whether a reservation with these arguments of `XMemVirtualAlloc` is the heap's and is to be made
/// without its commit.
pub fn on_demand(kind: u32, flags: u64, protect: u32) -> bool {
    ALLOCATOR.load(Relaxed) != 0 && (kind, flags, protect) == WC_HEAP
}

/// The heap was reserved at `[base, base + len)`, its pages to be committed with the host protection
/// `protect`.
pub fn reserved(base: usize, len: usize, protect: u32) {
    PROTECT.store(protect as usize, Relaxed);
    RANGE[1].store(base + len, Relaxed);
    RANGE[0].store(base, Relaxed);
    install();
}

fn in_range(at: usize) -> bool {
    let base = RANGE[0].load(Relaxed);
    base != 0 && base <= at && at < RANGE[1].load(Relaxed)
}

fn live() -> std::sync::MutexGuard<'static, BTreeMap<usize, usize>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The allocator object `allocator` handed out `[at, at + len)`: its pages are committed before the caller
/// has the address.
pub fn allocated(allocator: usize, at: usize, len: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let len = len.max(1);
    let (from, to) = pages_of(at, len);
    let mut live = live();
    live.insert(at, len);
    // SAFETY: pages of the heap's reservation; committing a committed page leaves it as it is.
    let done = unsafe { VirtualAlloc(from as *const _, to - from, MEM_COMMIT, PROTECT.load(Relaxed) as u32) };
    if done.is_null() {
        let error = std::io::Error::last_os_error();
        COUNTS[3].fetch_add(1, Relaxed);
        tracing::error!(at = format_args!("{at:#x}"), len, %error, "write-combined heap: an allocation's pages could not be committed");
        return;
    }
    let now = COUNTS[0].fetch_add((to - from) as u64, Relaxed) + (to - from) as u64;
    COUNTS[1].fetch_max(now, Relaxed);
    drop(live);
    say();
}

/// The allocator object `allocator` is about to free the allocation at `at`: the pages no live neighbour
/// shares are given back.
pub fn freeing(allocator: usize, at: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let mut live = live();
    let Some(len) = live.remove(&at) else {
        return;
    };
    let (page_from, page_to) = pages_of(at, len);
    // What the commit counted and this does not give back stays counted with the neighbours that share it: the
    // figure is pages, not bytes asked for, and a page two allocations share was counted by each.
    let counted = (page_to - page_from) as u64;
    let _ = COUNTS[0].fetch_update(Relaxed, Relaxed, |n| Some(n.saturating_sub(counted)));
    if let Some((from, to)) = release_span(&live, at, len) {
        // SAFETY: whole pages of the heap's reservation that no live allocation reaches; the allocator has not
        // freed the range yet, so none is handed it meanwhile.
        unsafe { VirtualFree(from as *mut _, to - from, MEM_DECOMMIT) };
    }
}

/// The journal line, at most every 10 s, from [`allocated`].
fn say() {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let ms = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
    let before = SAID_AT.load(Relaxed);
    if ms.saturating_sub(before) < 10_000 || SAID_AT.compare_exchange(before, ms, Relaxed, Relaxed).is_err() {
        return;
    }
    tracing::info!(
        committed_mb = COUNTS[0].load(Relaxed) >> 20,
        peak_mb = COUNTS[1].load(Relaxed) >> 20,
        faults = COUNTS[2].load(Relaxed),
        refused = COUNTS[3].load(Relaxed),
        "write-combined heap (on demand): pages committed for live allocations, the most, pages the handler committed \
         for an access outside one, commits the host refused"
    );
}

/// Installs the handler for an access of the heap outside a live allocation, once.
fn install() {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn outside(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != EXCEPTION_ACCESS_VIOLATION as NTSTATUS || r.NumberParameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let (what, at) = (r.ExceptionInformation[0], r.ExceptionInformation[1]);
        if what > 1 || !in_range(at) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let page = at & !(PAGE - 1);
        // SAFETY: a page of the heap's reservation. No lock is taken: a free giving the same page back at this
        // moment leaves it to fault once more.
        if unsafe { VirtualAlloc(page as *const _, PAGE, MEM_COMMIT, PROTECT.load(Relaxed) as u32) }.is_null() {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        if COUNTS[2].fetch_add(1, Relaxed) < 8 {
            tracing::warn!(
                at = format_args!("{at:#x}"),
                code = format_args!("{:#x}", r.ExceptionAddress as usize),
                write = what == 1,
                "write-combined heap: an access outside a live allocation, its page committed"
            );
        }
        EXCEPTION_CONTINUE_EXECUTION
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: a handler that reads the record it is given and commits memory of ours; first in line, it
    // leaves every other fault to the handlers after it.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(outside));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_allocation_takes_the_pages_it_touches() {
        assert_eq!(pages_of(0x10_0000, 1), (0x10_0000, 0x10_1000));
        assert_eq!(pages_of(0x10_0ff0, 0x20), (0x10_0000, 0x10_2000));
        assert_eq!(pages_of(0x10_0000, 0), (0x10_0000, 0x10_1000));
    }

    #[test]
    fn a_free_alone_gives_all_its_pages_back() {
        let live = BTreeMap::new();
        assert_eq!(release_span(&live, 0x10_0000, 0x3000), Some((0x10_0000, 0x10_3000)));
    }

    #[test]
    fn a_shared_page_stays_with_its_neighbour() {
        // Below: [0x10_0000, 0x10_0800) shares the first page; above starts inside the last page.
        let mut live = BTreeMap::new();
        live.insert(0x10_0000, 0x800);
        live.insert(0x10_3800, 0x100);
        assert_eq!(release_span(&live, 0x10_0800, 0x3000), Some((0x10_1000, 0x10_3000)));
    }

    #[test]
    fn a_free_inside_a_shared_page_gives_nothing() {
        let mut live = BTreeMap::new();
        live.insert(0x10_0000, 0x400);
        live.insert(0x10_0c00, 0x400);
        assert_eq!(release_span(&live, 0x10_0400, 0x800), None);
    }

    #[test]
    fn the_heap_is_asked_for_only_with_its_arguments_and_an_armed_allocator() {
        // Not armed in a test run: nothing is on demand, whatever the arguments.
        assert!(!on_demand(WC_HEAP.0, WC_HEAP.1, WC_HEAP.2));
    }

    #[test]
    fn the_hooks_check_the_allocator_and_the_range() {
        // Nothing armed or reserved: both ignore every call.
        allocated(1, 0x1000, 8);
        freeing(1, 0x1000);
        assert!(live().is_empty());
        assert!(!in_range(0x1000));
    }
}
