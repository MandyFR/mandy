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
//! Only whole 64 KiB pieces are left out, so no piece the card still compares holds a change that
//! was not landed. `LEONIDA_AB` can turn the switch while the title runs: when it goes off, the first
//! declaration after declares whole the non-coherent parts of every copy that left bytes on the card
//! ([`resync`]); their pieces were not compared meanwhile, so the card's changes differ from their
//! stored hashes and are fetched and landed then.
//! Hypothesis, not measured: about 100 MB of the title's 32-bit graphics heap are of this class
//! (protection 0x2004) and are compared four times a frame.
//!
//! The control (`LEONIDA_NONCOHERENT_NO_BACK_CHECK=1`, diagnostics): nothing is left on the card
//! (whatever `LEONIDA_NONCOHERENT_NO_BACK` says), what would have been is counted, and every 4 KiB
//! page of this memory where a landing put bytes the card changed is guarded (`PAGE_GUARD` over its
//! protection). The first access to a guarded page drops its guard: a read by a thread of the title
//! is a read the switch would have made stale, and is counted; a write is the title rewriting the
//! page, and the page is no longer watched: the write may cover only part of it, and a read of the
//! rest after it is not seen, so such pages are counted apart as not verified; an access by our own
//! copies is not counted. The count is by page, so its bytes are an upper bound of what was read.
//! It must stay 0, with the pages not verified said beside it. It can be wrong both ways: too few, a
//! read after a partial write of the title (above), or on a page whose protection the write watch
//! changed (views of physical pages: the guard goes silently); too many, a read by our own threads
//! outside the safe copies, counted as the title's.
//! A guarded page is also guarded against the kernel: a system call that reads or writes it for the
//! title (a file read into it, a driver) fails with a guard page violation instead of being counted,
//! which can change what the title does while the control is on. Our changes of protection are made
//! with the write watch's guards held ([`crate::watch::with_guards_held`]), never beside one of its own.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock, Weak};

use super::{Shadow, SmallRanges, merge_clipped_parts};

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

