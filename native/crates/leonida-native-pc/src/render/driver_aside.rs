//! The driver's compiles behind the game, kept off the processors a frame is made on (`LEONIDA_NATIVE_DRIVER_ASIDE`: on by itself on
//! Intel's cards, whose driver kept four processors of a player's sixteen busy in the usual engine while a quarter of the sound came too late, and with any
//! card on a processor that has [`SLOW_ENOUGH`] slow cores or more).
//!
//! An RTX 4070 Laptop's driver took five to six of such a processor's 22 while somebody played. With this 1, 0 and 6 frames of a run's three laps took over
//! 50 ms; without it 6, 3 and 13 in the run before and 13, 6 and 28 in the one after, at 38.8, 37.4 and 33.7 frames a second against 38.8, 38.5, 33.2 and
//! 35.4, 33.8, 31.2.
//!
//! For minutes after pipelines were made or read the driver compiles their programs again, better fitted to how they are used, on idle threads of
//! Direct3D's ("D3D Background Thread N"). They run where a processor has nothing else to do: that may be the other half of a core the engine's
//! threads run on, and on a laptop the power they take is the card's too. With this they go on on the slow cores of a processor that has two kinds,
//! on the last eighth of one with twelve or more of one kind, and in Windows' efficiency mode. They end later, so for longer the card runs what the
//! first compile made. (The usual engine's `LEONIDA_DRIVER_THREADS_ASIDE`, which counts here too; origin: NOTICE.md.)
//!
//! **Not while a draw waits for a program** (`LEONIDA_NATIVE_DRIVER_ASIDE_WAITS=0`: then too). A program from disk goes through Windows' file, which has one
//! lock (`docs/PC_RENDER.md`, "And Windows' file is not always at hand"). Whoever of these threads has it goes on slowly here, and the frame stands still
//! behind it. In the players' logs of v2.2.5 and v2.2.6 six frames of the world stood 168 ms to 1.9 s at such a program, on two PCs, both with these threads
//! aside; where they were not, the longest was 107 ms. (v2.2.2, which had no such thing, had 357 ms once, on an AMD card.) That one of them has the lock
//! then is not seen, only likely. So whoever waits longer than [`PATIENCE`] gives them back what they had, at a usual rank, until the program is there:
//! for [`AT_MOST`] of each second, in as many pieces as there are waits, for a frame may wait for several programs one behind the other.
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessAffinityMask, GetThreadPriority, OpenThread, SetThreadAffinityMask, SetThreadInformation, SetThreadPriority,
    THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_NORMAL,
    THREAD_QUERY_LIMITED_INFORMATION, THREAD_SET_INFORMATION, ThreadPowerThrottling,
};

/// They are left one processor of so many, two at least, where all are of one kind.
const SHARE: u32 = 8;
/// The fewest processors for that.
const LEAST: u32 = 12;
/// So many slow cores have room for them: of fewer, the engine's own threads need each.
const SLOW_ENOUGH: u32 = 4;
/// A draw waits this long before they are helped: a pipeline from disk takes one or two milliseconds.
const PATIENCE: Duration = Duration::from_millis(4);
/// They are helped for this long at the most (Windows had its lock for 60 to 90 ms when they were not aside) ...
const AT_MOST: Duration = Duration::from_millis(250);
/// ... of this: a compile may take seconds, and the sound wants a processor too.
const AGAIN: Duration = Duration::from_secs(1);
/// Less than this is not worth moving them for, and nobody waits for less at a time.
const SHORT: Duration = Duration::from_millis(1);

fn asked_for() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| wanted(|name| std::env::var(name).ok(), super::card::intels(), super::tick::slow_cores()))
}

/// What somebody said, by this engine's name first; without a word, whether it is a card of Intel's or there are slow cores enough.
fn wanted(said: impl Fn(&str) -> Option<String>, intels: bool, slow: u64) -> bool {
    let said = ["LEONIDA_NATIVE_DRIVER_ASIDE", "LEONIDA_DRIVER_THREADS_ASIDE"].iter().filter_map(|name| said(name)).find(|v| !v.trim().is_empty());
    said.map_or(intels || slow.count_ones() >= SLOW_ENOUGH, |v| ["1", "on", "true", "yes"].contains(&v.trim().to_ascii_lowercase().as_str()))
}

