//! The longest pieces of work of the last frames, for a long frame's line in the log (`docs/PC_RENDER.md`, "Long frames").
//!
//! When the main thread stands at the render thread, [`super::waits`] says where and for how long, and not what the render thread did meanwhile. So four
//! kinds of work are timed: the render thread's phases, what it does between two of them, each job of a frame's recording, and each stretch of a worker
//! of the two pools. Of each the long ones stay for a moment, with how much of the time the thread was on a processor and on which. A job that took 45 ms
//! and was on a processor for 44 of them worked, on a slow one perhaps; one that was on it for 5 stood at a lock, or others had the processors.
//!
//! What that costs: for a job of the recording (some 57 in a frame) four questions to Windows of a tenth of a microsecond; for a worker's stretch (some
//! 5,000) two looks at the processor's clock. `LEONIDA_NATIVE_WAIT_PLACES=0`, the switch of those waits, leaves all of it out.
//!
//! While the render thread's rounds are noted ([`super::round`], which knows whose picture each was) the first three are left to that, and only the workers' are
//! timed here.
use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Threading::{GetCurrentProcessorNumber, GetCurrentThread, GetCurrentThreadId};
use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

/// Shorter than this nothing is kept.
const LONG: Duration = Duration::from_millis(5);
/// So many of a kind are kept, for so long: a picture is shown a few frames after what it waited for.
const KEPT: usize = 16;
const KEPT_FOR: Duration = Duration::from_secs(2);

/// Whether anything is timed here.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::render::stays_on(super::waits::PLACES))
}

/// A thread at a moment.
#[derive(Clone, Copy)]
pub(super) struct At {
    when: Instant,
    /// The processor's ticks it was on one for, and those that went by.
    ran: u64,
    clock: u64,
    on: u32,
}

pub(super) fn clock() -> u64 {
    // SAFETY: every processor of this kind has it.
    unsafe { std::arch::x86_64::_rdtsc() }
}

impl At {
    pub(super) fn now() -> At {
        let mut ran = 0;
        // SAFETY: questions about the calling thread, with room for the answer.
        let on = unsafe {
            QueryThreadCycleTime(GetCurrentThread(), &mut ran);
            GetCurrentProcessorNumber()
        };
        At { when: Instant::now(), ran, clock: clock(), on }
    }

    /// What the thread did from `self` to `over`, if that is worth keeping.
    fn until(&self, over: &At, what: usize, from: Duration) -> Option<Piece> {
        let took = over.when.saturating_duration_since(self.when);
        let (ran, gone) = (over.ran.saturating_sub(self.ran), over.clock.saturating_sub(self.clock).max(1));
        (took >= LONG).then(|| Piece { over: over.when, took, ran: took.mul_f64((ran as f64 / gone as f64).min(1.0)), on: [self.on, over.on], what, from })
    }
}

/// One long piece of work.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Piece {
    over: Instant,
    took: Duration,
    /// Of that its thread was on a processor, and on which one when it began and when it was done.
    ran: Duration,
    on: [u32; 2],
    /// A kind of job, or a place in the engine's code; and how long after the frame's first job it began.
    what: usize,
    from: Duration,
}

/// What is timed.
#[derive(Clone, Copy)]
pub(super) enum Of {
    /// The render thread's phases, and from one run of them to the next.
    Phases,
    Between,
    /// A job of the frame's recording.
    Recording,
    /// What a worker did from one look for a job to the next.
    Worker,
}

type Kept = [Option<Piece>; KEPT];
static ALL: [Mutex<Kept>; 4] = [const { Mutex::new([None; KEPT]) }; 4];

/// Keeps one more: in the place of one that is long over, or else of the shortest, if that is shorter.
fn keep(kept: &mut Kept, one: Piece) {
    let worth = |p: &Option<Piece>| p.filter(|p| one.over.saturating_duration_since(p.over) < KEPT_FOR).map_or(Duration::ZERO, |p| p.took);
    if let Some(least) = kept.iter_mut().min_by_key(|p| worth(p)).filter(|p| worth(p) < one.took) {
        *least = Some(one);
    }
}

