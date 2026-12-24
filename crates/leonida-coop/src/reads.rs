//! Reads of the title's memory that end with an answer, whatever is there. Written for Leonida.
//!
//! The session follows the title's pointers all through its step, and one of them may lead to memory the title has just given
//! back. Before each read the system was asked whether it may be read, and the answer was kept for a while. But to say how far
//! a region goes the system walks its pages, one by one: a quarter of a millisecond for 64 MB that are in use, eight for a
//! gigabyte, and about two in the title's big pools. Every thread kept 16 answers, for 180 updates at the most, and then asked
//! anew: 40 to 140 ms on the title's thread at one update in every ten seconds, and some at others.
//!
//! Now nothing is asked. The bytes are taken by a few instructions a handler watches ([`copy`]): where the processor finds
//! nothing there, the handler has the copy return and say so. What was refused before is refused now (nothing there, set aside
//! and not in use, not to be read, a guard page, no address at all), with one difference to the good: memory that goes between
//! the question and the read could end the game, and now it is one more read that found nothing.
//!
//! Some of the title's memory is away for a moment and comes back: to change one page of a view the runtime takes the whole
//! view away and maps it again. A handler of the runtime's has whoever touches it wait and try again, but only if it is asked
//! before the one here, which nothing fixes. So a read that finds nothing asks the runtime ([`memory_comes_back`]), and is
//! done again if that was all. It waits for as long as the change takes, as whoever else touches the view does: a picture that
//! is late is seen less than a car that is taken for gone. [`WAITS_AT_MOST`] is there for a change that never ends.
//!
//! A read that finds nothing costs some microseconds, for the system has to find the handler. Who asks for the same page a
//! third time within a moment is told no without another try ([`MISSED`]).
//!
//! Writes are not done this way: whether memory may be written is asked of the system as before (`trainer::safe_write`).
//!
//! In a session, with `LEONIDA_ONLINE_READS=1`. Without either the system is asked before each read, as before.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use leonida_core::watched::changes_over;

use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, EXCEPTION_IN_PAGE_ERROR, NTSTATUS, STATUS_GUARD_PAGE_VIOLATION};
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, EXCEPTION_RECORD,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, VirtualProtect, VirtualQuery,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

/// The lowest address a read is tried at, and the first behind the last.
const LOWEST: usize = 0x1_0000;
const HIGHEST: usize = 0x8000_0000_0000;
const PAGE: usize = 0x1000;
/// Up to so many bytes are all taken before the first of them is stored.
const SHORT: usize = 64;

std::arch::global_asm!(
    ".section .text,\"xr\"",
    // Up to 64 bytes, from both ends towards the middle. It has no frame and keeps to the registers any function may use. A
    // number of 1, 2, 4, 8 or 16 bytes is taken by one instruction and stored by one: another thread of the title writes it
    // meanwhile, and half of what it was is no number. 0: they were taken; or what the handler puts there, the address where
    // nothing was.
    ".p2align 4",
    ".globl leonida_coop_read_short",
    ".def leonida_coop_read_short; .scl 2; .type 32; .endef",
    "leonida_coop_read_short:",
    ".globl leonida_coop_read_short_from",
    "leonida_coop_read_short_from:",
    "cmp r8, 8",
    "jb 2f",
    "cmp r8, 16",
    "jae 5f",
    "mov rax, [rdx]",
    "mov r9, [rdx + r8 - 8]",
    "mov [rcx], rax",
    "mov [rcx + r8 - 8], r9",
    "xor eax, eax",
    "ret",
    "2:",
    "cmp r8, 4",
    "jb 3f",
    "mov eax, [rdx]",
    "mov r9d, [rdx + r8 - 4]",
    "mov [rcx], eax",
    "mov [rcx + r8 - 4], r9d",
    "xor eax, eax",
    "ret",
    "3:",
    "cmp r8, 2",
    "jb 4f",
    "movzx eax, word ptr [rdx]",
    "movzx r9d, word ptr [rdx + r8 - 2]",
    "mov [rcx], ax",
    "mov [rcx + r8 - 2], r9w",
    "xor eax, eax",
    "ret",
    "4:",
    "movzx eax, byte ptr [rdx]",
    "mov [rcx], al",
    "xor eax, eax",
    "ret",
    "5:",
    "cmp r8, 32",
    "ja 6f",
    "movups xmm0, [rdx]",
    "movups xmm1, [rdx + r8 - 16]",
    "movups [rcx], xmm0",
    "movups [rcx + r8 - 16], xmm1",
    "xor eax, eax",
    "ret",
    "6:",
    "movups xmm0, [rdx]",
    "movups xmm1, [rdx + 16]",
    "movups xmm2, [rdx + r8 - 32]",
    "movups xmm3, [rdx + r8 - 16]",
    "movups [rcx], xmm0",
    "movups [rcx + 16], xmm1",
    "movups [rcx + r8 - 32], xmm2",
    "movups [rcx + r8 - 16], xmm3",
    "xor eax, eax",
    "ret",
    ".globl leonida_coop_read_short_missed",
    "leonida_coop_read_short_missed:",
    "ret",
    // More than that.
    ".p2align 4",
    ".globl leonida_coop_read_long",
    ".def leonida_coop_read_long; .scl 2; .type 32; .endef",
    ".seh_proc leonida_coop_read_long",
    "leonida_coop_read_long:",
    "push rdi",
    ".seh_pushreg rdi",
    "push rsi",
    ".seh_pushreg rsi",
    ".seh_endprologue",
    "mov rdi, rcx",
    "mov rsi, rdx",
    "mov rcx, r8",
    ".globl leonida_coop_read_long_at",
    "leonida_coop_read_long_at:",
    "rep movsb",
    "xor eax, eax",
    "pop rsi",
    "pop rdi",
    "ret",
    ".globl leonida_coop_read_long_missed",
    "leonida_coop_read_long_missed:",
    "pop rsi",
    "pop rdi",
    "ret",
    ".seh_endproc",
);

