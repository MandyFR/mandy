//! What the engine's render thread did in a round that took long, for a long frame's line (`docs/PC_RENDER.md`, "Long frames").
//!
//! Once a frame the main thread waits for the render thread, and a wait of 40 ms there says nothing of what it was for. The render thread's round: it waits
//! for the main thread and for the frame's list, queues the frame's recording jobs, sleeps for one after another, hands the lists of each over, and runs a few
//! phases itself; the end of the frame is in the last of them. Most of a round it sleeps for a job. So the line names the job it slept for longest: when that
//! was queued, taken, begun and done, how long its thread stood before it began, until the engine's workers had the lists of what is seen in the job's view,
//! and what was noted inside it: slow settings of programs (the driver may compile one anew there), waits of ours ([`crate::render::slow`]), memory asked of Windows.
//!
//! **Whose round.** A round goes from one end of a frame to the next, cut where the renderer is through with the frame and the engine is about to have it
//! shown. (What the engine does there behind that, it waits for the card too, is in the next round.) The thread that feeds the queues shows the picture, as
//! a rule right behind the end of its round, which is the newest then. (Where that thread stands for longer than a frame the next round is over by then,
//! and is told of in its place: the line explains too little there, never too much.) Each belongs to one picture, long or not ([`next`]): a late one
//! explains one long frame and not the one behind it as well. And what a round has a name for in every frame is in the usual time of a frame already: only
//! what is above that explains anything ([`told`]).
//!
//! That runs in every game, so it has to cost next to nothing: the borders are read off the processor's clock, a thread writes what it has to say of a job
//! once, as that is done, and only what the render thread waited for longest is read. Waits below [`SHORT`] are not noted here. A frame sets thousands of
//! programs, so those go by a clock that is cheaper still and goes on in steps ([`steps`]). How much a thread worked is asked for with jobs of [`LONG`] and
//! more. Words are put together for a long frame alone. `LEONIDA_NATIVE_LONG_ROUNDS=0`: nothing of it is measured.
//!
//! The places are those [`super::order`], [`super::phases`], [`super::waits`] and [`crate::render`] stand at already.
use std::cell::RefCell;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use leonida_game::subrender::PhaseQueue;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_READONLY, VirtualQuery};
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows_sys::Win32::System::Threading::{GetCurrentProcessorNumberEx, GetCurrentThread, GetCurrentThreadId};
use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

use crate::render::slow;

const SWITCH: &str = "LEONIDA_NATIVE_LONG_ROUNDS";

/// The engine has records for so many jobs.
const JOBS: usize = 128;
/// In a job's record: the event its thread sets when it is done.
const DONE_AT: usize = 0x18;
/// Behind the semaphore a job waits for before it begins: the number of the view. (`+0x4FF0330` gives each phase of a view that semaphore, 0x20 bytes into the
/// view's record, which has its number at 0x184; `+0x317F0` releases it, the end of the workers' jobs that gather what is seen there.)
const VIEW_AT: usize = 0x184 - 0x20;
/// The kinds of waits of [`slow`], and behind them what Windows was asked for.
const ASKED: usize = slow::KINDS;
const KINDS: usize = ASKED + 1;
/// The waits in which a thread does nothing itself. In the others, and as it sets a program, it may be at work: the driver compiles, Windows looks for memory.
const STANDS: [slow::On; 7] = [slow::On::Programs, slow::On::Textures, slow::On::Card, slow::On::Screen, slow::On::Stood, slow::On::TextureBooks, slow::On::SpaceBooks];
/// A wait that took less is not noted here (nanoseconds).
const SHORT: u64 = 50_000;
/// A job of so many ticks is a long one: around a millisecond.
const LONG: u64 = 3 << 20;
/// A thread's last waits, of which some may lie inside the next one that is noted.
const LAST: usize = 8;
/// Programs that were slow to set by no more than one step of the clock were not (nanoseconds).
const ONE_STEP: u64 = 1_100_000;
/// So many rounds are kept (whoever shows a picture has just asked which is its own), and of so many when their last job was done and what had a name.
const KEPT: usize = 4;
const ROUNDS: usize = 31;

/// The processor's clock.
#[inline]
fn tick() -> u64 {
    // SAFETY: every x64 processor has it.
    unsafe { std::arch::x86_64::_rdtsc() }
}

/// Where every program of 64 bits sees Windows' clocks (`KUSER_SHARED_DATA`): since the start at 0x8, and the time of day at 0x14, both in 100 ns.
const SHARED: usize = 0x7FFE_0000;

