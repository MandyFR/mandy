//! Where a frame's recording goes: when each job is queued, taken, begun and done, on which thread, and for which one the render thread waits.
//!
//! The render thread queues a frame's jobs ([`super::order`]), then waits for them one after another in the frame's order and hands the lists of each
//! over. So the frame goes on when the last job is done that it still waits for, however early the others were.
//!
//! `LEONIDA_NATIVE_PHASE_STATS=1` (off): a line every ten seconds, averages of the frames since the last. Without it nothing is measured here.
//!
//! How to read the line: `at the least` is what no order of the jobs could go below, its longest job or all of them shared out evenly, whichever is
//! more. If they are done hardly later than that, only a shorter longest job helps, and no other order. A job's `in our calls` is the renderer's part
//! of it with the driver's; the rest is the engine's own code.
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Threading::GetCurrentThread;
use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

pub(super) const SWITCH: &str = "LEONIDA_NATIVE_PHASE_STATS";
/// Between two lines.
const EVERY: Duration = Duration::from_secs(10);

/// The engine numbers its kinds of jobs below this, has records for so many jobs, and there are fewer recording threads than that.
const KINDS: usize = 256;
const JOBS: usize = 128;
const THREADS: usize = 16;
/// Jobs that have a part of the line to themselves, and kinds the render thread waits for that are named.
const LONGEST: usize = 6;
const WAITED: usize = 4;
/// A wait of the render thread's that counts as one (nanoseconds): shorter, the job was done.
const A_WAIT: u64 = 50_000;

/// One job of the frame under way (nanoseconds of [`now`]). Each word has one writer at a time: the render thread, or the thread that has the job.
#[derive(Default)]
struct Job {
    kind: AtomicU32,
    by: AtomicU32,
    queued: AtomicU64,
    taken: AtomicU64,
    began: AtomicU64,
    done: AtomicU64,
    /// How long the render thread waited for it.
    waited: AtomicU64,
    /// Of the time from `began` to `done`: in calls of ours, how many those were, and on a processor (in its ticks, with those that went by).
    ours: AtomicU64,
    calls: AtomicU32,
    ran: AtomicU64,
    ticks: AtomicU64,
}

/// The same, read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Read {
    kind: usize,
    by: usize,
    queued: u64,
    taken: u64,
    began: u64,
    done: u64,
    waited: u64,
    ours: u64,
    calls: u32,
    ran: u64,
    ticks: u64,
}

impl Job {
    fn read(&self) -> Read {
        Read {
            kind: self.kind.load(Relaxed) as usize % KINDS,
            by: self.by.load(Relaxed) as usize % THREADS,
            queued: self.queued.load(Relaxed),
            taken: self.taken.load(Relaxed),
            began: self.began.load(Relaxed),
            done: self.done.load(Acquire),
            waited: self.waited.load(Relaxed),
            ours: self.ours.load(Relaxed),
            calls: self.calls.load(Relaxed),
            ran: self.ran.load(Relaxed),
            ticks: self.ticks.load(Relaxed),
        }
    }
}

/// What is known of a kind of job since the last line: sums, in nanoseconds; moments from the frame's first job on.
#[derive(Clone, Copy, Default)]
struct Kind {
    n: u32,
    queued: u64,
    taken: u64,
    began: u64,
    done: u64,
    takes: u64,
    waited: u64,
    /// So often it was the last one waited for, and the last one done.
    held: u32,
    last: u32,
    ours: u64,
    calls: u64,
    ran: u64,
    ticks: u64,
}

struct Sums {
    /// Runs of the phases, and those jobs were queued in.
    frames: u32,
    batches: u32,
    jobs: u64,
    /// The runs in all; from the first job queued to the last; what the render thread waited for jobs; from one run to the next.
    runs: u64,
    queueing: u64,
    waited: u64,
    between: u64,
    /// From the first job queued until all were done, and the least that could be.
    done: u64,
    least: u64,
    kinds: [Kind; KINDS],
    /// How long each thread had a job.
    busy: [u64; THREADS],
    /// When the run under way began, and when the one before ended (nought: neither).
    began: u64,
    ended: u64,
    said: Option<Instant>,
}

impl Sums {
    const NONE: Sums = Sums {
        frames: 0,
        batches: 0,
        jobs: 0,
        runs: 0,
        queueing: 0,
        waited: 0,
        between: 0,
        done: 0,
        least: 0,
        kinds: [Kind { n: 0, queued: 0, taken: 0, began: 0, done: 0, takes: 0, waited: 0, held: 0, last: 0, ours: 0, calls: 0, ran: 0, ticks: 0 }; KINDS],
        busy: [0; THREADS],
        began: 0,
        ended: 0,
        said: None,
    };