/// Where they go, of the processors `allowed` with the slow ones `slow`. None: they stay where they are.
fn aside_of(allowed: u64, slow: u64) -> Option<u64> {
    if slow & allowed != 0 {
        return Some(slow & allowed);
    }
    let of = allowed.count_ones();
    if of < LEAST {
        return None;
    }
    let keep = (of / SHARE).next_multiple_of(2).max(2);
    let mut left = allowed;
    while left.count_ones() > keep {
        left &= left - 1;
    }
    Some(left)
}

/// The processors this process may use.
fn processors() -> Option<u64> {
    let (mut allowed, mut all) = (0, 0);
    // SAFETY: a plain question about this process, with two numbers for the answer.
    let known = unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut all) } != 0;
    (known && allowed != 0).then_some(allowed as u64)
}

/// Where they go, and all the processors there are for this process.
fn place() -> Option<(u64, u64)> {
    static TO: OnceLock<Option<(u64, u64)>> = OnceLock::new();
    *TO.get_or_init(|| {
        let to = processors().and_then(|all| Some((aside_of(all, super::tick::slow_cores())?, all)));
        match to {
            Some((to, all)) => tracing::info!("PC renderer: what the driver compiles behind the game goes on on {} of {} processors ({to:#x})", to.count_ones(), all.count_ones()),
            None => tracing::info!("PC renderer: what the driver compiles behind the game stays where it is: this processor has too few cores"),
        }
        to
    })
}

/// One of them that is aside. It is held open: so its number is nobody else's, also when it has ended.
struct Placed {
    id: u32,
    thread: HANDLE,
    /// The processors it had.
    had: usize,
    /// Its own rank, while it has a higher one.
    rank: Option<i32>,
    /// It is in Windows' efficiency mode, as far as Windows took our word.
    saving: bool,
}

// SAFETY: a handle is good on every thread.
unsafe impl Send for Placed {}

impl Drop for Placed {
    fn drop(&mut self) {
        // SAFETY: its own, closed once.
        unsafe { CloseHandle(self.thread) };
    }
}

impl Placed {
    /// Puts a thread on the processors `to`, of `all`. None: it has ended, or may not be moved.
    fn new(id: u32, to: u64, all: u64) -> Option<Placed> {
        // SAFETY: a handle for these wishes, closed when this goes.
        let thread = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION | THREAD_SET_INFORMATION, 0, id) };
        if thread.is_null() {
            return None;
        }
        let mut placed = Placed { id, thread, had: 0, rank: None, saving: false };
        // SAFETY: a plain wish.
        placed.had = unsafe { SetThreadAffinityMask(thread, to as usize) };
        if placed.had == 0 {
            return None;
        }
        // (It was aside already, and then missing from a list of them once: what it had before nobody knows any more.)
        if placed.had & !(to as usize) == 0 {
            placed.had = all as usize;
        }
        placed.saves(true);
        Some(placed)
    }

    /// Windows' efficiency mode. (An older Windows has none: the place counts.)
    fn saves(&mut self, on: bool) {
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: if on { THREAD_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        };
        // SAFETY: `state` outlives the call.
        if unsafe { SetThreadInformation(self.thread, ThreadPowerThrottling, (&raw const state).cast(), size_of_val(&state) as u32) } != 0 {
            self.saving = on;
        }
    }

    /// It has all it had before, and a usual rank if its own is lower. Whether Windows moved it.
    fn help(&mut self) -> bool {
        self.saves(false);
        // SAFETY: plain wishes and a question; a thread that has ended refuses them.
        unsafe {
            // (An error is more than any rank. One that kept the higher rank against our word has its own noted still.)
            let rank = GetThreadPriority(self.thread);
            if self.rank.is_none() && rank < THREAD_PRIORITY_NORMAL && SetThreadPriority(self.thread, THREAD_PRIORITY_NORMAL) != 0 {
                self.rank = Some(rank);
            }
            SetThreadAffinityMask(self.thread, self.had) != 0
        }
    }

    fn back(&mut self, to: u64) {
        // SAFETY: as above.
        unsafe {
            if let Some(rank) = self.rank
                && SetThreadPriority(self.thread, rank) != 0
            {
                self.rank = None;
            }
            SetThreadAffinityMask(self.thread, to as usize);
        }
        self.saves(true);
    }
}

