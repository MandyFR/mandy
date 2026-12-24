//! Counters of the title's render phases as our hooks see them
//! (`LEONIDA_PHASE_STATS=1`, off by default): per phase and per frame, the
//! jobs (calls of `frame_render_phase_invoke`), the lists reset in them,
//! the draws, the distinct threads, the longest job and list, the phase's
//! start (from the render thread's entry of `frame_run_render_phases`) and
//! span (first start to last end) and the time only one of its recorders
//! was busy; the render thread's wait in `frame_run_render_phases`; the
//! waits for the heap buffer pass and the phases whose job took it. What
//! the longest phases' time is made of is `crate::phasework`'s.
//!
//! Off, each place costs one load of a `OnceLock` bool. On, a job takes
//! two clock reads and a few atomics on its phase's counters; a draw adds
//! one to a plain counter of its thread, added to its phase when the job
//! ends; a list's reset and close take a clock read each. The render
//! thread folds the frame's counters into the line's at the end of each
//! `frame_run_render_phases`, or at the present when none ran since the
//! last (the title stops calling it after loading); one line comes every
//! five seconds with the frame line.

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, TryLockError};

/// Whether the counters run (`LEONIDA_PHASE_STATS=1`).
#[inline]
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_PHASE_STATS").is_ok_and(|v| v.trim() == "1"))
}

/// Nanoseconds since the counters' first clock read.
pub(crate) fn now() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
}

/// Phase numbers counted apart; a higher one is counted with the last.
const PHASES: usize = 256;

/// One busy recorder more (`enter`) or less at `now`, on a state packed
/// as the recorders busy (low 8 bits) and since when exactly one has
/// been (the rest, in nanoseconds): the new state, and the time of only
/// one busy that ends here.
pub(crate) const fn step(state: u64, now: u64, enter: bool) -> (u64, u64) {
    let busy = state & 0xFF;
    let since = state >> 8;
    let after = if enter {
        if busy == 0xFF { busy } else { busy + 1 }
    } else {
        busy.saturating_sub(1)
    };
    let alone = if busy == 1 && after != 1 { now.saturating_sub(since) } else { 0 };
    let since = if after == 1 && busy != 1 { now } else { since };
    ((since << 8) | after, alone)
}

/// [`step`] on a shared state: the time of only one busy that ends here.
fn step_shared(state: &AtomicU64, now: u64, enter: bool) -> u64 {
    let mut current = state.load(Ordering::Relaxed);
    loop {
        let (new, alone) = step(current, now, enter);
        match state.compare_exchange_weak(current, new, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return alone,
            Err(seen) => current = seen,
        }
    }
}

/// A phase's counters in the frame being recorded.
struct Slot {
    jobs: AtomicU32,
    lists: AtomicU32,
    draws: AtomicU64,
    /// A bit per thread ([`thread_bit`]).
    threads: AtomicU64,
    longest_job: AtomicU64,
    longest_list: AtomicU64,
    /// First start (`u64::MAX`: none) and last end, nanoseconds.
    first: AtomicU64,
    last: AtomicU64,
    alone: AtomicU64,
    /// Kept across frames ([`step`]).
    busy: AtomicU64,
}

impl Slot {
    const fn new() -> Self {
        Self {
            jobs: AtomicU32::new(0),
            lists: AtomicU32::new(0),
            draws: AtomicU64::new(0),
            threads: AtomicU64::new(0),
            longest_job: AtomicU64::new(0),
            longest_list: AtomicU64::new(0),
            first: AtomicU64::new(u64::MAX),
            last: AtomicU64::new(0),
            alone: AtomicU64::new(0),
            busy: AtomicU64::new(0),
        }
    }

    /// The frame's counters, and the slot ready for the next frame.
    fn take(&self) -> Raw {
        Raw {
            jobs: self.jobs.swap(0, Ordering::Relaxed),
            lists: self.lists.swap(0, Ordering::Relaxed),
            draws: self.draws.swap(0, Ordering::Relaxed),
            threads: self.threads.swap(0, Ordering::Relaxed),
            longest_job: self.longest_job.swap(0, Ordering::Relaxed),
            longest_list: self.longest_list.swap(0, Ordering::Relaxed),
            first: self.first.swap(u64::MAX, Ordering::Relaxed),
            last: self.last.swap(0, Ordering::Relaxed),
            alone: self.alone.swap(0, Ordering::Relaxed),
        }
    }
}