/// Windows' clock since its start: it goes on by half a millisecond to a whole one at a time (under Wine perhaps by more), and a look at it is one read, where any
/// other clock takes ten times as long. Who sees it go on over many short things has their time right all together as a rule, and each by a step at the most.
#[inline]
fn steps() -> u64 {
    // SAFETY: nobody comes here before [`is_shared`] has looked there.
    unsafe { ((SHARED + 0x8) as *const u64).read_volatile() }
}

/// Whether the clocks are where [`steps`] looks: the page can be read, and has the time of day that Windows says.
fn is_shared() -> bool {
    let (mut page, mut now) = (MEMORY_BASIC_INFORMATION::default(), FILETIME::default());
    // SAFETY: questions with room for the answers; what is read after that can be read.
    unsafe {
        VirtualQuery(SHARED as *const _, &mut page, size_of_val(&page));
        if page.State != MEM_COMMIT || page.Protect != PAGE_READONLY {
            return false;
        }
        GetSystemTimeAsFileTime(&mut now);
        let there = ((SHARED + 0x14) as *const u64).read_unaligned();
        there.abs_diff(u64::from(now.dwHighDateTime) << 32 | u64::from(now.dwLowDateTime)) < 10_000_000
    }
}

/// The ticks the calling thread has been on a processor for.
fn cycles() -> u64 {
    let mut cycles = 0;
    // SAFETY: the calling thread's own handle, and room for the answer.
    unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    cycles
}

/// The logical processor this thread is on (255: not one of Windows' first group).
#[inline]
fn core() -> u8 {
    let mut on = Default::default();
    // SAFETY: a plain question about this thread.
    unsafe { GetCurrentProcessorNumberEx(&mut on) };
    if on.Group == 0 { on.Number } else { u8::MAX }
}

/// How many ticks a millisecond has: measured over the first second, and kept. (A PC that sleeps with the game open stops one of the two clocks and not the
/// other.)
fn per_ms() -> f64 {
    static FIRST: OnceLock<(Instant, u64)> = OnceLock::new();
    static RATE: OnceLock<f64> = OnceLock::new();
    if let Some(&rate) = RATE.get() {
        return rate;
    }
    let (at, ticks) = *FIRST.get_or_init(|| (Instant::now(), tick()));
    let ms = at.elapsed().as_secs_f64() * 1000.0;
    match () {
        // (Nobody asks in the first moment but tests and the beginning itself.)
        () if ms < 1.0 => 3e6,
        () if ms < 1000.0 => tick().wrapping_sub(ticks) as f64 / ms,
        () => *RATE.get_or_init(|| tick().wrapping_sub(ticks) as f64 / ms),
    }
}

/// Something asked of Windows: what, for what, how many bytes, and how long that took (nanoseconds).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Asked {
    what: &'static str,
    of: &'static str,
    bytes: u64,
    took: u64,
}

/// What a thread noted inside a job, or inside a phase of the render thread's own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Noted {
    /// Of each kind how long (nanoseconds) and how often. A wait inside another counts as what it was itself.
    kinds: [(u64, u32); KINDS],
    /// Programs that were being set as the clock went on ([`steps`], nanoseconds): all together, the longest, how many.
    sets: (u64, u64, u32),
    asked: Option<Asked>,
}

impl Noted {
    /// Those that were slow for sure.
    fn slow_sets(&self) -> (u64, u64, u32) {
        if self.sets.1 > ONE_STEP { self.sets } else { (0, 0, 0) }
    }

    /// What it stood in, and the rest: in ticks.
    fn parts(&self, per_ms: f64) -> [u64; 2] {
        let of = |kinds: &mut dyn Iterator<Item = usize>| kinds.map(|k| self.kinds[k].0).sum::<u64>();
        let stood = of(&mut STANDS.iter().map(|&k| k as usize));
        let rest = self.slow_sets().0 + of(&mut (0..KINDS)) - stood;
        [stood, rest].map(|ns| (ns as f64 / 1e6 * per_ms) as u64)
    }

    /// All of it, in ticks.
    fn all(&self, per_ms: f64) -> u64 {
        self.parts(per_ms).iter().sum()
    }

