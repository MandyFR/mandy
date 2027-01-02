//! What the engine's own thread does with its time: it reads the pads, moves the world and builds the frame, one tick after the other.
//!
//! A frame that takes long while neither the card nor the lists are behind it takes long here. Then two things are to be told apart: the thread works
//! all the time, or it waits for somebody. The processor counts how long the thread was running; the rest of the time it was not. On a processor with
//! cores of two kinds a thread that Windows leaves on the slow ones works, and still takes twice as long, so that is counted too.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::SystemInformation::{GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessorNumberEx, GetCurrentThread, GetCurrentThreadId};
use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

/// Longer than this between two ticks and the game was not in play (a load, a film, the engine's menu).
const APART_US: u64 = 500_000;

/// A thread at a moment.
#[derive(Clone, Copy)]
struct At {
    when: Instant,
    /// By the processor's own count, which goes at the speed of `clock` whatever core it is.
    ran: u64,
    clock: u64,
    thread: u32,
}

impl At {
    fn now() -> At {
        let mut ran = 0;
        // SAFETY: this thread's own count, and a counter every x64 processor has.
        unsafe {
            QueryThreadCycleTime(GetCurrentThread(), &mut ran);
            At { when: Instant::now(), ran, clock: std::arch::x86_64::_rdtsc(), thread: GetCurrentThreadId() }
        }
    }

    /// Microseconds since `earlier`, and those of them it ran.
    fn since(&self, earlier: &At) -> (u64, u64) {
        let all = self.when.saturating_duration_since(earlier.when).as_micros() as u64;
        let (ran, clock) = (self.ran.saturating_sub(earlier.ran), self.clock.saturating_sub(earlier.clock).max(1));
        (all, (all as f64 * (ran as f64 / clock as f64).min(1.0)) as u64)
    }
}

/// Since the last line: how many, their microseconds, those of them the thread ran, the longest.
#[derive(Default)]
struct Sum([AtomicU64; 4]);

impl Sum {
    const fn new() -> Sum {
        Sum([const { AtomicU64::new(0) }; 4])
    }

    fn add(&self, (all, ran): (u64, u64)) {
        for (count, more) in self.0.iter().zip([1, all, ran]) {
            count.fetch_add(more, Relaxed);
        }
        self.0[3].fetch_max(all, Relaxed);
    }

    /// How many, and in milliseconds: each, at work, not at work, the longest.
    fn take(&self) -> (u64, [f64; 4]) {
        let [n, all, ran, longest] = self.0.each_ref().map(|c| c.swap(0, Relaxed));
        let each = |us: u64| us as f64 / 1000.0 / n.max(1) as f64;
        (n, [each(all), each(ran), each(all.saturating_sub(ran)), longest as f64 / 1000.0])
    }
}

static TICKS: Sum = Sum::new();
static BETWEEN: Sum = Sum::new();
/// Ticks that began on one of the processor's slow cores.
static SLOW: AtomicU64 = AtomicU64::new(0);
static ENDED: Mutex<Option<At>> = Mutex::new(None);
/// The last ones: when they ended, their microseconds, those of them the thread ran.
static LAST: Mutex<[Option<(Instant, u64, u64)>; 8]> = Mutex::new([None; 8]);

/// The slow cores of a processor that has two kinds, by their numbers in Windows' first group; none if all are of one kind.
pub(super) fn slow_cores() -> u64 {
    static CORES: OnceLock<u64> = OnceLock::new();
    *CORES.get_or_init(|| slow(&cores()))
}

/// Whether the processor has room for one thread more that the frame waits for: 12 logical processors, and six cores of its fastest kind (the usual
/// engine's rule for the same thing, `list/notes/rule.rs`).
pub(crate) fn has_room() -> bool {
    let sets = sets();
    // (A player may hold the game to some of the processors.)
    leonida_core::processors().is_some_and(|n| n.get() >= LOGICAL) && (sets.is_empty() || room(&sets))
}

/// Whether it has room for the one that makes the driver's part of the lighting ([`super::noted`]), which a frame gains more from: also eight cores of the
/// fastest kind with a thread each.
pub(super) fn has_room_to_note() -> bool {
    has_room() || leonida_core::processors().is_some_and(|n| n.get() >= CORES_ALONE) && cores_alone(&sets())
}

const LOGICAL: usize = 12;
const FAST_CORES: usize = 6;
const CORES_ALONE: usize = 8;

