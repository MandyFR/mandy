//! Memory the process is done with stays with it for a while (`docs/PC_SYSTEM.md`, "Memory stays").
//!
//! A page that comes from Windows is not there yet: whoever touches it first waits until it is, and is cleared. One that goes back is taken from every core
//! that knows it. So memory that goes and comes again all the time costs twice, and some of that on threads a frame waits for.
//!
//! Two stores of ours gave back what they had free, and give it back later now:
//!
//! * **The pool of what is streamed** ([`super::streamed`]) kept 256 MiB of what came back. Where the PC has much memory it keeps [`MUCH`]
//!   (`LEONIDA_NATIVE_POOL_KEPT=<MiB>`), while there is enough left.
//! * **Our own allocator** gave back what was free for 200 ms. It has no thread for that: whoever asked for the ten thousandth block since he last did was the
//!   one who gave back what all threads together had freed, a recording thread as well as any other. Now a thread of ours does it ([`own`]), now and then and
//!   at once where memory is short; for nobody else anything is ever due. `LEONIDA_NATIVE_OWN_MEMORY_BACK=0`: as it was.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

const MIB: usize = 1 << 20;
const GIB: u64 = 1 << 30;

/// A PC with more than this has much memory. (One of 16 GiB shares it with a card that is full.)
const ROOMY: u64 = 20 * GIB;
/// What the pool keeps, and what it keeps where there is much.
const LITTLE: usize = 256 * MIB;
const MUCH: usize = 1536 * MIB;
/// More than this nobody gets by asking.
const MOST: usize = 4096 * MIB;

/// What the pool keeps now.
static POOL: AtomicUsize = AtomicUsize::new(LITTLE);

fn much(asked: Option<&str>, total: u64) -> usize {
    let by_itself = if total > ROOMY { MUCH } else { LITTLE };
    asked.and_then(|v| v.trim().parse::<usize>().ok()).map(|mib| mib.saturating_mul(MIB)).filter(|&bytes| bytes <= MOST).unwrap_or(by_itself)
}

/// Little is left: as [`super::trim`] has it, before Windows begins to take from everybody.
fn short(total: u64, free: u64) -> bool {
    free < (total / 8).clamp(2 * GIB, 6 * GIB)
}

/// How many bytes of what came back the pool may keep.
pub(super) fn pool() -> usize {
    POOL.load(Relaxed)
}

/// Between two times our own allocator's free memory goes back.
fn every(total: u64, short: bool) -> Duration {
    Duration::from_secs(if short { 1 } else if total > ROOMY { 30 } else { 5 })
}

/// How often it went back, for how long in all and at the most (microseconds).
static BACK: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// From now on a thread looks after both. `back` gives all back that our own allocator has free: none where it does so by itself. Whether the thread is there
/// (if not, the allocator has to do it).
pub(crate) fn own(back: Option<fn()>) -> bool {
    let asked = std::env::var("LEONIDA_NATIVE_POOL_KEPT").ok();
    let Some((total, _)) = super::trim::memory() else { return false };
    let much = much(asked.as_deref(), total);
    POOL.store(much, Relaxed);
    let back = back.filter(|_| crate::render::stays_on("LEONIDA_NATIVE_OWN_MEMORY_BACK"));
    let work = move || looks_after(much, back);
    let there = std::thread::Builder::new().name("pc-gives-back".into()).spawn(work);
    if let Err(e) = &there {
        tracing::warn!("system: no thread gives memory back: {e}");
    }
    tracing::info!(
        "system: up to {} MiB of what was streamed stay (LEONIDA_NATIVE_POOL_KEPT); our own free memory goes back {}",
        much / MIB,
        if back.is_some() && there.is_ok() { format!("every {} s, by a thread of its own", every(total, false).as_secs()) } else { "after 200 ms, by whoever comes along".into() }
    );
    there.is_ok() && back.is_some()
}

fn looks_after(much: usize, back: Option<fn()>) {
    const LOOKS: Duration = Duration::from_secs(1);
    let mut last = Instant::now();
    loop {
        std::thread::sleep(LOOKS);
        let Some((total, free)) = super::trim::memory() else { continue };
        let short = short(total, free);
        POOL.store(if short { much.min(LITTLE) } else { much }, Relaxed);
        if let Some(back) = back.filter(|_| last.elapsed() >= every(total, short)) {
            let began = Instant::now();
            back();
            last = Instant::now();
            let took = last.saturating_duration_since(began).as_micros() as u64;
            BACK[0].fetch_add(1, Relaxed);
            BACK[1].fetch_add(took, Relaxed);
            BACK[2].fetch_max(took, Relaxed);
        }
    }
}

/// The pages Windows has put in place for the process so far, from the disk or not (the count begins anew behind 2^32).
fn pages() -> u32 {
    // SAFETY: a plain question about this process; the structure says how large it is.
    unsafe {
        let mut said: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        said.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut said, said.cb) != 0 { said.PageFaultCount } else { 0 }
    }
}

