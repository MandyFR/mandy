//! What the render thread stands for between two runs of its phases, with
//! [`crate::phasestats`]' line (`LEONIDA_PHASE_STATS=1`, nothing otherwise).
//!
//! The title's frame goes through three threads: its update thread runs a tick,
//! waits for the render thread, builds the frame's draws and flips the frame
//! heaps; the render thread posts the frame's token, runs the phases and hands
//! their lists on; its submit thread gives the lists to the queues and
//! presents. The time outside `frame_run_render_phases` is on no phase's
//! account and in no job, so none of the phases' figures say what it is.
//!
//! The line says how long after the phases' end the update thread flipped and
//! the token was posted, and how much of the title's queue calls and presents
//! fell in that time: whether the submission is something the render thread
//! stands for, or runs beside it. The flip is made with the render thread idle
//! and right before it is told to go on, so what the layer does in it (the fed
//! heap's last ranges of the frame, `crate::heapfeed`) is said apart. Who is
//! where meanwhile is asked by `LEONIDA_PHASE_SAMPLE` ([`Who`]).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use crate::phasestats::{now, on};

/// What happens on the way from a run's end to the next one's start.
#[derive(Clone, Copy)]
#[repr(usize)]
enum Mark {
    /// The update thread flipped the frame heaps: a frame is built.
    Flip,
    /// The render thread posted the frame's token.
    Token,
}

const MARKS: usize = 2;

/// A thread of the title's frame, for who asks where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    /// The render thread outside `frame_run_render_phases`.
    Between,
    /// The render thread inside it and in no phase of its own: it waits for a
    /// recording thread, or hands lists on.
    Waiting,
    /// The update thread while the render thread is outside its phases.
    Update,
    /// The thread in the title's queue calls and present, while it is in one.
    Submit,
}

/// 0: not known.
static RENDER: AtomicU32 = AtomicU32::new(0);
static UPDATE: AtomicU32 = AtomicU32::new(0);
static SUBMIT: AtomicU32 = AtomicU32::new(0);
/// The thread that submits is in a call now.
static IN_CALL: AtomicBool = AtomicBool::new(false);
/// The render thread is in a phase of its own.
static IN_JOB: AtomicBool = AtomicBool::new(false);
/// The last run's end and the start of the one behind it (0: not begun).
static ENDED: AtomicU64 = AtomicU64::new(0);
static BEGAN: AtomicU64 = AtomicU64::new(0);
/// The first of each mark since [`ENDED`] (0: none yet).
static AT: [AtomicU64; MARKS] = [const { AtomicU64::new(0) }; MARKS];

static SUMS: Sums = Sums::new();

/// Since the last line, in nanoseconds: the times between two runs, how many
/// and the longest; per mark the time from the run's end to it and how many
/// there were; the queue calls' time, and what of it fell between two runs;
/// the layer's part of the flip, the longest and its bytes.
struct Sums {
    between: [AtomicU64; 3],
    to: [[AtomicU64; 2]; MARKS],
    calls: [AtomicU64; 2],
    flip: [AtomicU64; 3],
}

impl Sums {
    const fn new() -> Self {
        Self {
            between: [const { AtomicU64::new(0) }; 3],
            to: [const { [const { AtomicU64::new(0) }; 2] }; MARKS],
            calls: [const { AtomicU64::new(0) }; 2],
            flip: [const { AtomicU64::new(0) }; 3],
        }
    }

    /// A run ended at `ended` and the next began at `began`, the marks between
    /// them `at`.
    fn add(&self, ended: u64, began: u64, at: [u64; MARKS]) {
        let took = began.saturating_sub(ended);
        self.between[0].fetch_add(took, Relaxed);
        self.between[1].fetch_add(1, Relaxed);
        self.between[2].fetch_max(took, Relaxed);
        for (sum, at) in self.to.iter().zip(at) {
            if at >= ended && at <= began {
                sum[0].fetch_add(at - ended, Relaxed);
                sum[1].fetch_add(1, Relaxed);
            }
        }
    }
}

