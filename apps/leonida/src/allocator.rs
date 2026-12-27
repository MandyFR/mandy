//! How mimalloc, the process's allocator (`main.rs` `HEAP`), is told to behave: as 3.3.2 did, which our memory figures were
//! taken with.
//!
//! 3.3.0 to 3.3.2 know the main thread by the address Windows gave it. Where a short thread runs in the process before
//! `main`, as an overlay's or a scanner's may, that one is taken for the main thread, and its heap is freed as it ends.
//! The next thread at the same address gets the freed heap and crashes at its first allocation, a read at 0x18, at the
//! start of the game. 3.4.0 mends it; 3.7.3 is the first release of the crate that has it.
// Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::ffi::{c_int, c_long};

use mimalloc::sys::{
    mi_option_arena_purge_immediate_size, mi_option_arena_purge_mult, mi_option_remap_threshold, mi_option_set_default,
};

/// Freed memory goes back after `MIMALLOC_PURGE_DELAY` (3.7.3 waits four times as long, and not at all for blocks of 32 MiB
/// and more: that size is in KiB), and such a block grows as any other (3.7.3 moves it to a reservation twice its size).
const SETTINGS: [(c_int, c_long); 3] = [
    (mi_option_arena_purge_mult, 1),
    (mi_option_arena_purge_immediate_size, c_long::MAX),
    (mi_option_remap_threshold, 0),
];

/// Tells it, as `main` begins. What `MIMALLOC_*` variables say goes before.
pub(crate) fn settings() {
    for (option, value) in SETTINGS {
        // SAFETY: an option of the version this is built with; it allocates nothing.
        unsafe { mi_option_set_default(option, value) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_taken() {
        settings();
        if std::env::vars_os().any(|(name, _)| name.to_string_lossy().starts_with("MIMALLOC_")) {
            return;
        }
        for (option, value) in SETTINGS {
            // SAFETY: as in `settings`.
            assert_eq!(unsafe { mimalloc::sys::mi_option_get(option) }, value, "option {option}");
        }
    }

    /// This thread's address (its TEB), by which mimalloc tells threads apart.
    fn thread_address() -> usize {
        let at: usize;
        // SAFETY: the TEB's own address, at a fixed place in it.
        unsafe { std::arch::asm!("mov {}, gs:[0x30]", out(reg) at, options(nostack, readonly, preserves_flags)) };
        at
    }

    /// Windows gives threads their addresses in turn, in pieces of 2 MiB with room for 256: more threads than that at once
    /// take every one, that of a thread that ended among them.
    const THREADS: usize = 320;

    /// The addresses of so many threads that are there at once and use the heap.
    fn many_threads() -> Vec<usize> {
        let all_there = std::sync::Barrier::new(THREADS);
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..THREADS)
                .map(|n| {
                    let all_there = &all_there;
                    scope.spawn(move || {
                        let blocks: Vec<Vec<u8>> = (1..64).map(|i| vec![n as u8; i * 40]).collect();
                        all_there.wait();
                        assert!(blocks.iter().flatten().all(|&b| b == n as u8));
                        thread_address()
                    })
                })
                .collect();
            threads.into_iter().map(|thread| thread.join().unwrap()).collect()
        })
    }

    /// The test program is started again, stopped before it runs, given a short thread as an overlay would, and told that
    /// thread's address.
    #[test]
    fn a_thread_may_get_the_address_of_one_that_ended_before_main() {
        use std::io::{Read, Write};
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        use windows_sys::Win32::Foundation::{FARPROC, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        };
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        use windows_sys::Win32::System::Threading::{
            CREATE_SUSPENDED, CreateRemoteThread, LPTHREAD_START_ROUTINE, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
            WaitForSingleObject,
        };

        const CHILD: &str = "LEONIDA_TEST_THREAD_BEFORE_MAIN";
        if std::env::var_os(CHILD).is_some() {
            let mut told = String::new();
            std::io::stdin().read_to_string(&mut told).unwrap();
            let gone: usize = told.trim().parse().unwrap();
            assert!(many_threads().contains(&gone), "no thread got the address {gone:#x}");
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap(), "--test-threads=1", "--nocapture"])
            .env(CHILD, "1")
            .creation_flags(CREATE_SUSPENDED)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // SAFETY: plain calls with places of the sizes given; each handle is checked, and closed by its owner.
        let gone = unsafe {
            let all = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            assert_ne!(all, INVALID_HANDLE_VALUE);
            let all = OwnedHandle::from_raw_handle(all);
            let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
            let mut more = Thread32First(all.as_raw_handle(), &mut entry);
            while more != 0 && entry.th32OwnerProcessID != child.id() {
                more = Thread32Next(all.as_raw_handle(), &mut entry);
            }
            assert_ne!(more, 0, "the child has no thread");
            let main = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
            assert!(!main.is_null());
            let main = OwnedHandle::from_raw_handle(main);

            // A system function that only ends the thread: at the same address in every process.
            let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
            let end = GetProcAddress(ntdll, c"RtlExitUserThread".as_ptr().cast());
            let end = std::mem::transmute::<FARPROC, LPTHREAD_START_ROUTINE>(end);
            assert!(end.is_some());
            let (none, no_id) = (std::ptr::null(), std::ptr::null_mut());
            let short = CreateRemoteThread(child.as_raw_handle(), none, 0, end, std::ptr::null(), 0, no_id);
            assert!(!short.is_null(), "{}", std::io::Error::last_os_error());
            let short = OwnedHandle::from_raw_handle(short);

            // `THREAD_BASIC_INFORMATION`: the TEB's address is its second word.
            type Query = unsafe extern "system" fn(*mut std::ffi::c_void, i32, *mut [usize; 6], u32, *mut u32) -> i32;
            let query = GetProcAddress(ntdll, c"NtQueryInformationThread".as_ptr().cast());
            let query = std::mem::transmute::<FARPROC, Option<Query>>(query).unwrap();
            let mut told = [0usize; 6];
            assert_eq!(query(short.as_raw_handle(), 0, &mut told, size_of_val(&told) as u32, std::ptr::null_mut()), 0);
            assert_ne!(told[1], 0);
            assert_eq!(WaitForSingleObject(short.as_raw_handle(), 60_000), WAIT_OBJECT_0);
            assert_eq!(ResumeThread(main.as_raw_handle()), 1);
            told[1]
        };
        write!(child.stdin.take().unwrap(), "{gone}").unwrap();
        let child = child.wait_with_output().unwrap();
        let (out, err) = (String::from_utf8_lossy(&child.stdout), String::from_utf8_lossy(&child.stderr));
        assert!(child.status.success() && out.contains("1 passed;"), "{}\n{out}\n{err}", child.status);
    }
}
