//! How old a frame is when its present is over and when the card is through with it, by NVIDIA's driver itself
//! (`NvAPI_D3D_GetLatency`): a line in the log every ten seconds, so that two runs can be compared without an overlay.
//!
//! The driver keeps the times of the last 64 frames whose marks it was given. They are read once in [`EVERY`] presents,
//! so that none is missed, and cost a copy of 15 KiB. Counted are the frames that a tick of the game began and that the
//! card is through with. What the screen takes after that is not in it, nor what an input waits before the tick.

use std::ffi::c_void;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// `NvAPI_D3D_GetLatency`'s number for `nvapi_QueryInterface`.
pub const GET_LATENCY: u32 = 0x1A58_7F9C;

/// The driver's times of one frame, in microseconds; each pair a beginning and an end.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Report {
    pub frame: u64,
    pub input: u64,
    pub simulation: [u64; 2],
    pub submit: [u64; 2],
    pub present: [u64; 2],
    pub driver: [u64; 2],
    pub queue: [u64; 2],
    pub card: [u64; 2],
    /// What the card worked in between.
    pub worked: u32,
    /// From the end of the frame before to this one's.
    pub each: u32,
    rest: [u8; 120],
}

/// `NV_LATENCY_RESULT_PARAMS_V1`: the newest frame last.
#[repr(C)]
pub struct Reports {
    version: u32,
    reports: [Report; KEPT],
    rest: [u8; 32],
}

const KEPT: usize = 64;
const EVERY: u32 = 48;
const LINE_EVERY: Duration = Duration::from_secs(10);
/// Fewer frames than this make no line, and more than that many no better one.
const FEWEST: usize = 30;
const MOST: usize = 8192;

const _: () = assert!(
    size_of::<Report>() == 240
        && std::mem::offset_of!(Report, worked) == 112
        && std::mem::offset_of!(Reports, reports) == 8
        && size_of::<Reports>() == 15_400
        && (EVERY as usize) < KEPT
);

/// `NvAPI_D3D_GetLatency`, with the device it is about.
pub type GetLatency = unsafe extern "C" fn(*mut c_void, *mut Reports) -> i32;

impl Report {
    const NONE: Report = Report {
        frame: 0,
        input: 0,
        simulation: [0; 2],
        submit: [0; 2],
        present: [0; 2],
        driver: [0; 2],
        queue: [0; 2],
        card: [0; 2],
        worked: 0,
        each: 0,
        rest: [0; 120],
    };

    /// The times that go into the line; none where one is missing or they are not of one frame.
    fn times(&self) -> Option<[u32; TIMES]> {
        const SECOND: u64 = 1_000_000;
        let began = self.simulation[0];
        let since = |at: u64| at.checked_sub(began).filter(|&t| t > 0 && t < SECOND);
        let long = |[from, to]: [u64; 2]| if from == 0 { 0 } else { to.saturating_sub(from).min(SECOND) };
        if began == 0 {
            return None;
        }
        Some([since(self.present[1])?, since(self.card[1])?, long(self.simulation), long(self.submit), u64::from(self.worked).min(SECOND)].map(|t| t as u32))
    }
}

/// From the tick's beginning until the present is over and until the card is through; the simulation, the submission,
/// what the card worked.
const TIMES: usize = 5;

/// The frames since the last line.
pub struct Watch {
    seen: u64,
    until: u32,
    since: Option<Instant>,
    times: [Vec<u32>; TIMES],
    /// Here and not on the stack of the thread that presents, which is the game's.
    all: Reports,
}

/// The newest frames' middle time until the card is through, in microseconds, and when it was read: for the F3 panel.
static NEWEST: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
/// Past this it is of a game that no longer presents, or of a mode that was turned off.
const NEWEST_FOR: Duration = Duration::from_secs(3);

/// How old a frame is now when the card is through with it, in ms; none where the driver does not say.
pub fn newest() -> Option<f64> {
    let newest = *NEWEST.lock().unwrap_or_else(PoisonError::into_inner);
    newest.filter(|(at, _)| at.elapsed() < NEWEST_FOR).map(|(_, us)| f64::from(us) / 1000.0)
}

impl Default for Watch {
    fn default() -> Self {
        Self::new()
    }
}

impl Watch {
    pub const fn new() -> Watch {
        let all = Reports { version: 0, reports: [Report::NONE; KEPT], rest: [0; 32] };
        Watch { seen: 0, until: EVERY, since: None, times: [const { Vec::new() }; TIMES], all }
    }

    /// Frame `frame` was presented at `now`. `ask` gets the driver's reports, 0 where it gave them. The line, if one is
    /// due.
    pub fn presented(&mut self, frame: u64, now: Instant, ask: impl FnOnce(&mut Reports) -> i32) -> Option<String> {
        self.until -= 1;
        if self.until > 0 {
            return None;
        }
        self.until = EVERY;
        self.all.version = size_of::<Reports>() as u32 | 1 << 16;
        self.all.reports.fill(Report::NONE);
        if ask(&mut self.all) == 0 {
            if let Some(us) = self.takes(frame) {
                *NEWEST.lock().unwrap_or_else(PoisonError::into_inner) = Some((now, us));
            }
        }
        let since = *self.since.get_or_insert(now);
        if now.saturating_duration_since(since) < LINE_EVERY {
            return None;
        }
        self.since = Some(now);
        self.line(now.saturating_duration_since(since))
    }

