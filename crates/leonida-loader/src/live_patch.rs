//! Changing the title's code while it runs.
//!
//! [`patch_live`] is the one way in. Bytes that lie in one aligned 16-byte line change in one
//! exchange: a thread fetches the old line or the new one, never a mix. Longer ones (a hook's
//! 14-byte jump) are written with every other thread of the process stopped, and only once none
//! of them is between the first byte and the last: such a thread would go on in the middle of
//! the new instruction. A thread at the first byte itself is fine, it runs the new code whole.
//!
//! [`movable`] tells whether a function's first bytes can run elsewhere, which a hook that keeps
//! the original callable needs: a matching hash says they are the expected bytes, not that they
//! can be moved.

use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use iced_x86::{Decoder, DecoderOptions, FlowControl};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_CONTROL_AMD64, FlushInstructionCache, GetThreadContext,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, GetExitCodeThread, GetThreadId, ResumeThread,
    SuspendThread, THREAD_GET_CONTEXT, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
};

use crate::detour::DetourError;

/// The longest write [`patch_live`] takes.
const MAX: usize = 32;
/// Threads it can stop: the title and its host have a few hundred.
const MAX_THREADS: usize = 4096;
/// How often it asks again when a thread stands in the bytes, a millisecond apart.
const TRIES: usize = 50;

/// How long it waits for others who stop threads, in all its tries together. They are through in far less, and on a PC full of work in a second or two. Only
/// if somebody who does not ask has stopped one of them, that one never comes back, and whoever waits for this code to be changed is not to stand with it.
const PATIENCE: Duration = Duration::from_secs(10);

/// Whether `code`, the first bytes of the function at `at`, can run from another address as they
/// are: whole instructions that end at the last byte, none that jumps, calls or returns, none
/// that names memory by its own address. `Err` says what stands in the way.
pub fn movable(code: &[u8], at: usize) -> Result<(), &'static str> {
    let mut decoder = Decoder::with_ip(64, code, at as u64, DecoderOptions::NONE);
    if code.is_empty() {
        return Err("no instruction");
    }
    while decoder.can_decode() {
        let one = decoder.decode();
        if one.is_invalid() {
            // Also an instruction the last byte cuts.
            return Err("they do not end with an instruction");
        }
        if one.flow_control() != FlowControl::Next {
            return Err("one of them jumps, calls or returns");
        }
        if one.is_ip_rel_memory_operand() {
            return Err("one of them addresses memory from where it is");
        }
    }
    Ok(())
}

/// Whether an instruction of the function `body`, which starts at `at`, jumps to a byte of
/// `within` (offsets from its start). Reads instructions one after the other up to the first run
/// of padding: enough for a check made beforehand, on a file.
pub fn branches_into(body: &[u8], at: usize, within: std::ops::Range<usize>) -> bool {
    let mut decoder = Decoder::with_ip(64, body, at as u64, DecoderOptions::NONE);
    while decoder.can_decode() {
        let one = decoder.decode();
        if one.is_invalid() || one.code() == iced_x86::Code::Int3 {
            break;
        }
        if matches!(
            one.flow_control(),
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch
        ) && (one.near_branch_target() as usize)
            .checked_sub(at)
            .is_some_and(|to| within.contains(&to))
        {
            return true;
        }
    }
    false
}

/// Writes `new` over the bytes `old` at `target` while the title runs. On an error the code is
/// as it was.
///
/// # Safety
/// `target` is mapped code whose bytes `old` are whole instructions no branch enters but at the
/// first, or the operand of one; `new` may stand there from then on, for any thread.
pub unsafe fn patch_live(target: usize, old: &[u8], new: &[u8]) -> Result<(), DetourError> {
    if old.is_empty() || old.len() > MAX || new.len() != old.len() {
        return Err(DetourError::Length(new.len()));
    }
    if (target & 15) + old.len() <= 16 && std::arch::is_x86_feature_detected!("cmpxchg16b") {
        // SAFETY: as this function's contract; one 16-byte line.
        return unsafe { exchange(target, old, new) };
    }
    // SAFETY: as this function's contract.
    unsafe { write_stopped(target, old, new, PATIENCE) }
}