fn fast_cores(sets: &[(u8, u8, u8)]) -> usize {
    let fastest = sets.iter().map(|c| c.1).max().unwrap_or(0);
    sets.iter().filter(|c| c.1 == fastest).map(|c| c.2).collect::<std::collections::BTreeSet<u8>>().len()
}

fn cores_alone(sets: &[(u8, u8, u8)]) -> bool {
    fast_cores(sets) >= CORES_ALONE
}

fn room(sets: &[(u8, u8, u8)]) -> bool {
    sets.len() >= LOGICAL && fast_cores(sets) >= FAST_CORES
}

/// Number and class of each (the higher the faster).
fn cores() -> Vec<(u8, u8)> {
    sets().into_iter().map(|(number, class, _)| (number, class)).collect()
}

/// Number, class and core of each logical processor.
fn sets() -> Vec<(u8, u8, u8)> {
    let mut bytes = 0;
    // SAFETY: a question for the size, then one with room for as much; the entries say how long they are.
    unsafe {
        GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut bytes, GetCurrentProcess(), 0);
        let mut room = vec![0u64; (bytes as usize).div_ceil(8)];
        if bytes == 0 || GetSystemCpuSetInformation(room.as_mut_ptr().cast(), bytes, &mut bytes, GetCurrentProcess(), 0) == 0 {
            return Vec::new();
        }
        let (mut at, mut all) = (0, Vec::new());
        while at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= bytes as usize {
            let one = room.as_ptr().cast::<u8>().add(at).cast::<SYSTEM_CPU_SET_INFORMATION>().read_unaligned();
            let set = one.Anonymous.CpuSet;
            if one.Type == 0 && set.Group == 0 {
                all.push((set.LogicalProcessorIndex, set.EfficiencyClass, set.CoreIndex));
            }
            at += (one.Size as usize).max(1);
        }
        all
    }
}

fn slow(cores: &[(u8, u8)]) -> u64 {
    let fastest = cores.iter().map(|c| c.1).max().unwrap_or(0);
    cores.iter().filter(|c| c.1 < fastest && c.0 < 64).fold(0, |all, c| all | 1 << c.0)
}

/// `tick`, with the time of its thread counted.
pub(super) fn timed<T>(tick: impl FnOnce() -> T) -> T {
    let begins = At::now();
    if let Some(ended) = ENDED.lock().unwrap_or_else(PoisonError::into_inner).take().filter(|e| e.thread == begins.thread) {
        let apart = begins.since(&ended);
        if apart.0 < APART_US {
            BETWEEN.add(apart);
        }
    }
    let mut on = Default::default();
    // SAFETY: a plain question about this thread.
    unsafe { GetCurrentProcessorNumberEx(&mut on) };
    if on.Group == 0 && slow_cores() >> on.Number & 1 != 0 {
        SLOW.fetch_add(1, Relaxed);
    }
    let done = tick();
    let ends = At::now();
    let (all, ran) = ends.since(&begins);
    TICKS.add((all, ran));
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    last.rotate_right(1);
    last[0] = Some((ends.when, all, ran));
    drop(last);
    *ENDED.lock().unwrap_or_else(PoisonError::into_inner) = Some(ends);
    done
}

/// One of the last ticks, for a long frame's line.
pub(super) struct Tick {
    pub(super) began: Instant,
    pub(super) ended: Instant,
    pub(super) line: String,
}

/// The longest of the last ticks that ended no longer ago than this.
pub(super) fn longest(within: Duration) -> Option<Tick> {
    let last = *LAST.lock().unwrap_or_else(PoisonError::into_inner);
    let (ended, all, ran) = last.into_iter().flatten().filter(|(ended, ..)| ended.elapsed() <= within).max_by_key(|t| t.1)?;
    let line = format!("the engine's thread took {:.1} ms for a tick, {:.1} of them at work", all as f64 / 1000.0, ran as f64 / 1000.0);
    Some(Tick { began: ended.checked_sub(Duration::from_micros(all)).unwrap_or(ended), ended, line })
}

