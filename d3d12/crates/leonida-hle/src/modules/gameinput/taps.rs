//! Leonida: a short keyboard or mouse press stays on the stand-in pad until the title has read it once.
//!
//! The host is polled every 8 ms (`POLL`), the title asks for the current reading once a frame. A key pressed and let
//! go between two of its frames (a quick tap of Space, a click) was in no reading it got: the stand-in pad went from
//! rest to rest. Here a button that went down stays down on the stand-in pad until a current reading with it pressed
//! has been handed out ([`Taps::read`]), or for [`KEEP`] at most, so a stalled title is not handed a stale press.
//! Only the digital part is kept (the buttons and the triggers as on or off); the sticks follow the keys as they are.

use super::PadState;

/// How long an unread press is kept, in microseconds (the clock of `now`): a few frames of a slow title.
const KEEP: u64 = 100_000;

/// The pad buttons kept: every button bit the title maps (up to the right stick click, 0x2000).
const BUTTONS: u16 = 0x3fff;
const LEFT_TRIGGER: u16 = 1 << 14;
const RIGHT_TRIGGER: u16 = 1 << 15;

/// A trigger counts as pressed past half way.
fn bits(pad: &PadState) -> u16 {
    let mut bits = (pad.buttons & u32::from(BUTTONS)) as u16;
    if pad.left_trigger > 0.5 {
        bits |= LEFT_TRIGGER;
    }
    if pad.right_trigger > 0.5 {
        bits |= RIGHT_TRIGGER;
    }
    bits
}

/// The presses of one stand-in pad not read yet.
#[derive(Default)]
pub(super) struct Taps {
    /// The bits down at the last poll.
    down: u16,
    /// The bits that went down and were not read yet.
    unread: u16,
    /// Per bit: until when it is kept unread.
    until: [u64; 16],
}

impl Taps {
    /// The keys' pad at this poll, with the presses not read yet still pressed. `delivered`: the title is handed
    /// this pad (no host pad took its place, the input is not held at the menu); when not, nothing is kept.
    pub(super) fn poll(&mut self, mut pad: PadState, delivered: bool, now: u64) -> PadState {
        if !delivered {
            *self = Self::default();
            return pad;
        }
        let down = bits(&pad);
        let pressed = down & !self.down;
        self.down = down;
        for i in 0..16 {
            let bit = 1u16 << i;
            if pressed & bit != 0 {
                self.until[i] = now.saturating_add(KEEP);
                self.unread |= bit;
            } else if self.unread & bit != 0 && now >= self.until[i] {
                self.unread &= !bit;
            }
        }
        pad.buttons |= u32::from(self.unread & BUTTONS);
        if self.unread & LEFT_TRIGGER != 0 {
            pad.left_trigger = 1.0;
        }
        if self.unread & RIGHT_TRIGGER != 0 {
            pad.right_trigger = 1.0;
        }
        pad
    }

    /// The title was handed `pad` as the current reading: the presses in it are read.
    pub(super) fn read(&mut self, pad: &PadState) {
        self.unread &= !bits(pad);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{A, B, LEFT_SHOULDER};
    use super::*;

    const REST: PadState = PadState {
        buttons: 0,
        left_trigger: 0.0,
        right_trigger: 0.0,
        left_x: 0.0,
        left_y: 0.0,
        right_x: 0.0,
        right_y: 0.0,
    };

    #[test]
    fn a_tap_between_two_frames_is_read_once() {
        let mut taps = Taps::default();
        let click = PadState {
            buttons: A,
            right_trigger: 1.0,
            ..REST
        };
        assert_eq!(taps.poll(click, true, 8_000), click);
        // Let go before the title's next frame: still pressed for it.
        let kept = taps.poll(REST, true, 16_000);
        assert_eq!(kept, click);
        assert_eq!(taps.poll(REST, true, 24_000), click);
        // Read: the next poll is at rest.
        taps.read(&kept);
        assert_eq!(taps.poll(REST, true, 32_000), REST);
    }

    #[test]
    fn a_held_key_is_its_own_and_reading_it_changes_nothing() {
        let mut taps = Taps::default();
        let held = PadState {
            buttons: B,
            left_x: 1.0,
            ..REST
        };
        assert_eq!(taps.poll(held, true, 0), held);
        taps.read(&held);
        assert_eq!(taps.poll(held, true, 8_000), held);
        // Let go after it was read: at rest at once.
        assert_eq!(taps.poll(REST, true, 16_000), REST);
    }

    #[test]
    fn unread_presses_expire_one_by_one() {
        let mut taps = Taps::default();
        // The left trigger (past half way), then A 80 ms later.
        taps.poll(
            PadState {
                left_trigger: 0.8,
                right_x: 0.5,
                ..REST
            },
            true,
            0,
        );
        taps.poll(REST, true, 8_000);
        taps.poll(PadState { buttons: A, ..REST }, true, 80_000);
        // At 90 ms both are kept; the sticks follow the keys as they are.
        assert_eq!(
            taps.poll(REST, true, 90_000),
            PadState {
                buttons: A,
                left_trigger: 1.0,
                ..REST
            }
        );
        // At 100 ms the trigger has expired, A not yet.
        assert_eq!(
            taps.poll(REST, true, 100_000),
            PadState { buttons: A, ..REST }
        );
        assert_eq!(taps.poll(REST, true, 180_000), REST);
    }

    #[test]
    fn a_light_trigger_pull_is_no_press() {
        let mut taps = Taps::default();
        taps.poll(
            PadState {
                right_trigger: 0.4,
                ..REST
            },
            true,
            0,
        );
        assert_eq!(taps.poll(REST, true, 8_000), REST);
    }

    #[test]
    fn nothing_is_kept_while_the_pad_is_not_handed_out() {
        let mut taps = Taps::default();
        taps.poll(
            PadState {
                buttons: LEFT_SHOULDER,
                ..REST
            },
            true,
            0,
        );
        // A host pad took the stand-in's place (or the input is held): the press is dropped, not replayed later.
        assert_eq!(taps.poll(REST, false, 8_000), REST);
        assert_eq!(taps.poll(REST, true, 16_000), REST);
        // A key held across the hand-back is a new press for the title: kept until it is read.
        let a = PadState { buttons: A, ..REST };
        taps.poll(a, false, 24_000);
        assert_eq!(taps.poll(a, true, 32_000), a);
        assert_eq!(taps.poll(REST, true, 40_000), a);
        taps.read(&a);
        assert_eq!(taps.poll(REST, true, 48_000), REST);
    }
}