/// [`patch_live`] within one aligned 16-byte line.
///
/// # Safety
/// As [`patch_live`]; the bytes lie in one such line and the processor has `cmpxchg16b`.
pub(crate) unsafe fn exchange(target: usize, old: &[u8], new: &[u8]) -> Result<(), DetourError> {
    let (start, offset) = (target & !15, target & 15);
    let mut before = 0u32;
    // SAFETY: the aligned 16 bytes that hold them, in one page of mapped code; made writable for
    // the exchange and given their protection back.
    unsafe {
        if VirtualProtect(start as *const _, 16, PAGE_EXECUTE_READWRITE, &mut before) == 0 {
            return Err(DetourError::Protect(target));
        }
        let word = start as *mut u128;
        // Exchanging 0 for 0 reads the 16 bytes whole.
        let now = std::arch::x86_64::cmpxchg16b(word, 0, 0, Ordering::SeqCst, Ordering::SeqCst);
        let mut bytes = now.to_le_bytes();
        let here = &mut bytes[offset..offset + old.len()];
        let ours = *here == *old;
        here.copy_from_slice(new);
        let next = u128::from_le_bytes(bytes);
        let written = ours
            && std::arch::x86_64::cmpxchg16b(word, now, next, Ordering::SeqCst, Ordering::SeqCst) == now;
        VirtualProtect(start as *const _, 16, before, &mut before);
        FlushInstructionCache(GetCurrentProcess(), start as *const _, 16);
        if written { Ok(()) } else { Err(DetourError::OtherCode(target)) }
    }
}

/// `NtGetNextThread(process, thread, access, attributes, flags, next)`: the process's threads one
/// after the other, straight from the kernel. The documented list (a toolhelp snapshot) allocates,
/// which nothing here may do once a thread is stopped: it may hold the heap's lock.
type NextThread = unsafe extern "system" fn(HANDLE, HANDLE, u32, u32, u32, *mut HANDLE) -> i32;
const NO_MORE_ENTRIES: i32 = 0x8000_001A_u32 as i32;

fn next_thread() -> Option<NextThread> {
    static FOUND: OnceLock<Option<NextThread>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let name: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        // SAFETY: ntdll is in every process, and the function has that signature since Windows Vista.
        unsafe {
            let found = GetProcAddress(GetModuleHandleW(name.as_ptr()), c"NtGetNextThread".as_ptr().cast())?;
            Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, NextThread>(found))
        }
    })
}

/// `GetThreadContext` wants a 16-byte aligned context.
#[repr(C, align(16))]
struct Aligned(CONTEXT);

/// Whether a thread is over: it runs no code any more, and cannot be stopped either. The kernel goes on listing it for as
/// long as anybody holds a handle to it, which may be for good.
///
/// # Safety
/// `thread` is a handle with the right to ask.
unsafe fn is_over(thread: HANDLE) -> bool {
    /// `STILL_ACTIVE`: also what a thread may return, and is then taken for running.
    const RUNS: u32 = 259;
    let mut code = RUNS;
    // SAFETY: as this function's contract; a call into the kernel.
    unsafe { GetExitCodeThread(thread, &mut code) != 0 && code != RUNS }
}

/// The process's threads, stopped but for the caller's; dropped, they go on.
struct Stopped {
    /// Each thread found, in the kernel's order, and whether it was stopped here.
    threads: Vec<(HANDLE, bool)>,
}

enum Halt {
    /// Every other thread stands still, outside the bytes asked about.
    Clear,
    /// One stands in them, or one could not be stopped just now.
    Busy,
}

impl Stopped {
    /// With the room for every thread, taken before the first is stopped.
    fn new() -> Self {
        Self { threads: Vec::with_capacity(MAX_THREADS) }
    }

