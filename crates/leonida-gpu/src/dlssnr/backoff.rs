//! Neural rendering makes way when the card's memory is short, and waits before it comes back.
//!
//! Its feature takes about 1 GB of the card's own memory. Past the budget the system moves something of the frame to the
//! PC's memory, and every frame waits for it: nothing the network adds is worth that. So the extra passes go first
//! ([`Backoff::shed`]); if one pass is still too much the feature goes with its memory, and is made again after
//! [`STABLE_FRAMES`] frames in a row with room for it. Where that ends in the same pressure soon after, the wait doubles
//! each time ([`RELAPSE_FRAMES`], [`MAX_BACKOFF`]), so that a card that is too small for it is not filled and emptied for
//! ever.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use crate::cardmem::Figures;

/// Good frames in a row before it comes back.
const STABLE_FRAMES: u32 = 300;
/// Frames in a row over the target before the pressure counts as lasting.
const SUSTAINED_FRAMES: u64 = 307;
/// A pause this soon after a resume counts as a relapse: lasting pressure takes [`SUSTAINED_FRAMES`] to call, so
/// [`STABLE_FRAMES`] would miss it.
const RELAPSE_FRAMES: u64 = 600;
const MAX_BACKOFF: u32 = STABLE_FRAMES * 32;
/// After the extra passes went, before the pressure is judged again.
const SETTLE_FRAMES: u64 = 300;

#[derive(Default)]
struct Recovery {
    good: u32,
    last: Option<u64>,
    required: u32,
}

impl Recovery {
    fn observe(&mut self, frame: u64, good: bool) -> bool {
        if !good {
            self.good = 0;
        } else if self.last != Some(frame) {
            self.good += 1;
        }
        self.last = Some(frame);
        self.good >= self.required
    }
}

/// Only the lists that hold the passes let go must finish.
#[derive(Clone, Copy)]
enum Shedding {
    Retiring,
    Settling(u64),
}

/// Lives across the feature's end and the menu's changes.
#[derive(Default)]
pub(super) struct Backoff {
    /// Since which frame the use has been over the target, and the last one looked at.
    over: Option<(u64, u64)>,
    shedding: Option<Shedding>,
    recovery: Option<Recovery>,
    /// The frame of the last return and the wait it took: the next one is longer only if this one ran out of room again
    /// at once.
    last_retry: Option<(u64, u32)>,
}

impl Backoff {
    pub(super) const NEW: Backoff = Backoff { over: None, shedding: None, recovery: None, last_retry: None };

    /// Whether the card is short now: over its budget, or over what the layer aims to stay under (without a small card's
    /// margin) for [`SUSTAINED_FRAMES`]. Called once a frame at least while neural rendering is on; a gap starts anew.
    pub(super) fn pressed(&mut self, frame: u64, memory: Option<Figures>) -> bool {
        let Some(f) = memory else {
            self.over = None;
            return false;
        };
        self.over = (f.used > f.before_margin().target()).then(|| match self.over {
            Some((since, last)) if frame.saturating_sub(last) <= 1 => (since, frame),
            _ => (frame, frame),
        });
        f.over_budget() || self.over.is_some_and(|(since, _)| frame.saturating_sub(since) + 1 >= SUSTAINED_FRAMES)
    }

    fn start_recovery(&mut self, frame: u64) -> &mut Recovery {
        self.recovery.get_or_insert_with(|| {
            let required = match self.last_retry {
                Some((retry, previous)) if frame.saturating_sub(retry) < RELAPSE_FRAMES => {
                    (previous * 2).min(MAX_BACKOFF)
                }
                _ => STABLE_FRAMES,
            };
            Recovery { required, ..Recovery::default() }
        })
    }

    /// The extra passes go: nothing is judged until they have, and a while after.
    pub(super) fn shed(&mut self) {
        self.shedding = Some(Shedding::Retiring);
    }

    /// Whether what the passes held is still on its way back. `gone`: no list holds them any more.
    fn settling(&mut self, frame: u64, gone: bool) -> bool {
        match self.shedding {
            Some(Shedding::Retiring) if gone => self.shedding = Some(Shedding::Settling(frame)),
            Some(Shedding::Settling(start)) if frame.saturating_sub(start) > SETTLE_FRAMES => self.shedding = None,
            _ => {}
        }
        self.shedding.is_some()
    }

    /// Whether neural rendering stays away this frame. `bad`: [`Self::pressed`]; `gone`: nothing of its last feature is
    /// held any more; `idle`: it has no feature; `fits`: there is room for its pictures.
    pub(super) fn blocked(&mut self, frame: u64, bad: bool, gone: bool, idle: bool, fits: bool) -> bool {
        if self.settling(frame, gone) {
            return false;
        }
        if bad {
            self.start_recovery(frame);
        }
        let Some(recovery) = &mut self.recovery else { return false };
        if recovery.observe(frame, !bad && idle && fits) {
            self.last_retry = Some((frame, recovery.required));
            self.recovery = None;
            return false;
        }
        true
    }