/// How much came and went since the last line, for the log.
pub(crate) fn line() -> String {
    static BEFORE: AtomicU32 = AtomicU32::new(0);
    static SINCE: OnceLock<Instant> = OnceLock::new();
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = pages();
    let at = SINCE.get_or_init(Instant::now).elapsed().as_millis() as u64;
    let gone = at.saturating_sub(LAST.swap(at, Relaxed)).max(1) as f64 / 1000.0;
    let new = now.wrapping_sub(BEFORE.swap(now, Relaxed));
    let [times, all, longest] = BACK.each_ref().map(|n| n.swap(0, Relaxed));
    format!(
        "memory: {new} pages were put in place since the last line, {:.0} a second; the pool may keep {} MiB; our own free memory went back {times} times, for \
         {:.1} ms in all, {:.1} at the most",
        f64::from(new) / gone,
        pool() / MIB,
        all as f64 / 1000.0,
        longest as f64 / 1000.0
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn much_stays_where_there_is_much() {
        assert_eq!([8, 16, 20, 24, 64].map(|gib| much(None, gib * GIB) / MIB), [256, 256, 256, 1536, 1536]);
        assert_eq!([Some("0"), Some(" 700 "), Some("4096"), Some("4097"), Some("x"), Some("")].map(|v| much(v, 16 * GIB) / MIB), [0, 700, 4096, 256, 256, 256]);
        assert!(short(16 * GIB, GIB) && !short(16 * GIB, 3 * GIB) && short(64 * GIB, 5 * GIB) && !short(64 * GIB, 7 * GIB));
        assert_eq!([every(16 * GIB, false), every(32 * GIB, false), every(32 * GIB, true)].map(|t| t.as_secs()), [5, 30, 1]);
    }

    /// What the process has from Windows, in bytes.
    fn has() -> u64 {
        // SAFETY: as above.
        unsafe {
            let mut said: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            said.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            assert!(K32GetProcessMemoryInfo(GetCurrentProcess(), &mut said, said.cb) != 0);
            said.PagefileUsage as u64
        }
    }

    /// The allocator itself, set as the game's library sets it. Some thread frees 256 MiB; another, which has nothing to do with that, asks for small blocks.
    /// The longest of its calls is the one that gives all of it back; with a thread for that there is none.
    #[test]
    fn nobody_who_asks_for_memory_gives_back_what_others_had() {
        use mimalloc::sys::*;
        const BLOCK: usize = 2 * MIB;
        const BLOCKS: usize = 128;
        /// More than after which a thread looks whether something is due.
        const CALLS: usize = 12_000;
        let set = |delay| {
            for (option, value) in [(mi_option_page_commit_on_demand, 1), (mi_option_arena_purge_mult, 1), (mi_option_arena_purge_immediate_size, std::ffi::c_long::MAX), (mi_option_purge_delay, delay)] {
                // SAFETY: options of the version this is built with. Nobody else in the tests uses this allocator.
                unsafe { mi_option_set(option, value) };
            }
        };
        let fills = || {
            let all: Vec<_> = (0..BLOCKS)
                .map(|_| {
                    // SAFETY: a block of so many bytes, written within.
                    unsafe {
                        let at = mi_malloc(BLOCK).cast::<u8>();
                        assert!(!at.is_null());
                        at.write_bytes(1, BLOCK);
                        at
                    }
                })
                .collect();
            // SAFETY: each once.
            all.into_iter().for_each(|at| unsafe { mi_free(at.cast()) });
        };
        let longest = || {
            let one = || {
                let began = Instant::now();
                // SAFETY: a block that goes back at once.
                unsafe { mi_free(mi_malloc(2048)) };
                began.elapsed()
            };
            (0..CALLS).map(|_| one()).max().unwrap()
        };
        // (Others may have the processors: of several tries the one that was disturbed least.)
        let of = |delay, back: bool| {
            set(delay);
            let tries = (0..5).map(|_| {
                std::thread::scope(|s| s.spawn(fills).join().unwrap());
                std::thread::sleep(Duration::from_millis(260));
                let held = std::thread::scope(|s| s.spawn(longest).join().unwrap());
                let (before, began) = (has(), Instant::now());
                if back {
                    // SAFETY: no requirement.
                    unsafe { mi_arenas_purge() };
                }
                (held, began.elapsed(), before.saturating_sub(has()))
            });
            tries.min_by_key(|t| t.0).unwrap()
        };
        let (was, ..) = of(200, false);
        let (is, took, went) = of(std::ffi::c_long::MAX, true);
        println!("the longest of {CALLS} calls: {was:?} with 256 MiB to give back, {is:?} with a thread for that, which took {took:?} for {} MiB", went / MIB as u64);
        assert!(was > 3 * is, "{was:?} {is:?}");
        assert!(went >= (BLOCK * BLOCKS / 2) as u64, "it goes back all the same: {went}");
    }

    #[test]
    fn the_line_counts_what_was_put_in_place() {
        line();
        let mut some = vec![0u8; 64 * MIB];
        some.iter_mut().step_by(4096).for_each(|b| *b = 1);
        let said = line();
        let new: u32 = said.strip_prefix("memory: ").unwrap().split(' ').next().unwrap().parse().unwrap();
        assert!(new >= 1000 && some[4096] == 1, "{said}");
    }
}
