//! `LEONIDA_PHASE_DELAY=1:4` (off; with `LEONIDA_PHASE_STATS=1`): what a millisecond of one of the title's render phases is
//! worth to the frame, found by making it longer. Written for Leonida.
//!
//! A phase that takes the longest need not be what the frame waits for: the card, the title's update or its
//! submissions may end later whatever the phases do. Two trials took milliseconds off the lighting's thread and
//! the frame rate did not move. Making a phase faster is long work; making it slower is not, and tells the same: here
//! the thread that begins phase 1 spins for 4 ms first, in every second [`WINDOW`] of frames, and the frames with
//! and without are compared window against window, in the same drive. A frame longer by all of the 4 ms waits for
//! that phase; one that is as long as before does not, and nothing taken off the phase will show.
//!
//! What is read is how the frame answers near where it is: a phase the frame does not wait for may still become the
//! longest if enough is added, and one it waits for stops being it once enough is taken off. So the time added should be
//! about what one hopes to take off.
//!
//! `run` in place of a phase's number: the render thread, before it hands the phases out. Several apart by commas
//! (`1:4,11:2`) are added together, in the same windows. Slows the game for half of the time: a measure, no setting.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// Frames with the time added, then as many without.
const WINDOW: u64 = 64;
/// The first frames of a window, which still have some of the one before in the queues.
const SETTLE: u64 = 8;
/// A frame longer than this (ns) is a stall of its own and counts for neither.
const STALL: u64 = 250_000_000;
/// The windows between two lines.
const SAID_EVERY: usize = 8;

/// Where time is added: a phase's number, or the render thread before them ([`RUN`]).
pub(crate) const RUN: usize = usize::MAX;

/// `1:4,run:2.5` as (where, ns). Nothing of a value that does not read so.
fn parse(value: &str) -> Vec<(usize, u64)> {
    let one = |part: &str| {
        let (at, ms) = part.trim().split_once(':')?;
        let at = if at.trim().eq_ignore_ascii_case("run") { RUN } else { at.trim().parse().ok()? };
        let ms: f64 = ms.trim().parse().ok()?;
        (ms > 0.0 && ms <= 50.0).then_some((at, (ms * 1e6) as u64))
    };
    value.split(',').map(one).collect::<Option<_>>().unwrap_or_default()
}

fn asked() -> &'static [(usize, u64)] {
    static ASKED: OnceLock<Vec<(usize, u64)>> = OnceLock::new();
    ASKED.get_or_init(|| {
        let Ok(value) = std::env::var("LEONIDA_PHASE_DELAY") else { return Vec::new() };
        let asked = parse(&value);
        if asked.is_empty() {
            tracing::warn!(value, "LEONIDA_PHASE_DELAY: takes a phase and milliseconds up to 50, as 1:4 or run:2; off");
        } else {
            tracing::info!(value, "LEONIDA_PHASE_DELAY: every second {WINDOW} frames are made longer, to measure what the frame waits for");
        }
        asked
    })
}

/// Whether the frame now recorded has the time added.
static ADDING: AtomicBool = AtomicBool::new(false);
/// The frames begun: a phase of several jobs waits in the first of a frame alone.
static FRAME: AtomicU64 = AtomicU64::new(0);

/// A job of phase `at` begins on this thread, or the render thread its run.
pub(crate) fn begins(at: usize) {
    if !ADDING.load(Relaxed) {
        return;
    }
    static LAST: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
    let frame = FRAME.load(Relaxed);
    for (&(phase, ns), last) in asked().iter().zip(&LAST) {
        if phase == at && last.swap(frame, Relaxed) != frame {
            let until = std::time::Instant::now() + std::time::Duration::from_nanos(ns);
            while std::time::Instant::now() < until {
                std::hint::spin_loop();
            }
        }
    }
}

/// The frames' lengths by window: the sum and count of the one going on, and of each pair (without, with) that ended the
/// difference of their means (ms) and those means.
#[derive(Default)]
struct Compared {
    began: Option<u64>,
    frames: u64,
    window: (u64, u64),
    without: Option<f64>,
    pairs: Vec<(f64, f64)>,
}

