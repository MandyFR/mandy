//! Windows' wake boost for the title's process (`LEONIDA_PRIORITY_BOOST`).
//!
//! The title turns the boost off for its whole process at its start, the
//! layer's threads with it: a thread woken from a wait (a fence, an event)
//! then waits for its turn at its base priority, where any other Windows
//! program's runs at once. On a processor that other programs kept busy the
//! frame rate was then some 70 % of what it is with the boost. On one with 12
//! logical processors and nothing else to do it is the boost that costs: a
//! thread woken takes the processor of another one of the title's, 4 to 10 %
//! of the frames a second on two PCs held to 12. With 16, 22 and 32 there was
//! nothing between the two (figures: `docs/environment-variables.md`).
//!
//! So, unless the player says ([`Choice`]), the boost is kept with more than
//! [`FEW`] processors, and with fewer the title's ask is passed on and a thread
//! of ours looks every [`EVERY`] at what the other programs take of the game's
//! processors: the boost comes back once they have kept [`BUSY`] of them busy
//! for [`BUSY_LOOKS`] looks, and goes again once they have left all but
//! [`CALM`] of one for [`CALM_LOOKS`]. Two figures and not one, because the
//! boost takes from the other programs what it gives the title: with it they
//! had two thirds to three quarters of the time they had without, and one
//! figure would have the boost come and go.
//!
//! For the whole process, not for a list of its threads: the threads wait for
//! each other's locks, and one that holds a lock and has no boost would be
//! passed by those that wait for it. No boost takes a thread past the sound's
//! mixer, which is time critical: at the top of the class already.
//!
//! Keeping the boost is adapted from a GPL-3.0-or-later port (docs/credits.md).
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::{Duration, Instant};

use crate::modules::files::host;

const BOOST: &str = "LEONIDA_PRIORITY_BOOST";

/// The most logical processors the boost was seen to cost anything on.
const FEW: u32 = 12;
/// How often the other programs are looked at.
const EVERY: Duration = Duration::from_secs(5);
/// Processors the others keep busy that bring the boost back. (Four of 12
/// busy: 8 % more frames with it; none: 4 to 5 % fewer. Nothing was measured
/// between, and a straight line crosses at one and a half.)
const BUSY: f64 = 2.0;
const BUSY_LOOKS: u32 = 2;
/// Processors the others keep busy under which it goes again.
const CALM: f64 = 1.0;
const CALM_LOOKS: u32 = 6;

/// What is done with the title's ask to turn the boost off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    /// Answered as done, not passed on: the boost stays.
    Kept,
    /// Passed on: the title's way.
    Passed,
    /// Passed on, and the boost comes and goes with the other programs' load.
    ByLoad,
}

/// The choice, read when the title first asks.
fn choice() -> Choice {
    static CHOICE: OnceLock<Choice> = OnceLock::new();
    *CHOICE.get_or_init(|| choice_from(std::env::var_os(BOOST).as_deref(), || own_mask().map(u64::count_ones)))
}

/// [`choice`] for the variable's value and the process's logical processors
/// (`None`: the host would not say, or they are in more than one group). A
/// switch word decides; not given, empty or `auto` leaves it to the processors.
fn choice_from(value: Option<&std::ffi::OsStr>, processors: impl FnOnce() -> Option<u32>) -> Choice {
    let given = value.filter(|v| {
        let v = v.to_string_lossy();
        !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("auto")
    });
    match given {
        Some(v) if leonida_core::switch::value_on(BOOST, Some(v)) => Choice::Kept,
        Some(_) => Choice::Passed,
        None if processors().is_some_and(|n| (1..=FEW).contains(&n)) => Choice::ByLoad,
        None => Choice::Kept,
    }
}

fn this_process() -> *mut c_void {
    host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)()
}

/// The processors the process may run on, where they are of one group.
fn own_mask() -> Option<u64> {
    let get = host!("kernel32.dll", "GetProcessAffinityMask": extern "system" fn(*mut c_void, *mut usize, *mut usize) -> i32);
    let (mut own, mut all) = (0usize, 0usize);
    (get(this_process(), &mut own, &mut all) != 0 && own != 0).then_some(own as u64)
}

