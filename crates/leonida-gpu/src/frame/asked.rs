//! The interval the title itself asks for, for the steady pacer's clock
//! (`LEONIDA_FRAME_ASKED_INTERVAL`; whose rules these are: `docs/credits.md`,
//! GPL-3.0-or-later). The clock else keeps to the cap whatever the title asks
//! for ([`super::paced`]): a cutscene that asks for 30 frames a second then
//! runs at 60, and the pacer looks at it against a tick that is not the
//! title's own.

use std::time::Duration;

use super::{MAX_CAP, SIXTIETH};

/// A cap changed while the title runs, and the frames it is held against what
/// the title asks for: the title reads the value from before once more, just
/// before it takes the changed one.
#[derive(Clone, Copy)]
struct Live {
    interval: Duration,
    /// The last frame of them.
    until: u64,
    /// The interval before the change, which the title may still ask for;
    /// none where there was none yet.
    stale: Option<Duration>,
}

/// Changed only with the clock locked.
pub(super) struct Asked {
    /// The cap the settings write, where they write one (0 never).
    configured: Option<u32>,
    live: Option<Live>,
    /// What it comes to; none before the title asked.
    interval: Option<Duration>,
}

/// The interval of a cap of `fps` frames a second (not 0), to the nearest
/// microsecond: 8 333 at 120.
pub(super) fn interval_of(fps: u32) -> Duration {
    let fps = u64::from(fps.min(MAX_CAP));
    Duration::from_micros((1_000_000 + fps / 2) / fps)
}

impl Asked {
    pub(super) const fn new() -> Self {
        Self {
            configured: None,
            live: None,
            interval: None,
        }
    }

    pub(super) fn interval(&self) -> Option<Duration> {
        self.interval
    }

    /// The settings are applied at `frame` with the cap `configured` of ours,
    /// else the title's own `title`; before the title's first ask they are
    /// only remembered, and so they are where `changed` says it is the same.
    pub(super) fn cap(&mut self, configured: Option<u32>, title: u32, changed: bool, frame: u64) {
        self.configured = configured;
        if self.interval.is_none() || !changed {
            return;
        }
        let Some(fps) = configured.or(Some(title)).filter(|&f| f > 0) else {
            self.live = None;
            return;
        };
        let interval = interval_of(fps);
        self.live = Some(Live {
            interval,
            until: frame.saturating_add(4),
            stale: self.interval,
        });
        self.interval = Some(interval);
    }

    /// The title asks for `asked_us` at `frame`.
    pub(super) fn ask(&mut self, asked_us: u32, frame: u64) {
        self.interval = Some(self.effective(asked_us, frame).max(interval_of(MAX_CAP)));
    }

