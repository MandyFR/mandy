//! For the benchmarks among the tests (`bench_*`, ignored: run by hand, in
//! release, on a quiet PC): the same work on several threads at once.

use std::sync::Barrier;
use std::time::{Duration, Instant};

/// Nanoseconds one thread spends in one call of `f(thread, i)`, with
/// `threads` of them making `each` calls at the same time: the best of
/// `runs`, which is the run the rest of the PC disturbed least.
pub(crate) fn best_ns(
    threads: usize,
    each: usize,
    runs: usize,
    f: impl Fn(usize, usize) + Sync,
) -> f64 {
    let mut best = Duration::MAX;
    for _ in 0..runs {
        let start = Barrier::new(threads);
        let took = std::thread::scope(|s| {
            let all: Vec<_> = (0..threads)
                .map(|t| {
                    let (start, f) = (&start, &f);
                    s.spawn(move || {
                        start.wait();
                        let began = Instant::now();
                        for i in 0..each {
                            f(t, i);
                        }
                        began.elapsed()
                    })
                })
                .collect();
            all.into_iter()
                .map(|t| t.join().expect("no panic"))
                .sum::<Duration>()
                / threads as u32
        });
        best = best.min(took);
    }
    best.as_nanos() as f64 / each as f64
}

/// `len` bytes of memory of the test's own, never freed, where the title's
/// lies: below 1 TiB. A view of memory above cannot be named whole in its
/// record (`crate::descriptor`, `PLACED_ADDRESS_BITS`) and is an entry of the
/// table of all views, under its one lock: some 20 times the time on eight
/// threads, which no view of the title's takes.
pub(crate) fn title_memory(len: usize) -> u64 {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
    let at = (1usize..250).map(|n| n << 32).find_map(|hint| {
        // SAFETY: new memory at an address nothing has, or none.
        let at = unsafe { VirtualAlloc(hint as *const _, len, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        (!at.is_null()).then_some(at as u64)
    });
    at.filter(|&at| at + len as u64 <= 1 << 40).expect("memory below 1 TiB")
}

/// Prints `before` and `after` side by side for 1, 4 and 8 threads.
pub(crate) fn compare(
    what: &str,
    each: usize,
    before: impl Fn(usize, usize) + Sync,
    after: impl Fn(usize, usize) + Sync,
) {
    for threads in [1, 4, 8] {
        // Taking turns, so that a slow minute of the PC's weighs on both.
        let (mut old, mut new) = (f64::MAX, f64::MAX);
        for _ in 0..12 {
            old = old.min(best_ns(threads, each, 1, &before));
            new = new.min(best_ns(threads, each, 1, &after));
        }
        println!("{what}, {threads} threads: {old:.1} -> {new:.1} ns a call (best of 12)");
    }
}