/// Whether the boost is to be on, by what the other programs keep busy.
#[derive(Default)]
struct Judge {
    on: bool,
    /// Looks one after the other that ask for the other state.
    run: u32,
}

impl Judge {
    /// The state after one look: `others` processors kept busy by the other
    /// programs since the last one.
    fn look(&mut self, others: f64) -> bool {
        let (asks, looks) = if self.on { (others < CALM, CALM_LOOKS) } else { (others >= BUSY, BUSY_LOOKS) };
        self.run = if asks { self.run + 1 } else { 0 };
        if self.run >= looks {
            *self = Judge { on: !self.on, run: 0 };
        }
        self.on
    }
}

/// Processor time so far, in 100 ns: of every program on some processors, and
/// of this one on all it runs on (which are those).
#[derive(Clone, Copy)]
struct Times {
    every: u64,
    own: u64,
}

impl Times {
    /// Processors the other programs (and the system's interrupts) kept busy
    /// from `before` to these times, `apart` later.
    fn others_since(self, before: Times, apart: Duration) -> f64 {
        let every = self.every.saturating_sub(before.every);
        let own = self.own.saturating_sub(before.own);
        every.saturating_sub(own) as f64 / (apart.as_nanos() as f64 / 100.0).max(1.0)
    }

    fn now(mask: u64) -> Option<Times> {
        Some(Times { every: busy_on(mask)?, own: own_time()? })
    }
}

/// `SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION`: one processor's times in 100 ns
/// since the start; its kernel time holds its idle time.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessorTimes {
    idle: i64,
    kernel: i64,
    user: i64,
    dpc: i64,
    interrupt: i64,
    interrupts: u32,
}

/// The time the processors of `mask` were not idle.
fn busy_on(mask: u64) -> Option<u64> {
    const PROCESSOR_TIMES: u32 = 8;
    let query = host!("ntdll.dll", "NtQuerySystemInformation": extern "system" fn(u32, *mut c_void, u32, *mut u32) -> i32);
    let mut each = [ProcessorTimes::default(); 64];
    let mut bytes = 0u32;
    if query(PROCESSOR_TIMES, each.as_mut_ptr().cast(), size_of_val(&each) as u32, &mut bytes) < 0 {
        return None;
    }
    let known = &each[..(bytes as usize / size_of::<ProcessorTimes>()).min(64)];
    // (Every processor of the mask, or nothing: a part would read as calm.)
    (known.len() as u32 >= u64::BITS - mask.leading_zeros()).then(|| {
        let busy = |t: &ProcessorTimes| t.kernel.saturating_add(t.user).saturating_sub(t.idle).max(0) as u64;
        known.iter().enumerate().filter(|(i, _)| mask >> i & 1 != 0).map(|(_, t)| busy(t)).sum()
    })
}

/// The processor time of this process.
fn own_time() -> Option<u64> {
    let get = host!("kernel32.dll", "GetProcessTimes": extern "system" fn(*mut c_void, *mut u64, *mut u64, *mut u64, *mut u64) -> i32);
    let [mut made, mut ended, mut kernel, mut user] = [0u64; 4];
    (get(this_process(), &mut made, &mut ended, &mut kernel, &mut user) != 0).then(|| kernel + user)
}

/// The title has asked for the boost to be off, and not for it to be on since.
static ASKED_OFF: AtomicBool = AtomicBool::new(false);
/// The load has brought the boost back ([`Choice::ByLoad`]).
static BACK: AtomicBool = AtomicBool::new(false);

/// Gives the process the boost, or takes it from it.
fn set_boost(on: bool) -> bool {
    host!("kernel32.dll", "SetProcessPriorityBoost": extern "system" fn(*mut c_void, i32) -> i32)(this_process(), i32::from(!on)) != 0
}

