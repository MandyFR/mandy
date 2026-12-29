//! A pad and the keyboard and mouse at the same time (`LEONIDA_CONTROLS=auto`): what comes from the one and from the
//! other counts together, a hand on each. The weapon wheel is held with LB and gone through with the mouse, or held with
//! its key and gone through with the pad's stick and buttons.
//!
//! Some programs press keys for a pad's buttons, beside the pad itself (a remapper, a store's layout for the desktop):
//! those keys follow a button at once, where no player's other hand does. One that goes down within [`ECHO`] of a
//! pad's button is set aside until it is let go. So is one that moves ([`moves`]), of a push of a stick.

use super::{KeyState, PADS, PadState, taps};

/// How long after a pad's press a key is still that press, in microseconds.
const ECHO: u64 = 40_000;

/// A stick is pushed from here on, of 1.
pub(super) const PUSHED: f32 = 0.25;

/// A set of virtual keys.
type Keys = [u64; 4];

fn bit(key: &KeyState) -> (usize, u64) {
    (usize::from(key.virtual_key >> 6), 1 << (key.virtual_key & 63))
}

/// Which ways the sticks of a pad are pushed.
fn ways(p: PadState) -> u8 {
    [p.left_x, p.left_y, p.right_x, p.right_y]
        .iter()
        .enumerate()
        .fold(0, |ways, (i, &v)| ways | u8::from(v > PUSHED) << (2 * i) | u8::from(v < -PUSHED) << (2 * i + 1))
}

/// The keys such programs make of a stick: the arrows, and W, A, S and D.
fn moves(key: u8) -> bool {
    matches!(key, 0x25..=0x28 | b'W' | b'A' | b'S' | b'D')
}

#[derive(Default)]
pub(super) struct Both {
    /// What each pad held at the last poll.
    pads: [u16; PADS],
    /// And which ways its sticks were pushed.
    sticks: [u8; PADS],
    /// Until when a key that goes down is the pad's, and until when one that moves is.
    until: u64,
    until_moves: u64,
    held: Keys,
    aside: Keys,
}

impl Both {
    /// One poll: the keys that press the pad's buttons, of those `held`.
    pub(super) fn poll(&mut self, pads: &[Option<PadState>; PADS], held: &[KeyState], now: u64) -> Vec<KeyState> {
        for (was, pad) in self.pads.iter_mut().zip(pads) {
            let down = pad.map_or(0, taps::bits);
            if down & !*was != 0 {
                self.until = now.saturating_add(ECHO);
            }
            *was = down;
        }
        for (was, pad) in self.sticks.iter_mut().zip(pads) {
            let ways = pad.map_or(0, ways);
            if ways & !*was != 0 {
                self.until_moves = now.saturating_add(ECHO);
            }
            *was = ways;
        }
        let mut moving = Keys::default();
        for key in (0..=u8::MAX).filter(|&k| moves(k)) {
            moving[usize::from(key >> 6)] |= 1 << (key & 63);
        }
        let mut keys = Keys::default();
        for key in held {
            let (word, bit) = bit(key);
            keys[word] |= bit;
        }
        for (((aside, was), down), moving) in self.aside.iter_mut().zip(&mut self.held).zip(keys).zip(moving) {
            let whose = if now < self.until { u64::MAX } else if now < self.until_moves { moving } else { 0 };
            *aside = (*aside | down & !*was & whose) & down;
            *was = down;
        }
        held.iter().filter(|key| { let (word, bit) = bit(key); self.aside[word] & bit == 0 }).copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{A, LEFT_SHOULDER, X};

    const TAB: u8 = 0x09;
    const ESCAPE: u8 = 0x1B;

    fn pad(buttons: u32) -> [Option<PadState>; PADS] {
        [Some(PadState { buttons, ..Default::default() }), None, None, None]
    }

    fn poll(both: &mut Both, buttons: u32, keys: &[u8], ms: u64) -> Vec<u8> {
        let held: Vec<_> = keys.iter().map(|&virtual_key| KeyState { virtual_key, ..Default::default() }).collect();
        both.poll(&pad(buttons), &held, ms * 1000).iter().map(|key| key.virtual_key).collect()
    }

    #[test]
    fn a_key_and_a_button_held_together_both_count() {
        let mut both = Both::default();
        assert_eq!(poll(&mut both, 0, &[TAB], 0), [TAB]);
        for ms in (100..2000).step_by(8) {
            assert_eq!(poll(&mut both, if ms % 400 < 200 { X } else { 0 }, &[TAB], ms), [TAB], "{ms}");
        }
        // The button first, the key well after it.
        let mut both = Both::default();
        assert!(poll(&mut both, LEFT_SHOULDER, &[], 0).is_empty());
        assert_eq!(poll(&mut both, LEFT_SHOULDER, &[b'W'], 48), [b'W']);
        assert_eq!(poll(&mut both, LEFT_SHOULDER, &[b'W'], 5000), [b'W']);
    }

    #[test]
    fn a_key_pressed_for_a_button_is_the_buttons() {
        let mut both = Both::default();
        assert_eq!(poll(&mut both, 0, &[b'W'], 0), [b'W']);
        // A remapper's Escape comes with the button or just after it, and goes just after it: W, held from before, stays.
        assert_eq!(poll(&mut both, A, &[b'W'], 1000), [b'W']);
        for ms in (1016..1200).step_by(8) {
            assert_eq!(poll(&mut both, A, &[b'W', ESCAPE], ms), [b'W'], "{ms}");
        }
        assert_eq!(poll(&mut both, 0, &[b'W', ESCAPE], 1200), [b'W']);
        assert_eq!(poll(&mut both, 0, &[b'W'], 1208), [b'W']);
        // The player's own.
        assert_eq!(poll(&mut both, 0, &[b'W', ESCAPE], 1300), [b'W', ESCAPE]);
    }

    #[test]
    fn an_arrow_pressed_for_a_stick_is_the_sticks() {
        const UP: u8 = 0x26;
        let mut both = Both::default();
        let mut poll = |left_y: f32, keys: &[u8], ms: u64| -> Vec<u8> {
            let held: Vec<_> = keys.iter().map(|&virtual_key| KeyState { virtual_key, ..Default::default() }).collect();
            let pads = [Some(PadState { left_y, ..Default::default() }), None, None, None];
            both.poll(&pads, &held, ms * 1000).iter().map(|key| key.virtual_key).collect()
        };
        assert!(poll(0.1, &[], 0).is_empty());
        // Another key at that moment is the player's; the arrow is the stick's until it is let go.
        assert_eq!(poll(0.7, &[UP, TAB], 8), [TAB]);
        assert_eq!(poll(1.0, &[UP, TAB], 500), [TAB]);
        assert!(poll(1.0, &[], 508).is_empty());
        // Pressed while the stick is held where it was.
        assert_eq!(poll(1.0, &[UP], 600), [UP]);
    }
}
