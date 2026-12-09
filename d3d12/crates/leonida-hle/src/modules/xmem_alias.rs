//! The alias pool's views, never committed at the mapping (`LEONIDA_ALIAS_POOL=1`, off by default).
//!
//! The vectored handler that commits a touched page.
//!
//! The title's render targets and pass buffers lie in one pool of physical pages, and neither the title nor the
//! layer reads their bytes in title memory: the objects live on the card. Its pages are therefore a section whose
//! views stay uncommitted (`xmem`: `Section::commit_shown` skips them), addresses to place
//! resources at and no memory. An access all the same commits the page it touches, counted.
//!
//! **Which faults are the handler's.** Only a page that is (1) inside a view of a pool section, by a lock-free
//! registry of 64 KiB granules ([`Views`], filled by `xmem`'s `show`, emptied after its unmapping), and (2) in the
//! state `MEM_RESERVE` of a mapped view (`VirtualQuery`), or already committed by another thread's touch of the same
//! page and open to the access (replayed, not counted). Everything else passes on: another fault, a committed page
//! a guard of the layer closed (`watch.rs`'s page guards and `LEONIDA_PAGE_ASK`'s look, the
//! watchdog's deliberate fault, `wcdemand`'s heap), a read of a page of a view that is not the pool's. The handler
//! takes no lock (the table of mappings is held across a change of mapping, and a fault passed on during it is
//! one nothing serves), writes nothing to the journal (the journal line is said from the mapping, [`said`]),
//! and makes one call, `VirtualAlloc` of the page.
//!
//! **Order.** [`enable`] registers the handler first in line, once, at the pool's allocation, before the title maps
//! a page of it. Handlers registered later (the watch's, at the first guarded block) are called before it; they
//! pass every fault of a reserved page on (`watch::on_write` answers a write only for a block it guards or a page
//! it can open), and `wcdemand`'s serves only the write-combined heap's own range, which is never in a pool
//! view. The handler is correct in any order because it claims only what the registry and the page's state say.
//!
//! Untested in a run: a tester watches `pages touched` in the line `alias pool` (every 10 s at a mapping).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering::{Acquire, Relaxed, Release}};

/// A pool granule: 64 KiB, the title's physical page.
const GRANULE: usize = 64 << 10;
/// Granules per leaf: 2 GiB of addresses in 512 words.
const LEAF_BITS: usize = 32_768;
/// Leaves for a 47-bit address space.
const LEAVES: usize = 1 << 16;

struct Leaf([AtomicU64; LEAF_BITS / 64]);

/// A lock-free set of the 64 KiB granules of the address space where a view of the pool is mapped. Leaves are
/// allocated when first needed and never freed, so a reader never meets a freed one.
pub(crate) struct Views {
    top: Box<[AtomicPtr<Leaf>]>,
}

impl Views {
    pub(crate) fn new() -> Views {
        Views { top: (0..LEAVES).map(|_| AtomicPtr::new(std::ptr::null_mut())).collect() }
    }

    fn spot(at: usize) -> Option<(usize, usize, u64)> {
        let granule = at / GRANULE;
        let leaf = granule / LEAF_BITS;
        (leaf < LEAVES).then(|| (leaf, granule % LEAF_BITS / 64, 1u64 << (granule % 64)))
    }

    fn leaf(&self, leaf: usize, make: bool) -> Option<&Leaf> {
        let slot = &self.top[leaf];
        // Acquire pairs with the Release of the installing CAS: the leaf's zeroed words are seen before its pointer.
        let mut p = slot.load(Acquire);
        if p.is_null() {
            if !make {
                return None;
            }
            let fresh = Box::into_raw(Box::new(Leaf([const { AtomicU64::new(0) }; LEAF_BITS / 64])));
            match slot.compare_exchange(std::ptr::null_mut(), fresh, Release, Acquire) {
                Ok(_) => p = fresh,
                Err(there) => {
                    // SAFETY: made here and never shared.
                    drop(unsafe { Box::from_raw(fresh) });
                    p = there;
                }
            }
        }
        // SAFETY: a leaf is never freed once installed.
        Some(unsafe { &*p })
    }