/// What there is for somebody who waits.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Help {
    /// They are helped until then, and he has to say when he is through ([`Aside::through`]).
    Until(Instant),
    /// They had their share of this second: from then on again.
    From(Instant),
    /// None of them is aside.
    Nobody,
}

/// Those that are aside, and who waits.
struct Aside {
    to: u64,
    threads: Vec<Placed>,
    /// So many draws wait for them to be done.
    waiting: u32,
    /// When the second began that [`AT_MOST`] is of, and what of that is gone.
    second: Option<Instant>,
    spent: Duration,
    /// Since when they are helped, and until when at the most.
    helped: Option<[Instant; 2]>,
    /// For the log: draws that waited longer than [`PATIENCE`], how often the threads were helped, for how long together, and how many of them Windows
    /// moved the last time.
    asked: u64,
    times: u64,
    together: Duration,
    moved: usize,
}

static ASIDE: Mutex<Aside> = Mutex::new(Aside::new());

fn lock(aside: &Mutex<Aside>) -> MutexGuard<'_, Aside> {
    aside.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Aside {
    const fn new() -> Aside {
        Aside {
            to: 0,
            threads: Vec::new(),
            waiting: 0,
            second: None,
            spent: Duration::ZERO,
            helped: None,
            asked: 0,
            times: 0,
            together: Duration::ZERO,
            moved: 0,
        }
    }

    fn put(&mut self, now: &[u32], (to, all): (u64, u64)) {
        self.to = to;
        self.threads.retain(|t| now.contains(&t.id));
        // (Who comes now while a draw waits is put aside the next time.)
        if self.waiting == 0 {
            let new: Vec<_> = now.iter().filter(|&&id| self.threads.iter().all(|t| t.id != id)).filter_map(|&id| Placed::new(id, to, all)).collect();
            self.threads.extend(new);
        }
    }

    /// Somebody waits.
    fn waits(&mut self, now: Instant) -> Help {
        if self.waiting == 0 {
            if self.threads.is_empty() {
                return Help::Nobody;
            }
            if self.second.is_none_or(|began| now.saturating_duration_since(began) >= AGAIN) {
                (self.second, self.spent) = (Some(now), Duration::ZERO);
            }
            let left = AT_MOST.saturating_sub(self.spent);
            if left >= SHORT {
                self.moved = self.threads.iter_mut().map(|t| usize::from(t.help())).sum();
                self.helped = Some([now, now + left]);
                self.times += 1;
            }
        }
        match self.helped {
            Some([_, until]) if now < until => {
                self.waiting += 1;
                Help::Until(until)
            }
            _ => Help::From(self.second.unwrap_or(now) + AGAIN),
        }
    }

    /// He is through. Whether he was the last one: then they are aside again.
    fn through(&mut self, now: Instant) -> bool {
        self.waiting -= 1;
        if self.waiting != 0 {
            return false;
        }
        let to = self.to;
        self.threads.iter_mut().for_each(|t| t.back(to));
        if let Some([began, _]) = self.helped.take() {
            let took = now.saturating_duration_since(began);
            self.spent += took;
            self.together += took;
        }
        true
    }

    /// For the log.
    fn line(&self) -> String {
        match self.asked {
            0 => format!("none waited longer than {} ms", PATIENCE.as_millis()),
            asked => format!(
                "{asked} waited longer than {} ms, and what the driver compiles behind the game was let go {} times meanwhile, for {} ms in all ({} of its {} threads moved the last time)",
                PATIENCE.as_millis(),
                self.times,
                self.together.as_millis(),
                self.moved,
                self.threads.len()
            ),
        }
    }
}

/// While somebody waits and they are helped. (Also where the wait ends in a panic: they would never be aside again.)
struct Helping<'a> {
    aside: &'a Mutex<Aside>,
    now: &'a dyn Fn() -> Instant,
}

impl Drop for Helping<'_> {
    fn drop(&mut self) {
        let now = (self.now)();
        let mut aside = lock(self.aside);
        let line = (aside.through(now) && aside.times.is_power_of_two()).then(|| aside.line());
        drop(aside);
        if let Some(line) = line {
            tracing::info!("PC renderer: of the draws whose program was not there {line} ({WAITS}=0: it stays aside)");
        }
    }
}

/// Puts those of the threads `now` aside that are not yet.
pub(super) fn put(now: impl Iterator<Item = u32>) {
    if !asked_for() {
        return;
    }
    let Some(place) = place() else { return };
    let now: Vec<u32> = now.collect();
    lock(&ASIDE).put(&now, place);
}