    /// Turned off meanwhile: the good frames so far count no more, and nothing settles.
    pub(super) fn off(&mut self, frame: u64) {
        self.shedding = None;
        if let Some(recovery) = &mut self.recovery {
            recovery.observe(frame, false);
        }
    }

    /// The good frames it waits for, while it does.
    pub(super) fn waits_for(&self) -> Option<u32> {
        self.recovery.as_ref().map(|r| r.required)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn figures(budget: u64, used: u64) -> Option<Figures> {
        Some(Figures { budget, unplanned: budget, system: budget + 1, margin: 0, used })
    }

    #[test]
    fn pressure_is_a_use_over_the_budget_or_over_the_target_for_long() {
        let mut b = Backoff::NEW;
        let budget = 8 << 30;
        let target = figures(budget, 0).unwrap().target();
        assert!(!b.pressed(0, None));
        assert!(!b.pressed(1, figures(budget, budget)), "at the budget is not over it");
        assert!(b.pressed(2, figures(budget, budget + 1)));
        assert!(!b.pressed(3, figures(budget, target)));
        // Over the target: from the 307th frame in a row on, looked at twice a frame or not.
        for frame in 4..310 {
            assert!(!b.pressed(frame, figures(budget, target + 1)), "{frame}");
            assert!(!b.pressed(frame, figures(budget, target + 1)), "{frame}");
        }
        assert!(b.pressed(310, figures(budget, target + 1)));
        // A frame under it, or one not looked at, starts anew.
        assert!(!b.pressed(311, figures(budget, target)));
        assert!(!b.pressed(312, figures(budget, target + 1)));
        assert!(!b.pressed(700, figures(budget, target + 1)));
        // A small card's margin moves nothing.
        let small = Figures { budget: budget - (512 << 20), margin: 512 << 20, ..figures(budget, target).unwrap() };
        let mut b = Backoff::NEW;
        assert!((0..400).all(|frame| !b.pressed(frame, Some(small))));
    }

    #[test]
    fn recovery_requires_distinct_good_frames_and_room() {
        let mut b = Backoff::NEW;
        assert!(!b.blocked(0, false, true, false, false));
        assert!(b.blocked(0, true, true, false, true));
        for frame in 1..=299 {
            assert!(b.blocked(frame, false, true, true, true));
            assert!(b.blocked(frame, false, true, true, true));
        }
        assert_eq!(b.recovery.as_ref().unwrap().good, 299);
        // Pressed again, its feature still there, or no room: from the start.
        for (bad, idle, fits) in [(true, true, true), (false, false, true), (false, true, false)] {
            assert!(b.blocked(300, false, true, true, true) || b.recovery.is_none());
            b.start_recovery(300);
            assert!(b.blocked(300, bad, true, idle, fits));
            assert_eq!(b.recovery.as_ref().unwrap().good, 0);
        }
        let required = u64::from(b.waits_for().unwrap());
        for frame in 301..300 + required {
            assert!(b.blocked(frame, false, true, true, true), "{frame}");
        }
        assert!(!b.blocked(300 + required, false, true, true, true));
        assert!(b.recovery.is_none() && b.waits_for().is_none());
    }

    #[test]
    fn shedding_waits_for_the_passes_let_go_then_looks_at_the_pressure_again() {
        for sustained in [false, true] {
            let mut b = Backoff::NEW;
            b.shed();
            // The pressure may outlast several frames and the passes' end: no pause meanwhile.
            for frame in 1..=5 {
                assert!(!b.blocked(frame, true, false, false, true));
            }
            for frame in 6..=306 {
                assert!(!b.blocked(frame, true, true, false, true), "{frame}");
                assert!(b.recovery.is_none());
            }
            assert_eq!(b.blocked(307, sustained, true, false, true), sustained);
            assert_eq!(b.recovery.is_some(), sustained);
            assert!(b.shedding.is_none());
        }
    }

    #[test]
    fn rapid_pressure_relapses_back_off_but_stable_play_resets_the_delay() {
        let mut b = Backoff::NEW;
        for required in [300, 600, 1200, 2400, 4800, 9600, 9600] {
            assert_eq!(b.start_recovery(100).required, required);
            assert_eq!(b.start_recovery(101).required, required);
            b.recovery = None;
            b.last_retry = Some((99, required));
        }
        // Lasting pressure takes 307 frames to call.
        b.last_retry = Some((99, STABLE_FRAMES));
        assert_eq!(b.start_recovery(99 + SUSTAINED_FRAMES).required, 2 * STABLE_FRAMES);
        b.recovery = None;
        assert_eq!(b.start_recovery(99 + RELAPSE_FRAMES).required, STABLE_FRAMES);
    }

    #[test]
    fn turned_off_meanwhile_the_wait_starts_again() {
        let mut b = Backoff::NEW;
        assert!(b.blocked(0, true, true, false, true));
        for frame in 1..=200 {
            b.blocked(frame, false, true, true, true);
        }
        b.off(201);
        assert_eq!(b.recovery.as_ref().unwrap().good, 0);
        assert_eq!(b.waits_for(), Some(300));
    }
}
