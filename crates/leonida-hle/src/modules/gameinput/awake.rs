//! A pad in use keeps the screen on, as on the console.
//!
//! Windows counts keys and the mouse as use, not a gamepad: played with a
//! pad alone, the screen went off at the display timeout in the middle of
//! the game. The title's own deferrals (`crate::modules::display`) only
//! cover what it asks them for. While a pad is in use the display's idle
//! timer is reset every [`EVERY_MS`]; one left alone, or held down by
//! something lying on it ([`HELD_MS`]), lets the screen go off as Windows
//! is set to. A screen saver is not held back (`SetThreadExecutionState`
//! does not stop it).

use std::sync::Mutex;

use super::{PADS, PadState};

/// Between two resets: under the shortest display timeout (a minute).
const EVERY_MS: u64 = 20_000;
/// How long the same hold counts as use: a trigger held along a road does, a
/// pad lying on its stick all night does not.
const HELD_MS: u64 = 300_000;
/// How far an axis moves to count: more than a held stick's noise.
const MOVE: f32 = 0.15;

/// What the pads did last.
struct Use {
    /// The pads as they were at the last change that counted.
    state: [Option<PadState>; PADS],
    /// When that last changed, and when the timer may next be reset, in
    /// milliseconds since the start.
    changed: u64,
    next: u64,
}

/// Whether a pad changed for good: one came or went, a button, or a trigger or
/// stick by more than its noise ([`MOVE`]).
fn moved(now: &Option<PadState>, kept: &Option<PadState>) -> bool {
    match (now, kept) {
        (Some(a), Some(b)) => {
            let axes = |p: &PadState| [p.left_trigger, p.right_trigger, p.left_x, p.left_y, p.right_x, p.right_y];
            a.buttons != b.buttons || axes(a).iter().zip(axes(b)).any(|(x, y)| (x - y).abs() > MOVE)
        }
        (a, b) => a.is_some() != b.is_some(),
    }
}

static USE: Mutex<Use> = Mutex::new(Use::new());

impl Use {
    const fn new() -> Self {
        Self { state: [None; PADS], changed: 0, next: 0 }
    }

    /// Whether the timer is to be reset at `now`; then not again for
    /// [`EVERY_MS`].
    fn due(&mut self, pads: &[Option<PadState>; PADS], now: u64) -> bool {
        if pads.iter().zip(&self.state).any(|(now, kept)| moved(now, kept)) {
            (self.state, self.changed) = (*pads, now);
        }
        let used = pads.iter().flatten().any(PadState::pressed) && now.saturating_sub(self.changed) < HELD_MS;
        if !used || now < self.next {
            return false;
        }
        self.next = now + EVERY_MS;
        true
    }
}

/// Each poll, with the host's pads as the settings menu reads them.
pub(super) fn poll(pads: &[Option<PadState>; PADS], now_ms: u64) {
    if USE.lock().unwrap_or_else(|e| e.into_inner()).due(pads, now_ms) {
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

    fn pad(right_trigger: f32, left_x: f32) -> [Option<PadState>; PADS] {
        [None, Some(PadState { right_trigger, left_x, ..Default::default() }), None, None]
    }

    #[test]
    fn a_pad_in_use_resets_the_timer_at_most_every_twenty_seconds_and_one_at_rest_never() {
        let mut u = Use::new();
        assert!(!u.due(&[None; PADS], 0));
        assert!(!u.due(&pad(0.0, 0.1), 5));
        assert!(u.due(&pad(1.0, 0.0), 10));
        assert!(!u.due(&pad(1.0, 0.0), 10 + EVERY_MS - 1));
        assert!(u.due(&pad(1.0, 0.0), 10 + EVERY_MS));
        assert!(!u.due(&pad(0.0, 0.1), 10 + 5 * EVERY_MS));
        assert!(u.due(&pad(1.0, 0.0), 10 + 5 * EVERY_MS + 1));
    }

    #[test]
    fn a_hold_that_never_changes_stops_counting_until_the_pad_moves() {
        let mut u = Use::new();
        assert!(u.due(&pad(1.0, 0.0), 1_000));
        assert!(u.due(&pad(1.0, 0.05), 1_000 + HELD_MS - 1));
        // Noise about the hold is no change, wherever on the axis it is.
        assert!(!u.due(&pad(0.9, 0.1), 1_000 + HELD_MS + EVERY_MS));
        assert!(u.due(&pad(1.0, 0.8), 1_000 + HELD_MS + EVERY_MS + 8));
    }
}