/// The title let go of `[at, at + len)` (`len` 0: of the allocation at `at`, its extent unknown).
/// Guarded pages in it are forgotten: memory given out there again is not ours.
pub(super) fn freed(at: usize, len: usize) {
    let (start, end) = (at as u64, (at as u64).saturating_add(len as u64));
    let mut all = NONCOHERENT.write().unwrap_or_else(|e| e.into_inner());
    // (A region the release meets is forgotten whole, as write-combined ones are, and so are the
    // guarded pages in it and in the released range.)
    let keep = |&(from, to): &(u64, u64)| if len == 0 { from != start } else { to <= start || from >= end };
    let mut gone: Vec<(u64, u64)> = all.iter().copied().filter(|r| !keep(r)).collect();
    all.retain(keep);
    ANY.store(!all.is_empty(), Relaxed);
    drop(all);
    if len != 0 {
        gone.push((start, end));
    }
    if ANY_PAGES.load(Relaxed) && !gone.is_empty() {
        let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
        for (from, to) in gone {
            let inside: Vec<usize> = pages.range(from as usize..to as usize).copied().collect();
            for page in inside {
                pages.remove(&page);
            }
        }
        // (`ANY_PAGES` stays set: a landing on another thread may have set it for pages it is
        // about to guard.)
    }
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

/// The parts of `parts` that are whole pieces of `piece` bytes of title memory (aligned on its
/// addresses), cut inward; parts that hold no whole piece are dropped.
pub(super) fn whole_pieces(parts: &SmallRanges, piece: u64) -> SmallRanges {
    let mut out = SmallRanges::new();
    for &(from, to) in parts.as_slice() {
        let (lo, hi) = (from.div_ceil(piece).saturating_mul(piece), to / piece * piece);
        if lo < hi {
            out.push((lo, hi));
        }
    }
    out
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

/// The mode now. `LEONIDA_AB` can name `LEONIDA_NONCOHERENT_NO_BACK` in diagnostics builds and turn it
/// while the title runs; when it goes off, the copies that left bytes on the card are declared whole
/// ([`resync`]).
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
/// The fifth: bytes declared again when the switch went off ([`resync`]).
pub(super) static LEFT: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
const BYTES_LEFT: usize = 0;
const DROPPED: usize = 1;
const SEEN: usize = 2;
const LANDED: usize = 3;
const RESYNCED: usize = 4;

/// Since the start: reads of the title on guarded pages, their bytes (4 KiB a page), the title's
/// writes on guarded pages (each page then not verified any more), accesses of our copies on them,
/// pages guarded, pages that could not be.
static GUARD: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
const READS: usize = 0;
const READ_BYTES: usize = 1;
const REWRITES: usize = 2;
const OURS: usize = 3;
const GUARDED: usize = 4;
const UNGUARDABLE: usize = 5;
/// Guards taken on memory of the class that were no longer (or not yet) in [`PAGES`]: a landing
/// letting go of them, or a release, met the access. Not classified.
const LOST: usize = 6;

/// A declared write of `len` bytes, of which `left` were left on the card (`dropped`: none was kept).
pub(super) fn left(left: u64, dropped: bool) {
    if left != 0 {
        LEFT[BYTES_LEFT].fetch_add(left, Relaxed);
    }
    if dropped {
        LEFT[DROPPED].fetch_add(1, Relaxed);
    }
}

/// Copies that left bytes on the card since the switch was last seen off.
static SKIPPED: Mutex<Vec<Weak<Shadow>>> = Mutex::new(Vec::new());
/// Whether [`SKIPPED`] may hold anything (looked at before its lock).
static ANY_SKIPPED: AtomicBool = AtomicBool::new(false);

/// Copies that ever left bytes on the card: their stored hashes of non-coherent pieces sent up are
/// made invalid ([`stale_pieces`]). Kept for the life of the copy.
static EVER: Mutex<Vec<Weak<Shadow>>> = Mutex::new(Vec::new());
/// Whether [`EVER`] may hold anything (looked at before its lock).
static ANY_EVER: AtomicBool = AtomicBool::new(false);

/// Whether `copy` is in `all`; dropped copies are let go on the way.
fn holds(all: &mut Vec<Weak<Shadow>>, copy: &Arc<Shadow>) -> bool {
    all.retain(|w| w.strong_count() > 0);
    all.iter().any(|w| std::ptr::eq(w.as_ptr(), Arc::as_ptr(copy)))
}

/// `copy` left bytes on the card (`Mode::Skip`).
pub(super) fn skipped(copy: &Arc<Shadow>) {
    {
        let mut all = SKIPPED.lock().unwrap_or_else(|e| e.into_inner());
        if !holds(&mut all, copy) {
            all.push(Arc::downgrade(copy));
        }
        ANY_SKIPPED.store(true, Relaxed);
    }
    let mut ever = EVER.lock().unwrap_or_else(|e| e.into_inner());
    if !holds(&mut ever, copy) {
        ever.push(Arc::downgrade(copy));
    }
    ANY_EVER.store(true, Relaxed);
}

/// After ranges were sent up to `copy` and the pieces of `runs` hashed again: the pieces of them that
/// are whole non-coherent pieces, if the copy ever left bytes on the card, as spans whose stored
/// hashes are to be made invalid (mode 3 of the compare).
///
/// Why: a piece left on the card holds what shaders wrote and title memory does not. The title
/// writing part of it sends that part up, and the hash taken after is of the whole piece, the
/// card's writes in the rest of it included; a later compare would find the piece as hashed and
/// never land them. With its hash invalid, the first compare that covers it after the switch goes
/// off ([`resync`]) finds it differing, and it is fetched and merged byte by byte. Pieces not sent up
/// keep the hash of the last state title memory and the card agreed on. The cost after the switch
/// went off: a sent piece of such a copy is fetched once more when next compared.
pub(crate) fn stale_pieces(copy: &Arc<Shadow>, runs: &[super::CardSpan]) -> Vec<super::CardSpan> {
    if !ANY_EVER.load(Relaxed) || runs.is_empty() || !holds(&mut EVER.lock().unwrap_or_else(|e| e.into_inner()), copy) {
        return Vec::new();
    }
    let piece = super::PIECE;
    let (start, len) = (copy.start as usize, copy.len as usize);
    let mut out = Vec::new();
    for run in runs {
        let skew = run.skew as usize;
        let lo = (run.first as usize * piece).saturating_sub(skew);
        let hi = ((run.first + run.pieces) as usize * piece).saturating_sub(skew).min(len);
        if lo >= hi {
            continue;
        }
        let whole = whole_pieces(&parts((start + lo) as u64, (start + hi) as u64), piece as u64);
        out.extend(whole.as_slice().iter().filter_map(|&(a, b)| copy.card_span(a as usize, b as usize)));
    }
    out
}

/// With the switch off (or the control on), the first declaration of a submission after it was on:
/// every copy that left bytes on the card has its parts in memory of the class declared written to
/// `put` (copy, address, length), so that they are compared, fetched and landed with it; then the
/// copies are forgotten. Nothing under `Mode::Skip`. Bytes so declared are counted.
pub(super) fn resync(mode: Mode, mut put: impl FnMut(&Arc<Shadow>, usize, usize)) {
    if mode == Mode::Skip || !ANY_SKIPPED.load(Relaxed) {
        return;
    }
    let copies = {
        let mut all = SKIPPED.lock().unwrap_or_else(|e| e.into_inner());
        ANY_SKIPPED.store(false, Relaxed);
        std::mem::take(&mut *all)
    };
    for copy in copies.iter().filter_map(Weak::upgrade) {
        for &(from, to) in parts(copy.start, copy.start.saturating_add(copy.len)).as_slice() {
            LEFT[RESYNCED].fetch_add(to - from, Relaxed);
            put(&copy, from as usize, (to - from) as usize);
        }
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
/// Whether [`PAGES`] may hold anything (looked at before its lock, in the handler). Set before the
/// first guard and never cleared.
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
    crate::watch::with_guards_held(|| {
        // (Taken out of the set under its lock, unguarded after it: an access in between is still
        // taken by the handler, as memory of the class.)
        let ours: Vec<usize> = {
            let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
            let ours: Vec<usize> = pages.range(range.start * PAGE..range.end * PAGE).copied().collect();
            for page in &ours {
                pages.remove(page);
            }
            ours
        };
        for (from, to) in runs_of(&ours) {
            protect_run(from, to, false);
        }
    });
}

/// Neighbouring pages of `pages` (ascending) as `[from, to)` runs.
fn runs_of(pages: &[usize]) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for &page in pages {
        match runs.last_mut() {
            Some(run) if run.1 == page => run.1 = page + PAGE,
            _ => runs.push((page, page + PAGE)),
        }
    }
    runs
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
    // The handler knows of our pages before the first guard is set: the flag first, then the pages
    // put in the set, then guarded.
    ANY_PAGES.store(true, std::sync::atomic::Ordering::Release);
    // (The write watch's guards first, then ours: its handler never holds ours while asking for its.)
    crate::watch::with_guards_held(|| {
        let fresh: Vec<usize> = {
            let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
            let mut fresh = Vec::new();
            for &(from, to) in parts.as_slice() {
                for page in pages_of(from as usize, (to - from) as usize) {
                    if pages.insert(page * PAGE) {
                        fresh.push(page * PAGE);
                    }
                }
            }
            fresh
        };
        // The system calls outside our lock, one per run of pages alike.
        let mut failed = Vec::new();
        for (from, to) in runs_of(&fresh) {
            let (guarded, missed) = protect_run(from, to, true);
            GUARD[GUARDED].fetch_add(guarded, Relaxed);
            failed.extend(missed);
        }
        if !failed.is_empty() {
            GUARD[UNGUARDABLE].fetch_add(failed.len() as u64, Relaxed);
            let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
            for page in failed {
                pages.remove(&page);
            }
        }
    });
}

/// [`protect`] of the pages `[from, to)`, one call per region of pages alike: the pages set as asked,
/// and those that could not be (not committed, guarded by someone else, no access).
fn protect_run(from: usize, to: usize, guard: bool) -> (u64, Vec<usize>) {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    let (mut at, mut done, mut missed) = (from, 0u64, Vec::new());
    while at < to {
        // SAFETY: plain data filled in by the query.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out pointer of the right size.
        let end = if unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) } == 0 {
            at + PAGE
        } else {
            (info.BaseAddress as usize).saturating_add(info.RegionSize).clamp(at + PAGE, to)
        };
        let end = end.min(to);
        if protect(at, end - at, guard) {
            done += ((end - at) / PAGE) as u64;
        } else {
            missed.extend((at..end).step_by(PAGE));
        }
        at = end;
    }
    (done, missed)
}

