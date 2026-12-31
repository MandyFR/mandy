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
//! then is not seen, only likely. So whoever waits longer than [`PATIENCE`] gives them back what they had, at a usual rank, for [`AT_MOST`].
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
/// They are helped for this long at the most, however long somebody waits (Windows had its lock for 60 to 90 ms when they were not aside) ...
const AT_MOST: Duration = Duration::from_millis(250);
/// ... and not again before so long after they last began to be: a compile may take seconds, and the sound wants a processor too.
const AGAIN: Duration = Duration::from_secs(1);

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

fn place() -> Option<u64> {
    static TO: OnceLock<Option<u64>> = OnceLock::new();
    *TO.get_or_init(|| {
        let (mut allowed, mut all) = (0, 0);
        // SAFETY: a plain question about this process, with two numbers for the answer.
        let known = unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut all) } != 0;
        let to = known.then(|| aside_of(allowed as u64, super::tick::slow_cores())).flatten();
        match to {
            Some(to) => tracing::info!("PC renderer: what the driver compiles behind the game goes on on {} of {} processors ({to:#x})", to.count_ones(), allowed.count_ones()),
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
    /// Puts a thread on the processors `to`. None: it has ended, or may not be moved.
    fn new(id: u32, to: u64) -> Option<Placed> {
        // SAFETY: a handle for these wishes, closed when this goes.
        let thread = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION | THREAD_SET_INFORMATION, 0, id) };
        if thread.is_null() {
            return None;
        }
        let mut placed = Placed { id, thread, had: 0, rank: None };
        // SAFETY: a plain wish.
        placed.had = unsafe { SetThreadAffinityMask(thread, to as usize) };
        (placed.had != 0).then(|| {
            placed.saves(true);
            placed
        })
    }

    /// Windows' efficiency mode. (An older Windows has none: the place counts.)
    fn saves(&self, on: bool) {
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: if on { THREAD_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        };
        // SAFETY: `state` outlives the call.
        unsafe { SetThreadInformation(self.thread, ThreadPowerThrottling, (&raw const state).cast(), size_of_val(&state) as u32) };
    }

    /// It has all it had before, and a usual rank if its own is lower.
    fn help(&mut self) {
        // SAFETY: plain wishes and a question; a thread that has ended refuses them.
        unsafe {
            SetThreadAffinityMask(self.thread, self.had);
            self.saves(false);
            // (An error is more than any rank.)
            let rank = GetThreadPriority(self.thread);
            self.rank = (rank < THREAD_PRIORITY_NORMAL && SetThreadPriority(self.thread, THREAD_PRIORITY_NORMAL) != 0).then_some(rank);
        }
    }

    fn back(&mut self, to: u64) {
        // SAFETY: as above.
        unsafe {
            if let Some(rank) = self.rank.take() {
                SetThreadPriority(self.thread, rank);
            }
            SetThreadAffinityMask(self.thread, to as usize);
        }
        self.saves(true);
    }
}

/// Those that are aside, and who waits.
struct Aside {
    to: u64,
    threads: Vec<Placed>,
    /// So many draws wait for them to be done.
    waiting: u32,
    /// When they were helped last.
    began: Option<Instant>,
    times: u64,
}

static ASIDE: Mutex<Aside> = Mutex::new(Aside::new());

fn lock(aside: &Mutex<Aside>) -> MutexGuard<'_, Aside> {
    aside.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Aside {
    const fn new() -> Aside {
        Aside { to: 0, threads: Vec::new(), waiting: 0, began: None, times: 0 }
    }

    fn put(&mut self, now: &[u32], to: u64) {
        self.to = to;
        self.threads.retain(|t| now.contains(&t.id));
        // (Who comes now while a draw waits is put aside the next time.)
        if self.waiting == 0 {
            let new: Vec<_> = now.iter().filter(|&&id| self.threads.iter().all(|t| t.id != id)).filter_map(|&id| Placed::new(id, to)).collect();
            self.threads.extend(new);
        }
    }

    /// Somebody waits: until when they are helped. None: they are not, and nobody has to say that he is through ([`Aside::through`]).
    fn waits(&mut self, now: Instant) -> Option<Instant> {
        if self.waiting == 0 {
            if self.threads.is_empty() || self.began.is_some_and(|began| now.saturating_duration_since(began) < AGAIN) {
                return None;
            }
            self.threads.iter_mut().for_each(Placed::help);
            self.began = Some(now);
            self.times += 1;
        }
        let until = self.began? + AT_MOST;
        (now < until).then(|| {
            self.waiting += 1;
            until
        })
    }

    /// He is through. The last one: how often there was one, and since when they were helped.
    fn through(&mut self) -> Option<(u64, Instant)> {
        self.waiting -= 1;
        if self.waiting != 0 {
            return None;
        }
        let to = self.to;
        self.threads.iter_mut().for_each(|t| t.back(to));
        Some((self.times, self.began?))
    }
}

/// Puts those of the threads `now` aside that are not yet.
pub(super) fn put(now: impl Iterator<Item = u32>) {
    if !asked_for() {
        return;
    }
    let Some(to) = place() else { return };
    let now: Vec<u32> = now.collect();
    lock(&ASIDE).put(&now, to);
}

/// A draw waits for a program with `wait`, up to `most`: whether it came. The driver's threads are not aside meanwhile, if that takes long.
pub(super) fn while_waiting(most: Duration, wait: impl Fn(Duration) -> bool) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    let on = *ON.get_or_init(|| std::env::var_os(WAITS).is_none() || leonida_native_core::switch::on(WAITS));
    if on { helped(&ASIDE, most, wait) } else { wait(most) }
}

const WAITS: &str = "LEONIDA_NATIVE_DRIVER_ASIDE_WAITS";