/// What of `[from, to]` lies between a run's end and the next one's start
/// (`began` 0, or before `ended`: it has not begun).
fn between(from: u64, to: u64, ended: u64, began: u64) -> u64 {
    if ended == 0 {
        return 0;
    }
    let until = if began < ended { to } else { to.min(began) };
    until.saturating_sub(from.max(ended))
}

fn thread() -> u32 {
    // SAFETY: a plain query.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

/// The render thread enters `frame_run_render_phases`.
pub(crate) fn run_started(at: u64) {
    RENDER.store(thread(), Relaxed);
    BEGAN.store(at, Relaxed);
    let ended = ENDED.load(Relaxed);
    if ended != 0 {
        SUMS.add(ended, at, AT.each_ref().map(|a| a.load(Relaxed)));
    }
}

/// It leaves.
pub(crate) fn run_ended(at: u64) {
    AT.iter().for_each(|a| a.store(0, Relaxed));
    ENDED.store(at, Relaxed);
}

fn mark(mark: Mark) {
    let _ = AT[mark as usize].compare_exchange(0, now(), Relaxed, Relaxed);
}

/// The title's update thread flips the frame heaps (`crate::reflex`).
pub(crate) fn flipped() {
    if on() {
        UPDATE.store(thread(), Relaxed);
        mark(Mark::Flip);
    }
}

/// The layer's part of the flip, `work`, timed, with the bytes it says it had
/// written (off: `work` alone).
pub fn at_flip(work: impl FnOnce() -> u64) {
    if !on() {
        work();
        return;
    }
    let began = now();
    let bytes = work();
    let took = now().saturating_sub(began);
    SUMS.flip[0].fetch_add(took, Relaxed);
    SUMS.flip[1].fetch_max(took, Relaxed);
    SUMS.flip[2].fetch_add(bytes, Relaxed);
}

/// The title's render thread posts a frame's token.
pub(crate) fn posted() {
    if on() {
        mark(Mark::Token);
    }
}

/// The render thread's own phase begins or is over; another thread's is not
/// looked at.
pub(crate) fn job(begins: bool) {
    if thread() == RENDER.load(Relaxed) {
        IN_JOB.store(begins, Relaxed);
    }
}

/// A queue call or present of the title's, until it goes.
pub(crate) struct Call(u64);

/// The title calls a queue or presents on this thread (`None`: off).
pub(crate) fn call() -> Option<Call> {
    on().then(|| {
        SUBMIT.store(thread(), Relaxed);
        IN_CALL.store(true, Relaxed);
        Call(now())
    })
}

impl Drop for Call {
    fn drop(&mut self) {
        let to = now();
        IN_CALL.store(false, Relaxed);
        SUMS.calls[0].fetch_add(to.saturating_sub(self.0), Relaxed);
        SUMS.calls[1].fetch_add(between(self.0, to, ENDED.load(Relaxed), BEGAN.load(Relaxed)), Relaxed);
    }
}

/// The thread `who` is, while it is where [`Who`] says. No lock and nothing
/// allocated: asked while the thread stands still.
pub fn at(who: Who) -> Option<u32> {
    let between = BEGAN.load(Relaxed) < ENDED.load(Relaxed);
    let (there, thread) = match who {
        Who::Between => (between, &RENDER),
        Who::Waiting => (!between && !IN_JOB.load(Relaxed), &RENDER),
        Who::Update => (between, &UPDATE),
        Who::Submit => (IN_CALL.load(Relaxed), &SUBMIT),
    };
    there.then(|| thread.load(Relaxed)).filter(|&t| t != 0)
}

/// Sums as taken for a line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Taken {
    between: [u64; 3],
    to: [[u64; 2]; MARKS],
    calls: [u64; 2],
    flip: [u64; 3],
}