/// Starts looking at the other programs, once. Without the thread, or where
/// the host tells no times, the boost is kept: a PC that is busy loses more
/// without it than a calm one does with it.
fn watch() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let mask = own_mask().filter(|&mask| Times::now(mask).is_some());
        let started = mask.is_some_and(|mask| {
            std::thread::Builder::new().name("leonida-boost".into()).spawn(move || look_on(mask)).is_ok()
        });
        if started {
            tracing::info!(
                processors = mask.map_or(0, u64::count_ones),
                "thread placement: the wake boost comes back while other programs keep {BUSY} processors or more busy \
                 (LEONIDA_PRIORITY_BOOST=1 keeps it, 0 leaves it off)"
            );
        } else {
            tracing::warn!("thread placement: the other programs' load cannot be told; the wake boost is kept");
            set_boost(true);
        }
    });
}

fn look_on(mask: u64) {
    let mut judge = Judge::default();
    let mut before: Option<(Times, Instant)> = None;
    let mut changes = 0u32;
    loop {
        let now = Times::now(mask).map(|times| (times, Instant::now()));
        if let (Some((times, at)), Some((then, since))) = (now, before) {
            let was = judge.on;
            let others = times.others_since(then, at - since);
            if ASKED_OFF.load(Relaxed) && judge.look(others) != was {
                BACK.store(judge.on, Relaxed);
                let done = set_boost(judge.on);
                changes += 1;
                if changes <= 20 {
                    tracing::info!(
                        busy = format_args!("{others:.1}"),
                        processors = mask.count_ones(),
                        done,
                        "thread placement: the wake boost is {}: processors the other programs keep busy{}",
                        if judge.on { "on" } else { "off" },
                        if changes == 20 { " (not said again)" } else { "" }
                    );
                }
            }
        }
        before = now;
        std::thread::sleep(EVERY);
    }
}

/// A title call that asks the wake boost of `what` off (`disable`) or on: an
/// ask to turn it off is answered as done and stays here where `kept`, any
/// other goes to the host by `pass`. The first few calls are said.
fn call(what: &str, disable: i32, kept: bool, pass: impl FnOnce() -> i32) -> i32 {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let answered = disable != 0 && kept;
    if CALLS.fetch_add(1, Relaxed) < 4 {
        tracing::info!(
            what,
            disable,
            answered,
            "thread placement: the title's ask about the wake boost (LEONIDA_PRIORITY_BOOST=0 passes it on)"
        );
    }
    if answered { 1 } else { pass() }
}

/// The title's `SetProcessPriorityBoost`.
pub extern "system" fn SetProcessPriorityBoost(process: *mut c_void, disable: i32) -> i32 {
    let choice = choice();
    let kept = choice == Choice::Kept || choice == Choice::ByLoad && BACK.load(Relaxed);
    let done = call("process", disable, kept, || {
        host!("kernel32.dll", "SetProcessPriorityBoost": extern "system" fn(*mut c_void, i32) -> i32)(process, disable)
    });
    if choice == Choice::ByLoad {
        ASKED_OFF.store(disable != 0, Relaxed);
        if disable != 0 {
            watch();
        }
    }
    done
}