    /// `[base, base + len)` is a view of the pool.
    pub(crate) fn add(&self, base: usize, len: usize) {
        for at in (base..base + len).step_by(GRANULE) {
            if let Some((leaf, word, bit)) = Self::spot(at)
                && let Some(l) = self.leaf(leaf, true)
            {
                l.0[word].fetch_or(bit, Relaxed);
            }
        }
    }

    /// `[base, base + len)` is not a view of the pool any more.
    pub(crate) fn remove(&self, base: usize, len: usize) {
        for at in (base..base + len).step_by(GRANULE) {
            if let Some((leaf, word, bit)) = Self::spot(at)
                && let Some(l) = self.leaf(leaf, false)
            {
                l.0[word].fetch_and(!bit, Relaxed);
            }
        }
    }

    /// Whether the address lies in a view of the pool. No lock, no allocation.
    pub(crate) fn contains(&self, at: usize) -> bool {
        let Some((leaf, word, bit)) = Self::spot(at) else { return false };
        // SAFETY: a leaf is never freed once installed.
        let p = self.top[leaf].load(Acquire);
        !p.is_null() && unsafe { &*p }.0[word].load(Relaxed) & bit != 0
    }
}

static VIEWS: OnceLock<Views> = OnceLock::new();
/// Pages committed by a touch, and the time (ms since the first call) the line was last said.
static TOUCHED: AtomicU64 = AtomicU64::new(0);
static SAID_AT: AtomicU64 = AtomicU64::new(0);

/// A view of a pool section was mapped at `[base, base + len)`.
pub(super) fn mapped(base: usize, len: usize) {
    if let Some(v) = VIEWS.get() {
        v.add(base, len);
    }
}

/// The view at `[base, base + len)` was unmapped (call after the unmapping).
pub(super) fn unmapped(base: usize, len: usize) {
    if let Some(v) = VIEWS.get() {
        v.remove(base, len);
    }
}

/// Pages committed because the title (or the layer) touched them.
pub(super) fn touched() -> u64 {
    TOUCHED.load(Relaxed)
}

/// Whether a fault of kind `what` (the record's first parameter: 0 read, 1 write, 8 execute) at `at` is a touch
/// of an uncommitted page of a pool view, and if so its page is committed. No lock, no journal.
pub(crate) fn serve(views: &Views, what: usize, at: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_MAPPED, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_READWRITE, VirtualAlloc, VirtualQuery,
    };
    if what > 1 || !views.contains(at) {
        return false;
    }
    let page = at & !0xFFF;
    // SAFETY: plain data.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: queries the process's own address space into `info`.
    let known = unsafe { VirtualQuery(page as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
    if !known || info.Type != MEM_MAPPED {
        return false;
    }
    // Committed already: another thread's touch of the same page won the race between the fault and this query.
    // The access is replayed only when the page's protection allows it now; a page a guard of the layer protected
    // (no access, a guard page, read-only against a write) is not this handler's and passes on.
    if info.State == MEM_COMMIT {
        return allows(info.Protect, what);
    }
    if info.State != MEM_RESERVE {
        return false;
    }
    // The protection the view was mapped with (the section's: read-write), not one assumed.
    let protect = if info.AllocationProtect == 0 { PAGE_READWRITE } else { info.AllocationProtect };
    // SAFETY: a reserved page of a view of the pool's reserved section.
    if unsafe { VirtualAlloc(page as *const _, 0x1000, MEM_COMMIT, protect) }.is_null() {
        return false;
    }
    TOUCHED.fetch_add(1, Relaxed);
    true
}

/// Whether a committed page of protection `protect` allows an access of kind `what` (0 read, 1 write).
fn allows(protect: u32, what: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY,
        PAGE_READWRITE, PAGE_WRITECOPY,
    };
    if protect & (PAGE_GUARD | PAGE_NOACCESS) != 0 {
        return false;
    }
    let base = protect & 0xFF;
    let write = matches!(base, PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY);
    let read = write || matches!(base, PAGE_READONLY | PAGE_EXECUTE_READ);
    if what == 1 { write } else { read }
}

