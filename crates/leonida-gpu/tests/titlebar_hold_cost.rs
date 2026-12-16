//! What the holds of `leonida_gpu::titlebar` cost the system's own search
//! for free address space: a measurement, not a check. No device, no game.
//!
//! Each test moves where the process's searches start (down, for good), so
//! each is run alone, in a process of its own, by its exact name:
//! `cargo test -p leonida-gpu --test titlebar_hold_cost -- --ignored --nocapture --test-threads 1 --exact <name>`.
//!
//! Each row takes a set of holds, then times a reservation of 64 MiB and one
//! of 2 MiB (a thread's stack) with no base given, as any other thread of the
//! process would ask, then releases everything. The wall time is set against
//! the CPU time of the asking thread (its cycles and its kernel time): equal,
//! the system is working on the search; far apart, the thread was waiting.

use std::time::{Duration, Instant};

use leonida_gpu::titlebar::{Held, Mode, SLACK, Stretch, Want, free_stretches, plan, user_top};
use windows_sys::Win32::Foundation::{FILETIME, HANDLE};
use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc, VirtualFree};
use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};

// (In windows-sys's `Win32_System_WindowsProgramming`, a feature this crate does not take for one test.)
#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryThreadCycleTime(thread: HANDLE, cycles: *mut u64) -> i32;
}

const MIB: usize = 1 << 20;
const GIB: usize = 1 << 30;
const TIB: usize = 1 << 40;
const TOP: usize = 1 << 40;

/// This thread's cycles, kernel time and user time (100 ns units) now.
fn cpu() -> (u64, u64, u64) {
    let filetime = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    // SAFETY: plain queries on this thread into our own structures.
    unsafe {
        let mut cycles = 0;
        QueryThreadCycleTime(GetCurrentThread(), &mut cycles);
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        GetThreadTimes(GetCurrentThread(), &mut created, &mut exited, &mut kernel, &mut user);
        (cycles, filetime(kernel), filetime(user))
    }
}

struct Search {
    wall: Duration,
    cycles: u64,
    kernel_ms: f64,
    user_ms: f64,
    at: usize,
}

/// A reservation of `size` with no base, timed, then released.
fn search(size: usize) -> Search {
    let (c0, k0, u0) = cpu();
    let started = Instant::now();
    // SAFETY: reserves addresses only; the base is the system's choice.
    let at = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_RESERVE, PAGE_NOACCESS) } as usize;
    let wall = started.elapsed();
    let (c1, k1, u1) = cpu();
    if at != 0 {
        // SAFETY: releases the reservation made above.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }
    Search {
        wall,
        cycles: c1 - c0,
        kernel_ms: (k1 - k0) as f64 / 1e4,
        user_ms: (u1 - u0) as f64 / 1e4,
        at,
    }
}

fn said(s: &Search) -> String {
    format!(
        "{:>10.3?} wall, {:>6.0} Mcycles, kernel {:>7.1} ms, user {:>5.1} ms, landed {:#x}",
        s.wall,
        s.cycles as f64 / 1e6,
        s.kernel_ms,
        s.user_ms,
        s.at
    )
}

/// Takes `holds`, times both searches under them, releases, and prints one row.
fn row(name: &str, holds: &[Stretch]) {
    let bytes: usize = holds.iter().map(|h| h.len).sum();
    let started = Instant::now();
    let held = Held::take(holds).expect("the holds");
    let taken = started.elapsed();
    let big = search(64 * MIB);
    let small = search(2 * MIB);
    let started = Instant::now();
    let pieces = held.pieces();
    drop(held);
    let released = started.elapsed();
    println!(
        "{name}: {} holds, {pieces} reservations, {} GiB, taken in {taken:.3?}, released in {released:.3?}\n    64 MiB: {}\n     2 MiB: {}",
        holds.len(),
        bytes >> 30,
        said(&big),
        said(&small)
    );
}

/// The free stretches above `from`, cut at `to`.
fn free_between(free: &[Stretch], from: usize, to: usize) -> Vec<Stretch> {
    free.iter()
        .filter_map(|f| {
            let (base, end) = (f.base.max(from), f.end().min(to));
            (end > base).then(|| Stretch { base, len: end - base })
        })
        .collect()
}

