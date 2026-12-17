//! The title's streaming thread waits where it would spin, while the pool
//! is at its budget (`LEONIDA_OPT_PAGER_PARK`; on by default; with `0` it spins).
//!
//! **The spin.** Read in the title's code: its streaming thread runs one
//! loop. Each turn begins with a pass over the loads that want memory
//! (`crate::pager::alloc_map` for each chunk of each), goes on with every
//! other request, and ends by waiting on the thread's own event, with no
//! timeout. The wait is skipped while any request still stands at "wants
//! its memory". On the console that is a matter of a turn or two; with the
//! pool at a budget the title was not sized for, loads stand there for
//! minutes, and the thread repeats the pass as fast as it can, with
//! millions of refusals a minute that all say the same.
//!
//! **The wait.** At the start of a turn ([`pass_starts`]) that follows one
//! which was refused memory and left the pool's use and budget as they
//! were, the thread waits: for its own event (what another thread asks of
//! it), for [`freed`] (memory back in the pool from another thread) or for
//! [`PARK_MS`], whichever is first, and then runs the turn as it would
//! have. Nothing that is accepted or refused changes.
//!
//! **Why it cannot hang.** The wait is the title's own wait seen from the
//! other end of the same jump: between the two the loop only reads its
//! quit byte and takes its flush byte, so the thread holds no lock here
//! that it does not hold there, where it may wait for ever. Here the wait
//! always ends at [`PARK_MS`]; a wake-up that is missed costs that much.
//!
//! **The event's signal is not lost.** The wait takes the signal, as the
//! title's own would. The turn that follows does all the work it may have
//! announced, but for the two bytes the loop reads before this point: if
//! either is set, the signal is given back, so a turn that reaches the
//! title's own wait goes past it and reads them. A thread that waits for a
//! turn to end (the flush byte) is never kept: a set byte means no wait.
//!
//! **Only that thread waits.** The pass has one caller in the title's code,
//! the loop. A wait by any other thread would take a signal meant for the
//! loop's, so the first thread seen there is the only one that ever waits,
//! and the only one whose refusals count.

use std::sync::atomic::{
    AtomicBool, AtomicU32, AtomicU64,
    Ordering::{Relaxed, SeqCst},
    fence,
};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{CreateEventW, GetCurrentThreadId, SetEvent, WaitForMultipleObjects};

/// The longest wait, in milliseconds: the next try of a refused load comes
/// at most that much later, many times a frame still.
const PARK_MS: u32 = 1;

/// The longest time between two turns of a loop that does not wait: after
/// more, the thread was in the title's own wait, so what woke it is served
/// at once.
const SPIN: Duration = Duration::from_millis(20);

/// Where the title's streaming thread keeps what its wait needs.
#[derive(Clone, Copy, Debug)]
pub struct Streamer {
    /// The address of the title's pointer to the thread's object; the
    /// object begins with the handle of the event the thread waits on.
    pub object: usize,
    /// Offsets in the object: the pool whose pass begins a turn, the byte
    /// that ends the loop, and the byte another thread sets to wait for a
    /// turn.
    pub pool_at: usize,
    pub quit_at: usize,
    pub flush_at: usize,
}

/// What ended a wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Woke {
    /// The thread's own event.
    Title,
    /// Memory back in the pool.
    Freed,
    Timeout,
    /// The system refused to wait.
    Failed,
}

/// The pool's use and budget, in bytes.
type Pool = (u64, u64);

/// The waits since the last line.
#[derive(Default)]
struct Counts {
    passes: AtomicU64,
    parks: AtomicU64,
    timeouts: AtomicU64,
    ns: AtomicU64,
    longest_ns: AtomicU64,
}

struct Park {
    streamer: Streamer,
    /// [`freed`]'s event, reset by the wait it ends.
    freed: usize,
    /// Whether the thread is in the wait, or about to look whether to.
    parked: AtomicBool,
    /// Hand-outs refused since the last turn began.
    refused: AtomicU64,
    /// The pool when the last turn began, and when it went on.
    last: Mutex<Option<(Pool, Instant)>>,
    /// No more waits: the system refused one.
    off: AtomicBool,
    /// [`SPIN`]; a test's own.
    spin: Duration,
    counts: Counts,
}