/// Registers the handler, first in line, once ([module comment](self), order).
pub(super) fn enable() {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn handler(info: *mut EXCEPTION_POINTERS) -> i32 {
        use leonida_core::title_stats::{Cat, enter};
        let mut entry = enter(Cat::Declined);
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != EXCEPTION_ACCESS_VIOLATION as NTSTATUS || r.NumberParameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        match VIEWS.get() {
            Some(v) if serve(v, r.ExceptionInformation[0], r.ExceptionInformation[1]) => {
                entry.set(Cat::AliasPage);
                EXCEPTION_CONTINUE_EXECUTION
            }
            _ => EXCEPTION_CONTINUE_SEARCH,
        }
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        VIEWS.get_or_init(Views::new);
        // SAFETY: a handler that reads the record it is given and commits a reserved page of a view of ours;
        // every other fault goes on to the handlers after it.
        unsafe { AddVectoredExceptionHandler(1, Some(handler)) };
    });
}

/// The journal line, at most every 10 s, said from a mapping (never from the handler).
pub(super) fn said() {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let ms = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
    let before = SAID_AT.load(Relaxed);
    if ms.saturating_sub(before) < 10_000 || SAID_AT.compare_exchange(before, ms, Relaxed, Relaxed).is_err() {
        return;
    }
    tracing::info!(
        pages_touched = touched(),
        "alias pool: pages of its views committed because something touched them (expected 0; each is 4 KiB)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_WRITE, MapViewOfFile, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE, SEC_RESERVE,
        UnmapViewOfFile, VirtualProtect, VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_NOACCESS,
        PAGE_READONLY,
    };

    #[test]
    fn views_are_added_and_removed_by_granule() {
        let v = Views::new();
        assert!(!v.contains(0x1_0000));
        v.add(0x1_0000, 0x3_0000);
        assert!(v.contains(0x1_0000) && v.contains(0x3_ffff));
        assert!(!v.contains(0x0_ffff) && !v.contains(0x4_0000));
        v.remove(0x2_0000, 0x1_0000);
        assert!(v.contains(0x1_ffff) && !v.contains(0x2_0000) && v.contains(0x3_0000));
        // Beyond 47 bits there is nothing to find.
        assert!(!v.contains(usize::MAX));
    }

    fn committed(at: usize) -> bool {
        // SAFETY: plain data, a query of our own space.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
        info.State == MEM_COMMIT
    }

    #[test]
    fn a_touch_of_a_reserved_page_of_ours_commits_it_and_only_that_page() {
        let size = 4 * GRANULE;
        // SAFETY: a pagefile-backed reserved section of ours, one view of it, both given back below.
        unsafe {
            let h = CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE | SEC_RESERVE, 0, size as u32, std::ptr::null());
            assert!(!h.is_null());
            let view = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, size);
            assert!(!view.Value.is_null());
            let base = view.Value as usize;
            let v = Views::new();
            // Not registered: not ours, whatever the state.
            assert!(!serve(&v, 1, base));
            assert!(!committed(base));
            v.add(base, size);
            // Not a read or a write (an execute): passed.
            assert!(!serve(&v, 8, base));
            let before = touched();
            assert!(serve(&v, 1, base + 0x1234));
            assert!(committed(base + 0x1000) && !committed(base) && !committed(base + 0x2000));
            assert_eq!(touched(), before + 1);
            // Committed already by another thread's touch: replayed, not counted again.
            assert!(serve(&v, 0, base + 0x1234) && serve(&v, 1, base + 0x1234));
            assert_eq!(touched(), before + 1);
            // Committed and protected by a guard of the layer: not this handler's.
            let mut old = 0;
            assert!(VirtualProtect((base + 0x1000) as *const _, 0x1000, PAGE_READONLY, &mut old) != 0);
            assert!(serve(&v, 0, base + 0x1234) && !serve(&v, 1, base + 0x1234));
            assert!(VirtualProtect((base + 0x1000) as *const _, 0x1000, PAGE_NOACCESS, &mut old) != 0);
            assert!(!serve(&v, 0, base + 0x1234) && !serve(&v, 1, base + 0x1234));
            // Outside the registered range: passed.
            assert!(!serve(&v, 1, base + size + GRANULE));
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: base as *mut _ });
            CloseHandle(h);
        }
    }
}
