//! Keeps every sampled press of a key or mouse button ([`Taps`]) and of a pad
//! ([`PadTaps`]) for the title, however its reads fall: the poll samples every
//! 8 ms, the title reads a pad's current reading once a frame and walks no
//! history, and a busy scene stalls it for hundreds of ms.
//! A press and release between two reads still reaches one read with the
//! button down; two presses reach three reads as down, up, down. A press
//! waits [`KEEP`] for a read. Never replayed on a later device, after a long
//! stall, or when another device's hold of the button ends; analog stick
//! motion follows its own rules.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).
use super::PadState;

/// How long an unread press waits for the title, in microseconds: longer than
/// the hitches of a busy scene (a frame of 150 to 800 ms), not a load's.
const KEEP: u64 = 1_000_000;
/// The most unread presses kept per key (a quick turn of the wheel, mashing).
const MOST: u8 = 8;
/// The most kept per pad button: the one the title is about to read and the
/// next. More would still be coming after a mashed button was let go.
const MOST_PAD: u8 = 2;
/// A trigger under this was let go.
const LET_GO: f32 = 0.25;

/// The triggers' bits, beside the 14 buttons'.
const LEFT_TRIGGER: u16 = 1 << 14;
const RIGHT_TRIGGER: u16 = 1 << 15;

#[derive(Default)]
pub(super) struct Taps {
    /// Held at the last poll.
    previous: u16,
    /// Down in the reading the title read last.
    shown: u16,
    /// Lifted at the last poll, for an unread press.
    lifted: u16,
    /// Presses per button the title has not read yet.
    unread: [u8; 16],
    /// When they go stale: [`KEEP`] after the newest.
    expires: [u64; 16],
}

pub(super) fn bits(p: PadState) -> u16 {
    let trigger = |level: f32, bit| if level > 0.5 { bit } else { 0 };
    (p.buttons & 0x3fff) as u16 | trigger(p.left_trigger, LEFT_TRIGGER) | trigger(p.right_trigger, RIGHT_TRIGGER)
}

impl Taps {
    pub(super) fn poll(&mut self, mut keys: PadState, active: bool, now: u64) -> PadState {
        if !active {
            *self = Self::default();
            return keys;
        }
        let (press, lift) = self.edges(bits(keys), MOST, now);
        keys.buttons = (keys.buttons | u32::from(press & 0x3fff)) & !u32::from(lift & 0x3fff);
        for (level, bit) in [(&mut keys.left_trigger, LEFT_TRIGGER), (&mut keys.right_trigger, RIGHT_TRIGGER)] {
            if press & bit != 0 {
                *level = 1.0;
            }
            if lift & bit != 0 {
                *level = 0.0;
            }
        }
        keys
    }

    /// What the title is to see instead of `down`, held at this poll: the
    /// bits shown down for a press it has not read, and those shown up first
    /// because it last saw them down. At most `most` presses wait per bit.
    fn edges(&mut self, down: u16, most: u8, now: u64) -> (u16, u16) {
        let rising = down & !std::mem::replace(&mut self.previous, down);
        let (mut press, mut lift) = (0u16, 0u16);
        for (i, (unread, expires)) in self.unread.iter_mut().zip(&mut self.expires).enumerate() {
            let bit = 1u16 << i;
            if *unread != 0 && now >= *expires {
                *unread = 0;
            }
            if rising & bit != 0 {
                *unread = (*unread + 1).min(most);
                *expires = now.saturating_add(KEEP);
            }
            if *unread != 0 {
                // The title last saw it down: the next press needs an up first.
                if self.shown & bit != 0 { lift |= bit } else { press |= bit }
            }
        }
        self.lifted = lift;
        (press, lift)
    }

    /// The title read `pad`: a button it now sees down, and did not before,
    /// was a press read. One seen down while it was lifted for a press is held
    /// by another device: the press went into that hold, and kept it would
    /// come after the hold ends, as a press of its own.
    pub(super) fn read(&mut self, pad: PadState) {
        let seen = bits(pad);
        for (i, unread) in self.unread.iter_mut().enumerate() {
            let bit = 1u16 << i;
            if seen & self.lifted & bit != 0 {
                *unread = 0;
            } else if seen & !self.shown & bit != 0 {
                *unread = unread.saturating_sub(1);
            }
        }
        self.shown = seen;
    }
}