    /// All of a batch's jobs are done and waited for.
    fn add(&mut self, jobs: &[Read]) {
        let Some(first) = jobs.first().map(|j| j.queued) else { return };
        // (One that was never recorded says nothing.)
        let whole = |j: &&Read| j.done >= j.began && j.began >= j.taken && j.taken >= first;
        self.batches += 1;
        self.jobs += jobs.len() as u64;
        self.queueing += jobs.iter().map(|j| j.queued).max().unwrap_or(first) - first;
        self.waited += jobs.iter().map(|j| j.waited).sum::<u64>();
        let mut busy = [0; THREADS];
        let mut longest = 0;
        for j in jobs.iter().filter(whole) {
            let k = &mut self.kinds[j.kind];
            let takes = j.done - j.began;
            k.n += 1;
            k.queued += j.queued.saturating_sub(first);
            k.taken += j.taken - first;
            k.began += j.began - first;
            k.done += j.done - first;
            k.takes += takes;
            k.waited += j.waited;
            k.ours += j.ours;
            k.calls += u64::from(j.calls);
            k.ran += j.ran;
            k.ticks += j.ticks;
            busy[j.by] += takes;
            longest = longest.max(takes);
        }
        for (all, busy) in self.busy.iter_mut().zip(busy) {
            *all += busy;
        }
        if let Some(j) = jobs.iter().filter(whole).max_by_key(|j| j.done) {
            self.kinds[j.kind].last += 1;
            self.done += j.done - first;
        }
        if let Some(j) = jobs.iter().rfind(|j| j.waited >= A_WAIT) {
            self.kinds[j.kind].held += 1;
        }
        let threads = super::threads::recording().max(busy.iter().filter(|b| **b > 0).count()).max(1) as u64;
        self.least += longest.max(busy.iter().sum::<u64>() / threads);
    }

    fn line(&self, name: impl Fn(usize) -> String) -> Option<String> {
        if self.frames == 0 || self.batches == 0 {
            return None;
        }
        let ms = |ns: u64, n: u32| ns as f64 / 1e6 / f64::from(n.max(1));
        let each = |ns: u64| ms(ns, self.batches);
        let of = |n: u32| format!("{:.0} %", 100.0 * f64::from(n) / f64::from(self.batches));
        let kinds = |by: fn(&Kind) -> u64, most: usize| {
            let mut all: Vec<_> = self.kinds.iter().enumerate().filter(|(_, k)| by(k) > 0).collect();
            all.sort_by_key(|(_, k)| std::cmp::Reverse(by(k)));
            all.truncate(most);
            all
        };
        let list = |all: Vec<String>| if all.is_empty() { "none".to_owned() } else { all.join(", ") };
        let waited = list(kinds(|k| k.waited, WAITED).iter().map(|(n, k)| format!("{} {:.2}", name(*n), each(k.waited))).collect());
        let held = list(kinds(|k| u64::from(k.held), WAITED).iter().map(|(n, k)| format!("{} {}", name(*n), of(k.held))).collect());
        let last = list(kinds(|k| u64::from(k.last), WAITED).iter().map(|(n, k)| format!("{} {}", name(*n), of(k.last))).collect());
        let part = |a: u64, b: u64| 100.0 * a as f64 / b.max(1) as f64;
        let mut long: Vec<_> = self.kinds.iter().enumerate().filter(|(_, k)| k.n > 0).collect();
        long.sort_by_key(|(_, k)| std::cmp::Reverse(k.takes / u64::from(k.n)));
        let long: Vec<_> = long
            .iter()
            .take(LONGEST)
            .map(|(n, k)| {
                format!(
                    "{} queued {:.2} taken {:.2} begun {:.2} done {:.2}, {:.2} ms: {:.0} % of it on a processor, {:.2} ms in our calls ({:.0})",
                    name(*n),
                    ms(k.queued, k.n),
                    ms(k.taken, k.n),
                    ms(k.began, k.n),
                    ms(k.done, k.n),
                    ms(k.takes, k.n),
                    part(k.ran, k.ticks),
                    ms(k.ours, k.n),
                    k.calls as f64 / f64::from(k.n)
                )
            })
            .collect();
        let mut busy: Vec<_> = self.busy.iter().filter(|b| **b > 0).collect();
        busy.sort_by_key(|b| std::cmp::Reverse(**b));
        let busy: Vec<_> = busy.iter().map(|b| format!("{:.1}", each(**b))).collect();
        Some(format!(
            "phases: {} frames, ms of each: the render thread is {:.2} in the phases ({:.2} from there to the next), {:.2} of it queueing {:.0} jobs and {:.2} waiting for \
             them: {waited}; the last it waits for: {held}; all done {:.2} after the first was queued, {:.2} at the least; the last done: {last}; the longest, from the first \
             queued on: {}; the threads have a job for {}",
            self.frames,
            ms(self.runs, self.frames),
            ms(self.between, self.frames),
            each(self.queueing),
            self.jobs as f64 / f64::from(self.batches),
            each(self.waited),
            each(self.done),
            each(self.least),
            long.join("; "),
            busy.join(" + "),
        ))
    }
}