    fn effective(&self, asked_us: u32, frame: u64) -> Duration {
        if let Some(live) = self.live
            && frame <= live.until
        {
            // Under a cap above 60 alone, a slower request that is neither
            // the value from before nor the title's 60 (a cutscene's 30 right
            // after 120 was chosen) is the title's own.
            let asked = Duration::from_micros(u64::from(asked_us));
            let own = live.interval < SIXTIETH
                && asked > live.interval
                && !matches!(asked_us, 16_666 | 16_667)
                && live.stale.is_some_and(|old| old != asked);
            if !own {
                return live.interval;
            }
        }
        // The title asks for 60 (rounded or truncated) at each commit of its
        // display's settings, under any cap: the cap stays. A slower request
        // is its own, a cutscene's 30 with it; a faster one is held to the cap.
        let asked = match asked_us {
            0 => SIXTIETH,
            us => Duration::from_micros(u64::from(us)),
        };
        match self.configured.filter(|&fps| fps != 0) {
            Some(fps) if matches!(asked_us, 16_666 | 16_667) => interval_of(fps),
            Some(fps) => asked.max(interval_of(fps)),
            None => asked,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK_120: Duration = Duration::from_micros(8_333);
    const CUTSCENE: Duration = Duration::from_micros(33_333);

    /// The title has asked for `us` at frame `frame`.
    fn asked(us: u32, frame: u64) -> Asked {
        let mut a = Asked::new();
        a.ask(us, frame);
        a
    }

    fn after(a: &mut Asked, us: u32, frame: u64) -> Duration {
        a.ask(us, frame);
        a.interval().unwrap()
    }

    #[test]
    fn a_cutscene_s_own_rate_is_followed_and_left_again() {
        let mut a = asked(16_667, 0);
        a.cap(Some(60), 60, true, 10);
        assert_eq!(after(&mut a, 16_667, 100), SIXTIETH);
        assert_eq!(after(&mut a, 33_333, 200), CUTSCENE);
        assert_eq!(after(&mut a, 16_667, 300), SIXTIETH);
    }

    #[test]
    fn the_first_settings_change_nothing_the_title_has_not_asked_for() {
        let mut a = Asked::new();
        a.cap(Some(40), 40, true, 0);
        assert_eq!(a.interval(), None);
        assert_eq!(after(&mut a, 16_667, 0), Duration::from_millis(25));
        // The same cap again: remembered, nothing else.
        a.cap(None, 40, false, 5);
        assert_eq!(a.interval(), Some(Duration::from_millis(25)));
        assert_eq!(after(&mut a, 16_667, 6), SIXTIETH);
    }

    #[test]
    fn a_new_cap_absorbs_the_title_s_stale_request() {
        let mut a = asked(16_667, 0);
        a.cap(Some(60), 60, true, 100);
        assert_eq!(after(&mut a, 33_333, 100), SIXTIETH);
        a.cap(Some(30), 30, true, 100);
        assert_eq!(a.interval(), Some(CUTSCENE));
        assert_eq!(after(&mut a, 16_667, 104), CUTSCENE);
        assert_eq!(after(&mut a, 25_000, 105), CUTSCENE);
    }

    #[test]
    fn display_commits_cannot_raise_a_configured_ceiling_or_drop_120_to_60() {
        for fps in [20, 30, 40, 45, 60, 120] {
            let mut a = Asked::new();
            a.cap(Some(fps), fps, true, 0);
            for us in [16_666, 16_667] {
                assert_eq!(after(&mut a, us, 0), interval_of(fps));
                a.cap(Some(fps), fps, true, 100);
                for frame in [104, 105, 200] {
                    assert_eq!(after(&mut a, us, frame), interval_of(fps));
                }
            }
            for us in [8_333, 20_000, 25_000, 33_333, 50_000] {
                let asked = Duration::from_micros(u64::from(us));
                assert_eq!(after(&mut a, us, 300), asked.max(interval_of(fps)));
            }
            assert_eq!(after(&mut a, 0, 300), SIXTIETH.max(interval_of(fps)));
        }
        for configured in [None, Some(0)] {
            let mut a = asked(16_667, 0);
            a.cap(configured, 60, false, 0);
            assert_eq!(after(&mut a, 16_667, 1), SIXTIETH);
        }
    }

    #[test]
    fn a_cap_of_120_keeps_its_interval_over_the_title_s_60() {
        let mut a = asked(16_667, 0);
        a.cap(Some(120), 120, true, 100);
        assert_eq!(a.interval(), Some(TICK_120));
        assert_eq!(after(&mut a, 16_667, 104), TICK_120);
        assert_eq!(after(&mut a, 16_667, 200), TICK_120);
        assert_eq!(after(&mut a, 33_333, 201), CUTSCENE);
        a.cap(Some(60), 60, true, 301);
        assert_eq!(after(&mut a, 16_667, 400), SIXTIETH);
        a.cap(None, 60, true, 401);
        assert_eq!(after(&mut a, 16_667, 500), SIXTIETH);
    }

    #[test]
    fn a_cutscene_request_right_after_a_change_still_takes_effect() {
        let mut a = asked(16_667, 90);
        a.cap(Some(120), 120, true, 100);
        assert_eq!(after(&mut a, 16_667, 101), TICK_120);
        assert_eq!(after(&mut a, 4_167, 101), TICK_120);
        assert_eq!(after(&mut a, 33_333, 102), CUTSCENE);
        assert_eq!(after(&mut a, 33_333, 110), CUTSCENE);
        assert_eq!(after(&mut a, 16_667, 120), TICK_120);
        // Up to 60 every request of those frames is absorbed.
        let mut a = asked(16_667, 90);
        a.cap(Some(40), 40, true, 100);
        assert_eq!(after(&mut a, 33_333, 102), Duration::from_millis(25));
        assert_eq!(after(&mut a, 50_000, 103), Duration::from_millis(25));
        assert_eq!(after(&mut a, 33_333, 105), CUTSCENE);
        // From 30, a request for 30 is the value from before.
        let mut a = asked(33_333, 90);
        a.cap(Some(120), 120, true, 100);
        assert_eq!(after(&mut a, 33_333, 102), TICK_120);
        assert_eq!(after(&mut a, 33_333, 105), CUTSCENE);
    }

    #[test]
    fn no_cap_s_interval_is_shorter_than_the_clock_s_highest() {
        let most = Duration::from_micros(4_167);
        let mut a = asked(1_000, 0);
        assert_eq!(a.interval(), Some(most));
        a.cap(Some(1_000), 1_000, true, 5);
        assert_eq!(a.interval(), Some(most));
        assert_eq!(after(&mut a, 16_667, 50), most);
        // No cap at all: what the title asks for.
        a.cap(None, 0, true, 60);
        assert_eq!(after(&mut a, 33_333, 61), CUTSCENE);
    }
}