/// The slow search, with another thread working beside it: what the other
/// thread's address-space calls take while it runs, and whether releasing
/// the holds from that thread shortens it.
fn beside_the_slow_search(name: &str, release_after: Option<Duration>, reserve: bool) {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    let top = user_top();
    let free = free_stretches(top);
    let holds = free_between(&free, TOP, top);
    let held = Mutex::new(None::<Held>);
    let (going, done) = (AtomicBool::new(false), AtomicBool::new(false));
    let (mut query_most, mut queries, mut alloc, mut released) = (Duration::ZERO, 0_u64, None, None);
    let big = std::thread::scope(|scope| {
        // Made before any hold is taken.
        let other = scope.spawn(|| {
            while !going.load(SeqCst) {
                std::hint::spin_loop();
            }
            let began = Instant::now();
            let (mut most, mut n, mut alloc, mut released) = (Duration::ZERO, 0_u64, None, None);
            while !done.load(SeqCst) {
                let at = Instant::now();
                // SAFETY: a plain query that fills our structure.
                unsafe {
                    let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                    VirtualQuery((&raw const n).cast(), &mut info, size_of_val(&info));
                }
                most = most.max(at.elapsed());
                n += 1;
                if reserve && alloc.is_none() && began.elapsed() > Duration::from_millis(50) {
                    let at = Instant::now();
                    // SAFETY: reserves addresses only; released at once.
                    let p = unsafe { VirtualAlloc(std::ptr::null(), 64 << 10, MEM_RESERVE, PAGE_NOACCESS) } as usize;
                    alloc = Some((at.elapsed(), p));
                    if p != 0 {
                        // SAFETY: releases the reservation made above.
                        unsafe { VirtualFree(p as *mut _, 0, MEM_RELEASE) };
                    }
                }
                if let Some(after) = release_after
                    && released.is_none()
                    && began.elapsed() >= after
                {
                    let at = Instant::now();
                    drop(held.lock().unwrap().take());
                    released = Some((began.elapsed(), at.elapsed()));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            (most, n, alloc, released)
        });
        let taken = Held::take(&holds);
        let ok = taken.is_some();
        *held.lock().unwrap() = taken;
        if !ok {
            // The other thread must not wait for a start that never comes.
            done.store(true, SeqCst);
            going.store(true, SeqCst);
            let _ = other.join();
            panic!("the holds above 2^40 could not be taken");
        }
        going.store(true, SeqCst);
        let big = search(64 * MIB);
        done.store(true, SeqCst);
        (query_most, queries, alloc, released) = other.join().expect("the other thread");
        drop(held.lock().unwrap().take());
        big
    });
    println!("{name}: {} holds above 2^40\n    64 MiB: {}", holds.len(), said(&big));
    println!(
        "    the other thread: {queries} queries, the longest {query_most:.3?}; a 64 KiB reservation with no base: {}",
        match alloc {
            Some((took, at)) => format!("{took:.3?}, landed {at:#x}"),
            None if !reserve => "not asked for in this row".to_owned(),
            None => "not made (the search ended within 50 ms)".to_owned(),
        }
    );
    if let Some((when, took)) = released {
        println!("    the holds released from the other thread at {when:.3?}; the release took {took:.3?}");
    }
}

#[test]
#[ignore = "a measurement: run alone, by hand, with --nocapture"]
fn the_cost_of_a_search_under_the_holds() {
    let top = user_top();
    let free = free_stretches(top);
    println!("user addresses end at {top:#x}; {} free stretches", free.len());
    for f in free.iter().filter(|f| f.end() > TOP) {
        println!("    free above 2^40: {:#x}+{:#x} ({} GiB)", f.base, f.len, f.len >> 30);
    }
    for n in 0..3 {
        println!("nothing held, try {n}:\n    64 MiB: {}\n     2 MiB: {}", said(&search(64 * MIB)), said(&search(2 * MIB)));
    }
    // Does a reservation at a given address move where base-less searches
    // start? At the lowest 64 MiB fit in the window, then a plain search.
    let free = free_stretches(top);
    let low = free.iter().find(|f| f.base >= 4 * GIB && f.len >= 128 * MIB).expect("room in the window").base;
    // SAFETY: reserves 64 KiB at a free address, released at once.
    let p = unsafe { VirtualAlloc(low as *const _, 64 << 10, MEM_RESERVE, PAGE_NOACCESS) } as usize;
    if p != 0 {
        // SAFETY: releases the reservation made above.
        unsafe { VirtualFree(p as *mut _, 0, MEM_RELEASE) };
    }
    println!("after a reservation at {p:#x}, nothing held:\n    64 MiB: {}", said(&search(64 * MIB)));
    // Up past held stretches, from where the system chose to start (it does
    // not move: only a search that goes down does): everything free from
    // 2^40 to 2^40 + span held.
    for span in [4 * TIB, 16 * TIB, 64 * TIB] {
        let free = free_stretches(top);
        row(&format!("held 2^40 .. 2^40 + {} TiB", span >> 40), &free_between(&free, TOP, TOP + span));
    }
    // The first search that has to go down (everything above 2^40 held),
    // from where the system chose to start, with another thread querying
    // and reserving beside it. It moves the start down to its landing.
    let first = search(64 * MIB).at;
    beside_the_slow_search(
        &format!("held everything above 2^40, searches starting at {first:#x}, another thread querying and reserving"),
        None,
        true,
    );
    println!("then, nothing held:\n    64 MiB: {}", said(&search(64 * MIB)));
    // The planner's own holds, as the probe takes them.
    let want = Want { size: 64 * MIB, align: 2 * MIB, lowest: 4 * GIB, end: TOP, most: 64 * MIB, slack: SLACK, hold_low: true, down_most: usize::MAX };
    // From the start the first search left at the window's top: loose goes
    // up (quick), tight down to the window's lowest fit (slow again).
    for mode in [Mode::Loose, Mode::Tight] {
        let at = search(64 * MIB).at;
        let free = free_stretches(top);
        let steer = plan(&free, want, mode).expect("a plan");
        row(&format!("searches starting at {at:#x}; {mode:?} plan, target {:#x}", steer.at), &steer.holds);
    }
}

/// In a process of its own (run it by its exact name): the first slow
/// search, from where the system chose to start, with another thread
/// releasing the holds 100 ms in. Does the release wait for the search, and
/// where does the search land?
#[test]
#[ignore = "a measurement: run alone, by its exact name, with --nocapture"]
fn releasing_the_holds_during_the_first_slow_search() {
    let first = search(64 * MIB).at;
    println!("the search starts where it chose: {first:#x}");
    beside_the_slow_search(
        "held everything above 2^40, the other thread releasing the holds after 100 ms (it reserves nothing)",
        Some(Duration::from_millis(100)),
        false,
    );
    println!("then, nothing held:\n    64 MiB: {}", said(&search(64 * MIB)));
}
