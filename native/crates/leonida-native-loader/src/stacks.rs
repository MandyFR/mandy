//! Where every thread is: `LEONIDA_NATIVE_STACKS=<seconds>[,<seconds>...]` logs
//! each thread's unwound stack as `module+rva` that many seconds after
//! [`dump_stacks_on_schedule`], to find what a title waits on.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ops::Range;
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

use crate::crash::{Held, MAX_FRAMES, WithinLimits, before_walking, diagnostic_read, locate, unwind_by, within_limits};

/// So much of a stack is copied at the most. (Some of the game's functions have more than 256 KiB on it.)
const COPIED: usize = 512 << 10;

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

    /// Where it is, and the return addresses of those that called, the innermost first. It is stopped while its stack is copied, and no longer.
    /// Nothing: it has ended.
    pub fn stack(&self, frames: &mut Vec<u64>) {
        self.stack_by(within_limits(), frames);
    }

    /// [`Thread::stack`] by this unwinder; `None`: by the older one.
    fn stack_by(&self, within: Option<WithinLimits>, frames: &mut Vec<u64>) {
        thread_local! {
            static ROOM: RefCell<Vec<u128>> = const { RefCell::new(Vec::new()) };
        }
        frames.clear();
        frames.reserve(MAX_FRAMES);
        // SAFETY: zeroed is a valid CONTEXT.
        let mut context = Aligned(unsafe { std::mem::zeroed() });
        context.0.ContextFlags = CONTEXT_FULL_AMD64;
        ROOM.with_borrow_mut(|room| {
            // (Written to, and not only asked for: else Windows would bring its pages while the thread is stopped.)
            let bytes = room_for(within);
            room.resize(bytes / size_of::<u128>(), 1);
            // SAFETY: the bytes of these numbers.
            let room = unsafe { std::slice::from_raw_parts_mut(room.as_mut_ptr().cast::<u8>(), bytes) };
            if let Some(copy) = self.copied(&mut context, &mut room[..COPIED]) {
                follow(within, &mut context, room, copy, frames);
            }
        });
    }

    /// Stops the thread, copies its registers and its stack from where it is, and lets it go on. Where in `room` the copy lies; `None`: it has ended.
    ///
    /// BETWEEN THE STOP AND THE GOING ON NOTHING MAY ALLOCATE, LOG, PANIC OR TAKE A LOCK. Whoever is stopped may have that very lock, and then both stand
    /// for good. That goes for following the stack as well: to find whose code an address is Windows takes the lock of its table of modules, and a thread
    /// that is just loading one has it. So the stack is copied here and followed by [`follow`].
    fn copied(&self, context: &mut Aligned, room: &mut [u8]) -> Option<Range<usize>> {
        let _alone = leonida_core::stops::alone();
        // SAFETY: stops and lets go on a thread that is not this one. Windows looks itself whether what is read there can be read.
        unsafe {
            if SuspendThread(self.handle) == u32::MAX {
                return None;
            }
            let (mut copy, mut ends) = (None, [0; 16]);
            // (In the thread's block: the base of its stack at +8, its limit, which moves as the stack grows, at +0x10.)
            if GetThreadContext(self.handle, &mut context.0) != 0 && diagnostic_read(self.teb as usize + 8, &mut ends) {
                let [high, low] = [0, 8].map(|n| usize::from_le_bytes(std::array::from_fn(|i| ends[n + i])));
                let at = context.0.Rsp as usize;
                // (As far behind a boundary of 16 bytes as it is on the stack: the unwinder reads by 16 there.)
                let from = at & 15;
                let to = from.saturating_add(high.saturating_sub(at)).min(room.len());
                let all = at >= low && room.get_mut(from..to).is_some_and(|room| diagnostic_read(at, room));
                copy = Some(from..if all { to } else { from });
            }
            ResumeThread(self.handle);
            copy
        }
    }

    /// The beginning of the function `address` lies in (or of the part of it that has unwind data of its own); itself if nobody knows.
    pub fn function(address: u64) -> u64 {
        // (As when a stack is followed: what nobody holds is not read of.)
        let Some(_held) = Held::of(address) else { return address };
        let mut image = 0;
        // SAFETY: looks up the entry of the function table that covers the address; what is found stays with its module, and that stays here.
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

/// The bytes of room a look needs. The older unwinder (all that Windows 10 has) is not told where the copy ends: of a stack that was cut it reads on behind
/// it, by as much as the function it is in has on the stack. So there is as much room again. (The game's largest functions have 384 KiB.)
fn room_for(within: Option<WithinLimits>) -> usize {
    if within.is_some() { COPIED } else { 2 * COPIED }
}

/// Follows a stack from where `context` was, by its `copy` in `room` alone: the thread has gone on, and nothing is there any more as it was. Nor does it
/// keep its modules in the process, so each is held while it is read of.
fn follow(within: Option<WithinLimits>, context: &mut Aligned, room: &mut [u8], copy: Range<usize>, frames: &mut Vec<u64>) {
    let (copy, behind) = room[copy.start..].split_at_mut(copy.len());
    let (was, is) = (context.0.Rsp, copy.as_ptr() as u64);
    let mut end = was.saturating_add(copy.len() as u64);
    if within.is_none() {
        // (A return address of nought ends it. And what points further out on the stack than was copied is not to lead back to the stack itself.)
        behind.fill(0);
        end = end.saturating_add(behind.len() as u64);
    }
    let moved = |at: u64| if (was..end).contains(&at) { at - was + is } else { at };
    // Some functions find what they put down by a register, and the registers of those further out lie on the stack themselves.
    for word in copy.as_chunks_mut::<8>().0 {
        *word = moved(u64::from_le_bytes(*word)).to_le_bytes();
    }
    let c = &mut context.0;
    for register in [&mut c.Rsp, &mut c.Rbx, &mut c.Rbp, &mut c.Rsi, &mut c.Rdi, &mut c.R12, &mut c.R13, &mut c.R14, &mut c.R15] {
        *register = moved(*register);
    }
    unwind_by(within, context.0, is as usize, is as usize + copy.len(), frames, true);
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
    // (All of them are looked at before anything is said of one, so that they
    // are seen close to each other. To follow a stack and to name a module
    // Windows is asked for its list of modules, which one of those that stand
    // still may have. None is stopped by us while this waits for it.)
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

    /// Whatever points into the stack points to the same place in its copy behind that, and everything else stays as it was.
    #[test]
    fn what_points_into_a_stack_points_into_its_copy() {
        let was = 0x12_3456_7000u64;
        let name: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        // SAFETY: a module that is always there. (In its first bytes there is no function: behind such a place the next one is the first word of the stack.)
        let module = unsafe { GetModuleHandleW(name.as_ptr()) } as u64;
        let words = [module + 0x20, was, was + 24, was + 32, was - 8, 0x3000].map(u64::to_le_bytes).concat();
        let mut room = [0u128; 3];
        // SAFETY: the bytes of these numbers.
        let copy = unsafe { std::slice::from_raw_parts_mut(room.as_mut_ptr().cast::<u8>(), 48) };
        copy.copy_from_slice(&words);
        let is = copy.as_ptr() as u64;
        // SAFETY: zeroed is a valid CONTEXT.
        let mut context = Aligned(unsafe { std::mem::zeroed() });
        let c = &mut context.0;
        (c.Rip, c.Rsp, c.Rax) = (module + 0x10, was, was + 8);
        for (n, register) in [&mut c.Rbx, &mut c.Rbp, &mut c.Rsi, &mut c.Rdi, &mut c.R12, &mut c.R13, &mut c.R14, &mut c.R15].into_iter().enumerate() {
            *register = was + 47 + n as u64 % 2;
        }
        let mut frames = Vec::with_capacity(MAX_FRAMES);
        follow(within_limits(), &mut context, copy, 0..48, &mut frames);
        assert_eq!(copy, [module + 0x20, is, is + 24, is + 32, was - 8, 0x3000].map(u64::to_le_bytes).concat());
        assert_eq!(frames, [module + 0x10, module + 0x20, is], "the first word of the copy is where it came from, and what is in no module ends it");
        let c = &context.0;
        // The last byte is still in it, and the one behind is not. (Nobody finds a frame by `rax`.)
        assert_eq!([c.Rsp, c.Rbx, c.Rbp, c.Rsi, c.Rdi], [is, is + 47, was + 48, is + 47, was + 48]);
        assert_eq!([c.R12, c.R13, c.R14, c.R15, c.Rax], [is + 47, was + 48, is + 47, was + 48, was + 8]);
        // Of a stack that could not be copied there is the place alone.
        frames.clear();
        context.0.Rsp = was;
        follow(within_limits(), &mut context, &mut [], 0..0, &mut frames);
        assert_eq!(frames, [module + 0x10]);
        // For the older unwinder what points behind the copy points behind it here too, where there is nothing.
        let mut room = [[1u64; 2]; 4];
        // SAFETY: the bytes of these numbers.
        let room = unsafe { std::slice::from_raw_parts_mut(room.as_mut_ptr().cast::<u8>(), 64) };
        let is = room.as_ptr() as u64;
        for (within, points, behind) in [(within_limits(), was + 40, 1), (None, is + 40, 0)] {
            room[..16].copy_from_slice(&[was + 40, was + 64].map(u64::to_le_bytes).concat());
            follow(within, &mut context, room, 0..16, &mut frames);
            assert_eq!(room[..16], [points, was + 64].map(u64::to_le_bytes).concat());
            assert!(room[16..].as_chunks::<8>().0.iter().all(|word| u64::from_le_bytes(*word) == behind));
            context.0.Rsp = was;
        }
    }

    /// The unwinder of Windows 10 is not told where a stack ends, and of one that was cut it reads on behind the copy. There is room for that, and nothing in it.
    #[test]
    fn of_a_stack_that_was_cut_the_older_unwinder_finds_what_was_copied() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        /// 200 KiB of stack a call at the least.
        #[inline(never)]
        fn large(n: u32, stands: &dyn Fn()) -> u64 {
            let mut much = [0u8; 200 << 10];
            std::hint::black_box(&mut much);
            let more = if n == 0 { stands(); 0 } else { large(n - 1, stands) };
            more + u64::from(std::hint::black_box(&much)[n as usize])
        }
        in_a_process_of_its_own(|| {
            let (says, hears) = std::sync::mpsc::channel();
            let (go_on, waits) = std::sync::mpsc::channel::<()>();
            let one = std::thread::Builder::new().stack_size(8 << 20).spawn(move || {
                large(5, &|| {
                    // SAFETY: a plain query.
                    says.send(unsafe { GetCurrentThreadId() }).unwrap();
                    waits.recv().unwrap();
                })
            });
            let thread = Thread::open(hears.recv().unwrap()).expect("it is there");
            let here = Thread::function(large as *const () as u64);
            let bytes = room_for(None);
            // (Behind it nothing can be read.)
            // SAFETY: memory of our own.
            let room = unsafe {
                let room = VirtualAlloc(std::ptr::null(), bytes + 4096, MEM_RESERVE, PAGE_NOACCESS);
                assert_eq!(VirtualAlloc(room, bytes, MEM_COMMIT, PAGE_READWRITE), room);
                std::slice::from_raw_parts_mut(room.cast::<u8>(), bytes)
            };
            let mut frames = Vec::new();
            for _ in 0..20 {
                // (What is there from the look before.)
                room.fill(1);
                // SAFETY: zeroed is a valid CONTEXT.
                let mut context = Aligned(unsafe { std::mem::zeroed() });
                context.0.ContextFlags = CONTEXT_FULL_AMD64;
                let copy = thread.copied(&mut context, &mut room[..COPIED]).expect("it has not ended");
                assert_eq!(copy.end, COPIED, "it has more on its stack than is copied");
                frames.clear();
                follow(None, &mut context, room, copy, &mut frames);
                LOOKED.fetch_add(1, SeqCst);
            }
            let places = || frames.iter().map(|&pc| locate(pc as usize)).collect::<Vec<_>>();
            assert!(frames.iter().filter(|&&pc| Thread::function(pc) == here).count() > 1, "{:?}", places());
            assert!(places().iter().all(|place| !place.starts_with("0x")), "{:?}", places());
            // SAFETY: as above.
            unsafe { VirtualFree(room.as_mut_ptr().cast(), 0, MEM_RELEASE) };
            go_on.send(()).unwrap();
            one.unwrap().join().unwrap();
        });
    }

    /// What lies on the stack is found in the copy, by registers and by what was put down of them, and nothing of the stack itself is read any more.
    #[test]
    fn a_copied_stack_is_followed_when_the_thread_is_gone() {
        #[inline(never)]
        fn deep(n: u32, there: &std::sync::Barrier) -> u32 {
            if n == 0 {
                there.wait();
                there.wait();
                return 0;
            }
            std::hint::black_box(deep(n - 1, there)) + 1
        }
        let there = std::sync::Arc::new(std::sync::Barrier::new(2));
        let its = there.clone();
        let (says, hears) = std::sync::mpsc::channel();
        let one = std::thread::spawn(move || {
            // SAFETY: a plain query.
            says.send(unsafe { GetCurrentThreadId() }).unwrap();
            deep(12, &its)
        });
        let id = hears.recv().unwrap();
        there.wait();
        let thread = Thread::others().into_iter().find(|t| t.id() == id).expect("it is among them");
        // SAFETY: zeroed is a valid CONTEXT.
        let mut context = Aligned(unsafe { std::mem::zeroed() });
        context.0.ContextFlags = CONTEXT_FULL_AMD64;
        let here = Thread::function(deep as *const () as u64);
        let mut room = vec![0u128; COPIED / 16];
        // SAFETY: the bytes of these numbers.
        let room = unsafe { std::slice::from_raw_parts_mut(room.as_mut_ptr().cast::<u8>(), COPIED) };
        let within = within_limits();
        // (It may still be on its way out of the first wait; it stands in `deep` in any case.)
        let copy = thread.copied(&mut context, room).expect("it has not ended");
        there.wait();
        assert_eq!(one.join().unwrap(), 12);
        // The thread has ended, and its stack is gone. What was copied still says who called whom.
        assert_eq!(copy.start, context.0.Rsp as usize & 15);
        let mut frames = Vec::new();
        follow(within, &mut context, room, copy, &mut frames);
        let times = frames.iter().filter(|&&pc| Thread::function(pc) == here).count();
        assert_eq!(times, 13, "{:?}", frames.iter().map(|&pc| locate(pc as usize)).collect::<Vec<_>>());
    }

    /// How many looks have ended.
    static LOOKED: AtomicU32 = AtomicU32::new(0);

    /// Runs `looks`, of which each one counts in [`LOOKED`], in a process of its own, which ends itself if it stands: nobody else could. The clock does not
    /// tell that on a PC that is full of work. A thread nobody looks at does: it goes on while no look ends any more.
    fn in_a_process_of_its_own(looks: impl FnOnce()) {
        use std::os::windows::io::AsRawHandle;
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetProcessTimes, TerminateProcess};
        const ALONE: &str = "LEONIDA_NATIVE_TEST_ALONE";
        const STANDS: i32 = 77;
        if std::env::var_os(ALONE).is_none() {
            let name = std::thread::current().name().unwrap().to_owned();
            let mut it = Command::new(std::env::current_exe().unwrap());
            let mut it = it.args(["--exact", &name]).env(ALONE, "1").stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            // (What stops all threads there stops the one that would say so as well. Then it uses no processor any more; one that only gets none has some now
            // and then.)
            let used = |it: &std::process::Child| {
                let none = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
                let mut times = [none; 4];
                let [a, b, kernel, user] = &mut times;
                // SAFETY: a process of ours, and four times to write.
                assert!(unsafe { GetProcessTimes(it.as_raw_handle(), a, b, kernel, user) } != 0);
                times.map(|t| (t.dwHighDateTime, t.dwLowDateTime))
            };
            let (began, mut before, mut since) = (Instant::now(), used(&it), Instant::now());
            let ended = loop {
                if let Some(ended) = it.try_wait().unwrap() {
                    break ended;
                }
                let now = used(&it);
                if now != before {
                    (before, since) = (now, Instant::now());
                }
                if since.elapsed() > Duration::from_secs(120) || began.elapsed() > Duration::from_secs(20 * 60) {
                    it.kill().unwrap();
                    it.wait().unwrap();
                    panic!("everybody there stands for good, or it did not end");
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            assert_ne!(ended.code(), Some(STANDS), "one that looked and one that was looked at stood for good");
            assert!(ended.success(), "{ended}");
            return;
        }
        static BEATS: AtomicU32 = AtomicU32::new(0);
        std::thread::spawn(|| {
            let (mut before, mut same) = (0, 0);
            loop {
                BEATS.fetch_add(1, SeqCst);
                std::thread::sleep(Duration::from_millis(10));
                let now = LOOKED.load(SeqCst);
                same = if now == before { same + 1 } else { 0 };
                before = now;
                if same == 1_000 {
                    // SAFETY: this process, of which a thread is stopped for good.
                    unsafe { TerminateProcess(GetCurrentProcess(), STANDS as u32) };
                }
            }
        });
        // (A new thread wants the loader's lock before it begins, and one that is stopped for good may have that.)
        while BEATS.load(SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        looks();
    }

    /// A thread that loads a module has the lock of Windows' table of modules now and then, and whoever follows a stack wants it too. Stopped and followed in
    /// one, both stood for good: with so many looks in six starts of ten. (Followed afterwards through a module that was just leaving, it ended in a few starts
    /// of a hundred or more; `what_nobody_holds_ends_the_way` sees that each time.)
    #[test]
    fn a_thread_that_loads_modules_is_looked_at_and_both_go_on() {
        use std::sync::atomic::AtomicBool;
        use windows_sys::Win32::Foundation::FreeLibrary;
        use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
        static ENOUGH: AtomicBool = AtomicBool::new(false);
        in_a_process_of_its_own(|| {
            let (says, hears) = std::sync::mpsc::channel();
            let loads = std::thread::spawn(move || {
                // SAFETY: a plain query.
                says.send(unsafe { GetCurrentThreadId() }).unwrap();
                // (One that hardly any program has: else it is only counted.)
                let name: Vec<u16> = "msimg32.dll\0".encode_utf16().collect();
                while !ENOUGH.load(SeqCst) {
                    // SAFETY: a module of Windows' own, given back at once.
                    unsafe {
                        let module = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
                        assert!(!module.is_null());
                        FreeLibrary(module);
                    }
                    if crate::crash::on_wine() {
                        // (Its lock goes to whoever is quickest, and that is the thread that just gave it back: the one that looks had no turn in 10 seconds.)
                        std::thread::sleep(std::time::Duration::from_micros(50));
                    }
                }
            });
            let thread = Thread::open(hears.recv().unwrap()).expect("it is there");
            let (mut frames, mut deep) = (Vec::new(), 0);
            for _ in 0..10_000 {
                thread.stack(&mut frames);
                deep = deep.max(frames.len());
                LOOKED.fetch_add(1, SeqCst);
            }
            ENOUGH.store(true, SeqCst);
            loads.join().unwrap();
            assert!(deep > 3, "{deep}: its stack was not followed");
        });
    }

    /// Two that stop each other would both stand for good.
    #[test]
    fn two_that_look_at_each_other_both_go_on() {
        static IDS: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
        in_a_process_of_its_own(|| {
            let there = std::sync::Barrier::new(2);
            let looks = |me: usize| {
                // SAFETY: a plain query.
                IDS[me].store(unsafe { GetCurrentThreadId() }, SeqCst);
                there.wait();
                let other = Thread::open(IDS[1 - me].load(SeqCst)).expect("it is there");
                there.wait();
                let (mut frames, mut deep) = (Vec::new(), 0);
                for _ in 0..10_000 {
                    other.stack(&mut frames);
                    deep = deep.max(frames.len());
                    LOOKED.fetch_add(1, SeqCst);
                }
                assert!(deep > 3, "{deep}: its stack was not followed");
            };
            std::thread::scope(|scope| {
                scope.spawn(|| looks(0));
                scope.spawn(|| looks(1));
            });
        });
    }

    /// What puts hooks in while the game runs (`leonida_loader::patch_live`, for an online session) stops every other thread for a moment, and whoever looks
    /// at a stack stops one. If each stopped the other, the whole game would stand.
    #[test]
    fn who_looks_and_what_puts_hooks_in_both_go_on() {
        use std::sync::atomic::AtomicBool;
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, VirtualAlloc};
        static IDS: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
        static ENOUGH: AtomicBool = AtomicBool::new(false);
        in_a_process_of_its_own(|| {
            let there = std::sync::Barrier::new(3);
            let begins = |me: usize| {
                // SAFETY: a plain query.
                IDS[me].store(unsafe { GetCurrentThreadId() }, SeqCst);
                there.wait();
                let others = [1, 2].map(|n| Thread::open(IDS[(me + n) % 3].load(SeqCst)).expect("it is there"));
                there.wait();
                others
            };
            let looks = |me: usize| {
                let (others, mut frames, mut deep) = (begins(me), Vec::new(), 0);
                for n in 0..1_000 {
                    others[n % 2].stack(&mut frames);
                    deep = deep.max(frames.len());
                    LOOKED.fetch_add(1, SeqCst);
                }
                assert!(deep > 3, "{deep}: no stack was followed");
            };
            let puts_in = || {
                begins(2);
                // (A page nobody runs. Twenty bytes are more than one exchange takes: they are written with all threads stopped.)
                // SAFETY: memory of our own.
                let at = unsafe { VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READ) } as usize;
                let (mut there, mut next, mut times) = ([0u8; 20], [0x90; 20], 0);
                while !ENOUGH.load(SeqCst) {
                    // SAFETY: bytes of that page, which no thread runs.
                    match unsafe { leonida_loader::patch_live(at, &there, &next) } {
                        Ok(()) => {
                            std::mem::swap(&mut there, &mut next);
                            times += 1;
                        }
                        // (One that looks had no processor for ten seconds: that is this PC's, and nothing was written.)
                        Err(leonida_loader::DetourError::Others(_)) => {}
                        Err(e) => panic!("{e}"),
                    }
                    LOOKED.fetch_add(1, SeqCst);
                }
                times
            };
            let times = std::thread::scope(|scope| {
                let writes = scope.spawn(puts_in);
                let lookers = [0, 1].map(|me| scope.spawn(move || looks(me)));
                let ends = lookers.map(|looker| looker.join());
                ENOUGH.store(true, SeqCst);
                ends.into_iter().for_each(|end| end.unwrap());
                writes.join().unwrap()
            });
            assert!(times > 10, "{times}: hardly anything was written beside the looks");
        });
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
