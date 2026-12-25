//! How evenly the look camera gets the mouse's motion, one line of the log for each minute with the mouse moving
//! (the first after ten seconds of it).
//!
//! A hand that turns the mouse steadily gives each ask of the camera about as many counts as the one before. An ask that
//! finds none between two that find many is a camera that stood still for a frame and then turned twice as far: the look
//! jerks, however even the frames are. The line says how many such asks there were, how much the counts changed from
//! one ask to the next, and on which threads the title asks for its camera and empties its window.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

/// The mouse's reports taken so far, and the thread that took the last one.
static REPORTS: AtomicU64 = AtomicU64::new(0);
static TAKEN_ON: AtomicU32 = AtomicU32::new(0);
/// The thread the game's window has its messages taken on.
static WINDOW_ON: AtomicU32 = AtomicU32::new(0);

/// A report of the mouse's motion was taken on this thread.
pub(crate) fn reported() {
    REPORTS.fetch_add(1, Relaxed);
    TAKEN_ON.store(this_thread(), Relaxed);
}

/// The game's window had a message about the mouse taken on this thread.
pub(crate) fn window_emptied() {
    WINDOW_ON.store(this_thread(), Relaxed);
}

fn this_thread() -> u32 {
    #[cfg(windows)]
    // SAFETY: a plain query.
    return unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    #[cfg(not(windows))]
    0
}

/// Counts an ask must find on both sides of one that found none, for that one to be a stop of the camera and not of a
/// slow hand.
const MOVING: u64 = 4;
/// The time with the mouse moving that the first line covers, and the others (µs).
const FIRST_US: u64 = 10_000_000;
const MORE_US: u64 = 60_000_000;
/// Longer between two asks is not mouse look.
const APART_US: u64 = 1_000_000;

/// The asks of the camera with the mouse moving, since the last line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Steps {
    pub(super) asks: u64,
    us: u64,
    counts: u64,
    /// The changes of the counts from one ask to the next, added up.
    changes: u64,
    /// The asks that found nothing between two that found [`MOVING`] or more.
    pub(super) stops: u64,
    reports: u64,
    /// The counts of the last two asks, the later first; when the last was, and the reports by then.
    last: [u64; 2],
    last_us: u64,
    last_reports: u64,
    lines: u64,
}

impl Steps {
    pub(super) const fn new() -> Self {
        Self { asks: 0, us: 0, counts: 0, changes: 0, stops: 0, reports: 0, last: [0; 2], last_us: 0, last_reports: 0, lines: 0 }
    }

    /// The camera was asked for at `now_us` and got `counts` of the mouse, `reports` of it taken so far. What the line
    /// says, when one is due.
    pub(super) fn ask(&mut self, now_us: u64, counts: u64, reports: u64) -> Option<Self> {
        let us = now_us.saturating_sub(std::mem::replace(&mut self.last_us, now_us));
        let of_it = reports.saturating_sub(std::mem::replace(&mut self.last_reports, reports));
        let [one, two] = self.last;
        self.last = [counts, one];
        if us >= APART_US {
            self.last = [counts, 0];
            return None;
        }
        if counts == 0 && one == 0 {
            return None;
        }
        self.asks += 1;
        self.us += us;
        self.counts += counts;
        self.changes += counts.abs_diff(one);
        self.reports += of_it;
        self.stops += u64::from(one == 0 && counts >= MOVING && two >= MOVING);
        if self.us < if self.lines == 0 { FIRST_US } else { MORE_US } {
            return None;
        }
        let line = *self;
        *self = Self { last: self.last, last_us: now_us, last_reports: reports, lines: self.lines + 1, ..Self::new() };
        Some(line)
    }

    /// How much the counts changed from one ask to the next, in % of the counts themselves.
    pub(super) fn change(&self) -> u64 {
        self.changes * 100 / self.counts.max(1)
    }

    pub(super) fn say(&self) {
        let (taken, window) = (TAKEN_ON.load(Relaxed), WINDOW_ON.load(Relaxed));
        tracing::info!(
            asks = self.asks,
            stops = self.stops,
            change_percent = self.change(),
            ask_ms = format_args!("{:.2}", self.us as f64 / 1e3 / self.asks.max(1) as f64),
            reports_a_second = self.reports * 1_000_000 / self.us.max(1),
            taken = if taken == window { "with the game's window, once a frame" } else { "as they come, on a thread of their own" },
            camera_thread = this_thread(),
            window_thread = window,
            "mouse camera: {} s of the mouse turning the view; stops: asks that found no motion between two that did",
            self.us / 1_000_000,
        );
    }
}

/// The reports taken so far ([`reported`]).
pub(super) fn reports() -> u64 {
    REPORTS.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ask_without_motion_between_two_with_it_is_a_stop() {
        let mut steps = Steps::new();
        let mut now = 0;
        let mut asks = |steps: &mut Steps, counts: &[u64]| {
            for &c in counts {
                now += 16_667;
                assert_eq!(steps.ask(now, c, 0), None);
            }
        };
        asks(&mut steps, &[10, 10, 0, 20, 10]);
        assert_eq!((steps.stops, steps.asks), (1, 5));
        // A slow hand's, one at a time; the mouse at rest; and a hand that stops.
        asks(&mut steps, &[1, 0, 1, 0, 1]);
        assert_eq!(steps.stops, 1);
        let before = steps.asks;
        asks(&mut steps, &[0, 0, 0, 0]);
        assert_eq!((steps.stops, steps.asks), (1, before + 1));
        asks(&mut steps, &[9, 0, 0, 9]);
        assert_eq!(steps.stops, 1);
    }

    #[test]
    fn a_line_comes_after_ten_seconds_of_motion_then_every_minute_and_begins_anew() {
        let mut steps = Steps::new();
        let mut lines = Vec::new();
        let (mut now, mut reports) = (0, 0);
        for n in 0..9_000u64 {
            now += 10_000;
            reports += 10;
            // (The camera is not asked for in a menu; the time in it is no mouse look.)
            if n == 500 {
                now += 30_000_000;
            }
            if let Some(line) = steps.ask(now, 10 + n % 2, reports) {
                lines.push(line);
            }
        }
        assert_eq!(lines.iter().map(|l| (l.us, l.stops)).collect::<Vec<_>>(), [(FIRST_US, 0), (MORE_US, 0)]);
        assert_eq!(lines[1].asks, 6_000);
        assert_eq!(lines[1].reports, 60_000);
        assert_eq!(lines[1].change(), 9);
    }
}
