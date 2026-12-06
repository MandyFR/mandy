//! Title memory the GPU reads and writes without coherence with the CPU's cache
//! (`noncoherent_rw` of `leonida-hle`'s memory classes), and what shaders write there
//! (`LEONIDA_NONCOHERENT_NO_BACK=1`, off by default).
//!
//! The title's CPU sees what the card wrote in such memory only after it has dropped its own cached
//! lines of it, which it does itself. So, with the switch, what shaders are declared to write there
//! in a copy with a card side stays on the card: it is not kept before the submission, compared,
//! fetched or landed, as for write-combined memory (`LEONIDA_WC_NO_BACK`) and memory the GPU reads
//! only (`LEONIDA_GPU_READ_ONLY_NO_BACK`). Nothing brings those bytes back later: the runtime does not
//! see the title drop its cache lines, so there is no moment to land them at, and none is made up.
//! Hypothesis, not measured: about 100 MB of the title's 32-bit graphics heap are of this class
//! (protection 0x2004) and are compared four times a frame.
//!
//! The control (`LEONIDA_NONCOHERENT_NO_BACK_CHECK=1`, diagnostics): nothing is left on the card
//! (whatever `LEONIDA_NONCOHERENT_NO_BACK` says), what would have been is counted, and every 4 KiB
//! page of this memory where a landing put bytes the card changed is guarded (`PAGE_GUARD` over its
//! protection). The first access to a guarded page drops its guard: a read by a thread of the title
//! is a read the switch would have made stale, and is counted; a write is the title rewriting the
//! page (nothing stale is read after it); an access by our own copies is not counted. The count is
//! by page, so its bytes are an upper bound. It must stay 0. What it misses: a page whose protection
//! the write watch changes (views of physical pages) loses its guard silently; a read by our own
//! threads outside the safe copies counts as the title's (too many, never too few).

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, RwLock};

use super::{SmallRanges, merge_clipped_parts};

/// Title memory of the class, as `[start, end)` ([`title_memory_noncoherent`]).
static NONCOHERENT: RwLock<Vec<(u64, u64)>> = RwLock::new(Vec::new());
/// Whether [`NONCOHERENT`] holds anything (looked at before its lock).
static ANY: AtomicBool = AtomicBool::new(false);

/// The title asked for `[at, at + len)` with the GPU reading and writing it, not coherent with the
/// CPU's cache.
pub fn title_memory_noncoherent(at: usize, len: usize) {
    if len == 0 {
        return;
    }
    let mut all = NONCOHERENT.write().unwrap_or_else(|e| e.into_inner());
    all.push((at as u64, (at as u64).saturating_add(len as u64)));
    all.sort_unstable();
    all.dedup();
    ANY.store(true, Relaxed);
}

/// The title let go of `[at, at + len)` (`len` 0: of the allocation at `at`).
pub(super) fn freed(at: usize, len: usize) {
    let (at, end) = (at as u64, (at as u64).saturating_add(len as u64));
    let mut all = NONCOHERENT.write().unwrap_or_else(|e| e.into_inner());
    all.retain(|&(from, to)| if len == 0 { from != at } else { to <= at || from >= end });
    ANY.store(!all.is_empty(), Relaxed);
}

/// Whether any memory of the class is registered.
#[inline]
pub(super) fn any() -> bool {
    ANY.load(Relaxed)
}

/// The parts of `[start, end)` in memory of the class, in order and cut to it.
pub(super) fn parts(start: u64, end: u64) -> SmallRanges {
    if !any() || start >= end {
        return SmallRanges::new();
    }
    let all = NONCOHERENT.read().unwrap_or_else(|e| e.into_inner());
    merge_clipped_parts(&all, start, end, 0)
}

/// What is done with shader writes declared in memory of the class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    /// As before: declared, compared, fetched and landed.
    Off,
    /// Left on the card (`LEONIDA_NONCOHERENT_NO_BACK=1`).
    Skip,
    /// As before, counted, and the landed pages guarded (`LEONIDA_NONCOHERENT_NO_BACK_CHECK=1`).
    Check,
}

