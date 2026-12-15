//! A pad in use keeps the screen on, as on the console.
//!
//! Windows counts keys and the mouse as use, not a gamepad: played with a
//! pad alone, the screen went off at the display timeout in the middle of
//! the game. The title's own deferrals (`crate::modules::display`) only
//! cover what it asks them for. While something on a pad is pressed or held
//! off its rest, the display's idle timer is reset every [`EVERY_MS`]; a pad
//! left alone lets the screen go off as Windows is set to.

use std::sync::atomic::{AtomicU64, Ordering};

use super::{PADS, PadState};

/// Between two resets: under the shortest display timeout (a minute).
const EVERY_MS: u64 = 20_000;

/// When the timer may next be reset, in milliseconds since the start.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// Whether the timer is to be reset at `now`; then not again for [`EVERY_MS`].
fn due(next: &AtomicU64, pads: &[Option<PadState>; PADS], now: u64) -> bool {
    if now < next.load(Ordering::Relaxed) || !pads.iter().flatten().any(PadState::pressed) {
        return false;
    }
    next.store(now + EVERY_MS, Ordering::Relaxed);
    true
}

/// Each poll, with the host's pads as the settings menu reads them: a pad used
/// in one of our menus counts too.
pub(super) fn poll(pads: &[Option<PadState>; PADS], now_ms: u64) {
    if due(&NEXT, pads, now_ms) {
        #[cfg(all(windows, not(test)))]
        // SAFETY: plain flags; without ES_CONTINUOUS it only resets the
        // idle timers, and nothing has to be given back.
        unsafe {
            use windows_sys::Win32::System::Power::{
                ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
            };
            SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pad_in_use_resets_the_timer_at_most_every_twenty_seconds_and_one_at_rest_never() {
        let next = AtomicU64::new(0);
        let rest = [Some(PadState { left_x: 0.1, ..Default::default() }), None, None, None];
        let used = [None, Some(PadState { right_trigger: 1.0, ..Default::default() }), None, None];
        assert!(!due(&next, &[None; PADS], 0));
        assert!(!due(&next, &rest, 5));
        assert!(due(&next, &used, 10));
        assert!(!due(&next, &used, 10 + EVERY_MS - 1));
        assert!(due(&next, &used, 10 + EVERY_MS));
        assert!(!due(&next, &rest, 10 + 5 * EVERY_MS));
        assert!(due(&next, &used, 10 + 5 * EVERY_MS));
    }
}
