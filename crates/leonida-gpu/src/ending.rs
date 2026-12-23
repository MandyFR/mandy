//! The end of a run whose card has failed: one thread reports it, and the run ends even if that report stands.
//!
//! A lost device fails many threads within moments, and each came to `crate::host::fail`: the first one done ended the
//! process, often one that had only seen a copy refused, while the one that knew which list the card stood in was still
//! asking the driver. The first to come here reports now ([`claim`], [`report`]); any other stays, with what it holds,
//! until the process ends.
//!
//! So the report must not be able to stand for good: in the driver, at a log nobody reads, at a lock of a thread that
//! stays here. A thread started before the device ([`prepare`]) ends the process if the report takes too long, and does
//! nothing else: no log, no lock, no clean-up. The cause is noted before anything is asked of the driver, so that it is
//! known then too. Where that thread does not run, none stays here: each reports, and the first one done ends the run.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering, fence};
use std::thread::Thread;
use std::time::{Duration, Instant};

/// What the thread that bounds a report may take to run before the device is made without it: a moment, unless
/// something holds new threads.
const START: Duration = Duration::from_secs(2);
/// What a report may take: the driver's data, the logs, and the three seconds a save under way is given to be whole.
const REPORT: Duration = Duration::from_secs(13);
/// More where vkd3d-proton writes its own first (`crate::host::fail` waits 6 s for it), and where NVIDIA's dump is
/// waited for (`crate::aftermath::wait_dump`, 30 s after the 10 s it has to begin).
const VKD3D: Duration = Duration::from_secs(6);
const DUMP: Duration = Duration::from_secs(40);

#[derive(PartialEq, Debug)]
enum Turn {
    First,
    /// The thread that came first, once more.
    Again,
    Later,
}

impl Turn {
    /// Whether the thread stays here for good: only where the end is `certain`, whatever the one that reports does.
    fn stays(&self, certain: bool) -> bool {
        certain && *self == Turn::Later
    }
}

/// The thread that reports (0: none yet), for good.
struct Owner(AtomicU32);

impl Owner {
    fn turn(&self, thread: u32) -> Turn {
        match self.0.compare_exchange(0, thread, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => Turn::First,
            Err(owner) if owner == thread => Turn::Again,
            Err(_) => Turn::Later,
        }
    }
}

/// A report has begun.
static BEGUN: AtomicBool = AtomicBool::new(false);
/// The thread that bounds it, put here by itself: it runs.
static BOUND: OnceLock<Thread> = OnceLock::new();
/// Where the cause is noted first ([`prepare`]).
static NOTE: OnceLock<fn(&str)> = OnceLock::new();

/// Makes this thread the one that reports `what`, or keeps it here until the process ends: called by whoever finds the
/// failure, before the driver is asked for more. Starts no thread: a failure is no time to need one.
#[cold]
pub(crate) fn claim(what: &str) {
    static OWNER: Owner = Owner(AtomicU32::new(0));
    let turn = OWNER.turn(this_thread());
    // By every thread that comes: none stays without the end set.
    BEGUN.store(true, Ordering::SeqCst);
    fence(Ordering::SeqCst);
    let bound = BOUND.get();
    if let Some(thread) = bound {
        thread.unpark();
    }
    while turn.stays(bound.is_some()) {
        std::thread::sleep(Duration::from_secs(60));
    }
    if turn != Turn::Again && let Some(note) = NOTE.get() {
        note(what);
    }
}

/// [`claim`], for the thread that writes the report from here on. One that fails again in it ends the run: the cause is
/// noted, and a second report would fail as the first did.
#[cold]
pub(crate) fn report(what: &str) {
    static REPORTS: AtomicU32 = AtomicU32::new(0);
    claim(what);
    let thread = this_thread();
    if REPORTS.swap(thread, Ordering::AcqRel) == thread {
        terminate();
    }
}

fn this_thread() -> u32 {
    // SAFETY: a plain query.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

/// Before the device is made, once: `note` is given the cause of a failure before its report, and a thread is started,
/// asleep, that ends the run if the report stands. A driver that stands may hold what a new thread needs to begin.
pub fn prepare(note: fn(&str)) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = NOTE.set(note);
        let mut limit = REPORT;
        if std::env::var_os("VKD3D_CONFIG").is_some() {
            limit += VKD3D;
        }
        if cfg!(feature = "aftermath") {
            limit += DUMP;
        }
        let made = std::thread::Builder::new()
            .name("leonida-end".into())
            .stack_size(64 << 10)
            .spawn(move || end_after(&BOUND, &BEGUN, limit, || terminate()));
        let error = made.err();
        if error.is_some() || !runs_within(&BOUND, START) {
            tracing::warn!(?error, "host device: the thread that ends a failure report that stands does not run");
        }
    });
}

