
//! The title's write-combined heap, committed as it is used (`LEONIDA_WC_ON_DEMAND=1`, off by default).
//!
//! The title commits the whole heap at start (the console's size for it) and its allocator hands out ranges of
//! it. On a PC that is commit charge the process never touches: on a card of 32 GB the system's commit left
//! fell to 4.8 GB (`docs/windows-memory.md`). Here the heap is only reserved ([`on_demand`], asked by
//! `XMemVirtualAlloc`, which leaves out `MEM_COMMIT`), and two entries of the title's allocator class are
//! detoured ([`place`], `detour.rs`: the build's hash and the entries' first bytes are compared before
//! anything is written): the pages of an allocation are committed when the allocator hands it out
//! ([`allocated`]), and when it is freed the pages no live neighbour shares are given back ten seconds later
//! ([`freeing`], `reap`: the host's deferred copies of title memory read a range after the title's free until
//! their lists are done).
//! The process then holds what the title has allocated, not the console's worst case. The size the title is
//! given is not changed (a larger heap is not done here).
//!
//! The system calls are made under one lock of their own, never under the map of live allocations, and the
//! first and last page of a freed span stay committed (an allocator may write a header into a page it shares).
//!
//! On the console a freed range stays readable. An access of the heap outside a live allocation (the title's
//! after a free, or the host's copy of title memory that reads a range just freed) faults; the handler commits
//! the page and has the instruction run again, and the count is in the journal line. Only a page that is
//! reserved and not committed is the handler's: a read-only guard of `watch.rs` or a fault of `safecopy` on
//! a committed page goes on to its own handler. A read of a freed range that was given back is counted apart
//! (`read_faults`). A page committed that way
//! stays until the heap's range is allocated and freed again.
//!
//! Untested in a run: the switch is off. A tester watches `committed`, `peak` and `faults` in the line
//! `write-combined heap` (every 10 s), and the process's commit (`Game RAM`) against the same run without it.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_DECOMMIT, VirtualAlloc, VirtualFree};

/// `LEONIDA_WC_ON_DEMAND=1`: the write-combined heap committed as the title allocates from it.
pub const WC_ON_DEMAND_ENV: &str = "LEONIDA_WC_ON_DEMAND";

/// The host's page.
const PAGE: usize = 4096;

/// The arguments of the title's `XMemVirtualAlloc` for that heap: its kind, flags and protection.
const WC_HEAP: (u32, u64, u32) = (0x2000_3000, 0x283, 0x2404);

/// The build's places (1.0.2.1), from another port's table for the same executable (BLAKE3 `b99f876b74d4a77f...`),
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
/// Bytes committed now, the most, pages the handler committed, commits the host refused, reads among the pages
/// the handler committed.
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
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
    let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
    allocated(allocator as usize, at as usize, size as usize);
    at
}