fn text(t: &Taken, frames: u64, same_thread: Option<bool>) -> String {
    let ms = |ns: u64, n: u64| ns as f64 / 1e6 / n.max(1) as f64;
    let [took, runs, longest] = t.between;
    let to = |mark: Mark, what: &str| {
        let [ns, n] = t.to[mark as usize];
        if n == 0 { format!("{what} not seen") } else { format!("{:.2} ms to {what} (in {:.0} %)", ms(ns, n), n as f64 * 100.0 / runs.max(1) as f64) }
    };
    format!(
        "render thread between its phases, per frame over {frames} frames: {:.2} ms (longest {:.2}): {}, {}; the title's queue calls and \
         present {:.2} ms, on {}, {:.2} ms of them while the render thread was between its phases; the layer's part of the flip {:.3} ms \
         (longest {:.2}) for {:.2} MB",
        ms(took, runs),
        longest as f64 / 1e6,
        to(Mark::Flip, "the update thread's flip"),
        to(Mark::Token, "the frame's token"),
        ms(t.calls[0], frames),
        match same_thread {
            None => "no thread seen",
            Some(true) => "the render thread itself",
            Some(false) => "a thread of their own",
        },
        ms(t.calls[1], frames),
        ms(t.flip[0], frames),
        t.flip[1] as f64 / 1e6,
        t.flip[2] as f64 / 1e6 / frames.max(1) as f64,
    )
}

/// With `phasestats`' line.
pub(crate) fn report(frames: u64) {
    let take = |a: &AtomicU64| a.swap(0, Relaxed);
    let taken = Taken {
        between: SUMS.between.each_ref().map(take),
        to: SUMS.to.each_ref().map(|m| m.each_ref().map(take)),
        calls: SUMS.calls.each_ref().map(take),
        flip: SUMS.flip.each_ref().map(take),
    };
    let (render, submit) = (RENDER.load(Relaxed), SUBMIT.load(Relaxed));
    let same = (render != 0 && submit != 0).then_some(render == submit);
    tracing::info!("{}", text(&taken, frames, same));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_counts_for_what_of_it_falls_between_two_runs() {
        // The run ended at 100 and the next began at 200.
        assert_eq!(between(50, 80, 100, 200), 0, "before");
        assert_eq!(between(50, 130, 100, 200), 30);
        assert_eq!(between(120, 150, 100, 200), 30);
        assert_eq!(between(120, 260, 100, 200), 80);
        assert_eq!(between(210, 260, 100, 200), 0, "in the next run");
        assert_eq!(between(50, 260, 100, 200), 100, "all of it");
        // The next has not begun (the start known is the one before).
        assert_eq!(between(50, 130, 100, 40), 30);
        assert_eq!(between(110, 130, 100, 0), 20);
        assert_eq!(between(110, 130, 0, 0), 0, "no run yet");
    }

    #[test]
    fn a_mark_counts_only_between_the_two_runs() {
        let s = Sums::new();
        s.add(1_000_000, 5_000_000, [4_000_000, 4_500_000]);
        // No flip since the end (0), and a token posted behind the start.
        s.add(10_000_000, 12_000_000, [0, 13_000_000]);
        let read = |a: &AtomicU64| a.load(Relaxed);
        let t = Taken {
            between: s.between.each_ref().map(read),
            to: s.to.each_ref().map(|m| m.each_ref().map(read)),
            calls: [30_000_000, 1_000_000],
            flip: [1_000_000, 700_000, 3_000_000],
        };
        assert_eq!(t.between, [6_000_000, 2, 4_000_000]);
        assert_eq!(t.to, [[3_000_000, 1], [3_500_000, 1]]);
        assert_eq!(
            text(&t, 2, Some(false)),
            "render thread between its phases, per frame over 2 frames: 3.00 ms (longest 4.00): 3.00 ms to the update thread's \
             flip (in 50 %), 3.50 ms to the frame's token (in 50 %); the title's queue calls and present 15.00 ms, on a thread of \
             their own, 0.50 ms of them while the render thread was between its phases; the layer's part of the flip 0.500 ms \
             (longest 0.70) for 1.50 MB"
        );
        assert!(text(&Taken::default(), 0, None).contains("the update thread's flip not seen"));
    }
}