/// Where the engine has its records of jobs, how long one is, and where the event is in it that says it is done.
struct Records {
    first: usize,
    size: usize,
    /// Where its kind is in it.
    kind: usize,
}
/// In a job's record: the event its thread sets when it is done.
const DONE_AT: usize = 0x18;

static ON: AtomicBool = AtomicBool::new(false);
static RECORDS: OnceLock<Records> = OnceLock::new();
static BATCH: [Job; JOBS] = [const {
    Job {
        kind: AtomicU32::new(0),
        by: AtomicU32::new(0),
        queued: AtomicU64::new(0),
        taken: AtomicU64::new(0),
        began: AtomicU64::new(0),
        done: AtomicU64::new(0),
        waited: AtomicU64::new(0),
        ours: AtomicU64::new(0),
        calls: AtomicU32::new(0),
        ran: AtomicU64::new(0),
        ticks: AtomicU64::new(0),
    }
}; JOBS];
/// How many of them were queued, and how many the render thread has waited for.
static QUEUED: AtomicUsize = AtomicUsize::new(0);
static WAITED_FOR: AtomicUsize = AtomicUsize::new(0);
static SUMS: Mutex<Sums> = Mutex::new(Sums::NONE);
/// The engine's wait for a job, behind ours.
static WAIT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// The record of the job this thread took (from 1 on), and the time in calls of ours since it began it, and their number.
    static HAS: Cell<usize> = const { Cell::new(0) };
    static OURS: Cell<(u64, u32)> = const { Cell::new((0, 0)) };
    /// The thread's number (from 1 on), as it comes.
    static NUMBER: Cell<u32> = const { Cell::new(0) };
}

/// Whether anything is measured.
#[inline]
pub(crate) fn on() -> bool {
    ON.load(Relaxed)
}

/// Nanoseconds since the first time it was asked, and never nought.
fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
}

/// The ticks this thread was on a processor for, and those that went by.
fn ticks() -> (u64, u64) {
    let mut ran = 0;
    // SAFETY: the calling thread's own handle, and room for the answer; the processor's clock.
    unsafe {
        QueryThreadCycleTime(GetCurrentThread(), &mut ran);
        (ran, std::arch::x86_64::_rdtsc())
    }
}

fn number() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    if NUMBER.get() == 0 {
        NUMBER.set(NEXT.fetch_add(1, Relaxed) % THREADS as u32 + 1);
    }
    NUMBER.get() - 1
}

fn place(job: usize) -> Option<usize> {
    let r = RECORDS.get()?;
    let at = job.checked_sub(r.first)?;
    (at % r.size == 0 && at / r.size < JOBS).then_some(at / r.size)
}

/// The render thread begins a frame's phases.
pub(super) fn run_begins() {
    if !on() {
        return;
    }
    let mut s = SUMS.lock().unwrap_or_else(PoisonError::into_inner);
    s.began = now();
    if s.ended != 0 {
        s.between += s.began - s.ended;
    }
}

/// It is through with them.
pub(super) fn run_ends() {
    if !on() {
        return;
    }
    let mut s = SUMS.lock().unwrap_or_else(PoisonError::into_inner);
    batch_ends(&mut s);
    s.ended = now();
    if s.began != 0 {
        s.runs += s.ended - s.began;
        s.frames += 1;
    }
    let due = s.said.get_or_insert_with(Instant::now).elapsed() >= EVERY;
    if due {
        let line = s.line(super::order::name);
        *s = Sums { ended: s.ended, said: Some(Instant::now()), ..Sums::NONE };
        drop(s);
        if let Some(line) = line {
            tracing::info!("{line}");
        }
    }
}