/// In place of `xmem_extheap_free_vfn(allocator, address)`: the pages only this allocation holds are given
/// back, then the function as it was.
extern "system" fn free_hook(allocator: u64, at: u64) -> u64 {
    {
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        freeing(allocator as usize, at as usize);
    }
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
    // Under `LEONIDA_EVENT_MEMORY` the application detours these two entries for the GPU layer's books
    // (`leonida_gpu::wcdemand`): one book of the heap, so these are not placed.
    if crate::heap_events::asked() {
        tracing::info!("{WC_ON_DEMAND_ENV}: not placed: the event memory's detours of the allocator's entries keep the heap on demand ({})", crate::heap_events::EVENT_MEMORY_ENV);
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

/// Serializes the commits and decommits against each other: an allocation inserts itself into [`LIVE`] and
/// commits under it, and the reaper works out what it gives back and gives it back under it, so a page a
/// neighbour has just been handed is never decommitted after the neighbour's commit. The `LIVE` map's own lock
/// is held only for the map, never across a system call.
static PAGES: Mutex<()> = Mutex::new(());
/// Frees waiting to give their pages back: when, the address, the length.
static PENDING: Mutex<VecDeque<(u64, usize, usize)>> = Mutex::new(VecDeque::new());
/// How long a freed allocation's pages stay committed. The host's copies of title memory (the shadow of a
/// buffer, a texture's upload) are read after the title's free until the lists that use them are done, which
/// takes a few frames; this is far past that, and a freed range handed out again in the meantime just keeps its
/// pages.
const DEFER_MS: u64 = 10_000;
/// Pages kept at each end of a freed span: an allocator may write a header of a range it is about to hand out
/// into a page this free shares, before the caller has the address and before it is live here.
const EDGE: usize = PAGE;

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

/// The allocator object `allocator` handed out `[at, at + len)`: its pages are committed before the caller
/// has the address.
pub fn allocated(allocator: usize, at: usize, len: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let len = len.max(1);
    let (from, to) = pages_of(at, len);
    {
        let _pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
        live().insert(at, len);
        // SAFETY: pages of the heap's reservation; committing a committed page leaves it as it is.
        let done = unsafe { VirtualAlloc(from as *const _, to - from, MEM_COMMIT, PROTECT.load(Relaxed) as u32) };
        if done.is_null() {
            COUNTS[3].fetch_add(1, Relaxed);
            LAST_ERROR.store(std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as usize, Relaxed);
        } else {
            let now = COUNTS[0].fetch_add((to - from) as u64, Relaxed) + (to - from) as u64;
            COUNTS[1].fetch_max(now, Relaxed);
        }
    }
    reap();
    say();
}

/// The allocator object `allocator` is about to free the allocation at `at`: its pages are given back
/// [`DEFER_MS`] later, those no live neighbour shares then.
pub fn freeing(allocator: usize, at: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let Some(len) = live().remove(&at) else {
        return;
    };
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).push_back((now_ms(), at, len));
}

/// Gives back the pages of the frees that have waited [`DEFER_MS`], by whole pages no live allocation reaches
/// (and not the [`EDGE`] pages of the span). Skipped when another thread is at it.
fn reap() {
    let Ok(_pages) = PAGES.try_lock() else { return };
    loop {
        let due = {
            let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
            match pending.front() {
                Some(&(when, at, len)) if now_ms().saturating_sub(when) >= DEFER_MS => {
                    pending.pop_front();
                    Some((at, len))
                }
                _ => None,
            }
        };
        let Some((at, len)) = due else { return };
        // What a later free still waits to give back covers its pages as a live allocation does: an
        // allocation taken and freed again inside the delay has its own.
        let mut held = live().clone();
        for &(_, a, n) in PENDING.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            held.entry(a).or_insert(n);
        }
        let span = release_span(&held, at, len).and_then(|(from, to)| trim_edges(from, to));
        if let Some((from, to)) = span {
            // SAFETY: whole pages of the heap's reservation that no live allocation reaches; `PAGES` is held,
            // so no allocation is committing meanwhile.
            unsafe { VirtualFree(from as *mut _, to - from, MEM_DECOMMIT) };
            let _ = COUNTS[0].fetch_update(Relaxed, Relaxed, |n| Some(n.saturating_sub((to - from) as u64)));
        }
    }
}

/// `[from, to)` less [`EDGE`] at each end; `None` if nothing is left.
fn trim_edges(from: usize, to: usize) -> Option<(usize, usize)> {
    (to > from && to - from > 2 * EDGE).then_some((from + EDGE, to - EDGE))
}

/// Sets a page committed that faulted while only reserved. Returns whether it was: a page in any other state
/// (committed with a protection the title or `watch.rs` set, for one) is not this module's fault to mend.
fn recover_page(at: usize, protect: u32) -> bool {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, MEM_RESERVE, VirtualQuery};
    let page = at & !(PAGE - 1);
    // SAFETY: a query of the address space; the record is ours.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let got = unsafe { VirtualQuery(page as *const _, &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
    if got == 0 || info.State != MEM_RESERVE {
        return false;
    }
    // SAFETY: a page of the heap's reservation.
    !unsafe { VirtualAlloc(page as *const _, PAGE, MEM_COMMIT, protect) }.is_null()
}

static LAST_ERROR: AtomicUsize = AtomicUsize::new(0);
/// The first accesses outside a live allocation: address, instruction, write (1) or read (0); said by [`say`].
static EVENTS: [[AtomicUsize; 3]; 8] = [const { [const { AtomicUsize::new(0) }; 3] }; 8];
static EVENTS_SAID: AtomicUsize = AtomicUsize::new(0);

/// Bytes of the heap committed now (`LEONIDA_COMMIT_BREAKDOWN`).
#[must_use]
pub fn committed_bytes() -> u64 {
    COUNTS[0].load(Relaxed)
}