/// What the draws waited, for the line of the pipelines.
pub(super) fn line() -> String {
    lock(&ASIDE).line()
}

const WAITS: &str = "LEONIDA_NATIVE_DRIVER_ASIDE_WAITS";

/// Whether they are helped while a draw waits, by what `WAITS` says.
fn helps(said: Option<&str>) -> bool {
    !said.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// A draw waits for a program with `wait`, which says whether the wait is over: the program is there, or never will be. Up to `most`; whether it was over
/// by then. The driver's threads are not aside meanwhile, if that takes long.
pub(super) fn while_waiting(most: Duration, wait: impl Fn(Duration) -> bool) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    let on = *ON.get_or_init(|| helps(std::env::var(WAITS).ok().as_deref()));
    helped(&ASIDE, on, most, &Instant::now, wait)
}

fn helped(aside: &Mutex<Aside>, on: bool, most: Duration, now: &dyn Fn() -> Instant, wait: impl Fn(Duration) -> bool) -> bool {
    let began = now();
    let left = || most.saturating_sub(now().saturating_duration_since(began));
    let left_until = |until: Instant| left().min(until.saturating_duration_since(now()).max(SHORT));
    if wait(most.min(PATIENCE)) {
        return true;
    }
    if !left().is_zero() {
        lock(aside).asked += 1;
    }
    while !left().is_zero() {
        // (The lock is not held while anybody waits.)
        let help = if on { lock(aside).waits(now()) } else { Help::Nobody };
        let over = match help {
            Help::Until(until) => {
                let _helping = Helping { aside, now };
                wait(left_until(until))
            }
            Help::From(when) => wait(left_until(when)),
            Help::Nobody => wait(left()),
        };
        if over {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::sync::{Arc, Condvar, mpsc};

    use windows_sys::Win32::System::Threading::{GetCurrentThreadId, THREAD_PRIORITY_LOWEST};

    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn by_itself_it_is_for_intels_cards_and_where_slow_cores_are() {
        assert_eq!([(true, 0), (false, 0), (false, 0x3000), (false, 0x3f_f000)].map(|(intels, slow)| wanted(|_| None, intels, slow)), [true, false, false, true]);
        assert!(!wanted(|name| (name == "LEONIDA_DRIVER_THREADS_ASIDE").then(|| "0".into()), true, 0x3f_f000));
        assert!(wanted(|name| Some(if name == "LEONIDA_NATIVE_DRIVER_ASIDE" { "1".into() } else { "0".into() }), false, 0));
        assert_eq!([None, Some("1"), Some(""), Some("0"), Some(" off ")].map(helps), [true, true, true, false, false]);
    }

    #[test]
    fn they_get_the_slow_cores_or_the_last_few_of_many() {
        assert_eq!(aside_of(0x3f_ffff, 0x3f_f000), Some(0x3f_f000));
        assert_eq!(aside_of(0x0f_ffff, 0x3f_f000), Some(0x0f_f000), "only what the program may use");
        assert_eq!(aside_of(0xffff, 0), Some(0xc000));
        assert_eq!(aside_of(0xffff_ffff, 0), Some(0xf000_0000));
        assert_eq!(aside_of(0xfff, 0), Some(0xc00));
        assert_eq!(aside_of(0xff, 0), None);
        assert_eq!(aside_of(0xff, 0xff00), None, "slow ones it may not use");
    }

    /// A thread that does nothing, aside on the first processor at the lowest rank.
    struct Idle {
        id: u32,
        tell: Option<mpsc::Sender<()>>,
        thread: Option<std::thread::JoinHandle<()>>,
        aside: Mutex<Aside>,
        all: usize,
    }

    impl Idle {
        fn new() -> Idle {
            let (tell, told) = mpsc::channel::<()>();
            let (id, its) = mpsc::channel();
            let thread = std::thread::spawn(move || {
                // SAFETY: a plain question about this thread.
                id.send(unsafe { GetCurrentThreadId() }).unwrap();
                let _ = told.recv();
            });
            let (id, all) = (its.recv().unwrap(), processors().unwrap());
            assert!(all.count_ones() > 1 && all & 1 != 0, "a PC with one processor has none to put it aside to");
            let aside = Mutex::new(Aside::new());
            lock(&aside).put(&[id, 0], (1, all));
            assert_eq!(lock(&aside).threads.len(), 1, "no such thread as the other");
            // SAFETY: a plain wish for a thread that is held open.
            assert_ne!(unsafe { SetThreadPriority(lock(&aside).threads[0].thread, THREAD_PRIORITY_LOWEST) }, 0);
            Idle { id, tell: Some(tell), thread: Some(thread), aside, all: all as usize }
        }

        /// The processors and the rank it has, and whether it is in the efficiency mode.
        fn has(&self) -> (usize, i32, bool) {
            let aside = lock(&self.aside);
            let Placed { thread, saving, .. } = aside.threads[0];
            // SAFETY: plain questions; the only way to hear the first is to wish for something else, and that is taken back.
            unsafe {
                let had = SetThreadAffinityMask(thread, 1);
                assert_eq!(SetThreadAffinityMask(thread, had), 1);
                (had, GetThreadPriority(thread), saving)
            }
        }

        fn is_aside(&self) -> bool {
            let has = self.has();
            assert!(has == (1, THREAD_PRIORITY_LOWEST, true) || has == (self.all, THREAD_PRIORITY_NORMAL, false), "all of it or nothing: {has:?}");
            has.0 == 1
        }

        /// What a draw does that waits up to `most` for a program that comes after `comes`, by a clock that only its waits move: how long it waits each
        /// time, and whether the thread is aside then. And whether it was over.
        fn draw(&self, clock: &Cell<Instant>, on: bool, most: Duration, comes: Duration) -> (Vec<(u128, bool)>, bool) {
            let (began, waits) = (clock.get(), RefCell::new(Vec::new()));
            let over = helped(&self.aside, on, most, &|| clock.get(), |up_to| {
                let is = up_to.min((began + comes).saturating_duration_since(clock.get()));
                waits.borrow_mut().push((up_to.as_millis(), self.is_aside()));
                clock.set(clock.get() + is);
                clock.get() >= began + comes
            });
            assert!(self.is_aside() && lock(&self.aside).waiting == 0, "all is as it was");
            (waits.into_inner(), over)
        }
    }

    impl Drop for Idle {
        fn drop(&mut self) {
            drop(self.tell.take());
            let _ = self.thread.take().unwrap().join();
        }
    }

    #[test]
    fn a_long_wait_is_helped_for_a_part_of_each_second() {
        let (idle, clock) = (Idle::new(), Cell::new(Instant::now()));
        let s = 1000 * MS;
        assert_eq!(idle.draw(&clock, true, 20 * s, 3 * MS), (vec![(4, true)], true), "it came soon: nobody was moved");
        assert_eq!(lock(&idle.aside).line(), "none waited longer than 4 ms");
        // Helped for 250 ms, aside for the rest of the second that began with the help, and so on until the program is there.
        assert_eq!(idle.draw(&clock, true, 20 * s, 1300 * MS), (vec![(4, true), (250, false), (750, true), (250, false), (750, true)], true));
        assert_eq!(
            lock(&idle.aside).line(),
            "1 waited longer than 4 ms, and what the driver compiles behind the game was let go 2 times meanwhile, for 500 ms in all (1 of its 1 threads moved the last time)"
        );
        // No longer than it was to wait, helped or not, and with the switch nobody is moved.
        clock.set(clock.get() + s);
        assert_eq!(idle.draw(&clock, true, 100 * MS, s), (vec![(4, true), (96, false)], false));
        clock.set(clock.get() + s);
        assert_eq!(idle.draw(&clock, true, 304 * MS, s), (vec![(4, true), (250, false), (50, true)], false));
        clock.set(clock.get() + s);
        assert_eq!(idle.draw(&clock, false, 2 * s, s), (vec![(4, true), (1996, true)], true));
        assert_eq!(idle.draw(&clock, true, 4 * MS, s), (vec![(4, true)], false));
        lock(&idle.aside).put(&[], (1, 3));
        assert_eq!(helped(&idle.aside, true, 20 * MS, &|| clock.get(), |most| most > PATIENCE), true, "nobody is aside: it waits all the same");
    }

    /// A frame may wait for several programs one behind the other: a short help does not use up the second.
    #[test]
    fn several_short_waits_are_all_helped() {
        let (idle, clock) = (Idle::new(), Cell::new(Instant::now()));
        for n in 0..10 {
            assert_eq!(idle.draw(&clock, true, 1000 * MS, 24 * MS), (vec![(4, true), (250 - 20 * n, false)], true), "wait {n}");
        }
        let helped = { let aside = lock(&idle.aside); (aside.times, aside.spent) };
        assert_eq!(helped, (10, 200 * MS));
        // The last piece of that second, and none after it.
        assert_eq!(idle.draw(&clock, true, 1000 * MS, 54 * MS), (vec![(4, true), (50, false)], true));
        assert_eq!(idle.draw(&clock, true, 100 * MS, 54 * MS).0.last().map(|w| w.1), Some(true));
    }

    #[test]
    fn the_last_who_waits_puts_them_back_and_nobody_makes_it_longer() {
        let idle = Idle::new();
        let (mut aside, began) = (lock(&idle.aside), Instant::now());
        let until = began + AT_MOST;
        assert_eq!([began, began + AT_MOST / 2].map(|now| aside.waits(now)), [Help::Until(until); 2], "who comes later does not make it longer");
        assert_eq!(aside.waits(until), Help::From(began + AGAIN));
        assert!(!aside.through(began + 2 * AT_MOST / 3));
        drop(aside);
        assert!(!idle.is_aside(), "one waits still");
        let mut aside = lock(&idle.aside);
        assert!(aside.through(until));
        assert_eq!(aside.waits(until), Help::From(began + AGAIN));
        assert_eq!(aside.waits(began + AGAIN), Help::Until(began + AGAIN + AT_MOST));
        assert!(aside.through(began + AGAIN));
        drop(aside);
        assert!(idle.is_aside());
    }

    #[test]
    fn a_wait_that_panics_puts_them_back_too() {
        let idle = Idle::new();
        let panics = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            helped(&idle.aside, true, 1000 * MS, &Instant::now, |most| if most > PATIENCE { panic!("a trial") } else { false })
        }));
        assert!(panics.is_err() && idle.is_aside() && lock(&idle.aside).waiting == 0);
    }

    #[test]
    fn one_that_was_missing_once_gets_all_its_processors_back() {
        let idle = Idle::new();
        let place = (1, idle.all as u64);
        lock(&idle.aside).put(&[], place);
        lock(&idle.aside).put(&[idle.id], place);
        assert_eq!(lock(&idle.aside).threads[0].had, idle.all);
        assert_eq!(idle.draw(&Cell::new(Instant::now()), true, 1000 * MS, 24 * MS).0, [(4, true), (250, false)]);
    }

    /// What it is for, without the game: a thread that is aside has something for a while that another waits for.
    /// `cargo test --release -p leonida-native-pc --lib how_long_a_lock -- --ignored --nocapture`, on a PC that does nothing else.
    #[test]
    #[ignore = "a measurement"]
    fn how_long_a_lock_is_waited_for() {
        let Some(place) = place() else { return println!("this processor has too few cores") };
        for on in [false, true, false, true, false, true] {
            let (has, go) = (Arc::new((Mutex::new(false), Condvar::new())), mpsc::channel::<()>());
            let (its, id) = (has.clone(), mpsc::channel());
            let holds = std::thread::spawn(move || {
                // SAFETY: a plain question about this thread.
                id.0.send(unsafe { GetCurrentThreadId() }).unwrap();
                go.1.recv().unwrap();
                let sum = (0..400_000_000u64).fold(1, |sum: u64, n| std::hint::black_box(sum.wrapping_mul(31).wrapping_add(n)));
                *its.0.lock().unwrap() = sum != 0 || !sum != 0;
                its.1.notify_all();
            });
            let aside = Mutex::new(Aside::new());
            lock(&aside).put(&[id.1.recv().unwrap()], place);
            // SAFETY: a plain wish for a thread that is held open.
            unsafe { SetThreadPriority(lock(&aside).threads[0].thread, THREAD_PRIORITY_LOWEST) };
            let began = Instant::now();
            go.0.send(()).unwrap();
            let over = helped(&aside, on, 60 * 1000 * MS, &Instant::now, |most| *has.1.wait_timeout_while(has.0.lock().unwrap(), most, |done| !*done).unwrap().0);
            println!("helped {on}: over {over} after {:.0} ms; {}", began.elapsed().as_secs_f64() * 1000.0, lock(&aside).line());
            holds.join().unwrap();
        }
    }
}