fn note(of: Of, one: Option<Piece>) {
    if let Some(one) = one {
        keep(&mut ALL[of as usize].lock().unwrap_or_else(PoisonError::into_inner), one);
    }
}

// ---- The render thread ---------------------------------------------------------------------------------------------------------------------

/// The render thread, by Windows' number (nought: not known yet).
static RENDER: AtomicU32 = AtomicU32::new(0);

/// Whether the calling thread is the render thread.
pub(super) fn is_render() -> bool {
    // SAFETY: no requirement.
    RENDER.load(Relaxed) == unsafe { GetCurrentThreadId() }
}

/// The render thread's phases of one frame, done by `engines`.
pub(super) fn phases<T>(engines: impl FnOnce() -> T) -> T {
    /// Longer than this between two and the game was not in play.
    const APART: Duration = Duration::from_millis(500);
    static ENDED: Mutex<Option<At>> = Mutex::new(None);
    if !on() {
        return engines();
    }
    // SAFETY: no requirement.
    RENDER.store(unsafe { GetCurrentThreadId() }, Relaxed);
    if super::round::on() {
        return engines();
    }
    let began = At::now();
    let ended = ENDED.lock().unwrap_or_else(PoisonError::into_inner).take();
    note(Of::Between, ended.and_then(|ended| ended.until(&began, 0, Duration::ZERO)).filter(|p| p.took < APART));
    let answer = engines();
    let over = At::now();
    note(Of::Phases, began.until(&over, 0, Duration::ZERO));
    *ENDED.lock().unwrap_or_else(PoisonError::into_inner) = Some(over);
    answer
}

// ---- The recording's jobs ------------------------------------------------------------------------------------------------------------------

/// A job of this kind is recorded by `engines`, so long after the frame's first one was queued.
pub(super) fn records<T>(kind: usize, from: Duration, engines: impl FnOnce() -> T) -> T {
    if !on() || super::round::on() {
        return engines();
    }
    let began = At::now();
    let answer = engines();
    note(Of::Recording, began.until(&At::now(), kind, from));
    answer
}

// ---- The workers ---------------------------------------------------------------------------------------------------------------------------

thread_local! {
    /// When this worker was last asked what it did: since then it was asleep for nothing. (None: it is no worker, or has not slept yet.)
    static AWAKE: Cell<Option<At>> = const { Cell::new(None) };
    /// When it took a job (nought: it has none), and what that one runs first.
    static TOOK: Cell<(u64, usize)> = const { Cell::new((0, 0)) };
}

/// The calling worker was asleep until now.
pub(super) fn wakes() {
    if on() {
        AWAKE.set(Some(At::now()));
    }
}

/// It has a job, which begins with the function at `entry`.
#[inline]
pub(super) fn takes(entry: usize) {
    if on() {
        TOOK.set((clock(), entry));
    }
}

/// It is done with that one, and with those that followed it, and looks for another. `millisecond`: so many ticks of the processor's clock.
#[inline]
pub(super) fn looks(millisecond: u64) {
    let (began, entry) = TOOK.replace((0, 0));
    if began != 0 && clock().saturating_sub(began) >= LONG.as_millis() as u64 * millisecond {
        stretch(began, entry);
    }
}

/// A long stretch is over. How long it was not on a processor is known since it last woke: a worker sleeps often, and has the processor while it looks.
#[cold]
fn stretch(began: u64, entry: usize) {
    let Some(awake) = AWAKE.get() else { return };
    let over = At::now();
    note(Of::Worker, worked(&awake, &over, began, entry));
    AWAKE.set(Some(over));
}

fn worked(awake: &At, over: &At, began: u64, entry: usize) -> Option<Piece> {
    let all = awake.until(over, entry, Duration::ZERO)?;
    let gone = over.clock.saturating_sub(awake.clock).max(1);
    let took = all.took.mul_f64((over.clock.saturating_sub(began) as f64 / gone as f64).min(1.0));
    let off = all.took.saturating_sub(all.ran);
    Some(Piece { took, ran: took.saturating_sub(off), ..all })
}

// ---- The line ------------------------------------------------------------------------------------------------------------------------------

