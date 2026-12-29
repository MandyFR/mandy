//! Where every thread is: `LEONIDA_NATIVE_STACKS=<seconds>[,<seconds>...]` logs
//! each thread's unwound stack as `module+rva` that many seconds after
//! [`dump_stacks_on_schedule`], to find what a title waits on.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows_sys::Wdk::System::Threading::{
    NtQueryInformationThread, ThreadBasicInformation, ThreadQuerySetWin32StartAddress,
};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, LocalFree, STATUS_NO_MORE_ENTRIES, STATUS_PENDING};
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, RtlLookupFunctionEntry,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetThreadDescription, GetThreadId, OpenThread, ResumeThread,
    SuspendThread, THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
};

use crate::crash::{MAX_FRAMES, before_walking, locate, unwind_into};

/// Reads `LEONIDA_NATIVE_STACKS` and, if set, starts a thread that logs every
/// thread's stack at each listed time (seconds from now).
pub fn dump_stacks_on_schedule() {
    let Ok(list) = std::env::var("LEONIDA_NATIVE_STACKS") else {
        return;
    };
    let mut times: Vec<f64> = list
        .split(',')
        .filter_map(|t| t.trim().parse().ok())
        .collect();
    times.sort_by(f64::total_cmp);
    let start = std::time::Instant::now();
    std::thread::spawn(move || {
        for t in times {
            let at = std::time::Duration::from_secs_f64(t.max(0.0));
            std::thread::sleep(at.saturating_sub(start.elapsed()));
            dump_stacks();
        }
    });
}

/// `THREAD_BASIC_INFORMATION` (ntddk).
#[repr(C)]
struct BasicInfo {
    exit_status: i32,
    teb: *const usize,
    client_id: [usize; 2],
    affinity: usize,
    priority: i32,
    base_priority: i32,
}

/// `GetThreadContext` wants a 16-byte aligned context.
#[repr(C, align(16))]
struct Aligned(CONTEXT);

/// A thread of this process, open to be looked at more than once.
pub struct Thread {
    id: u32,
    handle: HANDLE,
    /// Its environment block, there as long as the thread is.
    teb: *const usize,
}

impl Thread {
    /// All but the calling one. (Those that end in the meantime are left out.)
    pub fn others() -> Vec<Thread> {
        before_walking();
        ids_one_by_one().unwrap_or_else(ids_in_snapshot).into_iter().filter_map(Thread::open).collect()
    }

    fn open(id: u32) -> Option<Thread> {
        let access = THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION;
        // SAFETY: opens a thread of our own process.
        let handle = unsafe { OpenThread(access, 0, id) };
        if handle.is_null() {
            return None;
        }
        let mut thread = Thread { id, handle, teb: std::ptr::null() };
        let basic = thread.basic()?;
        thread.teb = basic.teb;
        // (None: it has ended. It is still counted among the process's as long as anybody has it open. Wine keeps the address of an ended one's
        // block; that it has ended its status says.)
        (!thread.teb.is_null() && basic.exit_status == STATUS_PENDING).then_some(thread)
    }

    /// The system's number for it.
    pub fn id(&self) -> u32 {
        self.id
    }

    /// What it was named, if it was.
    pub fn name(&self) -> String {
        name_of(self.handle)
    }

    /// Where it is, and the return addresses of those that called, the innermost first. It is stopped for as long as that takes, some ten
    /// microseconds. Nothing: it has ended.
    pub fn stack(&self, frames: &mut Vec<u64>) {
        frames.clear();
        // (Nothing may allocate while it is stopped: it may be the one that has the heap's lock.)
        frames.reserve(MAX_FRAMES);
        // SAFETY: zeroed is a valid CONTEXT.
        let mut context = Aligned(unsafe { std::mem::zeroed() });
        context.0.ContextFlags = CONTEXT_FULL_AMD64;
        // SAFETY: stops, reads and lets go on a thread that is not this one; between the two nothing allocates or takes a lock the thread could
        // have besides the unwinder's own. One that is stopped has not ended, so its block is there: the base of its stack at +8, its limit
        // (which moves as the stack grows) at +0x10.
        unsafe {
            if SuspendThread(self.handle) == u32::MAX {
                return;
            }
            if GetThreadContext(self.handle, &mut context.0) != 0 {
                let (high, low) = (self.teb.add(1).read_volatile(), self.teb.add(2).read_volatile());
                unwind_into(context.0, low, high, frames);
            }
            ResumeThread(self.handle);
        }
    }

    /// The beginning of the function `address` lies in (or of the part of it that has unwind data of its own); itself if nobody knows.
    pub fn function(address: u64) -> u64 {
        let mut image = 0;
        // SAFETY: looks up the entry of the function table that covers the address; what is found stays with its module.
        unsafe {
            let entry = RtlLookupFunctionEntry(address, &mut image, std::ptr::null_mut());
            if entry.is_null() { address } else { image + u64::from((*entry).BeginAddress) }
        }
    }