unsafe extern "C" {
    /// `(to, from, bytes)`, 1 to 64 of them: 0 if they were taken, or an address that is not there, and nothing stored then.
    fn leonida_coop_read_short(to: *mut u8, from: *const u8, bytes: usize) -> usize;
    static leonida_coop_read_short_from: u8;
    static leonida_coop_read_short_missed: u8;
    /// The same for any number of them; what was taken before the first that is not there is stored.
    fn leonida_coop_read_long(to: *mut u8, from: *const u8, bytes: usize) -> usize;
    static leonida_coop_read_long_at: u8;
    static leonida_coop_read_long_missed: u8;
}

/// Where a thread that found nothing at `rip` goes on, if that is in one of the two copies.
fn goes_on_at(rip: usize) -> Option<usize> {
    let short = (&raw const leonida_coop_read_short_from) as usize..(&raw const leonida_coop_read_short_missed) as usize;
    if short.contains(&rip) {
        return Some(short.end);
    }
    (rip == (&raw const leonida_coop_read_long_at) as usize).then_some((&raw const leonida_coop_read_long_missed) as usize)
}

/// The system takes the guard off a page as it says that somebody touched it: it is put on again, and whose it is hears of
/// their own touch.
unsafe fn guard_again(at: usize) {
    // SAFETY: of our own process's pages, into a value of ours; one page keeps what it had, with the guard.
    unsafe {
        let mut is: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        let known = VirtualQuery(at as *const _, &mut is, size_of::<MEMORY_BASIC_INFORMATION>()) != 0;
        if known && is.State == MEM_COMMIT && is.Protect & PAGE_GUARD == 0 {
            let mut was = 0;
            VirtualProtect(at as *const _, 1, is.Protect | PAGE_GUARD, &mut was);
        }
    }
}

/// Where a read of memory that is not there was, if the fault is one. (The copies store into memory of ours too: a fault there
/// is a fault of ours, and is reported as any other.)
fn read_of(what: &EXCEPTION_RECORD) -> Option<usize> {
    const READ: usize = 0;
    let is_known = matches!(what.ExceptionCode, EXCEPTION_ACCESS_VIOLATION | EXCEPTION_IN_PAGE_ERROR | STATUS_GUARD_PAGE_VIOLATION);
    (is_known && what.NumberParameters >= 2 && what.ExceptionInformation[0] == READ).then_some(what.ExceptionInformation[1])
}

unsafe extern "system" fn found_nothing(info: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: what the system hands to a handler: the exception, and the registers of the thread that has it.
    unsafe {
        let (what, registers) = (&*(*info).ExceptionRecord, &mut *(*info).ContextRecord);
        let Some((at, goes_on)) = read_of(what).zip(goes_on_at(registers.Rip as usize)) else { return EXCEPTION_CONTINUE_SEARCH };
        if what.ExceptionCode == STATUS_GUARD_PAGE_VIOLATION {
            guard_again(at);
        }
        (registers.Rip, registers.Rax) = (goes_on as u64, at.max(1) as u64);
        EXCEPTION_CONTINUE_EXECUTION
    }
}