impl Park {
    fn new(streamer: Streamer, freed: HANDLE) -> Park {
        Park {
            streamer,
            freed: freed as usize,
            parked: AtomicBool::new(false),
            refused: AtomicU64::new(0),
            last: Mutex::new(None),
            off: AtomicBool::new(false),
            spin: SPIN,
            counts: Counts::default(),
        }
    }

    /// Whether the turn before the one that begins now with the pool at
    /// `pool` was refused memory and changed nothing.
    fn fruitless(&self, pool: Pool) -> bool {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let refused = self.refused.swap(0, Relaxed);
        let now = Instant::now();
        let spins = last.is_some_and(|(was, at)| was == pool && now.duration_since(at) < self.spin);
        *last = Some((pool, now));
        spins && refused != 0
    }

    /// Whether `at` is the pool whose pass begins a turn of the loop.
    ///
    /// # Safety
    /// The streamer's addresses are the title's, its object alive.
    unsafe fn begins_a_turn(&self, at: usize) -> bool {
        // SAFETY: by the contract.
        let object = unsafe { (self.streamer.object as *const usize).read_volatile() };
        object != 0 && at == object + self.streamer.pool_at
    }

    /// The thread begins the pass over the pool at `at`; `pool` reads the
    /// title's counters. What ended the wait, if it waited.
    ///
    /// # Safety
    /// The streamer's addresses are the title's, its object alive; the
    /// caller is the title's streaming thread.
    unsafe fn pass_starts(&self, at: usize, pool: impl Fn() -> Pool, ms: u32) -> Option<Woke> {
        let s = &self.streamer;
        // SAFETY: by the contract.
        if !unsafe { self.begins_a_turn(at) } {
            return None;
        }
        let object = at - s.pool_at;
        self.counts.passes.fetch_add(1, Relaxed);
        let now = pool();
        // SAFETY: by the contract.
        let byte = |at: usize| unsafe { ((object + at) as *const u8).read_volatile() } != 0;
        let asked = || byte(s.quit_at) || byte(s.flush_at);
        if !self.fruitless(now) || asked() || self.off.load(Relaxed) {
            return None;
        }
        // SAFETY: by the contract.
        let event = unsafe { (object as *const usize).read_volatile() };
        let started = Instant::now();
        // Said before the pool is read again, as `freed` reads it after the
        // pool is written: one of the two sees the other.
        self.parked.store(true, SeqCst);
        fence(SeqCst);
        let woke = if pool() == now { wait(event, self.freed, ms) } else { Woke::Freed };
        self.parked.store(false, SeqCst);
        match woke {
            Woke::Title if asked() => {
                // SAFETY: the title's event, whose signal the wait took.
                unsafe { SetEvent(event as HANDLE) };
            }
            Woke::Failed => {
                self.off.store(true, Relaxed);
                tracing::warn!(
                    error = std::io::Error::last_os_error().to_string(),
                    "streamed memory: the title's streaming thread cannot wait for memory; it spins as \
                     without LEONIDA_OPT_PAGER_PARK"
                );
            }
            Woke::Timeout => {
                self.counts.timeouts.fetch_add(1, Relaxed);
            }
            _ => {}
        }
        // The time waited here is not the title's wait.
        if let Some((_, at)) = self.last.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            *at = Instant::now();
        }
        let ns = started.elapsed().as_nanos() as u64;
        self.counts.parks.fetch_add(1, Relaxed);
        self.counts.ns.fetch_add(ns, Relaxed);
        self.counts.longest_ns.fetch_max(ns, Relaxed);
        Some(woke)
    }

    /// Memory may have come back to the pool: ends the wait.
    fn freed(&self) {
        fence(SeqCst);
        if self.parked.load(SeqCst) {
            // SAFETY: our own event, never closed.
            unsafe { SetEvent(self.freed as HANDLE) };
        }
    }

    /// The waits since the last call, for the refusals' line.
    fn said(&self) -> String {
        let c = &self.counts;
        let take = |n: &AtomicU64| n.swap(0, Relaxed);
        format!(
            "; the title's streaming thread waited {} times in {} turns, {:.1} s in all, the longest \
             {:.1} ms, {} to the {PARK_MS} ms timeout",
            take(&c.parks),
            take(&c.passes),
            Duration::from_nanos(take(&c.ns)).as_secs_f64(),
            take(&c.longest_ns) as f64 / 1e6,
            take(&c.timeouts),
        )
    }
}