/// The jobs queued so far are done: the render thread has waited for all of them.
fn batch_ends(s: &mut Sums) {
    let n = QUEUED.swap(0, Relaxed).min(JOBS);
    WAITED_FOR.store(0, Relaxed);
    let mut read = [Read::default(); JOBS];
    for (to, job) in read.iter_mut().zip(&BATCH[..n]) {
        *to = job.read();
    }
    s.add(&read[..n]);
}

/// The render thread is about to queue `job`, the batch's `index`th.
pub(super) fn queues(job: usize, kind: u32, index: u32) {
    if !on() {
        return;
    }
    if index == 0 {
        batch_ends(&mut SUMS.lock().unwrap_or_else(PoisonError::into_inner));
    }
    let Some(at) = place(job) else { return };
    let j = &BATCH[at];
    j.kind.store(kind, Relaxed);
    for word in [&j.taken, &j.began, &j.done, &j.waited] {
        word.store(0, Relaxed);
    }
    j.queued.store(now(), Relaxed);
    QUEUED.store(at + 1, Relaxed);
}

/// The calling thread has taken `job`.
pub(super) fn takes(job: usize) {
    if !on() {
        return;
    }
    let at = place(job);
    HAS.set(at.map_or(0, |at| at + 1));
    if let Some(at) = at {
        BATCH[at].taken.store(now(), Relaxed);
        BATCH[at].by.store(number(), Relaxed);
    }
}

/// It records it, by `f`.
pub(super) fn records<T>(f: impl FnOnce() -> T) -> T {
    let has = if on() { HAS.take() } else { 0 };
    let Some(j) = has.checked_sub(1).and_then(|at| BATCH.get(at)) else { return f() };
    let (ran, ticked) = ticks();
    OURS.set((0, 0));
    j.began.store(now(), Relaxed);
    let answer = f();
    let (ours, calls) = OURS.get();
    let (ran_since, ticked_since) = ticks();
    j.ours.store(ours, Relaxed);
    j.calls.store(calls, Relaxed);
    j.ran.store(ran_since.saturating_sub(ran), Relaxed);
    j.ticks.store(ticked_since.saturating_sub(ticked), Relaxed);
    j.done.store(now(), Release);
    answer
}

/// A call of the engine's that is ours, by `f`.
#[inline]
pub(crate) fn ours<T>(f: impl FnOnce() -> T) -> T {
    if !on() {
        return f();
    }
    let began = now();
    let answer = f();
    let (time, calls) = OURS.get();
    OURS.set((time + (now() - began), calls + 1));
    answer
}

/// In place of the engine's wait for a job, whose event this is.
extern "system" fn waits(event: usize) -> usize {
    // SAFETY: the function the call was to, with its argument.
    let engines = || super::round::sleeps(event, || unsafe { std::mem::transmute::<usize, extern "system" fn(usize) -> usize>(WAIT.load(Acquire))(event) });
    let Some(r) = RECORDS.get() else { return engines() };
    // (A round says itself for which job the thread slept, and by the picture.)
    let in_a_round = super::round::on();
    if !on() {
        if in_a_round {
            return engines();
        }
        let began = Instant::now();
        let answer = engines();
        super::waits::for_a_recording(began, || kind_of(r, event));
        return answer;
    }
    // (They are waited for in their order.)
    let at = WAITED_FOR.fetch_add(1, Relaxed);
    // SAFETY: a record of the engine's, which are there as long as it is.
    let is = at < JOBS && unsafe { ((r.first + at * r.size + DONE_AT) as *const usize).read() } == event;
    let (began, when) = (now(), Instant::now());
    let answer = engines();
    if is {
        BATCH[at].waited.store(now() - began, Relaxed);
    }
    if !in_a_round {
        super::waits::for_a_recording(when, || kind_of(r, event));
    }
    answer
}

/// The kind of the job whose event this is.
fn kind_of(r: &Records, event: usize) -> Option<u32> {
    let at = |n: usize, of: usize| r.first + n * r.size + of;
    // SAFETY (both): records of the engine's, as in [`waits`]; the render thread, which fills them, is the one that asks.
    let n = (0..JOBS).find(|&n| unsafe { (at(n, DONE_AT) as *const usize).read() } == event)?;
    Some(unsafe { (at(n, r.kind) as *const u32).read() })
}

/// The render thread sleeps for the first of the engine's recording jobs, in `engines`: as if the engine called, whose records are memory of the test's.
#[cfg(test)]
pub(super) fn sleeps_for_the_first(engines: extern "system" fn(usize) -> usize) {
    const EVENT: usize = 0x9001;
    let r = RECORDS.get().expect("the engine's records are known");
    // SAFETY: as above.
    unsafe { ((r.first + DONE_AT) as *mut usize).write(EVENT) };
    assert!(kind_of(r, EVENT).is_some() && waits_through(engines as *const () as usize) == waits as *const () as usize);
    waits(EVENT);
}