/// Sets (`guard`) or clears the guard of the committed pages `[page, page + len)`, alike (one region
/// of [`protect_run`]), keeping the rest of their protection; whether they now are as asked. Pages
/// guarded by someone else are left alone.
/// Called with the write watch's guards held, so that the protection read is the one changed.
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
    // SAFETY: committed pages of title memory of one protection; only their guard flag changes.
    unsafe { VirtualProtect(page as *const _, len, to, &mut old) != 0 }
}

/// What the handler does with a guard taken on one of our pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Taken {
    /// The title read the page: what the switch would have left on the card was read.
    Read,
    /// The title wrote the page, perhaps only part of it: the page is not watched any more, and is
    /// counted as not verified.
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
        if r.ExceptionCode != STATUS_GUARD_PAGE_VIOLATION as NTSTATUS
            || r.NumberParameters < 2
            || !ANY_PAGES.load(std::sync::atomic::Ordering::Acquire)
        {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let page = r.ExceptionInformation[1] / PAGE * PAGE;
        if !PAGES.lock().unwrap_or_else(|e| e.into_inner()).remove(&page) {
            // A landing let go of the page while the access faulted, or a release forgot it: under
            // the control a guard on memory of the class is ours all the same. The system took it off,
            // so the access goes on; it is not classified.
            if check() && !parts(page as u64, (page + PAGE) as u64).is_empty() {
                GUARD[LOST].fetch_add(1, Relaxed);
                return EXCEPTION_CONTINUE_EXECUTION;
            }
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
    let [left, dropped, seen, landed, resynced] = [0, 1, 2, 3, 4].map(|i| LEFT[i].swap(0, Relaxed));
    let guard = GUARD.each_ref().map(|c| c.load(Relaxed));
    if mode == Mode::Off && left + dropped + seen + landed + resynced == 0 {
        return None;
    }
    Some(format_line(mode, frames, [left, dropped, seen, landed, resynced], guard))
}

/// [`line`] of counted values.
fn format_line(mode: Mode, frames: f64, [left, dropped, seen, landed, resynced]: [u64; 5], guard: [u64; 7]) -> String {
    let frames = frames.max(1.0);
    let mb = |v: u64| v as f64 / 1e6 / frames;
    let mut text = format!(
        "NONCOHERENT_NO_BACK per frame ({mode:?}): {:.1} MB declared written in non-coherent memory left on the card, \
         {:.1} declared ranges dropped (compare passes saved, at most)",
        mb(left),
        dropped as f64 / frames
    );
    if resynced != 0 {
        text.push_str(&format!(", {:.1} MB declared whole again when the switch went off", mb(resynced)));
    }
    if mode == Mode::Check {
        text.push_str(&format!(
            "; check: {:.1} MB declared there and kept, {:.1} MB landed there; since the start stale={} bytes \
             ({} reads of the title on landed pages before a rewrite); not verified: {} pages the title wrote, \
             perhaps in part, and no longer watched, {} accesses met as we let go; {} accesses of our copies, {} pages \
             guarded, {} not guardable)",
            mb(seen),
            mb(landed),
            guard[READ_BYTES],
            guard[READS],
            guard[REWRITES],
            guard[LOST],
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

    /// A release forgets the guarded pages in it, with a length or (its extent from the region it
    /// starts) without one; a page outside stays.
    #[test]
    fn a_release_forgets_its_guarded_pages() {
        let base = 0x7c30_0000_0000usize;
        let _a = Cleanup(base);
        title_memory_noncoherent(base, 0x10_0000);
        let (inside, later, outside) = (base + 0x2000, base + 0x8_0000, base + 0x20_0000);
        {
            let mut pages = PAGES.lock().unwrap();
            pages.extend([inside, later, outside]);
            ANY_PAGES.store(true, Relaxed);
        }
        // A decommit of part of the region forgets the region whole, and its pages.
        freed(base, 0x4000);
        assert!(!PAGES.lock().unwrap().contains(&inside), "inside the length");
        assert!(!PAGES.lock().unwrap().contains(&later), "in the region forgotten");
        assert!(PAGES.lock().unwrap().contains(&outside), "outside: kept");
        // A release of no length forgets the region it starts, to its end.
        title_memory_noncoherent(base, 0x10_0000);
        PAGES.lock().unwrap().insert(later);
        freed(base, 0);
        let pages = PAGES.lock().unwrap();
        assert!(!pages.contains(&later), "inside the region a release of no length starts");
        assert!(pages.contains(&outside), "outside: kept");
        drop(pages);
        PAGES.lock().unwrap().remove(&outside);
    }

    /// Non-coherent memory alone has a release of no length looked up (`has_memory_classes`), so that
    /// the whole allocation, not only a region that starts at its address, is forgotten.
    #[test]
    fn non_coherent_memory_has_a_release_looked_up() {
        let base = 0x7c40_0000_0000usize;
        let _a = Cleanup(base);
        title_memory_noncoherent(base, 0x1000);
        assert!(super::super::has_memory_classes());
    }

    /// A copy that left bytes on the card, once the switch is off, has its non-coherent parts declared
    /// whole at the next declaration, once; not while the switch is still on.
    #[test]
    fn a_copy_that_skipped_is_declared_whole_once_the_switch_goes_off() {
        let base = 0x7c50_0000_0000u64;
        let _a = Cleanup(base as usize + 0x1000);
        title_memory_noncoherent(base as usize + 0x1000, 0x2000);
        let copy = Shadow::unbacked(base, std::ptr::null_mut(), 0x10_000, true);
        skipped(&copy);
        skipped(&copy);
        // (Other tests may have registered copies of their own: only this one's ranges are looked at.)
        let ours = |mode| {
            let mut got = Vec::new();
            resync(mode, |c, at, len| {
                if Arc::ptr_eq(c, &copy) {
                    got.push((at, len));
                }
            });
            got
        };
        assert_eq!(ours(Mode::Skip), vec![], "still on: nothing");
        assert_eq!(ours(Mode::Off), vec![(base as usize + 0x1000, 0x2000)], "off: its part, once");
        assert_eq!(ours(Mode::Off), vec![], "then forgotten");
        skipped(&copy);
        assert_eq!(ours(Mode::Check), vec![(base as usize + 0x1000, 0x2000)], "the control as off");
    }

    /// Only whole 64 KiB pieces of a non-coherent part are left out; a piece it shares with kept bytes
    /// stays declared whole.
    #[test]
    fn only_whole_pieces_are_left_on_the_card() {
        use super::super::{GpuWritePolicy, for_each_gpu_write_range};
        const P: u64 = 64 << 10;
        let mut parts = SmallRanges::new();
        parts.push((P + 0x8000, 5 * P));
        parts.push((7 * P + 1, 8 * P - 1));
        assert_eq!(whole_pieces(&parts, P).as_slice(), [(2 * P, 5 * P)]);
        let base = 0x7c60_0000_0000usize;
        let _a = Cleanup(base + P as usize + 0x8000);
        title_memory_noncoherent(base + P as usize + 0x8000, (4 * P - 0x8000) as usize);
        let b = base as u64;
        let mut keep = Vec::new();
        let policy =
            GpuWritePolicy { copy_len: 8 * P, has_card: true, ro_on: true, wc_subrange_on: true, wc_min: 1 << 20, nc: Mode::Skip };
        let stats = for_each_gpu_write_range(b, 8 * P, policy, |from, to| keep.push((from, to)));
        assert_eq!(keep, vec![(b, b + 2 * P), (b + 5 * P, b + 8 * P)]);
        assert_eq!(stats.nc_left, 3 * P);
    }

    #[test]
    fn neighbouring_pages_make_one_run() {
        assert_eq!(runs_of(&[]), vec![]);
        assert_eq!(runs_of(&[0x1000, 0x2000, 0x4000]), vec![(0x1000, 0x3000), (0x4000, 0x5000)]);
    }

    /// A run of pages is guarded and let go in one call per region alike; an uncommitted page is
    /// said missed.
    #[test]
    fn a_run_is_guarded_by_region() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        // SAFETY: a fresh reservation of four pages, three committed, freed below.
        let at = unsafe { VirtualAlloc(std::ptr::null(), 4 * PAGE, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(at, 0);
        // SAFETY: inside the reservation.
        assert_ne!(unsafe { VirtualAlloc(at as *const _, 3 * PAGE, MEM_COMMIT, PAGE_READWRITE) } as usize, 0);
        assert_eq!(protect_run(at, at + 4 * PAGE, true), (3, vec![at + 3 * PAGE]));
        assert_eq!(protect_run(at, at + 3 * PAGE, false), (3, vec![]));
        // SAFETY: inside the committed pages, no guard left.
        assert_eq!(unsafe { std::ptr::read_volatile((at + PAGE) as *const u8) }, 0);
        // SAFETY: the reservation made above.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }

    /// The judge's case: a piece left on the card, then partly written by the title and sent up, is
    /// hashed whole again; its stored hash must be made invalid so that the compare after the switch
    /// goes off lands the card's writes in the rest of it. Only whole non-coherent pieces of the runs
    /// sent, and only for a copy that ever left bytes on the card.
    #[test]
    fn a_sent_piece_of_a_skipped_copy_has_its_hash_made_invalid() {
        const P: usize = 64 << 10;
        let base = 0x7c70_0000_0000usize;
        let _a = Cleanup(base + P);
        // Pieces 1 to 3 of the copy are non-coherent.
        title_memory_noncoherent(base + P, 3 * P);
        let copy = Shadow::unbacked(base as u64, std::ptr::null_mut(), 8 * P as u64, true);
        // The title wrote 4 KiB in piece 2 and in piece 6: those pieces were sent and hashed.
        let sent = [copy.card_run(2 * P + 0x1000, 2 * P + 0x2000), copy.card_run(6 * P, 6 * P + 0x1000)];
        assert_eq!(stale_pieces(&copy, &sent), vec![], "never skipped: the hashes are good");
        skipped(&copy);
        let stale = stale_pieces(&copy, &sent);
        assert_eq!(stale.len(), 1);
        assert_eq!((stale[0].first, stale[0].pieces), (2, 1), "piece 2 only: piece 6 is not non-coherent");
        // A run over all the copy (its first hashing) names its three non-coherent pieces.
        let all = stale_pieces(&copy, &[copy.card_run(0, usize::MAX)]);
        assert_eq!(all.iter().map(|s| s.pieces).sum::<u32>(), 3);
        // After the switch went off and the copy was declared whole, a sent piece is still made invalid.
        resync(Mode::Off, |_, _, _| {});
        assert_eq!(stale_pieces(&copy, &sent).len(), 1);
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
        let skip = format_line(Mode::Skip, 2.0, [200_000_000, 10, 0, 0, 0], [0; 7]);
        assert!(skip.contains("100.0 MB declared written in non-coherent memory left on the card"), "{skip}");
        assert!(skip.contains("5.0 declared ranges dropped"), "{skip}");
        assert!(!skip.contains("stale="), "{skip}");
        let check = format_line(Mode::Check, 1.0, [0, 0, 1_000_000, 500_000, 0], [2, 8192, 3, 4, 9, 1, 5]);
        assert!(check.contains("stale=8192 bytes (2 reads"), "{check}");
        assert!(check.contains("not verified: 3 pages the title wrote"), "{check}");
        assert!(check.contains("5 accesses met as we let go"), "{check}");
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