/// Whether somebody watches the copies: without, none is tried.
pub(crate) fn is_watched() -> bool {
    static IS: OnceLock<bool> = OnceLock::new();
    *IS.get_or_init(|| {
        // (Handlers that commit what is touched leave these alone, whichever of us is asked first.)
        leonida_core::watched::answer_for_themselves(
            (&raw const leonida_coop_read_short_from) as usize,
            (&raw const leonida_coop_read_long_missed) as usize,
        );
        // SAFETY: it only ever moves a thread that is in one of the copies above, to where that copy says that it failed.
        let watched = !unsafe { AddVectoredExceptionHandler(1, Some(found_nothing)) }.is_null();
        if !watched {
            tracing::warn!("online: nobody can watch over the reads; the system is asked before each, as before");
        }
        watched
    })
}

/// Whether reads are done this way, and not by asking first: in a session alone. (What else reads this way, the trainer's part
/// of the engine, does as before without one.)
#[inline]
pub(crate) fn on() -> bool {
    in_a_session() && are_wanted()
}

#[inline]
fn in_a_session() -> bool {
    // (All tests are in one, but one of them: with the switch set, the whole suite goes this way.)
    #[cfg(test)]
    return tests::SESSION.get();
    #[cfg(not(test))]
    crate::coop::is_active()
}

#[inline]
fn are_wanted() -> bool {
    // (Each test says for itself what it wants.)
    #[cfg(test)]
    return wanted() && is_watched();
    #[cfg(not(test))]
    {
        static ON: AtomicU8 = AtomicU8::new(0);
        decided(&ON, wanted, is_watched)
    }
}

/// Whether they are wanted and can be, asked once. `known`: 0, not yet; 1, they are; 2, they are not.
#[inline]
fn decided(known: &AtomicU8, wanted: impl FnOnce() -> bool, can: impl FnOnce() -> bool) -> bool {
    match known.load(Ordering::Acquire) {
        0 => {
            let on = wanted() && can();
            known.store(if on { 1 } else { 2 }, Ordering::Release);
            on
        }
        known => known == 1,
    }
}

fn wanted() -> bool {
    static WANTED: OnceLock<bool> = OnceLock::new();
    crate::hook::leonida_is_asked_for(&WANTED, "LEONIDA_ONLINE_READS")
}

/// What the runtime says of an address where nothing was found: whether it was away for a moment, and is to be read again. It
/// is told how many changes had ended before the read, and waits until that time at the most: `None`, it is away still.
pub type ComesBack = fn(usize, u64, Instant) -> Option<bool>;
static COMES_BACK: OnceLock<ComesBack> = OnceLock::new();

pub(crate) fn memory_comes_back(asks: ComesBack) {
    let _ = COMES_BACK.set(asks);
}

/// One read waits for so long at the most: something is wrong then, and the game is not to stand still for it. For a while
/// after that the reads of this thread do not wait at all.
const WAITS_AT_MOST: Duration = Duration::from_millis(250);
const WAITS_AGAIN_AFTER: Duration = Duration::from_secs(1);