    fn basic(&self) -> Option<BasicInfo> {
        let mut info = BasicInfo {
            exit_status: 0,
            teb: std::ptr::null(),
            client_id: [0; 2],
            affinity: 0,
            priority: 0,
            base_priority: 0,
        };
        // SAFETY: writes `info`, whose layout and size are the system's.
        let status = unsafe {
            NtQueryInformationThread(
                self.handle,
                ThreadBasicInformation,
                (&raw mut info).cast(),
                size_of::<BasicInfo>() as u32,
                std::ptr::null_mut(),
            )
        };
        (status == 0).then_some(info)
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        // SAFETY: we opened it.
        unsafe { CloseHandle(self.handle) };
    }
}

/// `NtGetNextThread` (windows-sys does not have it): opens the thread of a process that comes behind `before`, the first for none.
type NextThread =
    unsafe extern "system" fn(process: HANDLE, before: HANDLE, access: u32, attributes: u32, flags: u32, next: *mut HANDLE) -> i32;

fn next_thread() -> Option<NextThread> {
    static IT: OnceLock<Option<NextThread>> = OnceLock::new();
    *IT.get_or_init(|| {
        let name: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        // SAFETY: a module that is always there; the function has the signature above.
        unsafe {
            let it = GetProcAddress(GetModuleHandleW(name.as_ptr()), c"NtGetNextThread".as_ptr().cast())?;
            Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, NextThread>(it))
        }
    })
}

/// Asks for this process's threads alone. Windows' snapshot has those of every program, thousands, and takes tens of milliseconds to go through,
/// with a view of it mapped and taken away again for each.
fn ids_one_by_one() -> Option<Vec<u32>> {
    let next_thread = next_thread()?;
    let (mut ids, mut last) = (Vec::new(), std::ptr::null_mut());
    // SAFETY: plain queries; each handle is ours and is closed once, behind the call that goes on from it.
    unsafe {
        loop {
            let mut next = std::ptr::null_mut();
            let status = next_thread(GetCurrentProcess(), last, THREAD_QUERY_LIMITED_INFORMATION, 0, 0, &mut next);
            if !last.is_null() {
                CloseHandle(last);
            }
            match status {
                0 => ids.push(GetThreadId(next)),
                STATUS_NO_MORE_ENTRIES => break,
                _ => return None,
            }
            last = next;
        }
        ids.retain(|&id| id != 0 && id != GetCurrentThreadId());
    }
    Some(ids)
}

/// The same where the system has no such call, or it fails.
fn ids_in_snapshot() -> Vec<u32> {
    // SAFETY: plain queries and a snapshot of this process's threads.
    let (me, process, snapshot) = unsafe {
        (
            GetCurrentThreadId(),
            GetCurrentProcessId(),
            CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0),
        )
    };
    let mut ids = Vec::new();
    if snapshot == INVALID_HANDLE_VALUE {
        return ids;
    }
    // SAFETY: zeroed is a valid THREADENTRY32; its size is set before use.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    // SAFETY: `snapshot` is open; `entry` is sized.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == process && entry.th32ThreadID != me {
            ids.push(entry.th32ThreadID);
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }
    // SAFETY: we opened it.
    unsafe { CloseHandle(snapshot) };
    ids
}

/// Logs where every other thread is. (To the log and not to stderr: whoever
/// starts the program may give that to nobody.)
pub fn dump_stacks() {
    where_all_are(|line| tracing::warn!("{line}"));
}

/// A line to each stack: who has it, and its places, the innermost first.
fn where_all_are(mut says: impl FnMut(String)) {
    let threads = Thread::others();
    // (All of them are looked at before anything is said of one: a name of a
    // module takes the loader's lock, which one of those that stand still may
    // have, and until then nothing here waits for it.)
    let mut all: Vec<(Vec<u64>, Vec<(u32, String, usize)>)> = Vec::new();
    let mut frames = Vec::new();
    for thread in &threads {
        thread.stack(&mut frames);
        if frames.is_empty() {
            continue;
        }
        let who = (thread.id, thread.name(), start_of(thread.handle));
        match all.iter_mut().find(|(stack, _)| *stack == frames) {
            Some((_, those)) => those.push(who),
            None => all.push((frames.clone(), vec![who])),
        }
    }
    says(format!("stacks: {} threads in {} places", threads.len(), all.len()));
    for (stack, those) in all {
        let who = |(id, name, start): &(u32, String, usize)| if name.is_empty() { format!("{id} from {}", locate(*start)) } else { format!("{id} {name:?}") };
        let who: Vec<String> = those.iter().map(who).collect();
        let places: Vec<String> = stack.iter().map(|&pc| locate(pc as usize)).collect();
        says(format!("  {}: {}", who.join(", "), places.join(" < ")));
    }
}

