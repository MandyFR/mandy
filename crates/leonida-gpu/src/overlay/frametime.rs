//! Frame times as a distribution, not only a mean, so that stalls show: every
//! presented frame's time goes in, and with the frame line, every five
//! seconds, one line gives the median, the 95th and 99th percentiles, the
//! longest frame and how many took over 100 ms and over a second, beside what
//! stalls frames: host pipelines queued and made a second, and the commit the
//! system has left. The F3 panel (`super::panel`) shows the last one.

use std::time::Instant;

/// Frame times kept for the percentiles of one line (about 13 s at 300 fps);
/// past it the counts and the longest frame stay exact.
const KEPT: usize = 4096;

/// The times of the frames since the last [`FrameTimes::take`], in ms.
#[derive(Default)]
pub(crate) struct FrameTimes {
    ms: Vec<f32>,
    frames: u32,
    longest: f32,
    over_100: u32,
    over_1s: u32,
}

/// What [`FrameTimes::take`] gives back, in ms. The percentiles are nearest
/// rank: a value some frame took, such that that share of frames took as
/// long or less.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Summary {
    pub(crate) frames: u32,
    pub(crate) p50: f32,
    pub(crate) p95: f32,
    pub(crate) p99: f32,
    pub(crate) longest: f32,
    pub(crate) over_100: u32,
    pub(crate) over_1s: u32,
}

impl FrameTimes {
    pub(crate) fn push(&mut self, ms: f32) {
        self.frames += 1;
        self.longest = self.longest.max(ms);
        self.over_100 += u32::from(ms > 100.0);
        self.over_1s += u32::from(ms > 1000.0);
        if self.ms.len() < KEPT {
            self.ms.push(ms);
        }
    }

    /// The frames since the last call (none: `None`), and a fresh start.
    pub(crate) fn take(&mut self) -> Option<Summary> {
        if self.frames == 0 {
            return None;
        }
        self.ms.sort_unstable_by(f32::total_cmp);
        let n = self.ms.len();
        // Nearest rank, in whole numbers: the ceil(p * n / 100)-th time.
        let at = |percent: usize| self.ms[(percent * n).div_ceil(100).clamp(1, n) - 1];
        let summary = Summary {
            frames: self.frames,
            p50: at(50),
            p95: at(95),
            p99: at(99),
            longest: self.longest,
            over_100: self.over_100,
            over_1s: self.over_1s,
        };
        self.ms.clear();
        (self.frames, self.longest, self.over_100, self.over_1s) = (0, 0.0, 0, 0);
        Some(summary)
    }
}

/// One line's numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Stalls {
    pub(crate) times: Summary,
    /// Host pipelines queued and not made yet.
    pub(crate) queued: u64,
    pub(crate) made_per_s: f64,
    pub(crate) commit_left_gb: f64,
}

/// The last line's numbers, for the panel.
pub(crate) static LAST: std::sync::Mutex<Option<Stalls>> = std::sync::Mutex::new(None);

/// The last line's numbers, once there is one.
pub(crate) fn last() -> Option<Stalls> {
    *LAST.lock().unwrap_or_else(|e| e.into_inner())
}

/// The frame meter's part (`crate::host`'s): frame times, and the total the
/// next line counts from.
pub(crate) struct Meter {
    times: FrameTimes,
    last: Option<Instant>,
    since: Instant,
    made: u64,
}

impl Meter {
    /// From the host pipelines `made` so far, so that the first line counts
    /// only what came after.
    pub(crate) fn new(made: u64) -> Meter {
        Meter {
            times: FrameTimes::default(),
            last: None,
            since: Instant::now(),
            made,
        }
    }

    /// A frame was presented at `now`.
    pub(crate) fn presented(&mut self, now: Instant) {
        if let Some(last) = self.last.replace(now) {
            self.times
                .push(now.saturating_duration_since(last).as_secs_f32() * 1000.0);
        }
    }

    /// Logs the line, from `made` host pipelines since the start and
    /// `queued` now; the commit left is the system's now.
    pub(crate) fn line(&mut self, queued: u64, made: u64) {
        let Some(times) = self.times.take() else {
            return;
        };
        let now = Instant::now();
        let seconds = (now - self.since).as_secs_f64().max(1e-3);
        let stalls = Stalls {
            times,
            queued,
            made_per_s: made.saturating_sub(self.made) as f64 / seconds,
            commit_left_gb: super::facts::memory()
                .map_or(0.0, |[_, _, commit]| super::facts::gb(commit)),
        };
        (self.since, self.made) = (now, made);
        tracing::info!(
            "frame times over {seconds:.1} s, {} frames: median {:.1} ms, 95th percentile {:.1}, 99th {:.1}, longest {:.1}; \
             {} over 100 ms, {} over 1 s; host pipelines {queued} queued, {:.1} made a second; commit left \
             {:.1} GB",
            times.frames,
            times.p50,
            times.p95,
            times.p99,
            times.longest,
            times.over_100,
            times.over_1s,
            stalls.made_per_s,
            stalls.commit_left_gb
        );
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(stalls);
    }
}

#[cfg(test)]
mod tests {
    use super::FrameTimes;

    #[test]
    fn frame_times_give_percentiles_counts_and_the_longest() {
        let mut t = FrameTimes::default();
        assert_eq!(t.take(), None, "no frame, no line");
        // 98 smooth frames, one hitch and one stall.
        for _ in 0..98 {
            t.push(10.0);
        }
        t.push(150.0);
        t.push(2000.0);
        let s = t.take().unwrap();
        assert_eq!(
            (s.frames, s.p50, s.p95, s.longest),
            (100, 10.0, 10.0, 2000.0)
        );
        assert_eq!(s.p99, 150.0, "the 99th of 100 frames is the second longest");
        assert_eq!((s.over_100, s.over_1s), (2, 1));
        assert_eq!(t.take(), None, "taking starts afresh");
    }

    #[test]
    fn percentiles_are_nearest_rank_without_float_rounding() {
        let mut t = FrameTimes::default();
        for ms in 1..=20 {
            t.push(ms as f32);
        }
        let s = t.take().unwrap();
        // ceil(0.95 * 20) = 19, ceil(0.99 * 20) = 20, ceil(0.5 * 20) = 10.
        assert_eq!((s.p50, s.p95, s.p99), (10.0, 19.0, 20.0));
        for ms in 1..=100 {
            t.push(ms as f32);
        }
        let s = t.take().unwrap();
        assert_eq!((s.p50, s.p95, s.p99), (50.0, 95.0, 99.0));
    }

    #[test]
    fn past_the_kept_times_the_counts_stay_exact() {
        let mut t = FrameTimes::default();
        for _ in 0..super::KEPT {
            t.push(16.0);
        }
        for _ in 0..10 {
            t.push(1500.0);
        }
        let s = t.take().unwrap();
        assert_eq!(s.frames as usize, super::KEPT + 10);
        assert_eq!((s.over_100, s.over_1s, s.longest), (10, 10, 1500.0));
    }
}