    /// Stops the other threads. From the first one on, nothing here allocates, frees, logs or
    /// takes a lock: only calls into the kernel.
    fn stop(&mut self, next: NextThread, within: std::ops::Range<usize>) -> Halt {
        // SAFETY: zeroed is a valid CONTEXT.
        let mut context = Aligned(unsafe { std::mem::zeroed() });
        // SAFETY: calls into the kernel on handles opened here and closed on drop.
        unsafe {
            let me = GetCurrentThreadId();
            let access =
                THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_LIMITED_INFORMATION;
            loop {
                let known = self.threads.len();
                loop {
                    let last = self.threads.last().map_or(std::ptr::null_mut(), |t| t.0);
                    let mut thread: HANDLE = std::ptr::null_mut();
                    let status = next(GetCurrentProcess(), last, access, 0, 0, &mut thread);
                    if status == NO_MORE_ENTRIES {
                        break;
                    }
                    if status < 0 {
                        return Halt::Busy;
                    }
                    if self.threads.len() == self.threads.capacity() {
                        CloseHandle(thread);
                        return Halt::Busy;
                    }
                    let other = GetThreadId(thread) != me;
                    let stopped = other && SuspendThread(thread) != u32::MAX;
                    self.threads.push((thread, stopped));
                    if other && !stopped && !is_over(thread) {
                        // On its way out: over by the next try.
                        return Halt::Busy;
                    }
                }
                // Reading where a thread is also waits until it has really stopped.
                for &(thread, stopped) in &self.threads[known..] {
                    if !stopped {
                        continue;
                    }
                    context.0.ContextFlags = CONTEXT_CONTROL_AMD64;
                    if GetThreadContext(thread, &mut context.0) == 0
                        || within.contains(&(context.0.Rip as usize))
                    {
                        return Halt::Busy;
                    }
                }
                // Threads one of them made before it stopped are after it in the kernel's list.
                if self.threads.len() == known {
                    return Halt::Clear;
                }
            }
        }
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        // Every thread goes on before the first handle is closed or the list is freed.
        // SAFETY: handles opened by `stop`, each resumed as often as it was suspended there.
        unsafe {
            for &(thread, stopped) in &self.threads {
                if stopped {
                    ResumeThread(thread);
                }
            }
            for &(thread, _) in &self.threads {
                CloseHandle(thread);
            }
        }
    }
}

/// [`patch_live`] with the other threads stopped. For others who stop threads it waits for `most` in all.
///
/// # Safety
/// As [`patch_live`].
unsafe fn write_stopped(target: usize, old: &[u8], new: &[u8], most: Duration) -> Result<(), DetourError> {
    let next = next_thread().ok_or(DetourError::Busy(target))?;
    let len = old.len();
    again_and_again(most, |left| {
        let mut others = Stopped::new();
        let Some(alone) = leonida_core::stops::alone_within(left) else { return Some(Err(DetourError::Others(target))) };
        let done = match others.stop(next, target + 1..target + len) {
            Halt::Busy => None,
            Halt::Clear => {
                let mut before = 0u32;
                // SAFETY: mapped code, by contract, that no thread is in; made writable for the
                // write and given its protection back. Calls into the kernel and plain copies.
                Some(unsafe {
                    if std::slice::from_raw_parts(target as *const u8, len) != old {
                        Err(DetourError::OtherCode(target))
                    } else if VirtualProtect(target as *const _, len, PAGE_EXECUTE_READWRITE, &mut before) == 0 {
                        Err(DetourError::Protect(target))
                    } else {
                        std::ptr::copy_nonoverlapping(new.as_ptr(), target as *mut u8, len);
                        VirtualProtect(target as *const _, len, before, &mut before);
                        FlushInstructionCache(GetCurrentProcess(), target as *const _, len);
                        Ok(())
                    }
                })
            }
        };
        // (Everybody goes on first. And nobody else has to wait while this waits for the next try.)
        drop(others);
        drop(alone);
        done
    })
    .unwrap_or(Err(DetourError::Busy(target)))
}