/// Waits for either event, at most `ms` milliseconds; it takes the signal
/// of the one that ends the wait, the title's first.
fn wait(title: usize, freed: usize, ms: u32) -> Woke {
    let events = [title as HANDLE, freed as HANDLE];
    // SAFETY: two handles; a bad one fails the wait.
    match unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, ms) } {
        WAIT_OBJECT_0 => Woke::Title,
        n if n == WAIT_OBJECT_0 + 1 => Woke::Freed,
        WAIT_TIMEOUT => Woke::Timeout,
        _ => Woke::Failed,
    }
}

static PARK: OnceLock<Park> = OnceLock::new();

/// The title's streaming thread says the start of its turns
/// ([`pass_starts`]) and waits there. Call before the title runs.
pub fn install(streamer: Streamer) -> Result<(), std::io::Error> {
    // SAFETY: no attributes, no name; reset by the wait it ends, not set.
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
    if event.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    let _ = PARK.set(Park::new(streamer, event));
    Ok(())
}

/// The title's streaming thread begins a pass over the loads of the pool at
/// `at` that want memory.
///
/// # Safety
/// Called from the title's streaming thread, at that point of its loop.
pub unsafe fn pass_starts(at: usize) {
    if let Some(p) = PARK.get() {
        // SAFETY: the addresses are the installed table's, of this title.
        if !unsafe { p.begins_a_turn(at) } {
            return;
        }
        if !the_one(&THREAD, this_thread()) {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                tracing::warn!(
                    "streamed memory: a second title thread begins turns of the streaming loop; only the first waits \
                     for memory (said once)"
                );
            });
            return;
        }
        // SAFETY: the addresses are the installed table's, of this title.
        unsafe { p.pass_starts(at, super::title_use, PARK_MS) };
    }
}

/// The thread that waits: the first one seen (0: none yet; no thread's
/// identifier is 0).
static THREAD: AtomicU32 = AtomicU32::new(0);

fn this_thread() -> u32 {
    // SAFETY: no preconditions.
    unsafe { GetCurrentThreadId() }
}

/// Whether thread `me` is the one in `first`, which it becomes if there is
/// none.
fn the_one(first: &AtomicU32, me: u32) -> bool {
    match first.compare_exchange(0, me, Relaxed, Relaxed) {
        Ok(_) => true,
        Err(it) => it == me,
    }
}

/// Memory may have come back to the title's pool.
pub fn freed() {
    if let Some(p) = PARK.get() {
        p.freed();
    }
}

/// A hand-out was refused. Another thread's says nothing of the loop's.
pub(super) fn refused() {
    if let Some(p) = PARK.get()
        && THREAD.load(Relaxed) == this_thread()
    {
        p.refused.fetch_add(1, Relaxed);
    }
}