/// A phase's counters of one frame, as taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Raw {
    pub jobs: u32,
    pub lists: u32,
    pub draws: u64,
    pub threads: u64,
    pub longest_job: u64,
    pub longest_list: u64,
    pub first: u64,
    pub last: u64,
    pub alone: u64,
}

/// A phase's sums over the frames of a line (times in nanoseconds; the
/// longest job and list are the sums of each frame's).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sums {
    pub jobs: u64,
    pub lists: u64,
    pub draws: u64,
    pub threads: u64,
    pub longest_job: u64,
    pub longest_list: u64,
    pub start: u64,
    pub span: u64,
    pub alone: u64,
}

impl Sums {
    /// Adds a frame's counters; the frame began at `began`.
    pub(crate) fn add(&mut self, raw: &Raw, began: u64) {
        self.jobs += u64::from(raw.jobs);
        self.lists += u64::from(raw.lists);
        self.draws += raw.draws;
        self.threads += u64::from(raw.threads.count_ones());
        self.longest_job += raw.longest_job;
        self.longest_list += raw.longest_list;
        self.start += span(began, raw.first);
        self.span += span(raw.first, raw.last);
        self.alone += raw.alone;
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// First start to last end; 0 when the frame saw no start or no end.
pub(crate) const fn span(first: u64, last: u64) -> u64 {
    if first == u64::MAX || last == u64::MAX || last < first { 0 } else { last - first }
}

/// The sums of a line, under a lock only the render thread's fold and
/// the line take.
struct Line {
    frames: u64,
    phases: [Sums; PHASES],
}

static SLOTS: [Slot; PHASES] = [const { Slot::new() }; PHASES];
/// The phases a job started in since the last fold, a bit each.
static TOUCHED: [AtomicU64; PHASES / 64] = [const { AtomicU64::new(0) }; PHASES / 64];
const NONE: Sums =
    Sums { jobs: 0, lists: 0, draws: 0, threads: 0, longest_job: 0, longest_list: 0, start: 0, span: 0, alone: 0 };
static LINE: Mutex<Line> = Mutex::new(Line { frames: 0, phases: [NONE; PHASES] });

/// Over every phase's jobs (the outermost on a thread only): busy state
/// ([`step`]), time of only one busy, and the jobs' time.
static ALL_BUSY: AtomicU64 = AtomicU64::new(0);
static ALL_ALONE: AtomicU64 = AtomicU64::new(0);
static ALL_JOBS: AtomicU64 = AtomicU64::new(0);
/// The render thread in `frame_run_render_phases` since the last line:
/// its time, its wait (time not in a job of its own), the longest wait.
static RUN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// Where frames end: at `frame_run_render_phases` while the title calls it
/// (loading), at presents once it stops.
static FRAME_END: FrameEnd = FrameEnd::new();
static NEXT_THREAD: AtomicU32 = AtomicU32::new(0);
/// Heap buffer passes since the last line by the phase whose job took them
/// (its slot + 1; 0: a thread in no phase job).
static PASSES: [AtomicU32; PHASES + 1] = [const { AtomicU32::new(0) }; PHASES + 1];

thread_local! {
    /// The phase this thread records (its slot + 1; 0: none).
    static PHASE: Cell<u16> = const { Cell::new(0) };
    /// Draws on this thread since its job started.
    static DRAWS: Cell<u64> = const { Cell::new(0) };
    /// Jobs this thread is inside of.
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    /// Time of this thread's outermost jobs, nanoseconds.
    static OWN: Cell<u64> = const { Cell::new(0) };
    /// This thread's number + 1 (0: none yet).
    static INDEX: Cell<u32> = const { Cell::new(0) };
}

fn thread_bit() -> u64 {
    INDEX.with(|index| {
        let mut i = index.get();
        if i == 0 {
            i = NEXT_THREAD.fetch_add(1, Ordering::Relaxed) + 1;
            index.set(i);
        }
        1u64 << ((i - 1) % 64)
    })
}

/// A job started by [`job_start`].
pub struct Job {
    slot: u16,
    at: u64,
    phase: u16,
    draws: u64,
    outermost: bool,
    work: crate::phasework::Began,
}

/// At the start of the title's call of phase `id` on this thread: what
/// [`job_end`] takes (`None`: the counters are off).
pub fn job_start(id: u32) -> Option<Job> {
    if !on() {
        return None;
    }
    let slot = (id as usize).min(PHASES - 1);
    let at = now();
    let s = &SLOTS[slot];
    let touched = &TOUCHED[slot / 64];
    let bit = 1u64 << (slot % 64);
    if touched.load(Ordering::Relaxed) & bit == 0 {
        touched.fetch_or(bit, Ordering::Relaxed);
    }
    s.jobs.fetch_add(1, Ordering::Relaxed);
    let thread = thread_bit();
    if s.threads.load(Ordering::Relaxed) & thread == 0 {
        s.threads.fetch_or(thread, Ordering::Relaxed);
    }
    s.first.fetch_min(at, Ordering::Relaxed);
    let alone = step_shared(&s.busy, at, true);
    if alone != 0 {
        s.alone.fetch_add(alone, Ordering::Relaxed);
    }
    let outermost = DEPTH.replace(DEPTH.get() + 1) == 0;
    if outermost {
        crate::betweenruns::job(true);
        let alone = step_shared(&ALL_BUSY, at, true);
        if alone != 0 {
            ALL_ALONE.fetch_add(alone, Ordering::Relaxed);
        }
    }
    let phase = PHASE.replace(slot as u16 + 1);
    let draws = DRAWS.replace(0);
    let work = crate::phasework::job_start(slot);
    crate::phasedelay::begins(slot);
    Some(Job { slot: slot as u16, at, phase, draws, outermost, work })
}

/// At the end of the job [`job_start`] gave.
pub fn job_end(job: Option<Job>) {
    let Some(job) = job else { return };
    crate::phasework::job_end(job.slot as usize, job.work);
    let end = now();
    let took = end.saturating_sub(job.at);
    let s = &SLOTS[job.slot as usize];
    s.longest_job.fetch_max(took, Ordering::Relaxed);
    s.last.fetch_max(end, Ordering::Relaxed);
    let draws = DRAWS.replace(job.draws);
    if draws != 0 {
        s.draws.fetch_add(draws, Ordering::Relaxed);
    }
    PHASE.set(job.phase);
    let alone = step_shared(&s.busy, end, false);
    if alone != 0 {
        s.alone.fetch_add(alone, Ordering::Relaxed);
    }
    DEPTH.set(DEPTH.get().saturating_sub(1));
    if job.outermost {
        crate::betweenruns::job(false);
        OWN.set(OWN.get() + took);
        ALL_JOBS.fetch_add(took, Ordering::Relaxed);
        let alone = step_shared(&ALL_BUSY, end, false);
        if alone != 0 {
            ALL_ALONE.fetch_add(alone, Ordering::Relaxed);
        }
    }
}

/// At each title draw call (`list::count_draw`).
#[inline]
pub(crate) fn draw() {
    if on() {
        DRAWS.set(DRAWS.get().wrapping_add(1));
    }
}

/// A title list's recording: the phase it was reset in (+ 1; 0: none)
/// and when.
#[derive(Default)]
pub(crate) struct ListMark {
    phase: AtomicU32,
    at: AtomicU64,
}

/// At a title list's reset.
pub(crate) fn list_reset(mark: &ListMark) {
    if !on() {
        return;
    }
    let phase = PHASE.get();
    if phase != 0 {
        SLOTS[phase as usize - 1].lists.fetch_add(1, Ordering::Relaxed);
        mark.at.store(now(), Ordering::Relaxed);
    }
    mark.phase.store(u32::from(phase), Ordering::Relaxed);
}

/// At the end of a title list's close.
pub(crate) fn list_closed(mark: &ListMark) {
    if !on() {
        return;
    }
    let phase = mark.phase.swap(0, Ordering::Relaxed);
    if phase != 0 {
        let took = now().saturating_sub(mark.at.load(Ordering::Relaxed));
        SLOTS[phase as usize - 1].longest_list.fetch_max(took, Ordering::Relaxed);
    }
}

/// The waits for the heap buffer views pass (`draw`): nanoseconds waited,
/// waits, nanoseconds waited by a thread in a job, the longest wait.
static WAITS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The heap buffer views pass is taken by this thread.
pub(crate) fn pass_taken() {
    if on() {
        PASSES[PHASE.get() as usize].fetch_add(1, Ordering::Relaxed);
    }
}

/// `mutex`, the heap buffer views pass's, locked, the wait counted when the
/// counters run.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    if !on() {
        return mutex.lock().unwrap_or_else(|e| e.into_inner());
    }
    match mutex.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => {
            let at = now();
            let guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
            let took = now().saturating_sub(at);
            let w = &WAITS;
            w[0].fetch_add(took, Ordering::Relaxed);
            w[1].fetch_add(1, Ordering::Relaxed);
            if PHASE.get() != 0 {
                w[2].fetch_add(took, Ordering::Relaxed);
            }
            w[3].fetch_max(took, Ordering::Relaxed);
            guard
        }
    }
}