fn start_of(thread: HANDLE) -> usize {
    let mut start = 0usize;
    // SAFETY: writes one pointer-sized start address.
    unsafe {
        NtQueryInformationThread(
            thread,
            ThreadQuerySetWin32StartAddress,
            (&raw mut start).cast(),
            size_of::<usize>() as u32,
            std::ptr::null_mut(),
        )
    };
    start
}

fn name_of(thread: HANDLE) -> String {
    let mut name = std::ptr::null_mut();
    // SAFETY: the system allocates the string; we free it with LocalFree.
    unsafe {
        if GetThreadDescription(thread, &mut name) < 0 || name.is_null() {
            return String::new();
        }
        let len = (0..).take_while(|&i| *name.add(i) != 0).count();
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
        LocalFree(name.cast::<c_void>());
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

    static AT: AtomicU32 = AtomicU32::new(0);

    #[inline(never)]
    fn stands_here(go_on: &std::sync::mpsc::Receiver<()>) -> u32 {
        // SAFETY: a plain query.
        AT.store(unsafe { GetCurrentThreadId() }, SeqCst);
        go_on.recv().unwrap();
        AT.fetch_add(1, SeqCst)
    }

    /// Those that wait at the same place share a line.
    #[test]
    fn a_line_says_who_is_where() {
        let there = std::sync::Arc::new(std::sync::Barrier::new(3));
        let (go_on, waits) = (std::sync::Arc::new(std::sync::Barrier::new(3)), std::sync::Arc::new(AtomicU32::new(0)));
        let one = |name: &str| {
            let (there, go_on, waits) = (there.clone(), go_on.clone(), waits.clone());
            let work = move || {
                there.wait();
                waits.fetch_add(1, SeqCst);
                go_on.wait();
            };
            std::thread::Builder::new().name(name.into()).spawn(work).unwrap()
        };
        let all = [one("a first that waits"), one("a second that waits")];
        there.wait();
        let mut lines = Vec::new();
        // (They may still be on their way into the wait.)
        for _ in 0..1000 {
            lines.clear();
            where_all_are(|line| lines.push(line));
            if lines.iter().any(|l| l.contains("\"a first that waits\"") && l.contains("\"a second that waits\"")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(waits.load(SeqCst), 2);
        go_on.wait();
        all.into_iter().for_each(|t| t.join().unwrap());
        assert!(lines[0].starts_with("stacks: ") && lines[0].contains(" threads in "), "{}", lines[0]);
        let both = lines.iter().find(|l| l.contains("\"a first that waits\"")).expect("it is in one of them");
        let (who, places) = both.split_once("\": ").expect("who, then the places");
        assert!(who.contains("a second that waits") || who.contains("a first that waits"), "{both}");
        assert!(both.contains("\"a second that waits\"") && places.contains(" < ") && places.starts_with("ntdll.dll+0x"), "{both}");
    }

    #[test]
    fn a_thread_is_looked_at_and_goes_on() {
        let (go_on, waits) = std::sync::mpsc::channel();
        let one = std::thread::Builder::new().name("the one that waits".into()).spawn(move || stands_here(&waits)).unwrap();
        while AT.load(SeqCst) == 0 {
            std::thread::yield_now();
        }
        let id = AT.load(SeqCst);
        let all = Thread::others();
        // SAFETY: a plain query.
        assert!(all.iter().all(|t| t.id() != unsafe { GetCurrentThreadId() }));
        assert!(ids_one_by_one().is_some_and(|ids| ids.contains(&id)) && ids_in_snapshot().contains(&id));
        let thread = all.into_iter().find(|t| t.id() == id).expect("it is among them");
        assert_eq!(thread.name(), "the one that waits");
        let (mut frames, here) = (Vec::new(), Thread::function(stands_here as *const () as u64));
        let found = |frames: &[u64]| frames.iter().skip(1).any(|&pc| Thread::function(pc) == here);
        // (It may still be on its way into the wait.)
        for _ in 0..1000 {
            thread.stack(&mut frames);
            if found(&frames) {
                break;
            }
            std::thread::yield_now();
        }
        assert!(found(&frames), "{:?}", frames.iter().map(|&pc| locate(pc as usize)).collect::<Vec<_>>());
        go_on.send(()).unwrap();
        assert_eq!(one.join().unwrap(), id);
        // One that has ended has no stack any more, and is not listed although we have it open.
        thread.stack(&mut frames);
        assert!(frames.is_empty());
        assert!(Thread::others().iter().all(|t| t.id() != id));
        assert_eq!(Thread::function(0x10), 0x10);
    }
}
