//! In-game "Vibration & Haptics Strength" gate.
//!
//! The title scales its own rumble, adaptive trigger, and `PadHaptics` levels
//! for positions 1..=10, but at 0 it can still submit adaptive trigger
//! effects and `PadHaptics` audio. Both are muted at 0 here (queued audio and
//! held trigger effects dropped), with no second gain curve at 1..=10.
//! Credits and licence in `docs/credits.md`.
use std::sync::atomic::{AtomicU32, Ordering};

use super::{haptics, playstation};

/// Even generations are audible; odd generations are muted. Incrementing on
/// every edge prevents stale queued requests from replaying after a mute/unmute
/// cycle between worker ticks.
static GENERATION: AtomicU32 = AtomicU32::new(0);

/// The slider, 0 to 10; anything else before the title has told it.
static STRENGTH: AtomicU32 = AtomicU32::new(u32::MAX);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Feedback(u32);

impl Feedback {
    pub(super) fn current() -> Self {
        Self(GENERATION.load(Ordering::Acquire))
    }

    pub(super) fn enabled(self) -> bool {
        self.0 & 1 == 0
    }

    pub(super) fn allows(self) -> bool {
        self.enabled() && self == Self::current()
    }

    fn with_strength(self, strength: u32) -> Self {
        if strength <= 10 && (strength != 0) != self.enabled() {
            Self(self.0.wrapping_add(1))
        } else {
            self
        }
    }
}

/// What the title turns its pad shakes down by at `strength`; the last one is
/// its own for "off" (`0x145c90750`).
fn factor_at(strength: u32) -> f32 {
    match strength {
        0 => 1e-5,
        1..=10 => (strength as f32 * 0.1).powi(2),
        _ => 1.0,
    }
}

/// The slider's [`factor_at`].
pub(super) fn title_factor() -> f32 {
    factor_at(STRENGTH.load(Ordering::Acquire))
}

/// Called from `settings::applying` when the title applies its settings block
/// (in-game "Vibration & Haptics Strength" slider, `0..=10` at `block+0x230`).
/// Hardware I/O stays on the output threads even if the title stops issuing
/// new rumble/effect requests.
pub(crate) fn set_feedback_strength(strength: u32) {
    if strength <= 10 {
        STRENGTH.store(strength, Ordering::Release);
    }
    let previous = Feedback::current();
    let next = previous.with_strength(strength);
    if previous != next {
        GENERATION.store(next.0, Ordering::Release);
        if !next.enabled() {
            playstation::clear_triggers();
            haptics::clear_pending();
        }
        tracing::info!(
            strength,
            muted = !next.enabled(),
            "controller feedback: applied in-game Vibration & Haptics Strength"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonzero_strength_keeps_feedback_and_invalid_values_do_nothing() {
        let initial = Feedback::default();
        for strength in 1..=10 {
            assert_eq!(initial.with_strength(strength), initial);
        }
        let muted = initial.with_strength(0);
        assert!(!muted.enabled());
        assert_eq!(muted.with_strength(0), muted);
        assert_eq!(muted.with_strength(11), muted);
        assert_eq!(initial.with_strength(u32::MAX), initial);
    }

    #[test]
    fn the_shakes_factor_is_the_titles_own() {
        assert_eq!([0, 1, 5, 10, u32::MAX].map(|s| (factor_at(s) * 100.0).round()), [0.0, 1.0, 25.0, 100.0, 100.0]);
    }

    #[test]
    fn a_generation_from_before_a_mute_stays_muted() {
        let initial = Feedback::default();
        let muted = initial.with_strength(0);
        let resumed = muted.with_strength(1);
        assert!(resumed.enabled());
        assert_ne!(resumed, initial);
    }
}