    fn say(&self, line: &mut String) {
        /// No more kinds of waits are named.
        const NAMED: usize = 3;
        let (all, longest, n) = self.slow_sets();
        let mut parts = Vec::new();
        if n > 0 {
            parts.push(format!("{n} slow settings of programs {:.1} ms (the longest {:.1})", all as f64 / 1e6, longest as f64 / 1e6));
        }
        let mut kinds: Vec<_> = self.kinds.iter().enumerate().filter(|(_, k)| k.1 > 0).collect();
        kinds.sort_by_key(|(_, k)| std::cmp::Reverse(k.0));
        for (kind, (time, n)) in kinds.into_iter().take(NAMED) {
            let name = if kind == ASKED { "asking Windows for memory" } else { slow::called(kind) };
            parts.push(format!("{name} {:.1} ms ({n})", *time as f64 / 1e6));
        }
        if let Some(Asked { what, of, bytes, took }) = self.asked.filter(|a| a.took >= 1_000_000) {
            parts.push(format!("the longest it asked Windows for was {what} for {of} ({:.1} MiB), {:.1} ms", bytes as f64 / f64::from(1 << 20), took as f64 / 1e6));
        }
        if !parts.is_empty() {
            let _ = write!(line, "; in it {}", parts.join(", "));
        }
    }
}

/// What a thread has in hand, seen by itself alone.
struct Mine {
    /// It records a job or a phase: what it waits for is noted.
    open: bool,
    /// The job it took (from 1 on), the semaphore that waits for (nought: none), and when.
    job: usize,
    semaphore: usize,
    taken: u64,
    noted: Noted,
    /// The last waits that lie inside no other: when each began, and how long it was. How many there were, and how many of them count.
    last: [(u64, u64); LAST],
    top: usize,
    kept: usize,
    /// The round it was asked in how long it had been on a processor, or the last long job behind that; what it was then, and how long its jobs took since.
    round: u64,
    ran: u64,
    since: u64,
}

impl Mine {
    const NEW: Mine = Mine {
        open: false,
        job: 0,
        semaphore: 0,
        taken: 0,
        noted: Noted { kinds: [(0, 0); KINDS], sets: (0, 0, 0), asked: None },
        last: [(0, 0); LAST],
        top: 0,
        kept: 0,
        round: 0,
        ran: 0,
        since: 0,
    };

    fn begins(&mut self) {
        (self.open, self.noted, self.kept) = (true, Self::NEW.noted, 0);
    }

    /// It waited from `began` until `over` (nanoseconds of one clock): what was noted inside that already is not counted again.
    fn note(&mut self, kind: usize, began: u64, over: u64) {
        let all = over.saturating_sub(began);
        if !self.open || all < SHORT {
            return;
        }
        let mut inside = 0;
        while self.kept > 0 && self.last[(self.top - 1) % LAST].0 >= began {
            self.top -= 1;
            self.kept -= 1;
            inside += self.last[self.top % LAST].1;
        }
        self.last[self.top % LAST] = (began, all);
        self.top += 1;
        self.kept = (self.kept + 1).min(LAST);
        let (time, times) = &mut self.noted.kinds[kind];
        *time += all.saturating_sub(inside);
        *times += 1;
    }

    fn set(&mut self, took: u64) {
        if self.open {
            let (all, longest, n) = &mut self.noted.sets;
            (*all, *longest, *n) = (*all + took, took.max(*longest), *n + 1);
        }
    }
}

/// What a thread leaves of a job as it is done (moments and times in ticks).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Done {
    thread: u32,
    /// The view whose lists the job waited for before it began (none: it waited for nothing, or was there for a short time alone).
    view: Option<i32>,
    taken: u64,
    began: u64,
    done: u64,
    /// So long on a processor (none: it was no long job), and on which as it began and as it was done.
    ran: Option<u64>,
    cores: [u8; 2],
    noted: Noted,
}

/// (On lines of its own: several threads write beside each other.)
#[repr(align(128))]
struct Place(Mutex<Done>);
/// (The same: each job writes it, and what lies beside it is read all the time.)
#[repr(align(128))]
struct Alone(AtomicU64);

/// A job the render thread slept for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Late {
    kind: u32,
    queued: u64,
    /// From when on it slept for it, and how long.
    from: u64,
    slept: u64,
    job: Done,
}

impl Late {
    /// How much of that sleep has a name: its thread waited for the view's lists meanwhile, or noted something.
    fn named(&self, per_ms: f64) -> u64 {
        let stood = self.job.began.saturating_sub(self.job.taken.max(self.from));
        (stood + self.job.noted.all(per_ms)).min(self.slept)
    }
}

/// A round, or what there is of it so far (moments and times in ticks).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Round {
    /// When the frame before it ended (nought: no round goes on), and when its own did.
    began: u64,
    ended: u64,
    /// How long it waited for the main thread, and for the frame's list behind that.
    main: u64,
    listed: u64,
    /// When the first job was queued, how many there were, and how long after the first the last was done.
    first: u64,
    jobs: u32,
    done: u64,
    /// The next one it waits for, when it was back from the last, how long it slept for all, and what lay between two.
    next: usize,
    back: u64,
    slept: u64,
    handing: u64,
    late: Option<Late>,
    /// How long it was on a processor; in phases of its own, and on a processor in those, the longest of them with their numbers, what was noted in them, and in
    /// the end of the frame.
    ran: u64,
    own: u64,
    own_ran: u64,
    /// How many those phases were.
    phases: u32,
    longest: [(u64, u32); 3],
    noted: Noted,
    end: u64,
}