/// The mode the two switches ask for: the control wins, so that it compares what it counts.
pub(super) fn mode_of(skip: bool, check: bool) -> Mode {
    match (skip, check) {
        (_, true) => Mode::Check,
        (true, false) => Mode::Skip,
        (false, false) => Mode::Off,
    }
}

/// The mode of this run (`LEONIDA_AB` can name `LEONIDA_NONCOHERENT_NO_BACK` in diagnostics builds).
#[inline]
pub(super) fn mode() -> Mode {
    mode_of(crate::asked!("LEONIDA_NONCOHERENT_NO_BACK"), check())
}

/// Whether the control is on (read once).
#[inline]
fn check() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("LEONIDA_NONCOHERENT_NO_BACK_CHECK"))
}

/// Counted since the last line: bytes left on the card, declared ranges dropped whole (each a range
/// fewer to keep, compare, fetch and land), bytes the control saw declared (and kept), bytes the
/// control saw landed.
pub(super) static LEFT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
const BYTES_LEFT: usize = 0;
const DROPPED: usize = 1;
const SEEN: usize = 2;
const LANDED: usize = 3;

/// Since the start: reads of the title on guarded pages, their bytes (4 KiB a page), the title's
/// writes on guarded pages, accesses of our copies on them, pages guarded, pages that could not be.
static GUARD: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
const READS: usize = 0;
const READ_BYTES: usize = 1;
const REWRITES: usize = 2;
const OURS: usize = 3;
const GUARDED: usize = 4;
const UNGUARDABLE: usize = 5;

/// A declared write of `len` bytes, of which `left` were left on the card (`dropped`: none was kept).
pub(super) fn left(left: u64, dropped: bool) {
    if left != 0 {
        LEFT[BYTES_LEFT].fetch_add(left, Relaxed);
    }
    if dropped {
        LEFT[DROPPED].fetch_add(1, Relaxed);
    }
}

/// The control saw `bytes` declared in memory of the class, and kept them.
pub(super) fn seen(bytes: u64) {
    if bytes != 0 {
        LEFT[SEEN].fetch_add(bytes, Relaxed);
    }
}

/// The kernel's page, the unit of a guard.
const PAGE: usize = 4096;

/// Pages (their addresses) we guarded and whose guard has not been taken.
static PAGES: Mutex<BTreeSet<usize>> = Mutex::new(BTreeSet::new());
/// Whether [`PAGES`] may hold anything (looked at before its lock, in the handler).
static ANY_PAGES: AtomicBool = AtomicBool::new(false);

/// The 4 KiB pages `[at, at + len)` touches.
fn pages_of(at: usize, len: usize) -> std::ops::Range<usize> {
    if len == 0 {
        return 0..0;
    }
    let first = at / PAGE;
    first..(at.saturating_add(len) - 1) / PAGE + 1
}

/// The control: a landing is about to write `[at, at + len)` of title memory. Its guarded pages lose
/// their guard first, so that our own copies do not take it.
pub(super) fn landing(at: usize, len: usize) {
    if mode() != Mode::Check || !ANY_PAGES.load(Relaxed) {
        return;
    }
    let range = pages_of(at, len);
    let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
    let ours: Vec<usize> = pages.range(range.start * PAGE..range.end * PAGE).copied().collect();
    for page in ours {
        pages.remove(&page);
        protect(page, PAGE, false);
    }
}