fn runs_within(running: &OnceLock<Thread>, most: Duration) -> bool {
    let start = Instant::now();
    while running.get().is_none() {
        if start.elapsed() >= most {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

/// `running` first, then `begun`: a claim does the reverse, so either it finds the thread to wake or the thread finds
/// the claim.
fn end_after(running: &OnceLock<Thread>, begun: &AtomicBool, limit: Duration, end: impl FnOnce()) {
    let _ = running.set(std::thread::current());
    fence(Ordering::SeqCst);
    while !begun.load(Ordering::SeqCst) {
        std::thread::park();
    }
    std::thread::sleep(limit);
    end();
}

/// Ends the process at once, with the code a reported failure ends with (`leonida-hle`, `d3d12x`).
fn terminate() -> ! {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    const DXGI_ERROR_DEVICE_REMOVED: u32 = 0x887A_0005;
    // SAFETY: ends our own process.
    unsafe { TerminateProcess(GetCurrentProcess(), DXGI_ERROR_DEVICE_REMOVED) };
    std::process::abort()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn one_thread_reports_and_never_waits_for_itself() {
        let owner = Owner(AtomicU32::new(0));
        assert_eq!([7, 8, 7, 9].map(|thread| owner.turn(thread)), [Turn::First, Turn::Later, Turn::Again, Turn::Later]);
        // At the same moment too.
        let owner = &Owner(AtomicU32::new(0));
        let first = std::thread::scope(|s| {
            let turns: Vec<_> = (1..=16).map(|thread| s.spawn(move || owner.turn(thread))).collect();
            turns.into_iter().map(|t| t.join().unwrap()).filter(|t| *t == Turn::First).count()
        });
        assert_eq!(first, 1);
        // The others stay only where the process ends without the one that reports.
        assert!(Turn::Later.stays(true));
        assert!(![Turn::First, Turn::Again].iter().any(|turn| turn.stays(true)));
        assert!(![Turn::First, Turn::Again, Turn::Later].iter().any(|turn| turn.stays(false)));
    }

    #[test]
    fn the_end_comes_in_time_whatever_the_report_does_and_never_unasked() {
        static ON: AtomicBool = AtomicBool::new(false);
        static RUNS: OnceLock<Thread> = OnceLock::new();
        let (send, ended) = mpsc::channel();
        let (begin, begun) = mpsc::channel::<()>();
        let limit = Duration::from_millis(50);
        let thread = std::thread::spawn(move || {
            // Made, and held before its own code as the loader may hold it.
            begun.recv().unwrap();
            end_after(&RUNS, &ON, limit, || send.send(Instant::now()).unwrap())
        });
        assert!(!runs_within(&RUNS, Duration::from_millis(20)));
        begin.send(()).unwrap();
        // Woken without a failure: it goes on sleeping.
        thread.thread().unpark();
        assert!(ended.recv_timeout(Duration::from_millis(150)).is_err());
        assert!(runs_within(&RUNS, Duration::from_secs(5)));
        let failed = Instant::now();
        ON.store(true, Ordering::SeqCst);
        RUNS.get().unwrap().unpark();
        assert!(ended.recv_timeout(Duration::from_secs(5)).unwrap() - failed >= limit);
        thread.join().unwrap();
        // Failed before the thread ran: bounded once it does.
        let (late, on) = (OnceLock::new(), AtomicBool::new(true));
        let mut ended = false;
        end_after(&late, &on, Duration::ZERO, || ended = true);
        assert!(ended && late.get().is_some());
    }

    const CHILD: &str = "LEONIDA_TEST_ENDING_CHILD";

    /// The test `name` again in a process of its own: how long it took, once it has ended with the device's code and one
    /// cause noted, the first thread's.
    fn child(name: &str) -> Duration {
        let began = Instant::now();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("ending::tests::{name}"), "--nocapture"])
            .env(CHILD, "1")
            .env_remove("VKD3D_CONFIG")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code().map(|c| c as u32), Some(0x887A_0005), "{said}");
        assert_eq!(said.matches("noted: ").count(), 1, "{said}");
        assert!(said.contains("noted: the first"), "{said}");
        began.elapsed()
    }

    #[test]
    fn a_report_that_stands_does_not_keep_the_game_open() {
        if std::env::var_os(CHILD).is_none() {
            let took = child("a_report_that_stands_does_not_keep_the_game_open");
            assert!(took >= REPORT, "{took:?}");
            return;
        }
        prepare(|what| eprintln!("noted: {what}"));
        // Who found it asks the driver for more first, then reports: one cause.
        claim("the first");
        report("the first, with what the driver said");
        let others: Vec<_> = (0..2).map(|_| std::thread::spawn(|| report("another"))).collect();
        // (Its report stands: here.)
        others.into_iter().for_each(|t| t.join().unwrap());
        unreachable!("another thread came back");
    }

    #[test]
    fn a_report_that_fails_itself_ends_the_run_at_once() {
        if std::env::var_os(CHILD).is_none() {
            let took = child("a_report_that_fails_itself_ends_the_run_at_once");
            assert!(took < REPORT, "{took:?}");
            return;
        }
        prepare(|what| eprintln!("noted: {what}"));
        report("the first");
        report("a failure inside its report");
        unreachable!("the run goes on");
    }
}