impl Round {
    fn took(&self) -> u64 {
        self.ended.saturating_sub(self.began)
    }

    /// How much of it has a name: what held up the job it slept for longest, or its own phases, which the line names, as far as it was at work there or noted
    /// what it waited for. (Where it stood in them for something nobody notes, nobody knows why.) What it noted and may have worked at counts once, and is the
    /// longer of the two: rather too little is explained than too much.
    fn named(&self, per_ms: f64) -> u64 {
        let [stood, rest] = self.noted.parts(per_ms);
        let own = self.own.min(self.own_ran.max(rest) + stood);
        self.late.map_or(0, |l| l.named(per_ms)).max(own)
    }

    /// It was in phase `kind` of its own for so long, was on a processor for so much of it, and noted that meanwhile.
    fn was_in(&mut self, took: u64, ran: u64, kind: u32, noted: &Noted) {
        // (What it did meanwhile was no handing over.)
        self.back = 0;
        self.own += took;
        self.own_ran += ran;
        self.phases += 1;
        let mut one = (took, kind);
        for place in &mut self.longest {
            if one.0 > place.0 {
                std::mem::swap(place, &mut one);
            }
        }
        for (all, one) in self.noted.kinds.iter_mut().zip(noted.kinds) {
            *all = (all.0 + one.0, all.1 + one.1);
        }
        let (sets, one) = (&mut self.noted.sets, noted.sets);
        *sets = (sets.0 + one.0, sets.1.max(one.1), sets.2 + one.2);
        if noted.asked.map_or(0, |a| a.took) > self.noted.asked.map_or(0, |a| a.took) {
            self.noted.asked = noted.asked;
        }
    }

    /// `usual`: how long after the first was queued the jobs are done as a rule. `slow`: the processor's slow cores, a bit each. `waits`: its two
    /// waits are measured.
    fn say(&self, per_ms: f64, usual: u64, slow: u64, waits: bool, name: impl Fn(usize) -> String) -> String {
        let ms = |ticks: u64| ticks as f64 / per_ms;
        let at = |moment: u64| ms(moment.saturating_sub(self.first));
        let known = self.slept + self.handing + self.own + self.main + self.listed;
        let mut line = format!(
            "the render thread's round took {:.1} ms, {:.1} of it at work: {:.1} asleep for {} jobs, {:.1} handing their lists over, {:.1} in {} phases of its own, {:.1} of that at work",
            ms(self.took()),
            ms(self.ran),
            ms(self.slept),
            self.jobs,
            ms(self.handing),
            ms(self.own),
            self.phases,
            ms(self.own_ran)
        );
        if self.own > 0 {
            let longest: Vec<_> = self.longest.iter().filter(|(time, _)| *time > 0).map(|&(time, kind)| format!("{} {:.1}", name(kind as usize), ms(time))).collect();
            let _ = write!(line, " ({}; the frame's end {:.1} of all)", longest.join(", "), ms(self.end));
        }
        if waits {
            let _ = write!(line, ", {:.1} waiting for the main thread, {:.1} for its list", ms(self.main), ms(self.listed));
        }
        let _ = write!(line, ", {:.1} {}", ms(self.took().saturating_sub(known)), if waits { "elsewhere" } else { "elsewhere or waiting for the main thread and its list" });
        self.noted.say(&mut line);
        if let Some(Late { kind, queued, slept, job, .. }) = self.late {
            let _ = write!(line, "; it slept longest for {}, {:.1} ms: queued at {:.1}, taken at {:.1} by thread {}", name(kind as usize), ms(slept), at(queued), at(job.taken), job.thread);
            if let Some(view) = job.view {
                let _ = write!(line, ", stood {:.1} ms until the lists of view {view} were there", ms(job.began.saturating_sub(job.taken)));
            }
            let _ = write!(line, ", begun at {:.1}, done at {:.1}", at(job.began), at(job.done));
            if let Some(ran) = job.ran {
                let _ = write!(line, ", {:.0} % of it at work", 100.0 * (ran as f64 / job.done.saturating_sub(job.began).max(1) as f64).min(1.0));
            }
            line += match job.cores.map(|core| core < 64 && slow >> core & 1 != 0) {
                [true, true] => ", on a slow core",
                [true, false] => ", begun on a slow core",
                [false, true] => ", done on a slow core",
                [false, false] => "",
            };
            job.noted.say(&mut line);
        }
        let _ = write!(line, "; all jobs were done {:.1} ms after the first was queued, {:.1} as a rule", ms(self.done), ms(usual));
        line
    }
}