/// The render thread entering `frame_run_render_phases`.
pub struct Run {
    at: u64,
    own: u64,
}

/// At the start of `frame_run_render_phases` (`None`: off).
pub fn run_start() -> Option<Run> {
    if !on() {
        return None;
    }
    FRAME_END.run_started();
    let at = now();
    crate::betweenruns::run_started(at);
    crate::phasedelay::frame(at);
    crate::phasedelay::begins(crate::phasedelay::RUN);
    Some(Run { at, own: OWN.get() })
}

/// The render thread's wait in a run: its time less that of its own jobs.
pub(crate) const fn run_wait(took: u64, own: u64) -> u64 {
    took.saturating_sub(own)
}

/// At the end of `frame_run_render_phases`: the frame's counters folded
/// into the line's.
pub fn run_end(run: Option<Run>) {
    let Some(run) = run else { return };
    let ended = now();
    crate::betweenruns::run_ended(ended);
    let took = ended.saturating_sub(run.at);
    let wait = run_wait(took, OWN.get().wrapping_sub(run.own));
    RUN[0].fetch_add(took, Ordering::Relaxed);
    RUN[1].fetch_add(wait, Ordering::Relaxed);
    RUN[2].fetch_max(wait, Ordering::Relaxed);
    fold(Some(run.at));
}