/// Asks `one` up to [`TRIES`] times, a millisecond apart, until it has an answer. It is told how much is left of `most`, which is for all times together.
fn again_and_again<T>(most: Duration, mut one: impl FnMut(Duration) -> Option<T>) -> Option<T> {
    let end = Instant::now() + most;
    for _ in 0..TRIES {
        if let Some(done) = one(end.saturating_duration_since(Instant::now())) {
            return Some(done);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64};
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc,
        VirtualFree,
    };

    /// A page of ours that holds `code`, to run.
    fn page(code: &[u8]) -> usize {
        // SAFETY: a private page, filled and then made executable.
        unsafe {
            let mem = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
            assert!(!mem.is_null());
            std::ptr::write_bytes(mem.cast::<u8>(), 0xCC, 0x1000);
            std::ptr::copy_nonoverlapping(code.as_ptr(), mem.cast::<u8>(), code.len());
            let mut old = 0u32;
            assert_ne!(VirtualProtect(mem, 0x1000, PAGE_EXECUTE_READ, &mut old), 0);
            FlushInstructionCache(GetCurrentProcess(), mem, code.len());
            mem as usize
        }
    }

    // Hand-written instructions, none of them from the title.
    const SUB_RSP: [u8; 4] = [0x48, 0x83, 0xEC, 0x28];
    const MOV_EAX_5: [u8; 5] = [0xB8, 5, 0, 0, 0];
    const ADD_RSP: [u8; 4] = [0x48, 0x83, 0xC4, 0x28];

    #[test]
    fn whole_plain_instructions_are_movable_and_nothing_else_is() {
        let plain = [&SUB_RSP[..], &MOV_EAX_5, &ADD_RSP].concat();
        assert_eq!(movable(&plain, 0x1000), Ok(()));
        for cut in [1, 2, 3, 5, 8, 10] {
            assert!(movable(&plain[..cut], 0x1000).is_err(), "cut at {cut}");
        }
        let with = |last: &[u8]| movable(&[&SUB_RSP[..], last].concat(), 0x1000);
        assert!(with(&[0x8B, 0x05, 1, 0, 0, 0]).is_err(), "mov eax, [rip+1]");
        assert!(with(&[0x48, 0x8D, 0x0D, 1, 0, 0, 0]).is_err(), "lea rcx, [rip+1]");
        assert!(with(&[0x74, 0x02]).is_err(), "je +2");
        assert!(with(&[0xEB, 0x02]).is_err(), "jmp +2");
        assert!(with(&[0xE8, 1, 0, 0, 0]).is_err(), "call +1");
        assert!(with(&[0xFF, 0xD0]).is_err(), "call rax");
        assert!(with(&[0xE3, 0x02]).is_err(), "jrcxz +2");
        assert!(with(&[0xC3]).is_err(), "ret");
        assert!(with(&[0x06]).is_err(), "no such instruction");
        assert!(movable(&[], 0x1000).is_err());
    }

    #[test]
    fn a_branch_back_into_the_first_bytes_is_found() {
        // sub rsp, 28h; mov eax, 5; jmp to `to`; ret.
        let with = |to: i8| {
            [&SUB_RSP[..], &MOV_EAX_5, &[0xEB, (to - 11) as u8, 0xC3]].concat()
        };
        assert!(branches_into(&with(4), 0x1000, 1..9));
        assert!(!branches_into(&with(0), 0x1000, 1..9), "its start");
        assert!(!branches_into(&with(9), 0x1000, 1..9), "after them");
    }

    /// Fourteen bytes across a 16-byte line, changed back and forth under a thread that runs them:
    /// each call sees one function or the other. The two leave different values in rcx and return
    /// the sum of two moves, so a mix of them would show (or fault).
    #[test]
    fn a_long_patch_goes_in_under_a_thread_that_runs_it() {
        // At 8: mov eax, 1; mov ecx, 10; add eax, ecx; nop x2 (14 bytes), then ret.
        let one = [0xB8, 1, 0, 0, 0, 0xB9, 10, 0, 0, 0, 0x01, 0xC8, 0x90, 0x90];
        let two = [0xB9, 200, 0, 0, 0, 0xB8, 20, 0, 0, 0, 0x90, 0x90, 0x01, 0xC8];
        let at = page(&[&[0x90; 8][..], &one, &[0xC3]].concat()) + 8;
        // SAFETY: the page above: a leaf function that takes nothing and returns eax.
        let run: extern "system" fn() -> u32 = unsafe { std::mem::transmute(at) };
        assert_eq!(run(), 11);
        let (stop, calls) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
        let runners: Vec<_> = (0..3)
            .map(|_| {
                let (stop, calls) = (Arc::clone(&stop), Arc::clone(&calls));
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let got = run();
                        assert!(got == 11 || got == 220, "a mix: {got}");
                        calls.fetch_add(1, Ordering::Relaxed);
                    }
                })
            })
            .collect();
        while calls.load(Ordering::Relaxed) == 0 {
            std::thread::yield_now();
        }
        for i in 0..100 {
            let (old, new) = if i % 2 == 0 { (&one, &two) } else { (&two, &one) };
            // SAFETY: our page; both are whole instructions entered at the first.
            unsafe { patch_live(at, old, new) }.expect("written");
            assert_eq!(run(), if i % 2 == 0 { 220 } else { 11 });
        }
        // SAFETY: as above.
        let twice = unsafe { patch_live(at, &two, &one) };
        assert!(matches!(twice, Err(DetourError::OtherCode(a)) if a == at), "{twice:?}");
        stop.store(true, Ordering::Relaxed);
        for r in runners {
            r.join().expect("saw one function or the other, whole");
        }
        // SAFETY: nobody runs it any more.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }

    /// A thread that stands inside the bytes keeps them from being written; once it has left, they
    /// are.
    #[test]
    fn a_thread_inside_the_bytes_holds_the_write_off() {
        // At 8: mov eax, 1; test byte [rcx], 1; je -5; ... a loop inside the 14 bytes on a flag.
        let spin = [0xB8, 1, 0, 0, 0, 0xF6, 0x01, 0x01, 0x74, 0xFB, 0x90, 0x90, 0x90, 0x90];
        let new = [0xB8, 7, 0, 0, 0, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90];
        let at = page(&[&[0x90; 8][..], &spin, &[0xC3]].concat()) + 8;
        // SAFETY: the page above: loops until the byte at its argument is 1, then returns.
        let run: extern "system" fn(*const AtomicBool) -> u32 = unsafe { std::mem::transmute(at) };
        static GO: AtomicBool = AtomicBool::new(false);
        static IN: AtomicBool = AtomicBool::new(false);
        let inside = std::thread::spawn(move || {
            IN.store(true, Ordering::Release);
            run(&GO)
        });
        while !IN.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(20));
        // SAFETY: our page. The loop's own branch goes into the middle, which is what is tested.
        let held = unsafe { patch_live(at, &spin, &new) };
        assert!(matches!(held, Err(DetourError::Busy(a)) if a == at), "{held:?}");
        // SAFETY: fourteen bytes of our page.
        assert_eq!(unsafe { *(at as *const [u8; 14]) }, spin, "as it was");
        GO.store(true, Ordering::Release);
        assert_eq!(inside.join().expect("goes on"), 1);
        // SAFETY: as above, and nobody runs it now.
        unsafe { patch_live(at, &spin, &new) }.expect("written");
        assert_eq!(run(&GO), 7);
    }

    /// A thread that is over, but that somebody still holds a handle to, holds nothing off: the title keeps those of the
    /// threads it made, and from the first one on no long patch went in any more.
    #[test]
    fn a_finished_thread_holds_nothing_off() {
        // At 8: mov eax, 1, nine nops (14 bytes, across a line), then ret.
        let one = [0xB8, 1, 0, 0, 0, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90];
        let two = [0xB8, 2, 0, 0, 0, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90];
        let at = page(&[&[0x90; 8][..], &one, &[0xC3]].concat()) + 8;
        // Not joined: its handle stays open.
        let over = std::thread::spawn(|| {});
        while !over.is_finished() {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(50));
        // SAFETY: our page, which nobody runs; whole instructions entered at the first.
        unsafe { patch_live(at, &one, &two) }.expect("written");
        // SAFETY: the page above: a leaf function that takes nothing and returns eax.
        let run: extern "system" fn() -> u32 = unsafe { std::mem::transmute(at) };
        assert_eq!(run(), 2);
        over.join().expect("it did nothing");
    }

    /// A thread that is alive and cannot be stopped goes on holding it off.
    #[test]
    fn a_live_thread_that_cannot_be_stopped_holds_the_write_off() {
        use std::os::windows::io::AsRawHandle;
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let alive = std::thread::spawn(move || wait.recv().is_ok());
        let thread = alive.as_raw_handle() as HANDLE;
        std::thread::sleep(Duration::from_millis(50));
        let next = next_thread().expect("the kernel's list of threads");
        let (held, over) = {
            // Nobody else's patch meets it meanwhile.
            let _alone = leonida_core::stops::alone();
            // SAFETY: our thread, which waits for the message; let go again as often as it was stopped.
            unsafe {
                // Windows stops a thread 127 times at most: the next one is refused.
                let mut times = 0;
                while SuspendThread(thread) != u32::MAX {
                    times += 1;
                }
                let held = matches!(Stopped::new().stop(next, 0..1), Halt::Busy);
                let over = is_over(thread);
                for _ in 0..times {
                    ResumeThread(thread);
                }
                (held, over)
            }
        };
        assert!(held && !over);
        go.send(()).expect("it waits");
        assert!(alive.join().expect("goes on"));
    }

    /// Whoever looks may have no processor for a while on a PC full of work: then the write comes late, and it comes.
    #[test]
    fn somebody_who_is_slow_only_puts_the_write_off() {
        let at = page(&[0x90; 32]);
        let (has, there) = std::sync::mpsc::channel();
        let slow = std::thread::spawn(move || {
            let _alone = leonida_core::stops::alone();
            has.send(()).unwrap();
            std::thread::sleep(Duration::from_secs(2));
        });
        there.recv().unwrap();
        // SAFETY: our page, which nobody runs.
        unsafe { patch_live(at + 8, &[0x90; 14], &[0xcc; 14]) }.expect("written");
        slow.join().unwrap();
    }

    /// What is waited for others is counted over all tries together: fifty waits that are each just short enough would be fifty times as long.
    #[test]
    fn there_is_one_end_for_all_tries_together() {
        let mut left = Vec::new();
        let never: Option<()> = again_and_again(Duration::from_millis(100), |most| {
            left.push(most);
            std::thread::sleep(Duration::from_millis(5));
            None
        });
        assert!(never.is_none() && left.len() == TRIES);
        assert!(left[0] <= Duration::from_millis(100) && left.is_sorted_by(|a, b| a >= b) && left[TRIES - 1].is_zero(), "{left:?}");
        assert_eq!(again_and_again(Duration::ZERO, |most| most.is_zero().then_some(7)), Some(7), "asked once in any case");
    }

    /// Whoever looks at a stack meanwhile may never come back: the code stays as it is, and it is said why.
    #[test]
    fn while_somebody_else_stops_threads_nothing_is_written() {
        let at = page(&[0x90; 32]);
        let had = leonida_core::stops::alone();
        // SAFETY: our page, which nobody runs.
        let said = unsafe { write_stopped(at + 8, &[0x90; 14], &[0xcc; 14], Duration::ZERO) };
        drop(had);
        assert!(matches!(said, Err(DetourError::Others(where_it_is)) if where_it_is == at + 8), "{said:?}");
        // SAFETY: the page above.
        assert_eq!(unsafe { std::slice::from_raw_parts(at as *const u8, 32) }, [0x90; 32]);
    }

    /// Within one line the bytes around are untouched, and other bytes than expected are refused.
    #[test]
    fn a_short_patch_is_one_exchange() {
        let code: Vec<u8> = (0..32).collect();
        let at = page(&code);
        // SAFETY: our page, which nobody runs.
        unsafe {
            patch_live(at + 3, &[3, 4, 5, 6], &[9, 9, 9, 9]).expect("written");
            assert!(patch_live(at + 3, &[3, 4, 5, 6], &[1; 4]).is_err());
            assert!(patch_live(at, &[], &[]).is_err());
            assert!(patch_live(at, &[0, 1], &[1]).is_err());
            let now = std::slice::from_raw_parts(at as *const u8, 32);
            assert_eq!(&now[..8], &[0, 1, 2, 9, 9, 9, 9, 7]);
            assert_eq!(&now[8..], &code[8..]);
        }
    }
}