/// The render thread's own: the round under way, and when each of its jobs was queued, and its kind.
struct Way {
    round: Round,
    /// The phase of its own it is in: since when, what it had been on a processor for by then, and which.
    own: Option<(u64, u64, u32)>,
    queued: [(u64, u32); JOBS],
}

/// The last rounds, each in the place its number leaves over, and of more of them how long the jobs took and how much had a name.
struct Rounds {
    kept: [Round; KEPT],
    done: [u64; ROUNDS],
    named: [u64; ROUNDS],
    /// How many there were, which is the newest one's number, and the last one that a picture had.
    n: u64,
    had: u64,
}

impl Rounds {
    const NEW: Rounds = Rounds { kept: [NO_ROUND; KEPT], done: [0; ROUNDS], named: [0; ROUNDS], n: 0, had: 0 };

    fn add(&mut self, round: &Round, named: u64) {
        let at = self.n as usize % ROUNDS;
        (self.done[at], self.named[at]) = (round.done, named);
        self.n += 1;
        self.kept[self.n as usize % KEPT] = *round;
    }

    /// The number of the round whose picture is shown now: the newest, if no picture had it yet.
    fn next(&mut self) -> Option<u64> {
        let new = self.n > self.had;
        self.had = self.n;
        new.then_some(self.n)
    }

    /// Round `number`, if it is still there, and how much of it has a name that has none as a rule.
    fn told(&self, number: u64, per_ms: f64) -> Option<(Round, u64)> {
        let there = number > 0 && number <= self.n && self.n - number < KEPT as u64;
        let round = there.then(|| self.kept[number as usize % KEPT])?;
        Some((round, round.named(per_ms).saturating_sub(self.middle(self.named))))
    }

    /// The middle one of those of the last rounds.
    fn middle(&self, mut of: [u64; ROUNDS]) -> u64 {
        let n = self.n.min(ROUNDS as u64) as usize;
        if n == 0 { 0 } else { *of[..n].select_nth_unstable(n / 2).1 }
    }
}

/// Where the engine has what this goes by.
#[derive(Clone, Copy)]
struct Engines {
    /// Its records of jobs, and how long one is; in it the phase, and in that the semaphore it waits for.
    first: usize,
    size: usize,
    phase_at: usize,
    waits_at: usize,
}

impl Engines {
    /// The number of a job by its record.
    fn place(&self, job: usize) -> Option<usize> {
        let at = job.checked_sub(self.first)?;
        (at % self.size == 0 && at / self.size < JOBS).then_some(at / self.size)
    }

    /// The semaphore a job waits for before it begins (nought: none).
    ///
    /// # Safety
    /// A job of the engine's that was queued and is not done.
    unsafe fn semaphore(&self, job: usize) -> usize {
        // SAFETY: by contract: a phase's record stays as long as the engine's list of them.
        unsafe {
            let phase = ((job + self.phase_at) as *const usize).read();
            if phase == 0 { 0 } else { ((phase + self.waits_at) as *const usize).read() }
        }
    }
}

struct Books {
    on: AtomicBool,
    /// Programs are timed as well: there is a clock for it. And so are the render thread's waits for the main thread and for its list.
    sets: AtomicBool,
    waits: AtomicBool,
    engines: OnceLock<Engines>,
    done: [Place; JOBS],
    /// When the last job was done, and how many rounds have begun.
    last: Alone,
    begun: AtomicU64,
    rounds: Mutex<Rounds>,
}

const NO_DONE: Done = Done { thread: 0, view: None, taken: 0, began: 0, done: 0, ran: None, cores: [u8::MAX; 2], noted: Mine::NEW.noted };
const NO_ROUND: Round = Round {
    began: 0,
    ended: 0,
    main: 0,
    listed: 0,
    first: 0,
    jobs: 0,
    done: 0,
    next: 0,
    back: 0,
    slept: 0,
    handing: 0,
    late: None,
    ran: 0,
    own: 0,
    own_ran: 0,
    phases: 0,
    longest: [(0, 0); 3],
    noted: Mine::NEW.noted,
    end: 0,
};