/// The control: a landing put `put` bytes the card changed into `[at, at + len)`. Its pages in memory
/// of the class are guarded, if it put any.
pub(super) fn landed(at: usize, len: usize, put: u64) {
    if mode() != Mode::Check || put == 0 || !any() {
        return;
    }
    let (start, end) = (at as u64, (at as u64).saturating_add(len as u64));
    let parts = parts(start, end);
    if parts.is_empty() {
        return;
    }
    let inside: u64 = parts.as_slice().iter().map(|&(a, b)| b - a).sum();
    LEFT[LANDED].fetch_add((u128::from(put) * u128::from(inside) / u128::from(end - start).max(1)) as u64, Relaxed);
    install();
    let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
    for &(from, to) in parts.as_slice() {
        for page in pages_of(from as usize, (to - from) as usize) {
            let page = page * PAGE;
            if pages.contains(&page) {
                continue;
            }
            if protect(page, PAGE, true) {
                pages.insert(page);
                GUARD[GUARDED].fetch_add(1, Relaxed);
            } else {
                GUARD[UNGUARDABLE].fetch_add(1, Relaxed);
            }
        }
    }
    ANY_PAGES.store(!pages.is_empty(), Relaxed);
}

/// Sets (`guard`) or clears the guard of the committed page at `page`, keeping the rest of its
/// protection; whether the page now is as asked. A page guarded by someone else is left alone.
fn protect(page: usize, len: usize, guard: bool) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualProtect, VirtualQuery,
    };
    // SAFETY: plain data filled in by the query.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    if unsafe { VirtualQuery(page as *const _, &mut info, size_of_val(&info)) } == 0 || info.State != MEM_COMMIT {
        return false;
    }
    let has = info.Protect & PAGE_GUARD != 0;
    if guard && (has || info.Protect & PAGE_NOACCESS != 0 || info.Protect == 0) {
        return false;
    }
    if !guard && !has {
        return true;
    }
    let to = if guard { info.Protect | PAGE_GUARD } else { info.Protect & !PAGE_GUARD };
    let mut old = 0;
    // SAFETY: one committed page of title memory; only its guard flag changes.
    unsafe { VirtualProtect(page as *const _, len, to, &mut old) != 0 }
}

/// What the handler does with a guard taken on one of our pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Taken {
    /// The title read the page: what the switch would have left on the card was read.
    Read,
    /// The title wrote the page: what it reads after is its own.
    Rewrite,
    /// One of our copies.
    Ours,
}

/// How an access to a guarded page counts: `ours` if a safe copy of ours made it, `kind` the
/// exception's first parameter (0 read, 1 write, 8 execute).
fn taken(ours: bool, kind: usize) -> Taken {
    match (ours, kind) {
        (true, _) => Taken::Ours,
        (false, 1) => Taken::Rewrite,
        (false, _) => Taken::Read,
    }
}

/// Registers the handler of our guards, once, ahead of the write watch's (which it would otherwise
/// fail our own copies on).
fn install() {
    use windows_sys::Win32::Foundation::{NTSTATUS, STATUS_GUARD_PAGE_VIOLATION};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_guard(info: *mut EXCEPTION_POINTERS) -> i32 {
        use leonida_core::title_stats::{Cat, enter};
        let mut entry = enter(Cat::Declined);
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != STATUS_GUARD_PAGE_VIOLATION as NTSTATUS || r.NumberParameters < 2 || !ANY_PAGES.load(Relaxed) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let page = r.ExceptionInformation[1] / PAGE * PAGE;
        if !PAGES.lock().unwrap_or_else(|e| e.into_inner()).remove(&page) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        // (The system took the guard off the page: the access goes on as if it had none.)
        let ours = crate::safecopy::failing_exit(r.ExceptionAddress as usize).is_some();
        match taken(ours, r.ExceptionInformation[0]) {
            Taken::Read => {
                GUARD[READS].fetch_add(1, Relaxed);
                GUARD[READ_BYTES].fetch_add(PAGE as u64, Relaxed);
            }
            Taken::Rewrite => {
                GUARD[REWRITES].fetch_add(1, Relaxed);
            }
            Taken::Ours => {
                GUARD[OURS].fetch_add(1, Relaxed);
            }
        }
        entry.set(if ours { Cat::OurCopy } else { Cat::PageGuard });
        EXCEPTION_CONTINUE_EXECUTION
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        crate::watch::install();
        // SAFETY: the handler only touches our page set and counters.
        unsafe { AddVectoredExceptionHandler(1, Some(on_guard)) };
    });
}