/// The title's `SetThreadPriorityBoost`. (By the load, it is the process's that
/// comes and goes: an ask passed on for one thread would leave it without.)
pub extern "system" fn SetThreadPriorityBoost(thread: *mut c_void, disable: i32) -> i32 {
    call("thread", disable, choice() != Choice::Passed, || {
        host!("kernel32.dll", "SetThreadPriorityBoost": extern "system" fn(*mut c_void, i32) -> i32)(thread, disable)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    /// The player's word decides on any processor; without one, the boost is
    /// kept with more than 12 processors and goes by the load with 12 or fewer.
    #[test]
    fn the_boost_goes_by_the_load_on_few_processors_only_and_the_player_decides() {
        let of = |value: Option<&str>, processors: Option<u32>| choice_from(value.map(OsStr::new), || processors);
        for processors in [None, Some(4), Some(12), Some(16), Some(32)] {
            assert!(["1", "on", "yes", " 1"].iter().all(|v| of(Some(v), processors) == Choice::Kept));
            assert!(["0", "0 ", "off", "false", "no"].iter().all(|v| of(Some(v), processors) == Choice::Passed));
        }
        for unsaid in [None, Some(""), Some(" "), Some("auto"), Some("AUTO ")] {
            assert_eq!([4, 8, 12].map(|n| of(unsaid, Some(n))), [Choice::ByLoad; 3]);
            assert_eq!([13, 14, 16, 22, 32, 64].map(|n| of(unsaid, Some(n))), [Choice::Kept; 6]);
            assert_eq!(of(unsaid, None), Choice::Kept, "the host does not say");
        }
    }

    /// Calm PC: never on. A burst of one look (a page that loads) is no load. A
    /// load that lasts is one after 10 s, and is over after 30 s of calm.
    #[test]
    fn only_a_load_that_lasts_brings_the_boost_back() {
        let mut judge = Judge::default();
        let mut looks = |others: &[f64]| others.iter().map(|&o| judge.look(o)).collect::<Vec<_>>();
        assert_eq!(looks(&[0.0, 0.3, 1.9, 0.2]), [false; 4]);
        assert_eq!(looks(&[6.0, 0.4, 6.0, 0.4]), [false; 4], "one look at a time");
        assert_eq!(looks(&[4.0, 4.0, 4.0]), [false, true, true]);
        assert_eq!(looks(&[0.5, 0.5, 0.5, 0.5, 0.5, 1.2]), [true; 6], "not calm for long enough");
        assert_eq!(looks(&[0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5]), [true, true, true, true, true, false, false]);
    }

    /// With the boost the other programs get less of the processors. Any load
    /// that brings it back still counts as one then, so it does not come and go.
    #[test]
    fn what_the_boost_takes_from_the_others_does_not_turn_it_off() {
        // (41 and 48 % of the processor with it, 64 % without.)
        for share in [0.41 / 0.64, 0.48 / 0.64] {
            for load in [2.0, 2.5, 4.0, 8.0] {
                let mut judge = Judge::default();
                let changes = (0..200)
                    .filter(|_| {
                        let was = judge.on;
                        judge.look(if was { load * share } else { load }) != was
                    })
                    .count();
                assert_eq!((changes, judge.on), (1, true), "{load} processors, {share:.2} of them with the boost");
            }
        }
    }

    #[test]
    fn the_others_are_what_is_busy_less_the_games_own() {
        let second = 10_000_000u64;
        let before = Times { every: 5 * second, own: 3 * second };
        // Five seconds: 40 of processor time in all, 30 of them the game's.
        let after = Times { every: 45 * second, own: 33 * second };
        assert!((after.others_since(before, Duration::from_secs(5)) - 2.0).abs() < 1e-9);
        // Two clocks that do not agree to the last tick: no load, not a huge one.
        let ahead = Times { every: 6 * second, own: 5 * second };
        assert_eq!(ahead.others_since(before, Duration::from_secs(5)), 0.0);
        assert_eq!(before.others_since(before, Duration::ZERO), 0.0);
    }

    /// An ask to turn the boost off is answered as done and the host is not asked; one that turns it on always
    /// reaches the host, and where the boost is not kept both do. What the host answers is the title's answer.
    #[test]
    fn only_an_ask_to_turn_the_boost_off_stays_here() {
        let asked = |disable, kept| {
            let mut passed = false;
            let answer = call("test", disable, kept, || {
                passed = true;
                7
            });
            (answer, passed)
        };
        assert_eq!(asked(1, true), (1, false), "answered, not passed on");
        assert_eq!(asked(0, true), (7, true), "an ask to turn it on goes through");
        assert_eq!([asked(1, false), asked(0, false)], [(7, true); 2], "not kept: all go through");
    }

    /// One at a time for the tests below: they turn the whole process's boost off.
    fn boosts() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn process_is_off() -> bool {
        let get = host!("kernel32.dll", "GetProcessPriorityBoost": extern "system" fn(*mut c_void, *mut i32) -> i32);
        let mut off = -1;
        assert_ne!(get(this_process(), &mut off), 0);
        off != 0
    }

    /// The title's own call, for its process, by what Windows then says of the process.
    #[test]
    fn the_processs_boost_goes_by_the_choice_through_the_titles_ask() {
        let _one = boosts();
        assert!(!process_is_off(), "a new process has it");
        assert_eq!(SetProcessPriorityBoost(this_process(), 1), 1);
        assert_eq!(process_is_off(), choice() != Choice::Kept);
        assert_ne!(SetProcessPriorityBoost(this_process(), 0), 0);
        assert!(!process_is_off());
        assert!(!ASKED_OFF.load(Relaxed));
    }

    /// Windows takes the change while threads run and wait, and in no time: on
    /// this one the longest of 200 changes with 100 threads there.
    #[test]
    fn the_boost_comes_and_goes_while_the_threads_run() {
        let _one = boosts();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let threads: Vec<_> = (0..100)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    while !stop.load(Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                })
            })
            .collect();
        let mut longest = Duration::ZERO;
        for i in 0..200 {
            let on = i % 2 != 0;
            let begun = Instant::now();
            assert!(set_boost(on));
            longest = longest.max(begun.elapsed());
            assert_eq!(process_is_off(), !on);
        }
        stop.store(true, Relaxed);
        threads.into_iter().for_each(|t| t.join().unwrap());
        println!("the longest of 200 changes took {longest:?}");
        assert!(!process_is_off(), "left on");
    }

    /// The same on a thread of its own, by what Windows then says of it.
    #[test]
    fn a_threads_boost_stays_on_through_the_titles_ask() {
        use crate::modules::placement::current_thread;
        let _one = boosts();
        std::thread::spawn(|| {
            let set = host!("kernel32.dll", "SetThreadPriorityBoost": extern "system" fn(*mut c_void, i32) -> i32);
            let get = host!("kernel32.dll", "GetThreadPriorityBoost": extern "system" fn(*mut c_void, *mut i32) -> i32);
            let is_off = || {
                let mut off = -1;
                assert_ne!(get(current_thread(), &mut off), 0);
                off != 0
            };
            let ask = |disable, kept| call("test", disable, kept, || set(current_thread(), disable));
            assert!(!is_off(), "a new thread has it");
            assert_eq!((ask(1, true), is_off()), (1, false));
            assert_ne!(ask(1, false), 0);
            assert!(is_off());
            assert_ne!(ask(0, true), 0);
            assert!(!is_off());
            // The title's own call, by the choice as this process has it.
            assert_ne!(SetThreadPriorityBoost(current_thread(), 1), 0);
            assert_eq!(is_off(), choice() == Choice::Passed);
        })
        .join()
        .unwrap();
    }

    /// What a look costs, and that this process's own work is not taken for
    /// another program's: two threads of ours that run without a stop.
    #[test]
    fn the_games_own_work_is_no_load() {
        let mask = own_mask().expect("one group of processors");
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let ours: Vec<_> = (0..2)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || while !stop.load(Relaxed) { std::hint::spin_loop() })
            })
            .collect();
        let (first, begun) = (Times::now(mask).unwrap(), Instant::now());
        std::thread::sleep(Duration::from_millis(1500));
        let asked = Instant::now();
        let second = Times::now(mask).unwrap();
        let cost = asked.elapsed();
        let apart = begun.elapsed();
        stop.store(true, Relaxed);
        ours.into_iter().for_each(|t| t.join().unwrap());
        let of = |time: u64| time as f64 / (apart.as_nanos() as f64 / 100.0);
        let (every, own) = (of(second.every - first.every), of(second.own - first.own));
        let others = second.others_since(first, apart);
        println!("every program {every:.2}, this one {own:.2}, the others {others:.2} processors; a look took {cost:?}");
        assert!(every <= f64::from(mask.count_ones()) + 0.1, "no more than there are");
        assert!(others <= every - own + 0.01, "ours is not in it");
    }

    #[test]
    fn a_processor_the_host_does_not_tell_of_is_no_calm_one() {
        assert_eq!(size_of::<ProcessorTimes>(), 48);
        let all = std::thread::available_parallelism().unwrap().get();
        if all < 64 {
            assert!(busy_on(1 << 63).is_none());
        }
        assert!(busy_on(1).is_some());
    }
}