impl Books {
    const fn new() -> Books {
        Books {
            on: AtomicBool::new(false),
            sets: AtomicBool::new(false),
            waits: AtomicBool::new(false),
            engines: OnceLock::new(),
            done: [const { Place(Mutex::new(NO_DONE)) }; JOBS],
            last: Alone(AtomicU64::new(0)),
            begun: AtomicU64::new(0),
            rounds: Mutex::new(Rounds::NEW),
        }
    }

    fn rounds(&self) -> std::sync::MutexGuard<'_, Rounds> {
        self.rounds.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // The render thread, in the order of its round.

    /// It waits for the main thread, or for the frame's list (`whose`), in `f`.
    fn waits(&self, way: &RefCell<Way>, whose: impl FnOnce(&mut Round) -> &mut u64, f: impl FnOnce()) {
        let from = tick();
        f();
        *whose(&mut way.borrow_mut().round) += tick().saturating_sub(from);
    }

    /// It has queued `job`, the `index`th in a row.
    fn queues(&self, way: &RefCell<Way>, job: usize, kind: u32, index: u32) {
        let Some(at) = self.engines.get().and_then(|e| e.place(job)) else { return };
        let now = tick();
        let way = &mut *way.borrow_mut();
        way.queued[at] = (now, kind);
        let round = &mut way.round;
        if index == 0 {
            (round.next, round.back) = (0, 0);
        }
        if round.first == 0 {
            round.first = now;
        }
        round.jobs += 1;
    }

    /// It sleeps in `f` until the next job is done, whose event this is.
    fn sleeps<T>(&self, way: &RefCell<Way>, event: usize, f: impl FnOnce() -> T) -> T {
        let Some(e) = self.engines.get() else { return f() };
        let from = tick();
        let answer = f();
        let back = tick();
        let way = &mut *way.borrow_mut();
        let round = &mut way.round;
        let at = round.next;
        round.next += 1;
        if round.back != 0 {
            round.handing += from.saturating_sub(round.back);
        }
        round.back = back;
        let slept = back.saturating_sub(from);
        round.slept += slept;
        if slept > round.late.map_or(0, |l| l.slept) && at < JOBS {
            // SAFETY: a record of the engine's, which are there as long as it is. (They are waited for in their order.)
            let is = unsafe { ((e.first + at * e.size + DONE_AT) as *const usize).read() } == event;
            if is {
                let (queued, kind) = way.queued[at];
                let job = *self.done[at].0.lock().unwrap_or_else(PoisonError::into_inner);
                // (Else it is what another one left there, and nobody saw this one.)
                if job.taken >= queued {
                    round.late = Some(Late { kind, queued, from, slept, job });
                }
            }
        }
        answer
    }

    /// The calling thread runs phase `kind` itself, in `f`: that is the render thread in a round, or none of ours.
    fn own<T>(&self, way: &RefCell<Way>, mine: &RefCell<Mine>, kind: u32, f: impl FnOnce() -> T) -> T {
        // (One phase may run another: that is a part of it.)
        if way.borrow().round.began == 0 || mine.borrow().open {
            return f();
        }
        mine.borrow_mut().begins();
        way.borrow_mut().own = Some((tick(), cycles(), kind));
        let answer = f();
        let (now, ran) = (tick(), cycles());
        let (way, mine) = (&mut *way.borrow_mut(), &mut *mine.borrow_mut());
        mine.open = false;
        if let Some((from, had, kind)) = way.own.take() {
            way.round.was_in(now.saturating_sub(from), ran.saturating_sub(had), kind, &mine.noted);
        }
        answer
    }

    /// The frame ends, in `f`: with that a round is over, and the next one begins.
    fn ends_frame(&self, way: &RefCell<Way>, mine: &RefCell<Mine>, f: impl FnOnce()) {
        let from = tick();
        f();
        let (now, ran) = (tick(), cycles());
        let way = &mut *way.borrow_mut();
        way.round.end += now.saturating_sub(from);
        // (The phase the end is in goes on behind it: each of the two rounds has its part.)
        if let Some((from, had, kind)) = way.own {
            let mine = &mut *mine.borrow_mut();
            way.round.was_in(now.saturating_sub(from), ran.saturating_sub(had), kind, &mine.noted);
            mine.begins();
            way.own = Some((now, ran, kind));
        }
        let round = &mut way.round;
        if round.began != 0 {
            (round.ended, round.done) = (now, self.last.0.load(Relaxed).saturating_sub(round.first));
            round.ran = ran.saturating_sub(round.ran);
            let named = round.named(per_ms());
            self.rounds().add(round, named);
        }
        // (What it had worked until now is taken off when that one is over.)
        *round = Round { began: now, ran, ..NO_ROUND };
        self.last.0.store(0, Relaxed);
        self.begun.fetch_add(1, Relaxed);
    }

