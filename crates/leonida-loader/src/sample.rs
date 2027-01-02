//! Where a thread of ours is, asked many times a second: the same suspend,
//! read and resume as [`crate::stacks`], with everything kept between two
//! asks, and the functions' names for a report.

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, ReadProcessMemory, RtlLookupFunctionEntry,
    SYMBOL_INFOW, SYMOPT_DEFERRED_LOADS, SYMOPT_UNDNAME, SymFromAddrW, SymInitializeW,
    SymSetOptions,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT,
    THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
};

use crate::crash::{MAX_FRAMES, locate, unwind_copy};

/// The most of a stack read at an ask, and the zeros the walk may read past it.
const COPY: usize = 48 << 10;
const SLACK: usize = 64 << 10;

/// A thread whose stack is asked again and again.
pub struct Sampler {
    thread: HANDLE,
    /// The stack's end.
    high: usize,
    copy: Vec<u8>,
    frames: Vec<u64>,
}

/// `GetThreadContext` wants a 16-byte aligned context.
#[repr(C, align(16))]
struct Aligned(CONTEXT);

impl Sampler {
    /// Thread `id` of this process; `None` if it cannot be opened.
    pub fn open(id: u32) -> Option<Self> {
        // SAFETY: opens a thread; a null handle is told apart.
        let thread = unsafe {
            OpenThread(
                THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION,
                0,
                id,
            )
        };
        if thread.is_null() {
            return None;
        }
        let Some(high) = crate::stacks::stack_end(thread) else {
            // SAFETY: opened above.
            unsafe { CloseHandle(thread) };
            return None;
        };
        Some(Self {
            thread,
            high,
            copy: vec![0; COPY + SLACK],
            frames: Vec::with_capacity(MAX_FRAMES),
        })
    }

    /// The thread's frames now, the innermost first; empty if it cannot be
    /// read, or if `wanted`, asked while the thread stands still, says no
    /// (it must take no lock and allocate nothing: the thread may hold any).
    pub fn frames(&mut self, wanted: impl Fn() -> bool) -> &[u64] {
        self.frames.clear();
        // SAFETY: zeroed is a valid CONTEXT.
        let mut context = Aligned(unsafe { std::mem::zeroed() });
        context.0.ContextFlags = CONTEXT_FULL_AMD64;
        let mut read = 0usize;
        let alone = leonida_core::stops::alone();
        // SAFETY: suspends, reads and resumes another thread of this process
        // (the caller's is never its own: it would not come back); nothing in
        // between allocates or takes a lock. The stack is read through the
        // kernel, which fails where nothing is mapped.
        let ok = unsafe {
            if SuspendThread(self.thread) == u32::MAX {
                return &self.frames;
            }
            let ok = wanted() && GetThreadContext(self.thread, &mut context.0) != 0 && {
                let rsp = context.0.Rsp as usize;
                let len = self.high.saturating_sub(rsp).min(COPY);
                len != 0
                    && ReadProcessMemory(
                        GetCurrentProcess(),
                        rsp as *const c_void,
                        self.copy.as_mut_ptr().cast(),
                        len,
                        &mut read,
                    ) != 0
            };
            ResumeThread(self.thread);
            ok
        };
        // (Not had any more while the copy is followed: for that Windows takes a lock of its own.)
        drop(alone);
        if ok {
            self.copy[read..].fill(0);
            unwind_copy(context.0, &self.copy, read, &mut self.frames);
        }
        &self.frames
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        // SAFETY: opened by `open`.
        unsafe { CloseHandle(self.thread) };
    }
}