/// The line, per frame over `frames`, if anything was counted or the switch or control is on.
pub(crate) fn line(frames: f64) -> Option<String> {
    let mode = mode();
    let [left, dropped, seen, landed] = [0, 1, 2, 3].map(|i| LEFT[i].swap(0, Relaxed));
    let guard = GUARD.each_ref().map(|c| c.load(Relaxed));
    if mode == Mode::Off && left + dropped + seen + landed == 0 {
        return None;
    }
    Some(format_line(mode, frames, [left, dropped, seen, landed], guard))
}

/// [`line`] of counted values.
fn format_line(mode: Mode, frames: f64, [left, dropped, seen, landed]: [u64; 4], guard: [u64; 6]) -> String {
    let frames = frames.max(1.0);
    let mb = |v: u64| v as f64 / 1e6 / frames;
    let mut text = format!(
        "NONCOHERENT_NO_BACK per frame ({mode:?}): {:.1} MB declared written in non-coherent memory left on the card, \
         {:.1} declared ranges dropped (compare passes saved, at most)",
        mb(left),
        dropped as f64 / frames
    );
    if mode == Mode::Check {
        text.push_str(&format!(
            "; check: {:.1} MB declared there and kept, {:.1} MB landed there; since the start stale={} bytes \
             ({} reads of the title on landed pages before a rewrite; {} rewrites, {} of our copies, {} pages guarded, \
             {} not guardable)",
            mb(seen),
            mb(landed),
            guard[READ_BYTES],
            guard[READS],
            guard[REWRITES],
            guard[OURS],
            guard[GUARDED],
            guard[UNGUARDABLE]
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Cleanup(usize);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            freed(self.0, 0);
        }
    }

    #[test]
    fn the_control_wins_over_the_switch() {
        assert_eq!(mode_of(false, false), Mode::Off);
        assert_eq!(mode_of(true, false), Mode::Skip);
        assert_eq!(mode_of(false, true), Mode::Check);
        assert_eq!(mode_of(true, true), Mode::Check);
    }

    /// A range is cut into its parts of the class, clipped, and none once the memory is let go.
    #[test]
    fn parts_of_the_class_in_a_range() {
        let base = 0x7c10_0000_0000usize;
        let _a = Cleanup(base);
        let _b = Cleanup(base + 0x10_0000);
        title_memory_noncoherent(base, 0x1000);
        title_memory_noncoherent(base + 0x10_0000, 0x2000);
        let b = base as u64;
        assert_eq!(parts(b + 0x800, b + 0x10_1000).as_slice(), [(b + 0x800, b + 0x1000), (b + 0x10_0000, b + 0x10_1000)]);
        assert_eq!(parts(b + 0x1000, b + 0x10_0000).as_slice(), [], "between them");
        freed(base + 0x10_0000, 0);
        assert_eq!(parts(b, b + 0x20_0000).as_slice(), [(b, b + 0x1000)], "the second let go");
        freed(base, 0x800);
        assert_eq!(parts(b, b + 0x20_0000).as_slice(), [], "part of the first decommitted");
    }

    /// A declared write over a copy that is part non-coherent: off, as before (all kept); with the
    /// switch, the non-coherent part is not kept (nothing of it to compare, fetch or land); under the
    /// control, all kept and the part counted; without a card side, as before whatever the mode.
    #[test]
    fn a_declared_write_keeps_its_non_coherent_part_only_when_off_or_checked() {
        use super::super::{GpuWritePolicy, for_each_gpu_write_range};
        let base = 0x7c20_0000_0000usize;
        let _a = Cleanup(base + 0x40_0000);
        let mib = 0x10_0000u64;
        // A 12 MiB copy, its 4 MiB at +4 MiB non-coherent.
        title_memory_noncoherent(base + 0x40_0000, 0x40_0000);
        let b = base as u64;
        let plan = |nc: Mode, has_card: bool| {
            let mut keep = Vec::new();
            let policy = GpuWritePolicy { copy_len: 12 * mib, has_card, ro_on: true, wc_subrange_on: true, wc_min: mib, nc };
            let stats = for_each_gpu_write_range(b, 12 * mib, policy, |from, to| keep.push((from, to)));
            (keep, stats.nc_left, stats.nc_seen)
        };
        let whole = vec![(b, b + 12 * mib)];
        assert_eq!(plan(Mode::Off, true), (whole.clone(), 0, 0), "off: as before");
        assert_eq!(plan(Mode::Skip, true), (vec![(b, b + 4 * mib), (b + 8 * mib, b + 12 * mib)], 4 * mib, 0));
        assert_eq!(plan(Mode::Check, true), (whole.clone(), 0, 4 * mib), "the control keeps it all");
        assert_eq!(plan(Mode::Skip, false), (whole, 0, 0), "no card side: as before");
        // A write wholly inside the class keeps nothing.
        let mut keep = Vec::new();
        let policy =
            GpuWritePolicy { copy_len: 12 * mib, has_card: true, ro_on: true, wc_subrange_on: true, wc_min: mib, nc: Mode::Skip };
        let stats = for_each_gpu_write_range(b + 5 * mib, mib, policy, |from, to| keep.push((from, to)));
        assert_eq!((keep, stats.nc_left), (vec![], mib));
    }

    #[test]
    fn pages_a_range_touches() {
        assert_eq!(pages_of(0x1000, 0), 0..0);
        assert_eq!(pages_of(0x1000, 1), 1..2);
        assert_eq!(pages_of(0x1fff, 2), 1..3);
        assert_eq!(pages_of(0x1000, 0x2000), 1..3);
    }

    #[test]
    fn only_a_read_of_the_title_counts_as_stale() {
        assert_eq!(taken(false, 0), Taken::Read);
        assert_eq!(taken(false, 8), Taken::Read);
        assert_eq!(taken(false, 1), Taken::Rewrite);
        assert_eq!(taken(true, 0), Taken::Ours);
        assert_eq!(taken(true, 1), Taken::Ours);
    }

    #[test]
    fn the_line_says_the_stale_count_only_under_the_control() {
        let skip = format_line(Mode::Skip, 2.0, [200_000_000, 10, 0, 0], [0; 6]);
        assert!(skip.contains("100.0 MB declared written in non-coherent memory left on the card"), "{skip}");
        assert!(skip.contains("5.0 declared ranges dropped"), "{skip}");
        assert!(!skip.contains("stale="), "{skip}");
        let check = format_line(Mode::Check, 1.0, [0, 0, 1_000_000, 500_000], [2, 8192, 3, 4, 9, 1]);
        assert!(check.contains("stale=8192 bytes (2 reads"), "{check}");
        assert!(check.contains("1.0 MB declared there and kept, 0.5 MB landed"), "{check}");
    }

    /// A page of our own guarded by the control: a read through it drops the guard and counts once;
    /// the next read is free.
    #[test]
    fn a_read_of_a_guarded_page_is_counted_once() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        // SAFETY: a fresh allocation of two pages, freed below.
        let at = unsafe { VirtualAlloc(std::ptr::null(), 2 * PAGE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(at, 0);
        install();
        assert!(protect(at, PAGE, true));
        PAGES.lock().unwrap().insert(at);
        ANY_PAGES.store(true, Relaxed);
        let before = GUARD[READS].load(Relaxed);
        // SAFETY: inside the allocation.
        let first = unsafe { std::ptr::read_volatile(at as *const u8) };
        // SAFETY: as above.
        let second = unsafe { std::ptr::read_volatile(at as *const u8) };
        assert_eq!((first, second), (0, 0));
        // (Other tests may guard pages too, but none of this one's.)
        assert!(GUARD[READS].load(Relaxed) > before);
        assert!(!PAGES.lock().unwrap().contains(&at));
        // A page we did not guard is not ours: the handler leaves its fault to the others.
        assert!(protect(at + PAGE, PAGE, false), "an unguarded page is as asked");
        // SAFETY: the allocation made above.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }
}