/// The journal line, at most every 10 s, from [`allocated`].
fn say() {
    let ms = now_ms();
    let before = SAID_AT.load(Relaxed);
    if ms.saturating_sub(before) < 10_000 || SAID_AT.compare_exchange(before, ms, Relaxed, Relaxed).is_err() {
        return;
    }
    tracing::info!(
        committed_mb = COUNTS[0].load(Relaxed) >> 20,
        peak_mb = COUNTS[1].load(Relaxed) >> 20,
        faults = COUNTS[2].load(Relaxed),
        read_faults = COUNTS[4].load(Relaxed),
        refused = COUNTS[3].load(Relaxed),
        last_error = LAST_ERROR.load(Relaxed),
        "write-combined heap (on demand): pages committed for live allocations, the most, pages the handler committed \
         for an access outside one (of them, reads: a host copy of freed memory, or the title after a free), commits \
         the host refused"
    );
    let seen = COUNTS[2].load(Relaxed).min(EVENTS.len() as u64) as usize;
    let said = EVENTS_SAID.swap(seen, Relaxed);
    for e in &EVENTS[said.min(seen)..seen] {
        tracing::warn!(
            at = format_args!("{:#x}", e[0].load(Relaxed)),
            code = format_args!("{:#x}", e[1].load(Relaxed)),
            write = e[2].load(Relaxed) == 1,
            "write-combined heap: an access outside a live allocation, its page committed"
        );
    }
}

/// Installs the handler for an access of the heap outside a live allocation, once.
fn install() {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn outside(info: *mut EXCEPTION_POINTERS) -> i32 {
        use leonida_core::title_stats::{Cat, enter};
        let mut entry = enter(Cat::Declined);
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != EXCEPTION_ACCESS_VIOLATION as NTSTATUS || r.NumberParameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let (what, at) = (r.ExceptionInformation[0], r.ExceptionInformation[1]);
        if what > 1 || !in_range(at) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        // Only a page that is reserved and not committed is ours: the read-only guards of `watch.rs` and the
        // faults of `safecopy` on a page with another state go to their handlers.
        // No lock and no log here, only counts.
        if !recover_page(at, PROTECT.load(Relaxed) as u32) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let n = COUNTS[2].fetch_add(1, Relaxed) as usize;
        if what == 0 {
            COUNTS[4].fetch_add(1, Relaxed);
        }
        if let Some(e) = EVENTS.get(n) {
            e[1].store(r.ExceptionAddress as usize, Relaxed);
            e[2].store(what, Relaxed);
            e[0].store(at, Relaxed);
        }
        entry.set(Cat::WcPage);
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

    #[test]
    fn only_a_reserved_page_is_committed_by_the_handler() {
        use windows_sys::Win32::System::Memory::{
            MEM_RELEASE, MEM_RESERVE, PAGE_READONLY, PAGE_READWRITE, VirtualAlloc, VirtualFree,
        };
        // SAFETY: a region of our own, released at the end.
        unsafe {
            let base = VirtualAlloc(std::ptr::null(), 4 * PAGE, MEM_RESERVE, PAGE_READWRITE) as usize;
            assert_ne!(base, 0);
            // A committed read-only page (`watch.rs`'s guard) is not the handler's: the fault goes on.
            assert!(!VirtualAlloc(base as *const _, PAGE, MEM_COMMIT, PAGE_READONLY).is_null());
            assert!(!recover_page(base, PAGE_READWRITE));
            // A reserved page is committed, and then it is no longer one.
            assert!(recover_page(base + PAGE, PAGE_READWRITE));
            assert!(!recover_page(base + PAGE, PAGE_READWRITE));
            *((base + PAGE) as *mut u8) = 1;
            VirtualFree(base as *mut _, 0, MEM_RELEASE);
        }
    }

    #[test]
    fn a_freed_span_keeps_its_edge_pages() {
        assert_eq!(trim_edges(0x10_0000, 0x10_8000), Some((0x10_1000, 0x10_7000)));
        assert_eq!(trim_edges(0x10_0000, 0x10_2000), None);
        assert_eq!(trim_edges(0x10_0000, 0x10_3000), Some((0x10_1000, 0x10_2000)));
    }
}
