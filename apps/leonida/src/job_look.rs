//! `LEONIDA_JOB_LOOK=<microseconds>[x<workers>]` (off): the title's job workers look a moment longer for the next job
//! before they go to sleep.
//!
//! The title cuts a frame's work into thousands of jobs of some 20 microseconds, which the thirteen workers of its two
//! pools take. A worker that finds none sleeps at once, on an event of its own, and whoever queues a job wakes one.
//! On a PC sleeping and waking cost about as much as such a job, and half of it is paid by the thread that has the job,
//! often the one the frame waits for: here the title's main thread waits for jobs 8 times a frame, 19 ms in all (RTX 4070
//! Laptop, Core Ultra 7 155H, 949 half minutes of play, `join_wake`'s line).
//!
//! With this a worker looks on for so long, in its own pool and in the one that is linked to it, and counts as awake
//! meanwhile, so nobody wakes another for what it will find. What follows is the title's own again: it says that it
//! sleeps, looks once more, and sleeps. No job is taken in another order than the title's own function gives.
//!
//! A look takes a processor from somebody. The title's own frame needs six to eight recording threads, the render, the
//! main and the submitting thread: with fewer than [`LEAST_PROCESSORS`] logical processors this stays off whatever is
//! asked, and above that no more workers look at a time than there are processors past those twelve ([`at_once`]).
//!
//! Several values with commas between them take turns of ten seconds, `0` among them for the title's own way: one run
//! tells them apart, a line a turn. Only in the build whose code is compared here.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md). Written here: the bound by the processors, the counts and the
//! line.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use leonida_core::title_code::{Expected, call_bytes};

use crate::join_wake::{BUILD, EVENT_WAIT, EVENT_WAIT_CODE, LEVEL_STRIDE, POOL_LINK, TAKE_JOB, TAKE_JOB_CODE};

/// Where a worker asks its pool for a job, and where it sleeps on its event: calls of [`TAKE_JOB`] and [`EVENT_WAIT`].
const ASKS: usize = 0x0221_C25C;
const SLEEPS: usize = 0x0221_C3BD;

/// In a pool: its levels, the number of its workers, of its last level, and whether it runs (0 as the title ends).
const LEVELS: usize = 0x08;
const WORKERS: usize = 0x14;
const TOP: usize = 0x18;
const RUNS: usize = 0x20;

/// What a frame's own threads need: fewer logical processors, and no worker looks on.
const LEAST_PROCESSORS: usize = 12;
const MOST_MICROS: u32 = 200;
const TURN: Duration = Duration::from_secs(10);

/// How long a worker looks on, and how many may at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Look {
    micros: u32,
    at_once: u32,
}

/// How many workers may look on at a time with so many logical processors; none with too few.
fn at_once(processors: usize) -> Option<u32> {
    (processors >= LEAST_PROCESSORS).then(|| (processors - LEAST_PROCESSORS).clamp(2, 13) as u32)
}

/// The values of `LEONIDA_JOB_LOOK`; `None`: it says nothing of the kind.
fn parse(value: &str, at_once: u32) -> Option<Vec<Look>> {
    let one = |text: &str| {
        let (micros, most) = text.split_once('x').map_or((text, None), |(m, n)| (m, Some(n)));
        let micros = micros.trim().parse().ok().filter(|&m| m <= MOST_MICROS)?;
        Some(Look { micros, at_once: most.map_or(Some(at_once), |n| n.trim().parse().ok().filter(|&n| n >= 1))? })
    };
    value.split(',').map(one).collect()
}

// ---- the title's side ----

struct State {
    looks: Vec<Look>,
    take: usize,
    sleep: usize,
    /// Whose turn it is.
    turn: AtomicUsize,
}

static STATE: OnceLock<State> = OnceLock::new();
/// How many workers look on now.
static LOOKING: AtomicU32 = AtomicU32::new(0);

/// Jobs found by looking on, looks that found none, the time of both (ns), and times asleep.
#[repr(align(128))]
struct Counts([AtomicU64; 4]);
/// One for each thread that comes, by turns: a count they shared would cost more than what it counts.
static COUNTS: [Counts; 16] = [const { Counts([const { AtomicU64::new(0) }; 4]) }; 16];

thread_local! {
    static MINE: Cell<usize> = const { Cell::new(usize::MAX) };
}

fn mine() -> &'static Counts {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    if MINE.get() == usize::MAX {
        MINE.set(NEXT.fetch_add(1, Relaxed) % COUNTS.len());
    }
    &COUNTS[MINE.get()]
}