/// Whether the pads' presses are kept (`LEONIDA_PAD_TAPS`, on; read once).
pub(super) fn of_pads() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_PAD_TAPS"))
}

/// [`Taps`] for a pad in the player's hands. A button pressed and let go
/// inside one long frame was never seen, and two quick presses reached the
/// title as one hold: in a busy scene a pad lost the shots and presses the
/// keyboard kept. A held button passes as it is. A trigger is only ever shown
/// at a level it had: the furthest of the press, or the least between two.
#[derive(Default)]
pub(super) struct PadTaps {
    taps: Taps,
    /// Held at the last poll. A trigger is from past half way until it is
    /// back under [`LET_GO`]: a finger resting around half way is one press.
    down: u16,
    /// Per trigger: the furthest since it was pressed last.
    peaks: [f32; 2],
    /// Per trigger: the least since it was let go last.
    valleys: [f32; 2],
}

impl PadTaps {
    pub(super) fn poll(&mut self, mut pad: PadState, active: bool, now: u64) -> PadState {
        if !active {
            *self = Self::default();
            return pad;
        }
        let mut down = (pad.buttons & 0x3fff) as u16;
        for (i, (level, bit)) in [(pad.left_trigger, LEFT_TRIGGER), (pad.right_trigger, RIGHT_TRIGGER)].into_iter().enumerate() {
            let (peak, valley) = (&mut self.peaks[i], &mut self.valleys[i]);
            if self.down & bit != 0 {
                if level < LET_GO {
                    *valley = level;
                } else {
                    down |= bit;
                    *peak = peak.max(level);
                }
            } else if level > 0.5 {
                down |= bit;
                *peak = level;
            } else {
                *valley = valley.min(level);
            }
        }
        self.down = down;
        let (press, lift) = self.taps.edges(down, MOST_PAD, now);
        pad.buttons = (pad.buttons | u32::from(press & 0x3fff)) & !u32::from(lift & 0x3fff);
        let triggers = [(&mut pad.left_trigger, LEFT_TRIGGER), (&mut pad.right_trigger, RIGHT_TRIGGER)];
        for (i, (level, bit)) in triggers.into_iter().enumerate() {
            if press & bit != 0 && *level <= 0.5 {
                *level = self.peaks[i];
            }
            if lift & bit != 0 && *level > 0.5 {
                *level = self.valleys[i];
            }
        }
        pad
    }