/// What was counted since the last line; none if there was no tick.
pub(super) fn line() -> Option<String> {
    let ((n, [each, works, waits, longest]), (_, [apart, busy, idle, _])) = (TICKS.take(), BETWEEN.take());
    let slow = SLOW.swap(0, Relaxed);
    (n > 0).then(|| {
        let slow = if slow_cores() == 0 { String::new() } else { format!("; {:.0} % of them began on a slow core", 100.0 * slow as f64 / n as f64) };
        format!(
            "the engine's thread: {n} ticks of {each:.1} ms, {works:.1} of them at work and {waits:.1} not, the longest {longest:.1} ms; between two {apart:.1} ms, {busy:.1} at work and {idle:.1} not{slow}"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_works_and_one_that_waits_are_told_apart() {
        let took = |what: &dyn Fn()| {
            let before = At::now();
            what();
            At::now().since(&before)
        };
        let (all, ran) = took(&|| std::thread::sleep(Duration::from_millis(60)));
        assert!(all >= 55_000 && ran < all / 4, "asleep: {ran} of {all}");
        // (Another program may have the processor for a while: the best of a few.)
        let share = (0..20)
            .map(|_| {
                let (all, ran) = took(&|| {
                    let began = Instant::now();
                    while began.elapsed() < Duration::from_millis(10) {
                        std::hint::spin_loop();
                    }
                });
                ran as f64 / all as f64
            })
            .fold(0.0, f64::max);
        assert!(share > 0.7, "at work: {share}");
    }

    #[test]
    fn ticks_are_added_up_until_the_line_and_begin_anew() {
        let sum = Sum::new();
        sum.add((20_000, 5_000));
        sum.add((40_000, 25_000));
        assert_eq!(sum.take(), (2, [30.0, 15.0, 15.0, 40.0]));
        assert_eq!(sum.take(), (0, [0.0; 4]));
    }

    #[test]
    fn there_is_room_from_twelve_processors_and_six_fast_cores_on() {
        let made = |fast: u8, slow: u8| -> Vec<(u8, u8, u8)> {
            (0..fast).map(|n| (n, 1, n / 2 * 2)).chain((0..slow).map(|n| (fast + n, 0, fast + n))).collect()
        };
        assert!(room(&made(12, 0)) && room(&made(12, 10)) && room(&made(16, 0)));
        assert!(!room(&made(8, 0)) && !room(&made(8, 8)) && !room(&made(10, 4)) && !room(&[]));
    }

    #[test]
    fn eight_fast_cores_of_a_thread_each_have_room_for_the_lightings_notes() {
        let alone = |fast: u8, slow: u8| -> Vec<(u8, u8, u8)> { (0..fast).map(|n| (n, 1, n)).chain((0..slow).map(|n| (fast + n, 0, fast + n))).collect() };
        assert!(cores_alone(&alone(8, 0)) && cores_alone(&alone(8, 4)) && !room(&alone(8, 0)));
        // Six of them, four with two threads each, and eight of which only some are fast.
        let four: Vec<_> = (0..8).map(|n| (n, 1, n / 2 * 2)).collect();
        assert!(!cores_alone(&alone(6, 0)) && !cores_alone(&alone(6, 2)) && !cores_alone(&four) && !cores_alone(&[]));
    }

    #[test]
    fn only_a_processor_with_two_kinds_of_cores_has_slow_ones() {
        assert_eq!(slow(&[(0, 0), (1, 0), (2, 0)]), 0);
        assert_eq!(slow(&[(0, 1), (1, 1), (2, 0), (3, 0), (70, 0)]), 0b1100);
        assert_eq!(slow(&[]), 0);
        let all = cores();
        assert!(!all.is_empty() && all.len() <= 64 && slow_cores().count_ones() < all.len() as u32, "{all:?}");
    }

    /// (Ticks of other tests may be among the last eight: none of them takes so long.)
    #[test]
    fn the_longest_of_the_last_ticks_is_told_of() {
        timed(|| std::thread::sleep(Duration::from_millis(130)));
        timed(|| ());
        let Tick { began, ended, line } = longest(Duration::from_secs(5)).unwrap();
        assert!(ended - began >= Duration::from_millis(125));
        let ms: f64 = line.split_once("took ").and_then(|l| l.1.split_once(' ')).unwrap().0.parse().unwrap();
        assert!(ms >= 125.0 && line.ends_with(" of them at work"), "{line}");
        std::thread::sleep(Duration::from_millis(20));
        assert_ne!(longest(Duration::from_millis(5)).map(|tick| tick.line), Some(line), "too long ago");
    }

    #[test]
    fn a_tick_gives_back_what_it_made_and_the_line_names_it() {
        assert_eq!(timed(|| 7), 7);
        assert_eq!(timed(|| 8), 8);
        let line = line().unwrap();
        assert!(line.starts_with("the engine's thread: ") && line.contains(" ticks of "), "{line}");
    }
}