/// A pool of the title's.
#[derive(Clone, Copy)]
struct Pool(usize);

impl Pool {
    /// # Safety
    /// A pool of the title's, which stays; `at` a word its threads write whole.
    unsafe fn word(self, at: usize) -> u32 {
        // SAFETY: by contract.
        unsafe { (*((self.0 + at) as *const AtomicU32)).load(Relaxed) }
    }

    /// Whether a job may be queued. Only a look: the title's own function takes it, and somebody may be quicker.
    ///
    /// # Safety
    /// As [`Self::word`].
    unsafe fn has_some(self) -> bool {
        // SAFETY: by contract; each level begins with its counts of jobs put in and taken out.
        unsafe {
            let levels = (*((self.0 + LEVELS) as *const AtomicUsize)).load(Relaxed);
            let top = self.word(TOP);
            levels != 0
                && top < 16
                && (0..=top as usize).any(|l| {
                    let count = |at: usize| (*((levels + l * LEVEL_STRIDE + at) as *const AtomicU32)).load(Relaxed);
                    count(0) != count(4)
                })
        }
    }
}

type Take = unsafe extern "system" fn(usize) -> usize;

/// In place of the title's call by which a worker asks its pool for a job.
unsafe extern "system" fn next(pool: usize) -> usize {
    let Some(state) = STATE.get() else { return 0 };
    // SAFETY: the function the call was to, with its argument.
    let take: Take = unsafe { std::mem::transmute(state.take) };
    // SAFETY: as above.
    let job = unsafe { take(pool) };
    // SAFETY: the pool the title asks with. (One with a single worker has work now and then: that one sleeps.)
    if job != 0 || unsafe { Pool(pool).word(WORKERS) } <= 1 {
        return job;
    }
    let look = state.looks[state.turn.load(Relaxed) % state.looks.len()];
    // SAFETY: as above.
    unsafe { look_on(look, pool, |pool| take(pool), &mine().0) }
}

/// There was nothing in `pool`: looks there and in the pool linked to it until `take` gets a job or the time is over (0).
///
/// # Safety
/// `pool` is a pool of the title's.
unsafe fn look_on(look: Look, pool: usize, take: impl Fn(usize) -> usize, counts: &[AtomicU64; 4]) -> usize {
    /// Between two looks: under a microsecond, which the processor's other thread has for itself.
    const PAUSES: u32 = 8;
    if look.micros == 0 {
        return 0;
    }
    let mut found = 0;
    if LOOKING.fetch_add(1, Relaxed) < look.at_once {
        // SAFETY: by contract; the link is another pool of the title's, or 0.
        let linked = unsafe { (*((pool + POOL_LINK) as *const AtomicUsize)).load(Relaxed) };
        let (began, most) = (Instant::now(), Duration::from_micros(look.micros.into()));
        loop {
            for from in [pool, linked].into_iter().filter(|&p| p != 0) {
                // SAFETY: as above.
                if found == 0 && unsafe { Pool(from).has_some() } {
                    found = take(from);
                }
            }
            // SAFETY: as above.
            if found != 0 || began.elapsed() >= most || unsafe { Pool(pool).word(RUNS) } == 0 {
                break;
            }
            (0..PAUSES).for_each(|_| std::hint::spin_loop());
        }
        counts[usize::from(found == 0)].fetch_add(1, Relaxed);
        counts[2].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
    }
    LOOKING.fetch_sub(1, Relaxed);
    found
}

/// In place of the title's call by which a worker sleeps: the same, counted.
unsafe extern "system" fn sleep(event: usize) -> u32 {
    let Some(state) = STATE.get() else { return 0 };
    mine().0[3].fetch_add(1, Relaxed);
    // SAFETY: the function the call was to, with its argument.
    unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(usize) -> u32>(state.sleep)(event) }
}

/// A turn's line, of what was counted over `frames` frames in `s` seconds.
fn line(look: Look, counts: [u64; 4], frames: u64, s: f64) -> String {
    let each = |n: u64| n as f64 / frames.max(1) as f64;
    format!(
        "job look (LEONIDA_JOB_LOOK), {} us by {} workers at most: {frames} frames of {:.2} ms; per frame {:.0} jobs found by looking on, \
         {:.0} looks for nothing, {:.2} ms of looking over all workers, {:.0} times asleep",
        look.micros,
        look.at_once,
        s * 1000.0 / frames.max(1) as f64,
        each(counts[0]),
        each(counts[1]),
        each(counts[2]) / 1e6,
        each(counts[3]),
    )
}