impl Compared {
    /// A frame begins at `at` (ns): whether it has the time added, and whether a pair of windows ended.
    fn frame(&mut self, at: u64) -> (bool, bool) {
        let place = self.frames % WINDOW;
        let adding = |frames: u64| frames / WINDOW % 2 == 1;
        if let Some(began) = self.began.replace(at) {
            // The frame that ended is the one before `frames`.
            let (ended, took) = ((self.frames - 1) % WINDOW, at.saturating_sub(began));
            if ended >= SETTLE && took < STALL {
                self.window = (self.window.0 + took, self.window.1 + 1);
            }
        }
        let mut paired = false;
        if place == 0 && self.frames != 0 {
            let (sum, n) = std::mem::take(&mut self.window);
            let mean = (n >= WINDOW / 2).then(|| sum as f64 / n as f64 / 1e6);
            if adding(self.frames - 1) {
                if let (Some(without), Some(with)) = (self.without.take(), mean) {
                    self.pairs.push((without, with));
                    paired = true;
                }
            } else {
                self.without = mean;
            }
        }
        let now = adding(self.frames);
        self.frames += 1;
        (now, paired)
    }
}

/// Over `pairs` of windows: the mean frame without the time, the mean of the differences, and how far off that mean may
/// be (its standard error).
fn answer(pairs: &[(f64, f64)]) -> (f64, f64, f64) {
    let n = pairs.len().max(1) as f64;
    let without = pairs.iter().map(|p| p.0).sum::<f64>() / n;
    let mean = pairs.iter().map(|p| p.1 - p.0).sum::<f64>() / n;
    let spread = pairs.iter().map(|p| (p.1 - p.0 - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0);
    (without, mean, (spread / n).sqrt())
}

/// The render thread enters `frame_run_render_phases` at `at` (ns): a frame begins.
pub(crate) fn frame(at: u64) {
    if asked().is_empty() {
        return;
    }
    static COMPARED: Mutex<Option<Compared>> = Mutex::new(None);
    let mut compared = COMPARED.lock().unwrap_or_else(|e| e.into_inner());
    let c = compared.get_or_insert_with(Compared::default);
    let (adding, paired) = c.frame(at);
    ADDING.store(adding, Relaxed);
    FRAME.fetch_add(1, Relaxed);
    if paired && c.pairs.len().is_multiple_of(SAID_EVERY / 2) {
        let added = asked().iter().map(|a| a.1).sum::<u64>() as f64 / 1e6;
        let (without, mean, off) = answer(&c.pairs);
        tracing::info!(
            "phase delay (LEONIDA_PHASE_DELAY), {} pairs of {WINDOW} frames: {without:.2} ms a frame without; with {added:.1} ms added {mean:+.2} ms \
             (give or take {off:.2}): {:.0} % of what is added shows in the frame",
            c.pairs.len(),
            100.0 * mean / added,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_reads() {
        assert_eq!(parse("1:4"), [(1, 4_000_000)]);
        assert_eq!(parse(" 1:0.5, RUN:2 "), [(1, 500_000), (RUN, 2_000_000)]);
        for wrong in ["", "1", "1:", "1:0", "1:-2", "1:51", "x:2", "1:2;3:4", "1:2,"] {
            assert!(parse(wrong).is_empty(), "{wrong}");
        }
    }

    /// Frames of 30 ms, 3 ms longer with the time added, a stall now and then, and the first frames of a window as those
    /// of the one before: 3 ms are found.
    #[test]
    fn the_windows_give_what_the_time_added_costs() {
        let mut c = Compared::default();
        let (mut at, mut adding, mut before) = (0u64, false, [false; 4]);
        let mut pairs = 0;
        for n in 0..WINDOW * 41 {
            let (now, paired) = c.frame(at);
            assert_eq!(now, n / WINDOW % 2 == 1);
            pairs += usize::from(paired);
            before.rotate_right(1);
            before[0] = adding;
            adding = now;
            // (A frame feels the time added three frames ago.)
            at += if n % 97 == 50 { 600_000_000 } else { 30_000_000 + n % 3 * 100_000 + u64::from(before[2]) * 3_000_000 };
        }
        assert_eq!((pairs, c.pairs.len()), (20, 20));
        let (without, mean, off) = answer(&c.pairs);
        assert!((without - 30.1).abs() < 0.02 && (mean - 3.0).abs() < 0.02 && off < 0.01, "{without} {mean} {off}");
    }

    #[test]
    fn windows_of_stalls_make_no_pair() {
        let mut c = Compared::default();
        for n in 0..WINDOW * 9 {
            c.frame(n * (STALL + 1));
        }
        assert!(c.pairs.is_empty());
        assert_eq!(answer(&[(30.0, 32.0)]), (30.0, 2.0, 0.0));
    }
}