/// What is to be called to wait for a job where the engine calls `engines`: that, or ours in front of it.
pub(crate) fn waits_through(engines: usize) -> usize {
    if RECORDS.get().is_none() && !super::round::on() {
        return engines;
    }
    WAIT.store(engines, Release);
    waits as *const () as usize
}

/// Begins to measure, if it is asked for: the engine's records of jobs begin at `first` and are `size` long, with a job's `kind` there. (Else only the long
/// waits for one are remembered: [`super::waits`].)
pub(super) fn begin(first: usize, size: usize, kind: usize) {
    let measured = leonida_native_core::switch::on(SWITCH);
    if (measured || super::longest::on()) && RECORDS.set(Records { first, size, kind }).is_ok() && measured {
        now();
        ON.store(true, Release);
        tracing::info!("phases: a line every {} s says where the frames' recording goes ({SWITCH}=1)", EVERY.as_secs());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn job(kind: usize, by: usize, [queued, taken, began, done, waited]: [u64; 5]) -> Read {
        let [queued, taken, began, done, waited] = [queued, taken, began, done, waited].map(|tenths| tenths * MS / 10);
        Read { kind, by, queued: queued + 77, taken: taken + 77, began: began + 77, done: done + 77, waited, ours: (done - began) / 2, calls: 100, ran: 3, ticks: 4 }
    }

    #[test]
    fn the_line_says_what_the_render_thread_waits_for() {
        let mut s = Sums::NONE;
        assert_eq!(s.line(|n| n.to_string()), None);
        for _ in 0..2 {
            // One that is short, the longest, and one that is done after it but was not waited for long.
            s.add(&[job(3, 0, [0, 1, 1, 11, 11]), job(1, 1, [1, 2, 5, 125, 114]), job(7, 0, [2, 11, 11, 126, 0])]);
            (s.frames, s.runs, s.between) = (s.frames + 1, s.runs + 20 * MS, s.between + 5 * MS);
        }
        let line = s.line(|n| format!("job {n}")).unwrap();
        for has in [
            "phases: 2 frames, ms of each: the render thread is 20.00 in the phases (5.00 from there to the next), 0.20 of it queueing 3 jobs and 12.50 waiting for them: job 1 11.40, job 3 1.10;",
            "the last it waits for: job 1 100 %;",
            "all done 12.60 after the first was queued, 12.00 at the least; the last done: job 7 100 %;",
            "from the first queued on: job 1 queued 0.10 taken 0.20 begun 0.50 done 12.50, 12.00 ms: 75 % of it on a processor, 6.00 ms in our calls (100); job 7",
            "the threads have a job for 12.5 + 12.0",
        ] {
            assert!(line.contains(has), "{has}\n{line}");
        }
    }

    #[test]
    fn a_job_that_was_never_recorded_counts_for_nothing() {
        let mut s = Sums::NONE;
        s.add(&[]);
        assert_eq!(s.batches, 0);
        s.add(&[job(1, 0, [5, 6, 7, 27, 0]), Read { kind: 2, queued: 6 * MS, ..Read::default() }]);
        assert_eq!((s.batches, s.jobs, s.kinds[1].n, s.kinds[2].n), (1, 2, 1, 0));
    }

    /// The render thread's sleep for a job is in a long frame's line as well, whether this is on or not.
    #[test]
    fn a_long_frame_hears_of_the_sleep_for_a_job() {
        extern "system" fn engines(event: usize) -> usize {
            std::thread::sleep(Duration::from_millis(2));
            event + 1
        }
        super::super::round::tests::begins_here(0, 1, 0, 0);
        let ours = waits_through(engines as *const () as usize);
        assert_ne!(ours, engines as *const () as usize);
        // SAFETY: what stands for the engine's function has its signature.
        let ours: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(ours) };
        // (Nothing is read of a job: none of the records is the one it waits for.)
        super::super::round::tests::no_jobs();
        assert_eq!(ours(7), 8);
        assert!(super::super::round::tests::under_way().2 >= 1.9);
        super::super::round::tests::ends_here();
    }

    #[test]
    fn off_it_only_does_what_it_is_given() {
        assert!(!on());
        assert_eq!(waits_through(0x1234), 0x1234);
        assert_eq!((records(|| 5), ours(|| 6)), (5, 6));
        assert_eq!(OURS.get(), (0, 0));
    }
}