/// Says each turn's line and hands the turn on.
fn report() {
    let state = STATE.get().expect("set before the thread starts");
    loop {
        COUNTS.iter().flat_map(|c| &c.0).for_each(|n| n.store(0, Relaxed));
        let (began, frame) = (Instant::now(), leonida_gpu::frame::current());
        std::thread::sleep(TURN);
        let turn = state.turn.load(Relaxed) % state.looks.len();
        let counts = std::array::from_fn(|i| COUNTS.iter().map(|c| c.0[i].load(Relaxed)).sum());
        let frames = leonida_gpu::frame::current().saturating_sub(frame);
        if frames > 0 {
            tracing::info!("{}", line(state.looks[turn], counts, frames, began.elapsed().as_secs_f64()));
        }
        state.turn.store((turn + 1) % state.looks.len(), Relaxed);
    }
}

/// `LEONIDA_JOB_LOOK`, in the build `hash` mapped at `base`, before the title runs.
pub fn install(hash: &str, base: usize) {
    let Some(value) = std::env::var("LEONIDA_JOB_LOOK").ok().filter(|v| !matches!(v.trim(), "" | "0" | "off")) else { return };
    let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
    let Some(most) = at_once(processors) else {
        tracing::info!("LEONIDA_JOB_LOOK: off with {processors} logical processors (it needs {LEAST_PROCESSORS}): the title's frame has none to spare");
        return;
    };
    let Some(looks) = parse(&value, most) else {
        tracing::warn!("LEONIDA_JOB_LOOK={value}: not microseconds[xworkers], 0 to {MOST_MICROS}, with commas between several; off");
        return;
    };
    if hash != BUILD {
        tracing::warn!("LEONIDA_JOB_LOOK: another build of the title; off");
        return;
    }
    let calls = [(ASKS, TAKE_JOB, next as *const () as usize), (SLEEPS, EVENT_WAIT, sleep as *const () as usize)];
    // SAFETY: code of the image of that build, mapped.
    let known = unsafe { TAKE_JOB_CODE.read(base + TAKE_JOB).is_some() && EVENT_WAIT_CODE.read(base + EVENT_WAIT).is_some() }
        && calls.iter().all(|&(at, to, _)| unsafe { call_bytes(at, to).read(base + at) }.is_some());
    if !known {
        tracing::warn!("LEONIDA_JOB_LOOK: the title's code is another; off");
        return;
    }
    tracing::info!(?looks, processors, "job look: the title's workers look on before they sleep (LEONIDA_JOB_LOOK)");
    let state = State { looks, take: base + TAKE_JOB, sleep: base + EVENT_WAIT, turn: AtomicUsize::new(0) };
    if STATE.set(state).is_err() {
        return;
    }
    for (at, to, ours) in calls {
        // SAFETY: the calls compared above, before the title runs; ours take and give what the title's functions do.
        if let Err(e) = unsafe { leonida_loader::call_site(base + at, &call_bytes(at, to), ours) } {
            tracing::warn!("LEONIDA_JOB_LOOK: the call at {at:#x} not placed ({e:#})");
        }
    }
    if let Err(e) = std::thread::Builder::new().name("leonida-job-look".into()).spawn(report) {
        tracing::warn!("LEONIDA_JOB_LOOK: no thread for its line ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// [`LOOKING`] is one for the process.
    static ONE: Mutex<()> = Mutex::new(());

    #[test]
    fn too_few_processors_and_nobody_looks() {
        assert_eq!([1, 4, 8, 11].map(at_once), [None; 4]);
        assert_eq!([12, 14, 16, 22, 24, 32].map(at_once), [2, 2, 4, 10, 12, 13].map(Some));
    }

    #[test]
    fn the_switch_reads_a_time_a_number_and_turns() {
        let look = |micros, at_once| Look { micros, at_once };
        assert_eq!(parse("30", 10), Some(vec![look(30, 10)]));
        assert_eq!(parse(" 30 x 4 ,0", 10), Some(vec![look(30, 4), look(0, 10)]));
        for wrong in ["on", "30x", "30x0", "201", "-1", "30,,0", "x4"] {
            assert_eq!(parse(wrong, 10), None, "{wrong}");
        }
    }

    /// A pool laid out as the title's: one level, with so many jobs put in and taken out.
    struct Fake {
        pool: Box<[AtomicU64; 8]>,
        level: Box<[AtomicU32; LEVEL_STRIDE / 4]>,
    }

    impl Fake {
        fn new(linked: Option<&Fake>) -> Fake {
            let level: Box<[AtomicU32; LEVEL_STRIDE / 4]> =
                (0..LEVEL_STRIDE / 4).map(|_| AtomicU32::new(0)).collect::<Vec<_>>().try_into().unwrap();
            let pool = Box::new([const { AtomicU64::new(0) }; 8]);
            pool[LEVELS / 8].store(level.as_ptr() as u64, Relaxed);
            pool[WORKERS / 8].store(6 << 32, Relaxed);
            pool[RUNS / 8].store(1, Relaxed);
            pool[POOL_LINK / 8].store(linked.map_or(0, |p| p.at() as u64), Relaxed);
            Fake { pool, level }
        }

        fn at(&self) -> usize {
            self.pool.as_ptr() as usize
        }

        /// The title's take: a job's number, from 1 on, or 0.
        fn take(&self) -> usize {
            let taken = self.level[1].load(Relaxed);
            if taken == self.level[0].load(Relaxed) {
                return 0;
            }
            self.level[1].store(taken + 1, Relaxed);
            taken as usize + 1
        }
    }

    fn looked(look: Look, pool: &Fake, linked: Option<&Fake>) -> (usize, [u64; 4]) {
        let counts = [const { AtomicU64::new(0) }; 4];
        let take = |at: usize| if at == pool.at() { pool.take() } else { linked.map_or(0, Fake::take) };
        // SAFETY: pools laid out as the title's.
        let job = unsafe { look_on(look, pool.at(), take, &counts) };
        (job, counts.map(|n| n.into_inner()))
    }

    #[test]
    fn a_worker_finds_what_is_queued_while_it_looks() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let look = Look { micros: 200, at_once: 13 };
        let linked = Fake::new(None);
        let pool = Fake::new(Some(&linked));
        assert_eq!(unsafe { Pool(pool.at()).word(WORKERS) }, 6);
        // Nothing comes: it gives up when its time is over, and not before.
        let began = Instant::now();
        let (job, counts) = looked(look, &pool, Some(&linked));
        assert!(job == 0 && began.elapsed() >= Duration::from_micros(200));
        assert_eq!((counts[0], counts[1]), (0, 1));
        assert!(counts[2] >= 200_000);
        // In its own pool, then in the linked one.
        pool.level[0].store(1, Relaxed);
        let (job, counts) = looked(look, &pool, Some(&linked));
        assert_eq!((job, counts[0], counts[1]), (1, 1, 0));
        linked.level[0].store(1, Relaxed);
        assert_eq!(looked(look, &pool, Some(&linked)).0, 1);
        // Queued by another thread meanwhile. (A second at the most, for a PC that is busy.)
        let found = (0..5_000).any(|_| {
            std::thread::scope(|s| {
                s.spawn(|| pool.level[0].fetch_add(1, Relaxed));
                looked(look, &pool, Some(&linked)).0 != 0
            })
        });
        assert!(found);
        assert_eq!(LOOKING.load(Relaxed), 0);
    }

    #[test]
    fn it_does_not_look_when_it_may_not() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let pool = Fake::new(None);
        pool.level[0].store(5, Relaxed);
        assert_eq!(looked(Look { micros: 0, at_once: 13 }, &pool, None), (0, [0; 4]), "the title's own way");
        LOOKING.store(2, Relaxed);
        assert_eq!(looked(Look { micros: 200, at_once: 2 }, &pool, None), (0, [0; 4]), "two look already");
        assert_eq!(LOOKING.swap(0, Relaxed), 2);
        // The title ends: one look and no more.
        let ended = Fake::new(None);
        ended.pool[RUNS / 8].store(0, Relaxed);
        let (job, counts) = looked(Look { micros: 200, at_once: 13 }, &ended, None);
        assert_eq!((job, counts[1]), (0, 1));
    }

    #[test]
    fn the_line_is_per_frame() {
        let said = line(Look { micros: 30, at_once: 10 }, [3_000, 600, 12_000_000, 900], 300, 9.9);
        for part in ["30 us by 10 workers", "300 frames of 33.00 ms", "10 jobs found", "2 looks for nothing", "0.04 ms", "3 times asleep"] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert!(line(Look { micros: 0, at_once: 1 }, [0; 4], 0, 1.0).contains("0 frames"));
    }

    /// The two calls in the player's own copy of the game.
    #[test]
    fn the_calls_are_there_in_the_players_copy() {
        use leonida_core::title_code::{in_file, player_copy};
        let Some(file) = player_copy() else { return };
        for (at, to) in [(ASKS, TAKE_JOB), (SLEEPS, EVENT_WAIT)] {
            assert_eq!(in_file(&file, at, 5).expect("in a section"), call_bytes(at, to), "{at:#x}");
        }
    }
}