// (A plain number, with nothing to do at the end of a thread.)
thread_local! {
    /// When a read of this thread waited in vain.
    static IN_VAIN: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// So long a read of this thread waits that begins to at `now`.
fn may_wait(now: Instant) -> Duration {
    let lately = IN_VAIN.get().is_some_and(|at| now.saturating_duration_since(at) < WAITS_AGAIN_AFTER);
    if lately { Duration::ZERO } else { WAITS_AT_MOST }
}

/// Pages where nothing was found just now, each in the place of its number: the page, how often it was tried (two bits), and
/// when, in the system's count of milliseconds, which goes on every 15 or so (its lowest 26 bits). All in one number, for all
/// threads: one that is written over by another's is tried once more.
static MISSED: [AtomicU64; 64] = [const { AtomicU64::new(0) }; 64];
const MISSED_WHEN: u64 = (1 << 26) - 1;
const MISSED_ONCE: u64 = 1 << 26;
/// Tried so often within one step of that count, and no more until the next.
const MISSED_AT_MOST: u64 = 2;

fn missed(at: usize) -> (u64, &'static AtomicU64) {
    let page = at / PAGE;
    (page as u64, &MISSED[(page ^ (page >> 6) ^ (page >> 12)) % MISSED.len()])
}

fn now() -> u64 {
    // SAFETY: no arguments; it reads the system's count.
    (unsafe { GetTickCount64() }) & MISSED_WHEN
}

/// A step of the session begins: the title went on since the one before, and what was not there may be.
pub(crate) fn a_step_begins() {
    MISSED.iter().for_each(|one| one.store(0, Ordering::Relaxed));
}

/// Whether it is known that there is nothing on the page of `at`.
#[inline]
fn is_known_missed(at: usize) -> bool {
    let (page, place) = missed(at);
    let known = place.load(Ordering::Relaxed);
    known >> 28 == page && (known >> 26) & 3 >= MISSED_AT_MOST && known & MISSED_WHEN == now()
}

#[cold]
fn note_missed(at: usize) {
    let (page, place) = missed(at);
    let (known, now) = (place.load(Ordering::Relaxed), now());
    let again = known >> 28 == page && known & MISSED_WHEN == now;
    let times = if again { ((known >> 26) & 3) + 1 } else { 1 };
    place.store(page << 28 | times.min(3) * MISSED_ONCE | now, Ordering::Relaxed);
}

/// Takes the `bytes` at `from` into `to`. `false`: not all of them are there or may be read, and nothing was stored.
/// (Something may be, of more than 64 bytes on several pages of which one goes that very moment.)
///
/// # Safety
///
/// `to` has room for that many bytes, and is no memory the title could have at `from`.
#[inline]
pub(crate) unsafe fn copy(to: *mut u8, from: usize, bytes: usize) -> bool {
    let Some(last) = bytes.checked_sub(1).and_then(|more| from.checked_add(more)) else { return false };
    if from < LOWEST || last >= HIGHEST {
        return false;
    }
    if is_known_missed(from) {
        crate::trainer::count_missed(0);
        return false;
    }
    let over_before = changes_over();
    // SAFETY: the room is the caller's word, so below; whatever `from` is, the copies are watched ([`on`] was asked before).
    unsafe {
        match take(to, from, bytes, last) {
            0 => true,
            missing => take_again((missing, over_before), to, (from, bytes, last)),
        }
    }
}

/// 0, or an address where nothing was.
///
/// # Safety
///
/// As [`copy`]'s; the copies are watched.
#[inline]
unsafe fn take(to: *mut u8, from: usize, bytes: usize, last: usize) -> usize {
    // SAFETY: the caller's word.
    unsafe {
        if bytes <= SHORT {
            return leonida_coop_read_short(to, from as *const u8, bytes);
        }
        match first_missing(from, last) {
            0 => leonida_coop_read_long(to, from as *const u8, bytes),
            missing => missing,
        }
    }
}

/// Nothing was at `missing`: that counts unless the runtime says that it was away for a moment.
#[cold]
unsafe fn take_again((mut missing, mut over_before): (usize, u64), to: *mut u8, (from, bytes, last): (usize, usize, usize)) -> bool {
    let Some(comes_back) = COMES_BACK.get() else {
        note_missed(missing);
        crate::trainer::count_missed(1);
        return false;
    };
    let began = Instant::now();
    let until = began + may_wait(began);
    let (mut faults, mut found, mut away) = (1, false, false);
    loop {
        match comes_back(missing, over_before, until) {
            Some(true) => away = true,
            Some(false) => {
                note_missed(missing);
                break;
            }
            // (It is there, only not now: that is no page to be held for missing.)
            None => {
                away = true;
                if until > began {
                    IN_VAIN.set(Some(Instant::now()));
                }
                break;
            }
        }
        over_before = changes_over();
        // SAFETY: the caller's word.
        missing = unsafe { take(to, from, bytes, last) };
        found = missing == 0;
        if found {
            break;
        }
        faults += 1;
        // (Each time it was a change of its own that ended. The runtime sees to the time only while one is under way.)
        if Instant::now() >= until {
            break;
        }
    }
    crate::trainer::count_away(away, began.elapsed());
    if !found {
        crate::trainer::count_missed(faults);
    }
    found
}

/// The first address, one of each page from the one of `first` to that of `last`, that cannot be read; 0: they all can. (A long
/// copy that stops in the middle would have stored what is before.)
unsafe fn first_missing(first: usize, last: usize) -> usize {
    if first / PAGE == last / PAGE {
        return 0;
    }
    let mut one = 0u8;
    let mut pages = std::iter::once(first).chain((first / PAGE + 1..=last / PAGE).map(|page| page * PAGE));
    // SAFETY: one byte into one of ours.
    pages.find_map(|at| Some(unsafe { leonida_coop_read_short(&mut one, at as *const u8, 1) }).filter(|at| *at != 0)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trainer;
    use windows_sys::Win32::System::Memory::{
        MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_NOACCESS,
        PAGE_READONLY, PAGE_READWRITE, VirtualAlloc, VirtualFree,
    };

    thread_local! {
        /// This thread's test is in a session.
        pub(super) static SESSION: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    }

    /// Pages of the test's own, set aside; those in use are filled with a byte that tells their place.
    struct Pages(usize);

    impl Pages {
        const MANY: usize = 16;

        fn new() -> Self {
            // SAFETY: new memory.
            let at = unsafe { VirtualAlloc(std::ptr::null(), Self::MANY * PAGE, MEM_RESERVE, PAGE_NOACCESS) };
            assert!(!at.is_null());
            Self(at as usize)
        }

        fn at(&self, page: usize) -> usize {
            self.0 + page * PAGE
        }

        /// This page is in use, and may be used like that.
        fn is(&self, page: usize, protect: u32) -> usize {
            let at = self.at(page);
            // SAFETY: a page of ours.
            unsafe {
                assert!(!VirtualAlloc(at as *const _, PAGE, MEM_COMMIT, PAGE_READWRITE).is_null());
                (0..PAGE).for_each(|i| ((at + i) as *mut u8).write(Self::byte(at + i)));
                let mut was = 0;
                assert_ne!(VirtualProtect(at as *const _, PAGE, protect, &mut was), 0);
            }
            at
        }

        fn byte(at: usize) -> u8 {
            (at ^ (at >> 8) ^ 0x5A) as u8
        }

        fn protect(&self, page: usize) -> u32 {
            // SAFETY: a question about pages of ours.
            unsafe {
                let mut is: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                VirtualQuery(self.at(page) as *const _, &mut is, size_of::<MEMORY_BASIC_INFORMATION>());
                is.Protect
            }
        }
    }

    impl Drop for Pages {
        fn drop(&mut self) {
            // SAFETY: what `new` set aside.
            unsafe { VirtualFree(self.0 as *mut _, 0, MEM_RELEASE) };
        }
    }

    /// What is there, by the way before (`None`: it may not be read) and by this one; what was refused left the room as it was.
    fn both(at: usize, bytes: usize) -> [Option<Vec<u8>>; 2] {
        assert!(is_watched());
        const EMPTY: u8 = 0xEE;
        let mut asked = vec![EMPTY; bytes];
        let asked = trainer::read_after_asking(at, &mut asked).then_some(asked);
        // (Each read is tried, whatever was missed there just now.)
        missed(at).1.store(0, Ordering::Relaxed);
        let mut watched = vec![EMPTY; bytes + 16];
        // SAFETY: room of ours.
        let there = unsafe { copy(watched.as_mut_ptr(), at, bytes) };
        let beyond = if there { bytes } else { 0 };
        assert!(watched[beyond..].iter().all(|b| *b == EMPTY), "{at:#x}, {bytes} bytes: stored where nothing was to be");
        watched.truncate(bytes);
        [asked, there.then_some(watched)]
    }

    #[track_caller]
    fn is_refused(at: usize, bytes: usize) {
        assert_eq!(both(at, bytes), [None, None], "{at:#x}, {bytes} bytes");
    }

    #[track_caller]
    fn is_read(at: usize, bytes: usize) {
        let is: Vec<u8> = (at..at + bytes).map(Pages::byte).collect();
        assert_eq!(both(at, bytes), [Some(is.clone()), Some(is)], "{at:#x}, {bytes} bytes");
    }

    const LENGTHS: [usize; 24] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 15, 16, 17, 24, 31, 32, 33, 48, 63, 64, 65, 100, 128, 1_000];

    #[test]
    fn what_is_no_address_is_refused_as_before() {
        for at in [0, 1, 8, 0xFFF, 0x1000, 0xFFFF, HIGHEST, HIGHEST + 8, 0xFFFF_8000_0000_0000, 0xDEAD_BEEF_DEAD_BEEF, usize::MAX] {
            for bytes in [1, 4, 8, 16, 200] {
                is_refused(at, bytes);
            }
        }
        // (The last one ends where no address is, or after the greatest number.)
        for at in [HIGHEST - 4, usize::MAX - 3, 0xFFFC] {
            is_refused(at, 8);
        }
        is_refused(HIGHEST - 0x1000, 8);
        let there = Pages::new();
        is_refused(there.is(0, PAGE_READWRITE), 0);
    }

    #[test]
    fn what_is_there_is_read_whole_at_any_length() {
        let pages = Pages::new();
        for protect in [PAGE_READWRITE, PAGE_READONLY, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE] {
            let at = pages.is(3, protect);
            for bytes in LENGTHS {
                for from in [0, 1, 7, 64, PAGE - bytes] {
                    is_read(at + from, bytes);
                }
            }
        }
    }

    #[test]
    fn what_is_not_there_is_refused_as_before() {
        let pages = Pages::new();
        // Set aside and not in use; in use and not to be touched; used no more; given back.
        is_refused(pages.at(1), 8);
        is_refused(pages.is(2, PAGE_NOACCESS), 8);
        let gone = pages.is(3, PAGE_READWRITE);
        is_read(gone, 8);
        // SAFETY: a page of ours.
        unsafe { VirtualFree(gone as *mut _, PAGE, MEM_DECOMMIT) };
        // (The way before keeps its answer for a while, and a read then ended the game. It has to ask anew.)
        trainer::bump_safe_mem_epoch();
        for bytes in LENGTHS {
            is_refused(gone, bytes);
        }
    }

    #[test]
    fn a_guard_page_is_refused_and_keeps_its_guard() {
        let pages = Pages::new();
        let at = pages.is(5, PAGE_READWRITE | PAGE_GUARD);
        for bytes in LENGTHS {
            is_refused(at + 16, bytes);
            assert_eq!(pages.protect(5), PAGE_READWRITE | PAGE_GUARD, "{bytes} bytes");
        }
        // The other way round: the last bytes of what comes before it, and its first.
        pages.is(4, PAGE_READWRITE);
        for bytes in LENGTHS.into_iter().filter(|b| *b > 1) {
            is_refused(at - bytes / 2, bytes);
            is_read(at - bytes, bytes);
        }
        assert_eq!(pages.protect(5), PAGE_READWRITE | PAGE_GUARD);
    }

    #[test]
    fn over_the_edge_of_two_regions_it_is_all_or_nothing() {
        let pages = Pages::new();
        // One of each sort beside another: that is two regions for the system.
        pages.is(1, PAGE_READWRITE);
        pages.is(2, PAGE_READONLY);
        pages.is(3, PAGE_EXECUTE_READ);
        pages.is(4, PAGE_NOACCESS);
        pages.is(6, PAGE_READWRITE);
        for bytes in LENGTHS.into_iter().filter(|b| *b > 1) {
            for before in [1, bytes / 2, bytes - 1] {
                is_read(pages.at(2) - before, bytes);
                is_read(pages.at(3) - before, bytes);
                is_refused(pages.at(4) - before, bytes);
                // Nothing before it, nothing behind it.
                is_refused(pages.at(6) - before, bytes);
                is_refused(pages.at(7) - before, bytes);
            }
        }
        is_read(pages.at(1) + 100, 2 * PAGE);
        is_refused(pages.at(1) + 100, 3 * PAGE);
    }

    /// The one difference: the way before refused code that may be run and not read. No processor of ours keeps that apart, and
    /// nothing in the game is marked so.
    #[test]
    fn code_that_may_only_be_run_is_read_all_the_same() {
        let pages = Pages::new();
        let at = pages.is(1, PAGE_EXECUTE);
        let is: Vec<u8> = (at..at + 8).map(Pages::byte).collect();
        assert_eq!(both(at, 8), [None, Some(is)]);
    }

    /// The title gives a page back and takes it again on another thread while this one reads it: each read is whole or refused.
    #[test]
    fn what_goes_while_it_is_read_is_one_more_read_that_found_nothing() {
        let pages = Pages::new();
        let at = pages.at(0);
        let over = std::sync::atomic::AtomicBool::new(false);
        let (mut whole, mut nothing) = (0u32, 0u32);
        std::thread::scope(|on| {
            on.spawn(|| {
                // SAFETY: a page of ours, which only the watched copies read.
                while !over.load(Ordering::Relaxed) {
                    unsafe {
                        VirtualAlloc(at as *const _, PAGE, MEM_COMMIT, PAGE_READWRITE);
                        (0..64).for_each(|i| ((at + i * 8) as *mut u64).write_volatile(u64::MAX));
                        std::thread::yield_now();
                        VirtualFree(at as *mut _, PAGE, MEM_DECOMMIT);
                    }
                }
            });
            assert!(is_watched());
            let began = std::time::Instant::now();
            while (whole < 100 || nothing < 100) && began.elapsed().as_secs() < 20 {
                let mut value = 1u64;
                // SAFETY: room of ours.
                if unsafe { copy((&raw mut value).cast(), at, 8) } {
                    assert!(value == 0 || value == u64::MAX, "{value:#x}");
                    whole += 1;
                } else {
                    assert_eq!(value, 1);
                    nothing += 1;
                }
            }
            over.store(true, Ordering::Relaxed);
        });
        assert!(whole >= 100 && nothing >= 100, "{whole} {nothing}");
    }

    /// A page with nothing on it is tried twice in a moment, not a hundred times; and it is tried again after that.
    #[test]
    fn who_follows_the_same_dead_pointer_all_the_time_is_told_at_once() {
        let pages = Pages::new();
        let at = pages.at(9);
        assert!(is_watched());
        let mut value = [0u8; 8];
        // SAFETY: room of ours.
        let mut tries = || unsafe { copy(value.as_mut_ptr(), at + 8, 8) };
        let known = (0..1_000).find(|_| !tries() && is_known_missed(at));
        assert!(known.is_some(), "it is known after the second in the same moment");
        // (That of another page is not.)
        assert!(!is_known_missed(at + PAGE) && !is_known_missed(at - PAGE));
        pages.is(9, PAGE_READWRITE);
        std::thread::sleep(std::time::Duration::from_millis(40));
        assert!(!is_known_missed(at) && tries());
    }

    /// The game's own report of what ends it is told of every fault nobody took: of these it hears nothing, and of one that
    /// is no read of ours, at the same place, it does.
    #[test]
    fn the_report_of_a_crash_hears_nothing_of_them() {
        const CHILD: &str = "LEONIDA_TEST_READS_REPORTED";
        const OVER: &str = "the reads are over";
        if std::env::var_os(CHILD).is_some() {
            leonida_loader::report_crashes();
            assert!(is_watched());
            let pages = Pages::new();
            pages.is(3, PAGE_READWRITE | PAGE_GUARD);
            let mut into = [0u8; 200];
            for i in 0..1_600 {
                let at = pages.at(i % Pages::MANY);
                missed(at).1.store(0, Ordering::Relaxed);
                // SAFETY: room of ours.
                assert!(!unsafe { copy(into.as_mut_ptr(), at, 1 + i % 200) });
            }
            eprintln!("{OVER}");
            // SAFETY: none, and there is nothing: that is how this process ends.
            unsafe { (pages.at(1) as *const u8).read_volatile() };
            unreachable!("nothing is there");
        }
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap(), "--test-threads=1", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&child.stderr);
        let (of_the_reads, of_the_other) = said.split_once(OVER).unwrap_or_else(|| panic!("{said}"));
        assert!(!of_the_reads.contains("exception"), "{of_the_reads}");
        assert!(of_the_other.contains("first-chance exception") && !child.status.success(), "{of_the_other}");
    }

    /// Only a read of the copies is theirs to answer for: not a fault of what they store into, and not one of anybody else's.
    #[test]
    fn a_fault_that_is_no_read_of_theirs_is_left_alone() {
        use windows_sys::Win32::System::Diagnostics::Debug::CONTEXT;
        let copies = [
            ((&raw const leonida_coop_read_short_from) as usize + 8, (&raw const leonida_coop_read_short_missed) as usize),
            ((&raw const leonida_coop_read_long_at) as usize, (&raw const leonida_coop_read_long_missed) as usize),
        ];
        let answer = |code: NTSTATUS, does: usize, rip: usize| {
            let mut what = EXCEPTION_RECORD { ExceptionCode: code, NumberParameters: 2, ..Default::default() };
            what.ExceptionInformation[..2].copy_from_slice(&[does, 0x7FF0_0000]);
            let mut registers = CONTEXT { Rip: rip as u64, Rax: 5, ..Default::default() };
            let mut info = EXCEPTION_POINTERS { ExceptionRecord: &mut what, ContextRecord: &mut registers };
            // SAFETY: what a handler is given, made up here; there is no guard page at that address.
            let says = unsafe { found_nothing(&mut info) };
            (says == EXCEPTION_CONTINUE_EXECUTION).then_some((registers.Rip as usize, registers.Rax))
        };
        let [reads, writes, runs] = [0, 1, 8];
        for (rip, goes_on) in copies {
            for code in [EXCEPTION_ACCESS_VIOLATION, EXCEPTION_IN_PAGE_ERROR, STATUS_GUARD_PAGE_VIOLATION] {
                assert_eq!(answer(code, reads, rip), Some((goes_on, 0x7FF0_0000)));
                assert_eq!(answer(code, writes, rip), None, "what they store into is ours");
                assert_eq!(answer(code, runs, rip), None);
                assert_eq!(answer(code, reads, goes_on + 64), None, "of somebody else's code");
            }
            assert_eq!(answer(0xC000_001D_u32 as NTSTATUS, reads, rip), None, "no such instruction");
        }
    }

    /// `LEONIDA_ONLINE_READS=1` does not ask the system, in a session; without either it is asked.
    #[test]
    fn the_switch_and_a_session_end_the_asking() {
        let pages = Pages::new();
        let at = pages.is(1, PAGE_READONLY);
        let is = u64::from_ne_bytes(std::array::from_fn(|i| Pages::byte(at + i)));
        let asked_for = || {
            trainer::bump_safe_mem_epoch();
            trainer::take_asked();
            assert_eq!(trainer::safe_read::<u64>(at), Some(is));
            assert_eq!(trainer::FastSafeReader::new().read::<u64>(at), Some(is));
            let mut bytes = [0; 8];
            assert!(trainer::safe_read_bytes(at, &mut bytes) && bytes == is.to_ne_bytes());
            assert!(trainer::safe_read::<u64>(pages.at(2)).is_none());
            trainer::take_asked()
        };
        let asks = |asked: trainer::Asked| asked.to_read >= 2 && asked.missed == 0;
        if std::env::var_os("LEONIDA_ONLINE_READS").is_none() {
            assert!(asks(asked_for()), "it is off");
        }
        crate::hook::SAY_YES.with_borrow_mut(|all| all.push("LEONIDA_ONLINE_READS"));
        let now = asked_for();
        assert_eq!((now.to_read, now.to_write, now.missed), (0, 0, 1));
        SESSION.set(false);
        assert!(asks(asked_for()), "there is no session");
        SESSION.set(true);
        // Whether it may be written is asked either way.
        trainer::take_asked();
        assert!(!trainer::safe_write::<u64>(at, 1));
        assert_eq!(trainer::take_asked().to_write, 1);
        assert_eq!(trainer::safe_read::<u64>(at), Some(is));
        crate::hook::SAY_YES.with_borrow_mut(|all| all.clear());
    }

    /// Whether they are on is asked once, and both the player and the system have to say yes.
    #[test]
    fn they_are_on_if_they_are_wanted_and_can_be() {
        for (wants, can) in [(true, true), (true, false), (false, true), (false, false)] {
            let known = AtomicU8::new(0);
            assert_eq!(decided(&known, || wants, || can), wants && can);
            assert_eq!(decided(&known, || unreachable!(), || unreachable!()), wants && can, "asked once");
        }
        // Without the player's word nobody is registered.
        assert!(!decided(&AtomicU8::new(0), || false, || unreachable!()));
    }

    /// An object that is made in the next step where a dead pointer led in the one before is there at once.
    #[test]
    fn what_was_missed_in_one_step_is_tried_in_the_next() {
        let pages = Pages::new();
        let at = pages.at(7);
        assert!(is_watched());
        let mut value = [0u8; 8];
        // SAFETY: room of ours.
        let mut tries = || unsafe { copy(value.as_mut_ptr(), at, 8) };
        for _ in 0..50 {
            (0..1_000).find(|_| !tries() && is_known_missed(at)).expect("it is known");
            pages.is(7, PAGE_READWRITE);
            a_step_begins();
            assert!(tries());
            // SAFETY: a page of ours.
            unsafe { VirtualFree(at as *mut _, PAGE, MEM_DECOMMIT) };
        }
    }

    /// A thread that waited in vain does not do so again at once.
    #[test]
    fn who_waited_in_vain_waits_no_more_for_a_while() {
        let now = Instant::now();
        assert_eq!(may_wait(now), WAITS_AT_MOST);
        IN_VAIN.set(Some(now));
        assert_eq!(may_wait(now + WAITS_AGAIN_AFTER / 2), Duration::ZERO);
        assert_eq!(may_wait(now + WAITS_AGAIN_AFTER), WAITS_AT_MOST);
    }

    /// Not a test: what each way costs here. `cargo test --release -p leonida-coop reads -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn what_a_read_costs() {
        const BIG: usize = 256 << 20;
        // SAFETY: new memory of ours, given back at the end.
        let big = unsafe { VirtualAlloc(std::ptr::null(), BIG, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(big, 0);
        (0..BIG / PAGE).for_each(|i| unsafe { ((big + i * PAGE) as *mut u64).write(i as u64) });
        assert!(is_watched());
        let one = |name: &str, times: u32, does: &mut dyn FnMut(usize) -> bool| {
            let began = std::time::Instant::now();
            let there = (0..times as usize).filter(|i| does(*i)).count();
            println!("{name}: {:.1} ns each, {there} of {times} found", began.elapsed().as_nanos() as f64 / f64::from(times));
        };
        let mut into = [0u8; 16];
        let place = |i: usize| big + (i * 4_096 * 17) % (BIG - 4_096);
        one("8 bytes after asking, the answer kept", 1_000_000, &mut |i| trainer::read_after_asking(place(i), &mut into[..8]));
        one("8 bytes after asking, nothing kept", 20, &mut |i| {
            trainer::bump_safe_mem_epoch();
            trainer::read_after_asking(place(i), &mut into[..8])
        });
        // SAFETY: room of ours, so below.
        one("8 bytes watched", 1_000_000, &mut |i| unsafe { copy(into.as_mut_ptr(), place(i), 8) });
        one("16 bytes watched", 1_000_000, &mut |i| unsafe { copy(into.as_mut_ptr(), place(i), 16) });
        let nothing = Pages::new();
        one("8 bytes that are not there, each time tried", 2_000, &mut |_| unsafe {
            leonida_coop_read_short(into.as_mut_ptr(), nothing.at(1) as *const u8, 8) == 0
        });
        one("8 bytes that are not there, known", 100_000, &mut |_| unsafe { copy(into.as_mut_ptr(), nothing.at(1), 8) });
        unsafe { VirtualFree(big as *mut _, 0, MEM_RELEASE) };
    }
}