/// At each present: the frame's counters folded when no
/// `frame_run_render_phases` started since the last present (the title
/// stops calling it after loading, or kept its own recording threads, so
/// that function is not hooked); one that did folds them at its end.
pub(crate) fn frame() {
    if on() && FRAME_END.present_folds() {
        fold(None);
    }
}

/// Whether a present ends the frame: not when a `frame_run_render_phases`
/// started since the present before the last, whose end folds the frame (so a
/// frame both paths see is folded once). Two presents, as the title presents
/// on another thread than the one that runs the phases: the present of a frame
/// often comes when the next one's phases have begun, two then fall between
/// two starts, and one frame in eight was counted twice (every figure of the
/// line an eighth too low).
pub(crate) struct FrameEnd {
    /// The presents to come that fold nothing.
    after_run: std::sync::atomic::AtomicU32,
}

impl FrameEnd {
    pub(crate) const fn new() -> Self {
        Self { after_run: std::sync::atomic::AtomicU32::new(0) }
    }

    /// At the start of `frame_run_render_phases`.
    pub(crate) fn run_started(&self) {
        self.after_run.store(2, Ordering::Relaxed);
    }

    /// At a present: whether it folds the frame.
    pub(crate) fn present_folds(&self) -> bool {
        self.after_run.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
    }
}

/// The frame's counters into the line's; the frame began at `began` (the
/// first job's start when not known).
fn fold(began: Option<u64>) {
    let mut line = LINE.lock().unwrap_or_else(|e| e.into_inner());
    line.frames += 1;
    let mut taken: Vec<(usize, Raw)> = Vec::with_capacity(96);
    for (word, touched) in TOUCHED.iter().enumerate() {
        let mut bits = touched.swap(0, Ordering::Relaxed);
        while bits != 0 {
            let slot = word * 64 + bits.trailing_zeros() as usize;
            bits &= bits - 1;
            taken.push((slot, SLOTS[slot].take()));
        }
    }
    let began = began.or_else(|| taken.iter().map(|(_, raw)| raw.first).min()).unwrap_or(u64::MAX);
    for (slot, raw) in &taken {
        line.phases[*slot].add(raw, began);
    }
}