/// The start of the function `address` is in, by its module's unwind table;
/// `address` itself for code that has no entry there.
pub fn function_at(address: usize) -> usize {
    const CHAINED: u8 = 4;
    let mut image = 0;
    // SAFETY: looks up the table's entry, if any.
    let entry = unsafe { RtlLookupFunctionEntry(address as u64, &mut image, std::ptr::null_mut()) };
    if entry.is_null() {
        return address;
    }
    // SAFETY: the entry the system found, in a loaded image.
    let (mut begin, mut info) =
        unsafe { ((*entry).BeginAddress, (*entry).Anonymous.UnwindInfoAddress) };
    // A part of a function names the part before it, up to its start.
    for _ in 0..32 {
        let at = (image as usize + info as usize) as *const u8;
        // SAFETY: the image's unwind information: version and flags, the
        // prologue's size, the count of codes, the frame register, the codes
        // (an even count of words), then a chained part's parent entry.
        unsafe {
            if at.read() >> 3 & CHAINED == 0 {
                break;
            }
            let codes = usize::from(at.add(2).read()).next_multiple_of(2);
            let parent = at.add(4 + codes * 2).cast::<[u32; 3]>().read_unaligned();
            (begin, info) = (parent[0], parent[2]);
        }
    }
    image as usize + begin as usize
}

/// `module+rva`, with the function's name where this PC has the module's
/// symbols (ours beside the program; for another, what it exports).
/// Called by one thread only: the system's symbol functions are not for two.
pub fn name_at(address: usize) -> String {
    static READY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let process = READY.get_or_init(|| {
        let beside: Vec<u16> = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.to_string_lossy().into_owned()))
            .unwrap_or_default()
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: the program's own process; a path that ends in 0. (The
        // path given, the system asks no symbol server.)
        unsafe {
            SymSetOptions(SYMOPT_DEFERRED_LOADS | SYMOPT_UNDNAME);
            SymInitializeW(GetCurrentProcess(), beside.as_ptr(), 1) != 0
        }
    });
    let place = locate(address);
    if !*process {
        return place;
    }
    const MOST: usize = 400;
    #[repr(C, align(8))]
    struct Room {
        info: SYMBOL_INFOW,
        more: [u16; MOST],
    }
    // SAFETY: plain data, zeroed is valid; the sizes are set before the call.
    let mut room: Room = unsafe { std::mem::zeroed() };
    room.info.SizeOfStruct = size_of::<SYMBOL_INFOW>() as u32;
    room.info.MaxNameLen = MOST as u32;
    // SAFETY: `room` holds the structure and `MOST` units of name behind it.
    let found = unsafe {
        SymFromAddrW(
            GetCurrentProcess(),
            address as u64,
            std::ptr::null_mut(),
            &mut room.info,
        )
    } != 0;
    if !found {
        return place;
    }
    let len = (room.info.NameLen as usize).min(MOST);
    // SAFETY: the name's units, inside `room`.
    let name =
        unsafe { std::slice::from_raw_parts((&raw const room.info.Name).cast::<u16>(), len) };
    format!(
        "{place} {}",
        String::from_utf16_lossy(name).trim_end_matches('\0')
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    static STOP: AtomicBool = AtomicBool::new(false);
    static THREAD: AtomicU32 = AtomicU32::new(0);

    #[inline(never)]
    fn a_function_that_spins() {
        // SAFETY: a plain query.
        THREAD.store(
            unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
            Ordering::Release,
        );
        while !STOP.load(Ordering::Relaxed) {
            std::hint::spin_loop();
        }
    }

    #[test]
    fn a_running_thread_is_found_in_its_function() {
        let worker = std::thread::spawn(|| {
            a_function_that_spins();
            std::hint::black_box(())
        });
        while THREAD.load(Ordering::Acquire) == 0 {
            std::thread::yield_now();
        }
        let mut sampler = Sampler::open(THREAD.load(Ordering::Acquire)).unwrap();
        assert!(
            sampler.frames(|| false).is_empty(),
            "not wanted: nothing is read"
        );
        let wanted = function_at(a_function_that_spins as *const () as usize);
        let mut seen = 0;
        for _ in 0..50 {
            let frames = sampler.frames(|| true);
            seen += usize::from(frames.iter().any(|&f| function_at(f as usize) == wanted));
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        STOP.store(true, Ordering::Relaxed);
        worker.join().unwrap();
        assert!(seen >= 45, "{seen} of 50");
        let name = name_at(wanted);
        assert!(name.contains("a_function_that_spins"), "{name}");
    }
}