/// For a long frame's line: of each kind the longest that ended no longer ago than `within`. None: there was none.
pub(crate) fn line(within: Duration) -> Option<String> {
    let from = Instant::now().checked_sub(within);
    let most = ALL.each_ref().map(|kept| longest(&*kept.lock().unwrap_or_else(PoisonError::into_inner), from));
    said(&most, super::order::name)
}

fn longest(kept: &Kept, from: Option<Instant>) -> Option<Piece> {
    kept.iter().flatten().filter(|p| from.is_none_or(|from| p.over >= from)).max_by_key(|p| p.took).copied()
}

fn said([phases, between, recording, worker]: &[Option<Piece>; 4], name: impl Fn(usize) -> String) -> Option<String> {
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    let on = |p: &Piece| format!("{:.1} of them on a processor ({}, then {})", ms(p.ran), p.on[0], p.on[1]);
    let render = [(phases, "for its phases"), (between, "from one frame's to the next")]
        .into_iter()
        .filter_map(|(p, what)| p.as_ref().map(|p| format!("{:.1} ms {what}, {}", ms(p.took), on(p))))
        .collect::<Vec<_>>();
    let parts = [
        (!render.is_empty()).then(|| format!("the render thread took {}", render.join(", and "))),
        recording.as_ref().map(|p| format!("the longest recording job was {}: {:.1} ms from {:.1} on, {}", name(p.what), ms(p.took), ms(p.from), on(p))),
        worker.as_ref().map(|p| format!("a worker's longest stretch began with the job at +{:#x}: {:.1} ms, {}", p.what, ms(p.took), on(p))),
    ];
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// For as long as a test is the render thread: who that is, is one word for the whole program, so no other may be it meanwhile.
    pub(in crate::engine) fn as_render() -> std::sync::MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        ONE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn piece(over: Instant, took: u32, ran: u32, what: usize) -> Piece {
        Piece { over, took: took * MS, ran: ran * MS, on: [3, 14], what, from: 2 * MS }
    }

    #[test]
    fn the_line_has_the_longest_of_each_kind() {
        let now = Instant::now();
        let name = |kind: usize| format!("job {kind}");
        assert_eq!(said(&[None; 4], name), None);
        let all = [Some(piece(now, 61, 5, 0)), Some(piece(now, 20, 4, 0)), Some(piece(now, 45, 44, 78)), Some(piece(now, 49, 9, 0x1234))];
        assert_eq!(
            said(&all, name).unwrap(),
            "the render thread took 61.0 ms for its phases, 5.0 of them on a processor (3, then 14), and 20.0 ms from one frame's to the next, 4.0 of them on a \
             processor (3, then 14); the longest recording job was job 78: 45.0 ms from 2.0 on, 44.0 of them on a processor (3, then 14); a worker's longest stretch \
             began with the job at +0x1234: 49.0 ms, 9.0 of them on a processor (3, then 14)"
        );
        let [_, between, recording, _] = all;
        assert!(said(&[None, between, None, None], name).unwrap().starts_with("the render thread took 20.0 ms from one frame's"));
        assert!(said(&[None, None, recording, None], name).unwrap().starts_with("the longest recording job"));
    }

    #[test]
    fn the_longest_stay_for_a_moment() {
        let start = Instant::now();
        let mut kept = [None; KEPT];
        (0..KEPT as u32).for_each(|i| keep(&mut kept, piece(start + i * MS, 10 + i, 1, 0)));
        keep(&mut kept, piece(start + 20 * MS, 6, 1, 0));
        let least = |kept: &Kept| kept.iter().flatten().map(|p| p.took).min().unwrap();
        assert_eq!(least(&kept), 10 * MS, "a shorter one has no place");
        keep(&mut kept, piece(start + 21 * MS, 40, 1, 7));
        assert_eq!((least(&kept), longest(&kept, None).unwrap().what), (11 * MS, 7));
        assert_eq!(longest(&kept, Some(start + 30 * MS)), None);
        keep(&mut kept, piece(start + 2 * KEPT_FOR, 6, 1, 9));
        assert_eq!(longest(&kept, Some(start + KEPT_FOR)).unwrap().what, 9, "those that are long over go first");
    }

    /// (By the clock: longer than asked for on a busy PC, never shorter.)
    #[test]
    fn a_thread_that_works_and_one_that_stands_are_told_apart() {
        let did = |what: &dyn Fn()| {
            let began = At::now();
            what();
            began.until(&At::now(), 0, Duration::ZERO)
        };
        let stood = did(&|| std::thread::sleep(30 * MS)).expect("a long one");
        assert!(stood.took >= 30 * MS && stood.ran < 10 * MS, "{stood:?}");
        // (Others may have the processors: then once more.)
        let works = || {
            let until = Instant::now() + 30 * MS;
            while Instant::now() < until {
                std::hint::spin_loop();
            }
        };
        assert!((0..50).any(|_| did(&works).is_some_and(|p| p.ran >= p.took.mul_f64(0.8))));
        assert!((0..50).any(|_| did(&|| ()).is_none()), "a short one is not kept");
    }

    /// Else a long frame's line had the same job twice, and the second time perhaps another picture's.
    #[test]
    fn what_a_round_says_is_not_said_here_as_well() {
        let kept = |of: Of, what: usize| ALL[of as usize].lock().unwrap().iter().flatten().filter(|p| p.what == what).count();
        let long = || std::thread::sleep(2 * LONG);
        let _render = as_render();
        super::super::round::tests::off_here();
        records(0xB1, Duration::ZERO, long);
        let phases_before = kept(Of::Phases, 0);
        super::super::round::tests::begins_here(0, 1, 0, 0);
        records(0xB2, Duration::ZERO, long);
        phases(long);
        super::super::round::tests::ends_here();
        assert!(on() && kept(Of::Recording, 0xB1) == 1 && kept(Of::Recording, 0xB2) == 0 && kept(Of::Phases, 0) <= phases_before);
        assert!(is_render(), "who the render thread is has to be known all the same");
    }

    /// A worker slept, had short jobs for a while and then a long one, in which it was off the processor for 30 ms.
    #[test]
    fn a_workers_stretch_has_the_time_it_stood() {
        let start = Instant::now();
        let at = |ms: u32, ran: u64, on| At { when: start + ms * MS, ran, clock: u64::from(ms) * 1000, on };
        let long = worked(&at(0, 500, 3), &at(100, 70_500, 14), 60_000, 0x99).unwrap();
        assert_eq!((long.took, long.ran, long.on, long.what), (40 * MS, 10 * MS, [3, 14], 0x99));
        // (It stood before the stretch, then: nobody knows, and nothing is less than nought.)
        let long = worked(&at(0, 0, 3), &at(100, 20_000, 3), 60_000, 0x99).unwrap();
        assert_eq!((long.took, long.ran), (40 * MS, Duration::ZERO));
    }

    #[test]
    fn a_worker_is_timed_from_one_look_to_the_next() {
        let millisecond = {
            let (at, from) = (Instant::now(), clock());
            std::thread::sleep(5 * MS);
            (clock() - from) / at.elapsed().as_millis().max(1) as u64
        };
        let mine = |entry: usize| ALL[Of::Worker as usize].lock().unwrap().iter().flatten().any(|p| p.what == entry);
        looks(millisecond);
        wakes();
        takes(0xA1);
        looks(millisecond);
        takes(0xA2);
        std::thread::sleep(2 * LONG);
        looks(millisecond);
        std::thread::sleep(2 * LONG);
        looks(millisecond);
        assert!(!mine(0xA1) && mine(0xA2) && !mine(0), "only the long one, and not what it slept behind it");
        let (began, times) = (Instant::now(), 1_000_000u32);
        (0..times).for_each(|_| {
            takes(0xA3);
            looks(millisecond);
        });
        println!("a worker's stretch with its time: {:.1} ns", began.elapsed().as_nanos() as f64 / f64::from(times));
        let began = Instant::now();
        (0..times / 10).for_each(|_| records(5, Duration::ZERO, || ()));
        println!("a recording job with its time: {:.1} ns", began.elapsed().as_nanos() as f64 / f64::from(times / 10));
    }
}