    // The recording threads.

    /// The calling thread has taken `job`.
    ///
    /// # Safety
    /// A job of the engine's that was just taken out of its ring.
    unsafe fn takes(&self, mine: &RefCell<Mine>, job: usize) {
        let Some(e) = self.engines.get() else { return };
        let mine = &mut *mine.borrow_mut();
        let Some(at) = e.place(job) else {
            mine.job = 0;
            return;
        };
        // SAFETY: by contract.
        (mine.job, mine.semaphore, mine.taken) = (at + 1, unsafe { e.semaphore(job) }, tick());
    }

    /// It records it, in `f`. (The engine is told that it is done behind this: until then the job's phase and its view stay.)
    fn records<T>(&self, mine: &RefCell<Mine>, f: impl FnOnce() -> T) -> T {
        let Some(at) = std::mem::take(&mut mine.borrow_mut().job).checked_sub(1) else { return f() };
        {
            let mine = &mut *mine.borrow_mut();
            mine.begins();
            let round = self.begun.load(Relaxed);
            if mine.round != round {
                (mine.round, mine.ran, mine.since) = (round, cycles(), 0);
            }
        }
        let (on, began) = (core(), tick());
        let answer = f();
        let done = tick();
        let mine = &mut *mine.borrow_mut();
        mine.open = false;
        let took = done.saturating_sub(began);
        // (It costs half a microsecond to ask. The short ones since the last time were at work all the time, as far as that matters here.)
        let ran = (took >= LONG).then(|| {
            let now = cycles();
            let ran = now.saturating_sub(mine.ran + mine.since);
            (mine.ran, mine.since) = (now, 0);
            ran
        });
        mine.since += if ran.is_none() { took } else { 0 };
        // (Nobody has looked at that part of the view's record lately: not for each job, and not while the ring is locked.)
        let view = (mine.semaphore != 0 && done.saturating_sub(mine.taken) >= LONG).then(|| {
            // SAFETY: the record of the view the semaphore is in, which stays as said above.
            unsafe { ((mine.semaphore + VIEW_AT) as *const i32).read() }
        });
        // SAFETY: always there.
        let thread = unsafe { GetCurrentThreadId() };
        *self.done[at].0.lock().unwrap_or_else(PoisonError::into_inner) = Done { thread, view, taken: mine.taken, began, done, ran, cores: [on, core()], noted: mine.noted };
        self.last.0.fetch_max(done, Relaxed);
        answer
    }

}

static BOOKS: Books = Books::new();

thread_local! {
    static WAY: RefCell<Way> = const { RefCell::new(Way { round: NO_ROUND, own: None, queued: [(0, 0); JOBS] }) };
    static MINE: RefCell<Mine> = const { RefCell::new(Mine::NEW) };
}

/// The books everybody writes into. (A test has its own, for its thread.)
#[inline]
fn books() -> &'static Books {
    #[cfg(test)]
    if let Some(books) = tests::HERE.get() {
        return books;
    }
    &BOOKS
}

/// Whether anything of it is measured.
#[inline]
pub(super) fn on() -> bool {
    books().on.load(Relaxed)
}

/// Whether it is to be: unless somebody says otherwise. Without it nothing of the engine's is changed for it.
pub(super) fn wanted() -> bool {
    super::enabled(SWITCH)
}

/// The render thread's two waits go through ours ([`list`], [`main`]), or why not: then those times are `elsewhere`.
pub(super) fn hooked(both: Result<(), String>) {
    match both {
        Ok(()) => BOOKS.waits.store(true, Relaxed),
        Err(why) => tracing::warn!("long frames: how long the render thread waits for the main thread and for its list is not said: {why}"),
    }
}

/// Begins to, unless told not to. `base`: where the program is; `queue`: where it has its jobs.
pub(super) fn begin(base: usize, queue: &PhaseQueue) {
    if !wanted() {
        return tracing::info!("long frames: what the render thread did is not said ({SWITCH})");
    }
    let engines = Engines { first: base + queue.tasks, size: queue.task_size, phase_at: queue.phase_at, waits_at: queue.waits_at };
    if BOOKS.engines.set(engines).is_ok() {
        per_ms();
        let clock = is_shared();
        BOOKS.sets.store(clock, Relaxed);
        BOOKS.on.store(true, Relaxed);
        let but = if clock { "" } else { "; not which programs were slow to set, for want of a clock" };
        tracing::info!("long frames: their line says what the render thread did, and for which job it slept longest{but} ({SWITCH})");
    }
}

