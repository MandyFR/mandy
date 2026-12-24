//! The first frames that trace held back (`LEONIDA_RT_HOLD_FRAMES`): the dispatches that trace are dropped, as before the
//! host side is ready, for a number of frames from the first one that traces, once a run. Off on every card.
//!
//! A test for a Radeon that stops as the world is entered. One other port kept an RX 7600 in 5 of 5 starts so, with 60
//! frames, where it was lost in most. It is not a default: another had it as one on AMD cards for two versions and took
//! it out, as the light's buffers no dispatch has written show as coloured grain over the first picture of the world,
//! and an RX 6600 was lost 0.2 s after its first real trace all the same.
// Adapted: see docs/credits.md.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// The frames held back, of `LEONIDA_RT_HOLD_FRAMES`'s value: 0 unless it is a number.
fn frames_of(value: Option<&str>) -> u64 {
    value.and_then(|v| v.trim().parse().ok()).unwrap_or(0)
}

/// Whether frame `now` is one of the `frames` held back; the first ever asked starts them (`first`, `u64::MAX` before).
fn held_at(first: &AtomicU64, now: u64, frames: u64) -> bool {
    let first = first.compare_exchange(u64::MAX, now, Ordering::Relaxed, Ordering::Relaxed).map_or_else(|f| f, |_| now);
    now.saturating_sub(first) < frames
}

/// Whether a dispatch that traces is dropped now.
pub(super) fn held() -> bool {
    static FRAMES: OnceLock<u64> = OnceLock::new();
    let frames = *FRAMES.get_or_init(|| {
        let frames = frames_of(std::env::var("LEONIDA_RT_HOLD_FRAMES").ok().as_deref());
        if frames > 0 {
            tracing::warn!(frames, "host ray tracing: the first frames that trace are held back (LEONIDA_RT_HOLD_FRAMES, a test)");
        }
        frames
    });
    static FIRST: AtomicU64 = AtomicU64::new(u64::MAX);
    frames > 0 && held_at(&FIRST, crate::frame::current(), frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_held_back_unless_a_number_asks() {
        for value in [None, Some(""), Some("0"), Some("on"), Some("-1")] {
            assert_eq!(frames_of(value), 0, "{value:?}");
        }
        assert_eq!(frames_of(Some(" 60 ")), 60);
    }

    #[test]
    fn the_first_frames_that_trace_are_held_back_once_a_run() {
        let first = AtomicU64::new(u64::MAX);
        assert!(held_at(&first, 100, 60) && held_at(&first, 159, 60));
        assert!(!held_at(&first, 160, 60));
        // A pause, a loading: nothing more.
        assert!(!held_at(&first, 5_000, 60));
    }
}