    /// The middle one's time until the card is through, of the frames that are new. (A frame above `presented` is another
    /// program's: an overlay in the game marks its own.)
    fn takes(&mut self, presented: u64) -> Option<u32> {
        let before = self.seen;
        let (mut new, mut count) = ([0; KEPT], 0);
        for r in self.all.reports.iter().filter(|r| r.frame > before && r.frame <= presented) {
            let Some(times) = r.times() else { continue };
            self.seen = self.seen.max(r.frame);
            new[count] = times[1];
            count += 1;
            if self.times[0].len() < MOST {
                self.times.iter_mut().zip(times).for_each(|(all, t)| all.push(t));
            }
        }
        let new = &mut new[..count];
        new.sort_unstable();
        new.get(count / 2).copied()
    }

    fn line(&mut self, over: Duration) -> Option<String> {
        let frames = self.times[0].len();
        let [present, card, simulation, submit, worked] = self.times.each_mut().map(|all| {
            all.sort_unstable();
            let at = |part: usize| all.get(all.len().saturating_sub(1) * part / 100).map_or(0.0, |&t| f64::from(t) / 1000.0);
            let found = [at(50), at(95)];
            all.clear();
            found
        });
        (frames >= FEWEST).then(|| {
            format!(
                "latency by the driver, {frames} frames in {:.0} s: from a tick's beginning until its present is over {:.1} ms (95 of 100 under {:.1}), until the card is through {:.1} ms (95 of 100 under {:.1}); in that the simulation {:.1}, the submission {:.1}, the card's work {:.1}",
                over.as_secs_f64(), present[0], present[1], card[0], card[1], simulation[0], submit[0], worked[0]
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(frame: u64, began: u64) -> Report {
        Report {
            frame,
            simulation: [began, began + 6_000],
            submit: [began + 5_000, began + 13_000],
            present: [began + 13_500, began + 14_000],
            card: [began + 9_000, began + 22_000],
            worked: 11_000,
            ..Report::NONE
        }
    }

    #[test]
    fn a_frame_without_all_its_times_is_not_counted() {
        assert_eq!(report(1, 100).times(), Some([14_000, 22_000, 6_000, 8_000, 11_000]));
        assert_eq!(report(1, 0).times(), None, "no tick began it");
        assert_eq!(Report { card: [0; 2], ..report(1, 100) }.times(), None, "the card is not through");
        assert_eq!(Report { present: [5, 50], ..report(1, 100) }.times(), None, "times of two frames");
        assert_eq!(Report { card: [100, 2_000_000], ..report(1, 100) }.times(), None, "a pause");
    }

    #[test]
    fn every_frame_counts_once_and_others_marks_do_not() {
        let mut watch = Watch::new();
        let all: Vec<_> = (1..=64).map(|n| report(n, n * 16_000)).collect();
        watch.all.reports[..40].copy_from_slice(&all[..40]);
        assert_eq!(watch.takes(40), Some(22_000));
        watch.all.reports.copy_from_slice(&all);
        watch.all.reports[45..].iter_mut().for_each(|r| r.card[1] += 5_000);
        assert_eq!(watch.takes(60), Some(27_000), "the middle one of the new ones alone");
        assert_eq!(watch.takes(60), None);
        assert_eq!((watch.times[0].len(), watch.seen), (60, 60));
        watch.all.reports[0] = report(900, 1);
        watch.takes(60);
        assert_eq!(watch.seen, 60);
    }

    #[test]
    fn a_line_comes_every_ten_seconds_and_says_the_middle_frame() {
        let mut watch = Watch::new();
        let begin = Instant::now();
        let mut asked = 0;
        let mut lines = Vec::new();
        for n in 1..=1300u64 {
            let line = watch.presented(n, begin + Duration::from_millis(n * 16), |all| {
                asked += 1;
                assert_eq!(all.version, 0x1_3C28);
                for (to, frame) in all.reports.iter_mut().zip(n.saturating_sub(65) + 1..n) {
                    *to = report(frame, frame * 16_000);
                }
                0
            });
            lines.extend(line);
        }
        assert_eq!(asked, 1300 / EVERY);
        assert_eq!(lines.len(), 1, "{lines:?}");
        let [line] = &lines[..] else { unreachable!() };
        assert!(line.contains("present is over 14.0 ms") && line.contains("through 22.0 ms"), "{line}");
        assert_eq!(newest(), Some(22.0));
        // A driver that refuses: no line, and no harm.
        let mut watch = Watch::new();
        assert!((1..=2000u64).all(|n| watch.presented(n, begin + Duration::from_millis(n * 16), |_| -1).is_none()));
    }
}