/// A phase's figures per frame over a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PerFrame {
    pub id: usize,
    pub jobs: f64,
    pub lists: f64,
    pub threads: f64,
    pub draws: f64,
    /// Milliseconds.
    pub job_ms: f64,
    pub list_ms: f64,
    pub start_ms: f64,
    pub span_ms: f64,
    pub alone_ms: f64,
}

/// The phases' figures per frame over `frames`, longest span first.
pub(crate) fn per_frame(phases: &[Sums], frames: u64) -> Vec<PerFrame> {
    let n = frames.max(1) as f64;
    let ms = |ns: u64| ns as f64 / 1e6 / n;
    let mut out: Vec<PerFrame> = phases
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.is_empty())
        .map(|(id, s)| PerFrame {
            id,
            jobs: s.jobs as f64 / n,
            lists: s.lists as f64 / n,
            threads: s.threads as f64 / n,
            draws: s.draws as f64 / n,
            job_ms: ms(s.longest_job),
            list_ms: ms(s.longest_list),
            start_ms: ms(s.start),
            span_ms: ms(s.span),
            alone_ms: ms(s.alone),
        })
        .collect();
    out.sort_by(|a, b| b.span_ms.total_cmp(&a.span_ms).then(a.id.cmp(&b.id)));
    out
}

/// The whole-frame figures of a line (times in nanoseconds, summed over
/// its frames, but the longest wait).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Totals {
    pub frames: u64,
    pub run: u64,
    pub wait: u64,
    pub wait_max: u64,
    pub jobs: u64,
    pub alone: u64,
    /// [`WAITS`]: waited, waits, waited in jobs, longest.
    pub waits: [u64; 4],
}

/// The line, from its totals, the passes by phase (`None`: in no phase
/// job) and its phases' figures.
pub(crate) fn text(t: &Totals, passes: &[(Option<usize>, u32)], phases: &[PerFrame]) -> String {
    use std::fmt::Write as _;
    let n = t.frames.max(1) as f64;
    let ms = |ns: u64| ns as f64 / 1e6 / n;
    let parallel = if t.run == 0 { 0.0 } else { t.jobs as f64 / t.run as f64 };
    let mut s = format!(
        "phase stats per frame over {} frames: render thread {:.2} ms in run_phases, {:.2} ms waiting (longest {:.2}); \
         jobs {:.2} ms ({parallel:.2} busy on average), one busy {:.2} ms; heap pass wait {:.3} ms ({:.1} waits, {:.3} ms in jobs, \
         longest {:.2}); view pass taken in",
        t.frames,
        ms(t.run),
        ms(t.wait),
        t.wait_max as f64 / 1e6,
        ms(t.jobs),
        ms(t.alone),
        ms(t.waits[0]),
        t.waits[1] as f64 / n,
        ms(t.waits[2]),
        t.waits[3] as f64 / 1e6,
    );
    for (i, (phase, passes)) in passes.iter().enumerate() {
        let comma = if i == 0 { "" } else { "," };
        let _ = match phase {
            Some(phase) => write!(s, "{comma} [{phase}] {passes}"),
            None => write!(s, "{comma} [-] {passes}"),
        };
    }
    if passes.is_empty() {
        s.push_str(" none");
    }
    s.push_str("; phases by span (jobs/lists/threads/draws, longest job/list, start+span, one busy, ms):");
    for p in phases {
        let _ = write!(
            s,
            " [{}] {:.1}/{:.1}/{:.1}/{:.0} {:.2}/{:.2} {:.2}+{:.2} {:.2};",
            p.id, p.jobs, p.lists, p.threads, p.draws, p.job_ms, p.list_ms, p.start_ms, p.span_ms, p.alone_ms
        );
    }
    if s.ends_with(';') {
        s.pop();
    }
    s
}