/// What the refusals' line adds of the waits; nothing where there are none
/// to be.
pub(super) fn said() -> String {
    PARK.get().map_or_else(String::new, Park::said)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    const POOL_AT: usize = 0xB0;
    const QUIT_AT: usize = 0x10;
    const FLUSH_AT: usize = 0xE8;
    /// A wait no test may reach the end of.
    const LONG: u32 = 20_000;
    const FULL: Pool = (2000, 2000);

    fn event() -> usize {
        // SAFETY: a plain event.
        let e = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        assert!(!e.is_null());
        e as usize
    }

    fn set(event: usize) {
        // SAFETY: an event of the test's.
        assert_ne!(unsafe { SetEvent(event as HANDLE) }, 0);
    }

    /// Whether `event` is signalled; takes the signal.
    fn signalled(event: usize) -> bool {
        // SAFETY: an event of the test's.
        unsafe { WaitForMultipleObjects(1, [event as HANDLE].as_ptr(), 0, 0) == WAIT_OBJECT_0 }
    }

    /// A stand-in for the title's streaming object and the pointer to it.
    struct Title {
        object: Box<[AtomicU64; 0x100 / 8]>,
        pointer: Box<AtomicUsize>,
        event: usize,
    }

    impl Title {
        fn new() -> Title {
            let t = Title {
                object: Box::new([const { AtomicU64::new(0) }; 0x100 / 8]),
                pointer: Box::new(AtomicUsize::new(0)),
                event: event(),
            };
            t.object[0].store(t.event as u64, SeqCst);
            t.pointer.store(t.at(0), SeqCst);
            t
        }

        fn at(&self, offset: usize) -> usize {
            self.object.as_ptr() as usize + offset
        }

        fn put(&self, offset: usize, byte: u8) {
            self.object[offset / 8].store(u64::from(byte) << (8 * (offset % 8)), SeqCst);
        }

        fn park(&self) -> Park {
            let streamer = Streamer {
                object: self.pointer.as_ref() as *const AtomicUsize as usize,
                pool_at: POOL_AT,
                quit_at: QUIT_AT,
                flush_at: FLUSH_AT,
            };
            // However long the machine takes between a test's two turns.
            Park { spin: Duration::from_secs(3600), ..Park::new(streamer, event() as HANDLE) }
        }

        /// A park whose last turn was refused `FULL`'s memory for nothing.
        fn starved(&self) -> Park {
            let p = self.park();
            assert_eq!(self.turn(&p, FULL, 0), None, "the first turn has none before it");
            p.refused.fetch_add(3, Relaxed);
            p
        }

        fn turn(&self, p: &Park, pool: Pool, ms: u32) -> Option<Woke> {
            // SAFETY: the test's own object.
            unsafe { p.pass_starts(self.at(POOL_AT), || pool, ms) }
        }
    }

    #[test]
    fn only_a_turn_refused_memory_that_changed_nothing_waits() {
        let t = Title::new();
        let p = t.starved();
        assert_eq!(t.turn(&p, FULL, 0), Some(Woke::Timeout));
        // Nothing refused since: the thread goes on.
        assert_eq!(t.turn(&p, FULL, 0), None);
        // Refused, but memory came or went, or the budget moved.
        p.refused.fetch_add(1, Relaxed);
        assert_eq!(t.turn(&p, (1990, 2000), 0), None);
        p.refused.fetch_add(1, Relaxed);
        assert_eq!(t.turn(&p, (1990, 2100), 0), None);
        // Refused again and the pool as it was.
        p.refused.fetch_add(1, Relaxed);
        assert_eq!(t.turn(&p, (1990, 2100), 0), Some(Woke::Timeout));
    }

    #[test]
    fn a_turn_after_the_titles_own_wait_does_not_wait() {
        let t = Title::new();
        let mut p = t.starved();
        // Any time at all is longer than a loop that spins takes.
        let spin = std::mem::replace(&mut p.spin, Duration::ZERO);
        assert_eq!(t.turn(&p, FULL, LONG), None);
        // The next one spins again.
        p.spin = spin;
        p.refused.fetch_add(1, Relaxed);
        assert_eq!(t.turn(&p, FULL, 0), Some(Woke::Timeout));
    }

    #[test]
    fn the_time_waited_here_is_not_the_titles_wait() {
        let t = Title::new();
        let p = t.starved();
        let started = Instant::now();
        assert_eq!(t.turn(&p, FULL, 30), Some(Woke::Timeout));
        let (_, at) = p.last.lock().unwrap().unwrap();
        assert!(at.duration_since(started) >= Duration::from_millis(10));
    }

    #[test]
    fn another_pool_or_no_object_never_waits() {
        let t = Title::new();
        let p = t.starved();
        // SAFETY: the test's own object.
        assert_eq!(unsafe { p.pass_starts(t.at(0x18), || FULL, LONG) }, None);
        t.pointer.store(0, SeqCst);
        // SAFETY: as above.
        assert_eq!(unsafe { p.pass_starts(POOL_AT, || FULL, LONG) }, None);
        // Neither counted as a turn: the refusals still stand.
        assert_eq!(p.refused.load(Relaxed), 3);
    }

    #[test]
    fn the_first_thread_seen_is_the_only_one_that_waits() {
        let first = AtomicU32::new(0);
        assert!(the_one(&first, 7));
        assert!(!the_one(&first, 8));
        assert!(the_one(&first, 7));
    }

    #[test]
    fn a_lost_wake_up_ends_at_the_timeout() {
        let t = Title::new();
        let p = t.starved();
        let started = Instant::now();
        // Memory comes back and nobody says so.
        assert_eq!(t.turn(&p, FULL, 30), Some(Woke::Timeout));
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(10), "{took:?}");
        assert!(took < Duration::from_secs(10), "{took:?}");
        // And the thread is not left marked as waiting.
        assert!(!p.parked.load(SeqCst));
        assert_eq!(p.counts.timeouts.load(Relaxed), 1);
    }

    #[test]
    fn an_event_set_before_the_wait_ends_it_at_once() {
        let t = Title::new();
        let p = t.starved();
        set(t.event);
        assert_eq!(t.turn(&p, FULL, LONG), Some(Woke::Title));
        // Its signal is taken, as the title's own wait takes it.
        assert!(!signalled(t.event));
    }

    #[test]
    fn freed_memory_ends_the_wait() {
        let t = Title::new();
        let p = t.starved();
        std::thread::scope(|s| {
            let waiter = s.spawn(|| t.turn(&p, FULL, LONG));
            while !p.parked.load(SeqCst) {
                std::thread::yield_now();
            }
            p.freed();
            assert_eq!(waiter.join().unwrap(), Some(Woke::Freed));
        });
        // With nobody waiting it signals nothing.
        p.freed();
        assert!(!signalled(p.freed));
    }

    #[test]
    fn memory_freed_between_the_turn_and_the_wait_is_seen() {
        let t = Title::new();
        let p = t.starved();
        let reads = AtomicU64::new(0);
        let pool = || if reads.fetch_add(1, SeqCst) == 0 { FULL } else { (1000, 2000) };
        // SAFETY: the test's own object.
        let woke = unsafe { p.pass_starts(t.at(POOL_AT), pool, LONG) };
        assert_eq!(woke, Some(Woke::Freed));
    }

    #[test]
    fn a_thread_that_waits_for_a_turn_or_for_the_end_is_not_kept() {
        for at in [QUIT_AT, FLUSH_AT] {
            let t = Title::new();
            let p = t.starved();
            t.put(at, 1);
            assert_eq!(t.turn(&p, FULL, LONG), None, "{at:#x}");
        }
    }

    #[test]
    fn a_signal_for_a_byte_read_before_the_wait_is_given_back() {
        for at in [QUIT_AT, FLUSH_AT] {
            let t = Title::new();
            let p = t.starved();
            std::thread::scope(|s| {
                let waiter = s.spawn(|| t.turn(&p, FULL, LONG));
                while !p.parked.load(SeqCst) {
                    std::thread::yield_now();
                }
                // As the title does it: the byte, then the event.
                t.put(at, 1);
                set(t.event);
                assert_eq!(waiter.join().unwrap(), Some(Woke::Title), "{at:#x}");
            });
            assert!(signalled(t.event), "the title's own wait must go past: {at:#x}");
        }
    }

    #[test]
    fn a_wait_the_system_refuses_is_the_last() {
        let t = Title::new();
        let p = t.starved();
        // No handle at all.
        t.object[0].store(0, SeqCst);
        assert_eq!(t.turn(&p, FULL, LONG), Some(Woke::Failed));
        p.refused.fetch_add(1, Relaxed);
        assert_eq!(t.turn(&p, FULL, LONG), None);
    }

    #[test]
    fn the_line_says_the_waits_and_starts_again() {
        let t = Title::new();
        let p = t.starved();
        t.turn(&p, FULL, 0);
        p.counts.ns.store(41_250_000_000, Relaxed);
        p.counts.longest_ns.store(2_300_000, Relaxed);
        assert_eq!(
            p.said(),
            "; the title's streaming thread waited 1 times in 2 turns, 41.2 s in all, the longest \
             2.3 ms, 1 to the 1 ms timeout"
        );
        assert!(p.said().contains("waited 0 times in 0 turns, 0.0 s"));
    }
}