fn helped(aside: &Mutex<Aside>, most: Duration, wait: impl Fn(Duration) -> bool) -> bool {
    let began = Instant::now();
    let left = || most.saturating_sub(began.elapsed());
    if wait(most.min(PATIENCE)) {
        return true;
    }
    if left().is_zero() {
        return false;
    }
    // (The lock is not held while anybody waits.)
    let until = lock(aside).waits(Instant::now());
    if let Some(until) = until {
        let came = wait(left().min(until.saturating_duration_since(Instant::now())));
        let over = lock(aside).through();
        if let Some((times, since)) = over.filter(|(times, _)| times.is_power_of_two()) {
            let ms = since.elapsed().as_secs_f64() * 1000.0;
            tracing::info!("PC renderer: a draw waited for its program, and what the driver compiles behind the game was not kept aside for {ms:.0} ms ({times} times so far; {WAITS}=0: it stays aside)");
        }
        if came {
            return true;
        }
    }
    wait(left())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_itself_it_is_for_intels_cards_and_where_slow_cores_are() {
        assert_eq!([(true, 0), (false, 0), (false, 0x3000), (false, 0x3f_f000)].map(|(intels, slow)| wanted(|_| None, intels, slow)), [true, false, false, true]);
        assert!(!wanted(|name| (name == "LEONIDA_DRIVER_THREADS_ASIDE").then(|| "0".into()), true, 0x3f_f000));
        assert!(wanted(|name| Some(if name == "LEONIDA_NATIVE_DRIVER_ASIDE" { "1".into() } else { "0".into() }), false, 0));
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

    /// A thread that does nothing until it is told to end, and its number.
    fn idles() -> (u32, std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
        let (tell, told) = std::sync::mpsc::channel::<()>();
        let (id, its) = std::sync::mpsc::channel();
        let idles = std::thread::spawn(move || {
            // SAFETY: a plain question about this thread.
            id.send(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }).unwrap();
            let _ = told.recv();
        });
        (its.recv().unwrap(), tell, idles)
    }

    /// The processors and the rank a thread has.
    fn has(aside: &Aside) -> (usize, i32) {
        let thread = aside.threads[0].thread;
        // SAFETY: plain questions; the only way to hear the first is to wish for something else, and that is taken back.
        unsafe {
            let had = SetThreadAffinityMask(thread, 1);
            assert_eq!(SetThreadAffinityMask(thread, had), 1);
            (had, GetThreadPriority(thread))
        }
    }

    #[test]
    fn a_thread_goes_where_it_is_told_and_is_helped_while_a_draw_waits() {
        const LOW: i32 = windows_sys::Win32::System::Threading::THREAD_PRIORITY_LOWEST;
        let (id, tell, idles) = idles();
        let aside = Mutex::new(Aside::new());
        assert!(!helped(&aside, 2 * PATIENCE, |_| false), "nobody is aside: nothing to do");
        lock(&aside).put(&[id, 0], 1);
        assert_eq!(lock(&aside).threads.len(), 1, "no such thread as the other");
        let all = lock(&aside).threads[0].had;
        // SAFETY: a plain wish for a thread that is held open.
        assert_ne!(unsafe { SetThreadPriority(lock(&aside).threads[0].thread, LOW) }, 0);
        assert_eq!(has(&lock(&aside)), (1, LOW));

        // What it has each time somebody goes on waiting.
        let seen = Mutex::new(Vec::new());
        let looks = |comes: usize| {
            let seen = &seen;
            let aside = &aside;
            move |_: Duration| {
                let mut seen = seen.lock().unwrap();
                seen.push(has(&lock(aside)));
                seen.len() == comes
            }
        };
        assert!(helped(&aside, Duration::from_secs(5), looks(1)));
        assert_eq!((std::mem::take(&mut *seen.lock().unwrap()), lock(&aside).times), (vec![(1, LOW)], 0), "it came soon");
        assert!(helped(&aside, Duration::from_secs(5), looks(2)));
        assert_eq!(std::mem::take(&mut *seen.lock().unwrap()), [(1, LOW), (all, THREAD_PRIORITY_NORMAL)]);
        let now = lock(&aside);
        assert_eq!((has(&now), now.waiting), ((1, LOW), 0), "and all is as it was");
        drop(now);
        assert!(!helped(&aside, Duration::from_secs(5), |most| looks(9)(most)));
        assert_eq!(std::mem::take(&mut *seen.lock().unwrap()), [(1, LOW), (1, LOW)], "not again so soon");
        assert_eq!(lock(&aside).times, 1);

        lock(&aside).put(&[], 1);
        assert!(lock(&aside).threads.is_empty());
        tell.send(()).unwrap();
        idles.join().unwrap();
    }

    #[test]
    fn the_last_who_waits_puts_them_back_and_nobody_is_helped_for_long() {
        let (id, tell, idles) = idles();
        let (mut aside, began) = (Aside::new(), Instant::now());
        aside.put(&[id], 1);
        let all = aside.threads[0].had;
        let until = aside.waits(began).unwrap();
        assert_eq!(until, began + AT_MOST);
        assert_eq!(aside.waits(began + AT_MOST / 2), Some(until), "who comes later does not make it longer");
        assert_eq!(aside.waits(until), None);
        assert!(aside.through().is_none());
        assert_eq!(has(&aside).0, all, "one waits still");
        assert_eq!(aside.through(), Some((1, began)));
        assert_eq!(has(&aside).0, 1);
        assert_eq!(aside.waits(began + AGAIN - PATIENCE), None);
        assert!(aside.waits(began + AGAIN).is_some());
        assert_eq!(aside.through(), Some((2, began + AGAIN)));
        tell.send(()).unwrap();
        idles.join().unwrap();
    }
}