/// With the frame line every five seconds: the line of the frames folded
/// since the last, which starts the next.
pub(crate) fn report() {
    if !on() {
        return;
    }
    let (frames, phases) = {
        let mut line = LINE.lock().unwrap_or_else(|e| e.into_inner());
        let phases = per_frame(&line.phases, line.frames);
        let frames = std::mem::take(&mut line.frames);
        line.phases = [NONE; PHASES];
        (frames, phases)
    };
    let take = |a: &AtomicU64| a.swap(0, Ordering::Relaxed);
    let totals = Totals {
        frames,
        run: take(&RUN[0]),
        wait: take(&RUN[1]),
        wait_max: take(&RUN[2]),
        jobs: take(&ALL_JOBS),
        alone: take(&ALL_ALONE),
        waits: WAITS.each_ref().map(take),
    };
    let mut passes: Vec<(Option<usize>, u32)> = PASSES
        .iter()
        .enumerate()
        .map(|(i, n)| (i.checked_sub(1), n.swap(0, Ordering::Relaxed)))
        .filter(|&(_, n)| n != 0)
        .collect();
    passes.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    if frames == 0 {
        tracing::info!("phase stats: no frame recorded since the last line");
        return;
    }
    tracing::info!("{}", text(&totals, &passes, &phases));
    crate::betweenruns::report(frames);
    crate::phasework::report(frames);
    crate::deferrec::report(frames);
    crate::draw::constonce::report(frames);
    crate::draw::omdedup::report(frames);
    crate::draw::targetviews::report(frames);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs (time, enter) events through [`step`]: the time of only one
    /// busy.
    fn alone_of(events: &[(u64, bool)]) -> u64 {
        let mut state = 0;
        let mut alone = 0;
        for &(at, enter) in events {
            let (next, add) = step(state, at, enter);
            state = next;
            alone += add;
        }
        alone
    }

    /// Runs events through a [`FrameEnd`]: `r` a whole
    /// `frame_run_render_phases` (its end always folds), `s` its start and
    /// `e` its end apart, `p` a present. The frames folded.
    fn folds_of(events: &str) -> u32 {
        let end = FrameEnd::new();
        let mut folds = 0;
        for c in events.chars() {
            match c {
                'r' => {
                    end.run_started();
                    folds += 1;
                }
                's' => end.run_started(),
                'e' => folds += 1,
                'p' => folds += u32::from(end.present_folds()),
                _ => unreachable!(),
            }
        }
        folds
    }

    #[test]
    fn a_frame_both_paths_see_ends_once() {
        assert_eq!(folds_of("rp"), 1);
        assert_eq!(folds_of("rprprp"), 3);
        // A present while the run is under way does not fold it a second time.
        assert_eq!(folds_of("spe"), 1);
        // Presents that come late, two between two starts.
        assert_eq!(folds_of("rspperrpp"), 4);
        assert_eq!(folds_of("sepsesppeseppsepp"), 5);
    }

    #[test]
    fn presents_alone_count_frames() {
        assert_eq!(folds_of("ppp"), 3);
        // Loading ran the phases, then the title stopped calling them: from
        // the second present without.
        assert_eq!(folds_of("rprpppp"), 4);
    }

    #[test]
    fn one_job_alone_all_along() {
        assert_eq!(alone_of(&[(100, true), (350, false)]), 250);
    }

    #[test]
    fn overlapping_jobs_count_only_the_single_stretches() {
        // A 0..100, B 40..160, C 60..80: one busy 0..40 and 100..160.
        let events = [(0, true), (40, true), (60, true), (80, false), (100, false), (160, false)];
        assert_eq!(alone_of(&events), 40 + 60);
    }

    #[test]
    fn a_gap_with_none_busy_is_not_alone() {
        let events = [(0, true), (10, false), (50, true), (70, false)];
        assert_eq!(alone_of(&events), 10 + 20);
    }

    #[test]
    fn step_packs_busy_and_since() {
        let (s, a) = step(0, 1_000, true);
        assert_eq!((s & 0xFF, s >> 8, a), (1, 1_000, 0));
        let (s, a) = step(s, 1_500, true);
        assert_eq!((s & 0xFF, a), (2, 500));
        let (s, a) = step(s, 1_700, false);
        assert_eq!((s & 0xFF, s >> 8, a), (1, 1_700, 0));
        // An end with none busy (a job started before the counters) stays at 0.
        let (s, a) = step(0, 5, false);
        assert_eq!((s, a), (0, 0));
    }

    #[test]
    fn step_saturates_the_busy_count() {
        let full = (7u64 << 8) | 0xFF;
        let (s, a) = step(full, 9, true);
        assert_eq!((s & 0xFF, a), (0xFF, 0));
    }

    #[test]
    fn shared_step_matches_the_pure_one() {
        let state = AtomicU64::new(0);
        assert_eq!(step_shared(&state, 10, true), 0);
        assert_eq!(step_shared(&state, 25, false), 15);
        assert_eq!(state.load(Ordering::Relaxed) & 0xFF, 0);
    }

    #[test]
    fn span_needs_a_start_and_an_end_after_it() {
        assert_eq!(span(100, 400), 300);
        assert_eq!(span(u64::MAX, 400), 0);
        assert_eq!(span(500, 0), 0);
    }

    #[test]
    fn sums_add_frames_and_count_threads() {
        let mut sums = Sums::default();
        let raw = Raw {
            jobs: 3,
            lists: 2,
            draws: 40,
            threads: 0b1011,
            longest_job: 7,
            longest_list: 5,
            first: 10,
            last: 30,
            alone: 4,
        };
        sums.add(&raw, 4);
        sums.add(&Raw { first: u64::MAX, ..Raw::default() }, 4);
        assert_eq!(
            sums,
            Sums { jobs: 3, lists: 2, draws: 40, threads: 3, longest_job: 7, longest_list: 5, start: 6, span: 20, alone: 4 }
        );
    }

    #[test]
    fn per_frame_divides_and_orders_by_span() {
        let mut phases = [Sums::default(); 8];
        phases[2] = Sums { jobs: 10, lists: 4, draws: 1000, threads: 6, longest_job: 2_000_000, longest_list: 0, start: 1_000_000, span: 4_000_000, alone: 1_000_000 };
        phases[5] = Sums { jobs: 2, span: 8_000_000, ..Sums::default() };
        let out = per_frame(&phases, 2);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].id, 5);
        assert_eq!(out[0].span_ms, 4.0);
        let p = out[1];
        assert_eq!((p.id, p.jobs, p.lists, p.threads, p.draws), (2, 5.0, 2.0, 3.0, 500.0));
        assert_eq!((p.job_ms, p.start_ms, p.span_ms, p.alone_ms), (1.0, 0.5, 2.0, 0.5));
    }

    #[test]
    fn run_wait_is_the_time_not_in_own_jobs() {
        assert_eq!(run_wait(10_000, 3_000), 7_000);
        assert_eq!(run_wait(1_000, 3_000), 0);
    }

    #[test]
    fn the_line_reads() {
        let totals = Totals {
            frames: 2,
            run: 20_000_000,
            wait: 16_000_000,
            wait_max: 9_000_000,
            jobs: 40_000_000,
            alone: 6_000_000,
            waits: [2_000_000, 6, 2_000_000, 800_000],
        };
        let phases = [PerFrame {
            id: 22,
            jobs: 6.0,
            lists: 4.0,
            threads: 3.0,
            draws: 812.0,
            job_ms: 1.4,
            list_ms: 1.1,
            start_ms: 3.5,
            span_ms: 1.92,
            alone_ms: 0.6,
        }];
        assert_eq!(
            text(&totals, &[(Some(62), 98), (None, 2)], &phases),
            "phase stats per frame over 2 frames: render thread 10.00 ms in run_phases, 8.00 ms waiting (longest 9.00); \
             jobs 20.00 ms (2.00 busy on average), one busy 3.00 ms; heap pass wait 1.000 ms (3.0 waits, 1.000 ms in jobs, \
             longest 0.80); view pass taken in [62] 98, [-] 2; phases by span \
             (jobs/lists/threads/draws, longest job/list, start+span, one busy, ms): [22] 6.0/4.0/3.0/812 1.40/1.10 3.50+1.92 0.60"
        );
    }

    #[test]
    fn the_timed_lock_hands_the_guard() {
        let m = Mutex::new(5);
        *lock(&m) += 1;
        assert_eq!(*m.lock().unwrap(), 6);
    }
}