/// The render thread waits for the main thread, in `f`.
pub(super) fn main(f: impl FnOnce()) {
    if on() { WAY.with(|way| books().waits(way, |round| &mut round.main, f)) } else { f() }
}

/// It waits for the frame's list, in `f`.
pub(super) fn list(f: impl FnOnce()) {
    if on() { WAY.with(|way| books().waits(way, |round| &mut round.listed, f)) } else { f() }
}

/// It has queued `job`, the `index`th in a row, of this kind.
pub(super) fn queues(job: usize, kind: u32, index: u32) {
    if on() {
        WAY.with(|way| books().queues(way, job, kind, index));
    }
}

/// It sleeps in `f` until the next job is done, whose event this is.
pub(super) fn sleeps<T>(event: usize, f: impl FnOnce() -> T) -> T {
    if on() { WAY.with(|way| books().sleeps(way, event, f)) } else { f() }
}

/// The calling thread runs phase `kind`, which was in no ring, in `f`.
pub(super) fn own<T>(kind: u32, f: impl FnOnce() -> T) -> T {
    if on() { WAY.with(|way| MINE.with(|mine| books().own(way, mine, kind, f))) } else { f() }
}

/// The renderer ends the frame, in `f`; the engine has it shown next.
pub(crate) fn ends_frame(f: impl FnOnce()) {
    if on() { WAY.with(|way| MINE.with(|mine| books().ends_frame(way, mine, f))) } else { f() }
}

/// The calling thread has taken `job`.
///
/// # Safety
/// A job of the engine's that was just taken out of its ring.
pub(super) unsafe fn takes(job: usize) {
    if on() {
        // SAFETY: by contract.
        MINE.with(|mine| unsafe { books().takes(mine, job) });
    }
}

/// It records it, in `f`.
pub(super) fn records<T>(f: impl FnOnce() -> T) -> T {
    if on() { MINE.with(|mine| books().records(mine, f)) } else { f() }
}

/// The calling thread waited for `kind` of [`slow`]'s, from `began` until `over` (nanoseconds).
#[inline]
pub(crate) fn noted(kind: usize, began: u64, over: u64) {
    if over.saturating_sub(began) >= SHORT && on() {
        MINE.with(|mine| mine.borrow_mut().note(kind, began, over));
    }
}

/// It asked Windows for `bytes` (`what`, for `of`), from `began` until `over` (nanoseconds of the same clock).
pub(crate) fn asked(what: &'static str, of: &'static str, bytes: u64, began: u64, over: u64) {
    if over.saturating_sub(began) >= SHORT && on() {
        MINE.with(|mine| asks(&mut mine.borrow_mut(), what, of, bytes, began, over));
    }
}

fn asks(mine: &mut Mine, what: &'static str, of: &'static str, bytes: u64, began: u64, over: u64) {
    let took = over.saturating_sub(began);
    mine.note(ASKED, began, over);
    if mine.open && took > mine.noted.asked.map_or(0, |a| a.took) {
        mine.noted.asked = Some(Asked { what, of, bytes, took });
    }
}

/// It sets a program in a list, in `f`.
#[inline]
pub(crate) fn sets<T>(f: impl FnOnce() -> T) -> T {
    if !books().sets.load(Relaxed) {
        return f();
    }
    let began = steps();
    let answer = f();
    let took = 100 * steps().saturating_sub(began);
    if took != 0 {
        MINE.with(|mine| mine.borrow_mut().set(took));
    }
    answer
}

/// A picture is shown, long or not: the number of its round. None: none ended since the one before had its own, or nothing is measured.
pub(crate) fn next() -> Option<u64> {
    if on() { books().rounds().next() } else { None }
}

/// For a long frame's line: what round `number` was, and how much of it has a name that has none as a rule: that much of the frame is not unexplained.
pub(crate) fn told(number: Option<u64>) -> (Duration, Option<String>) {
    if !on() {
        return (Duration::ZERO, None);
    }
    let per_ms = per_ms();
    let found = {
        let rounds = books().rounds();
        number.and_then(|n| rounds.told(n, per_ms)).map(|(round, named)| (round, named, rounds.middle(rounds.done)))
    };
    let Some((round, named, usual)) = found else {
        return (Duration::ZERO, Some("no round of the render thread's ended for this picture".into()));
    };
    (Duration::from_secs_f64(named as f64 / per_ms / 1000.0), Some(round.say(per_ms, usual, crate::render::slow_cores(), books().waits.load(Relaxed), super::order::name)))
}

#[cfg(test)]
#[path = "round_tests.rs"]
pub(crate) mod tests;