    /// The title read `pad` ([`Taps::read`]).
    pub(super) fn read(&mut self, pad: PadState) {
        self.taps.read(pad);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::gameinput::{A, B, LEFT};

    fn pad(buttons: u32) -> PadState {
        PadState { buttons, ..PadState::default() }
    }

    fn trigger(right_trigger: f32) -> PadState {
        PadState { right_trigger, ..PadState::default() }
    }

    /// What the title sees reading `t` after a poll with `keys` at `now` ms.
    fn read(t: &mut Taps, keys: PadState, now: u64) -> PadState {
        let pad = t.poll(keys, true, now * 1000);
        t.read(pad);
        pad
    }

    /// Polls every 8 ms from `from` to before `to` ms with what `at` holds.
    fn hold(t: &mut PadTaps, from: u64, to: u64, at: impl Fn(u64) -> PadState) -> PadState {
        (from..to).step_by(8).fold(PadState::default(), |_, ms| t.poll(at(ms), true, ms * 1000))
    }

    #[test]
    fn a_16ms_press_reaches_a_30fps_reader_once_on_its_own_device() {
        let neutral = PadState::default();
        let held = PadState { buttons: A, right_trigger: 1., ..neutral };
        let mut slots: [Taps; 2] = Default::default();
        for slot in &mut slots {
            slot.poll(held, true, 8_000);
            assert_eq!(slot.poll(neutral, true, 24_000), held);
        }
        slots[1].read(held);
        assert_eq!(slots[1].poll(neutral, true, 32_000), neutral);
        let read = slots[0].poll(neutral, true, 32_000);
        assert_eq!(read, held);
        slots[0].read(read);
        assert_eq!(slots[0].poll(neutral, true, 40_000), neutral);
    }

    #[test]
    fn a_tap_waits_out_a_hitch_and_a_long_stall_drops_it() {
        let (rest, jump) = (pad(0), pad(A));
        let mut t = Taps::default();
        t.poll(jump, true, 8_000);
        // Let go 8 ms later; the title's next read comes after a frame of 800 ms.
        for now in (16..800).step_by(8) {
            t.poll(rest, true, now * 1000);
        }
        assert_eq!(read(&mut t, rest, 808), jump);
        assert_eq!(read(&mut t, rest, 841), rest);
        // One the title does not read for longer than KEEP is gone.
        t.poll(jump, true, 900_000);
        t.poll(rest, true, 960_000);
        assert_eq!(t.poll(rest, true, 1_890_000), jump);
        assert_eq!(read(&mut t, rest, 1_910), rest);
    }

    #[test]
    fn a_new_press_after_a_poll_stall_does_not_revive_expired_taps() {
        let mut taps = Taps::default();
        taps.poll(pad(A), true, 0);
        taps.poll(pad(0), true, 8_000);
        assert_eq!(read(&mut taps, pad(A), 1200), pad(A));
        assert_eq!(read(&mut taps, pad(0), 1216), pad(0));
        assert_eq!(read(&mut taps, pad(0), 1232), pad(0));
    }

    #[test]
    fn presses_between_two_reads_reach_the_title_one_by_one() {
        let mut t = Taps::default();
        // Three notches of the wheel, a press each, before the title reads once.
        for now in [8, 24, 40] {
            t.poll(pad(LEFT), true, now * 1000);
            t.poll(pad(0), true, (now + 8) * 1000);
        }
        let seen: Vec<bool> = (0..6).map(|n| read(&mut t, pad(0), 60 + 33 * n).buttons & LEFT != 0).collect();
        assert_eq!(seen, [true, false, true, false, true, false]);
    }

    #[test]
    fn a_press_after_a_read_hold_shows_a_release_first() {
        let rest = PadState::default();
        let crouch = PadState { buttons: B, left_trigger: 1., ..rest };
        let mut t = Taps::default();
        assert_eq!(read(&mut t, crouch, 8), crouch);
        // Let go and pressed again, held, before the next read.
        t.poll(rest, true, 16_000);
        assert_eq!(read(&mut t, crouch, 41), rest);
        assert_eq!(read(&mut t, crouch, 74), crouch);
        assert_eq!(read(&mut t, crouch, 107), crouch);
        assert_eq!(read(&mut t, rest, 140), rest);
    }

    #[test]
    fn unread_presses_are_capped_and_capture_changes_discard_them() {
        let (rest, tap) = (pad(0), pad(A));
        let mut t = Taps::default();
        for n in 0..10 {
            t.poll(tap, true, (8 + 16 * n) * 1000);
            t.poll(rest, true, (16 + 16 * n) * 1000);
        }
        let presses = (0..30).filter(|n| read(&mut t, rest, 200 + 33 * n).buttons & A != 0).count();
        assert_eq!(presses, usize::from(MOST));
        t.poll(tap, true, 2_000_000);
        assert_eq!(t.poll(rest, false, 2_008_000), rest);
        assert_eq!(t.poll(rest, true, 2_016_000), rest);
    }

    /// A key tapped at 200 ms while a pad holds the same button until
    /// `let_go`, the title reading every 32 ms: no press of it after that.
    #[test]
    fn a_key_tapped_inside_a_pad_s_hold_does_not_press_after_it() {
        for let_go in [400, 700, 1100] {
            let physical = |ms: u64| if ms < let_go { A } else { 0 };
            let (mut taps, mut was) = (Taps::default(), false);
            for ms in (8..=let_go + 400).step_by(8) {
                let key = if (200..216).contains(&ms) { A } else { 0 };
                let keys = taps.poll(pad(key), true, ms * 1000);
                if ms % 32 == 0 {
                    let merged = pad(keys.buttons | physical(ms));
                    taps.read(merged);
                    let down = merged.buttons & A != 0;
                    assert!(!(down && !was && ms >= let_go), "a late press at {ms} ms (let go at {let_go} ms)");
                    was = down;
                }
            }
        }
    }

    #[test]
    fn a_pad_press_inside_a_long_frame_reaches_the_title() {
        for (tap, rest) in [(pad(A), pad(0)), (trigger(0.8), trigger(0.0))] {
            let mut t = PadTaps::default();
            // Read, then a frame of 150 ms with a press of 60 ms in it.
            let before = hold(&mut t, 0, 20, |_| rest);
            t.read(before);
            let after = hold(&mut t, 24, 170, |ms| if (40..100).contains(&ms) { tap } else { rest });
            assert_eq!(after, tap);
            t.read(after);
            assert_eq!(hold(&mut t, 176, 200, |_| rest), rest, "one press, one read");
        }
    }

    #[test]
    fn a_pad_s_hold_and_its_release_pass_at_once() {
        let mut t = PadTaps::default();
        assert_eq!(t.poll(pad(A), true, 0), pad(A));
        t.read(pad(A));
        assert_eq!(hold(&mut t, 8, 400, |_| pad(A)), pad(A));
        assert_eq!(t.poll(pad(0), true, 400_000), pad(0));
        // A held trigger follows the finger, above and below half way.
        assert_eq!(t.poll(trigger(0.7), true, 408_000), trigger(0.7));
        t.read(trigger(0.7));
        for (n, level) in [0.9, 0.55, 0.45, 0.3, 0.52, 0.48, 0.6, 0.1, 0.0].into_iter().enumerate() {
            let now = 416_000 + 8_000 * n as u64;
            assert_eq!(t.poll(trigger(level), true, now), trigger(level));
            if n % 2 == 0 {
                t.read(trigger(level));
            }
        }
    }

    /// The sticks, a trigger at rest and a light pull are the pad's own at
    /// every poll, whatever waits.
    #[test]
    fn what_is_not_a_press_is_never_touched() {
        let mut t = PadTaps::default();
        t.poll(pad(A), true, 0);
        for n in 1..20u64 {
            let at = n as f32 / 20.0;
            let moved = PadState { left_x: at, right_y: -at, left_trigger: at / 2.0, ..PadState::default() };
            let seen = t.poll(moved, true, n * 8_000);
            assert_eq!(seen, PadState { buttons: A, ..moved });
        }
    }

    #[test]
    fn two_pad_presses_inside_a_frame_stay_two() {
        let at = |t: &mut PadTaps, level: f32, ms: u64| t.poll(trigger(level), true, ms * 1000);
        let mut t = PadTaps::default();
        // Down at the read, let go to 0.1 and pulled again before the next.
        let first = at(&mut t, 0.9, 0);
        t.read(first);
        at(&mut t, 0.1, 8);
        assert_eq!(at(&mut t, 0.7, 16), trigger(0.1));
        t.read(trigger(0.1));
        assert_eq!(at(&mut t, 0.8, 24), trigger(0.8));
        t.read(trigger(0.8));
        assert_eq!(at(&mut t, 0.0, 32), trigger(0.0));
    }

    #[test]
    fn a_mashed_pad_button_stops_with_the_finger() {
        let mut t = PadTaps::default();
        // Ten presses in 800 ms while the title reads every 160 ms.
        let mash = |ms: u64| pad(if ms < 800 && ms % 80 < 40 { A } else { 0 });
        let mut late = 0;
        for n in 1..=12 {
            let seen = hold(&mut t, 160 * (n - 1), 160 * n, mash);
            t.read(seen);
            late += u32::from(160 * n > 800 && seen.buttons & A != 0);
        }
        assert!(late <= 2, "{late} presses after the last one");
    }

    #[test]
    fn a_menu_over_the_game_drops_unread_pad_presses() {
        let mut t = PadTaps::default();
        t.poll(pad(A), true, 0);
        assert_eq!(t.poll(pad(0), false, 8_000), pad(0));
        assert_eq!(t.poll(pad(0), true, 16_000), pad(0));
    }
}
