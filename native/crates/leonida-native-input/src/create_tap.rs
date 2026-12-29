//! A PlayStation pad's Create pressed alone is the game's View, which opens the map, as in the usual engine.
//!
//! Create begins combinations of ours, so what it was is known when it is let go: with no other button pressed meanwhile the game gets a short
//! View then. (Buttons that were held before do not count: who drives holds a trigger.)
// (origin: NOTICE.md)

use std::time::{Duration, Instant};

use crate::hotkeys::CREATE;
use crate::pad::{PadState, VIEW};

/// How long the game sees it.
const TAP: Duration = Duration::from_millis(60);

#[derive(Default)]
pub(crate) struct CreateTap {
    /// While it is held: the buttons held with it so far.
    held: Option<u32>,
    /// What is held now is no press of its own.
    spent: bool,
    until: Option<Instant>,
}

impl CreateTap {
    /// What is held was for something else.
    pub(crate) fn spend(&mut self) {
        self.spent = true;
        self.until = None;
    }

    /// One reading: `raw` as the pad has its buttons, `pad` what the game will see.
    pub(crate) fn step(&mut self, raw: u32, pad: &mut PadState, now: Instant) {
        let others = raw & !CREATE;
        if raw & CREATE != 0 {
            self.spent |= self.held.is_some_and(|before| others & !before != 0);
            self.held = Some(others);
        } else {
            if self.held.take().is_some() && !self.spent {
                self.until = Some(now + TAP);
            }
            self.spent = false;
        }
        if self.until.is_some_and(|until| now < until) {
            pad.buttons |= VIEW;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkeys::RT;
    use crate::pad::{A, Y};

    /// Whether the game sees View at so many milliseconds.
    fn seen<const N: usize>(at: [(u64, u32); N]) -> [bool; N] {
        let (mut tap, begin) = (CreateTap::default(), Instant::now());
        at.map(|(ms, raw)| {
            let mut pad = PadState::REST;
            tap.step(raw, &mut pad, begin + Duration::from_millis(ms));
            pad.buttons & VIEW != 0
        })
    }

    #[test]
    fn alone_it_is_a_short_view_however_long_it_was_held() {
        assert_eq!(seen([(0, CREATE), (30, 0), (60, 0), (100, 0)]), [false, true, true, false]);
        assert_eq!(seen([(0, CREATE), (900, CREATE), (910, 0), (980, 0)]), [false, false, true, false]);
        assert_eq!(seen([(0, RT), (10, RT | CREATE), (40, RT)]), [false, false, true], "at the wheel");
    }

    #[test]
    fn with_another_button_it_is_not() {
        assert_eq!(seen([(0, CREATE), (20, CREATE | Y), (40, CREATE), (60, 0), (70, 0)]), [false; 5]);
        assert_eq!(seen([(0, CREATE), (20, CREATE | A), (40, 0), (60, CREATE), (80, 0)]), [false, false, false, false, true], "the next one is");
        let (mut tap, now, mut pad) = (CreateTap::default(), Instant::now(), PadState::REST);
        tap.step(CREATE, &mut pad, now);
        tap.spend();
        tap.step(0, &mut pad, now);
        assert_eq!(pad.buttons, 0, "it was for something of ours");
    }
}
