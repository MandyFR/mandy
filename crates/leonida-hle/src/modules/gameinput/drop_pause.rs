//! The pad in use dropping out (unplugged, flat battery). The keyboard's
//! stand-in pad connects whenever the host has no pad, so when the last one
//! went the title was handed another gamepad in the same poll and play just
//! went on: its own "controller disconnected" screen, the one a console
//! shows (play paused, "press A"), never came up.
//!
//! Now, when the pad the player was using goes, the stand-in is held back:
//! the title has no gamepad and shows that screen. The next key or mouse
//! button press brings the stand-in back (the keyboard and mouse carry on,
//! the title's screen takes their A), and a pad connecting again is the
//! title's to take.
//!
//! "In use" means a pad was pressed after the keyboard and mouse last were
//! (a key, a click, the wheel, or the mouse moved [`MOUSE_MOVED`] counts
//! while captured: aiming with the mouse is using it): a pad left idle, say
//! switching itself off while the keyboard plays, changes nothing. Nor does a drop while F10 or the pipeline hold owns
//! input, and presses made while it does say nothing of the device in use.
//!
//! The pads seen here are the devices after [`super::grace`]: a pad is gone
//! only once it stayed away past the grace period, so an emulator making its
//! virtual pad again pauses nothing. `LEONIDA_PAD_DROP_PAUSE=0` turns the
//! hold off (`State::poll`).

use std::time::{Duration, Instant};

use super::{KeyState, PADS, PadState};

/// A trigger pulled past this is pressed.
const TRIGGER_PRESSED: f32 = 0.25;
/// A stick pushed past this on an axis, for [`STICK_HELD`], is a press: a
/// worn stick drifts past a quarter of its travel, not past half for a
/// tenth of a second.
const STICK_PUSHED: f32 = 0.5;
const STICK_HELD: Duration = Duration::from_millis(100);

/// Raw mouse travel (|dx| + |dy|, counts) since the last device used that
/// counts as using the mouse: well under a millimetre of a slow aim at
/// usual DPIs, above the odd count a mouse knocked by a vibrating pad on
/// the desk sends.
const MOUSE_MOVED: u32 = 16;

/// The kind of device the player pressed something on last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Used {
    Pad,
    KeyboardMouse,
}

/// Press edges between two polls: a key going down, a mouse button message
/// on the window, the mouse moving or its wheel turning, a pad button or
/// trigger going down or a stick pushed and held ([`STICK_PUSHED`]). Each
/// part is compared and stored on every poll, whatever the others found.
#[derive(Default)]
struct Presses {
    /// Whether a poll was seen: the first only takes the counts.
    primed: bool,
    /// Virtual keys held at the last poll, one bit each.
    keys: [u64; 4],
    /// The window's mouse button-down count at the last poll.
    mouse: u32,
    /// The mouse's travel count ([`super::mouse::activity`]) when it last
    /// counted as moved, or when a pad was last pressed.
    travel: u32,
    /// Per device: buttons down, triggers pulled, and since when a stick
    /// is pushed (and whether that push was counted).
    pad_buttons: [u32; PADS],
    pad_triggers: [bool; PADS],
    stick_since: [Option<Instant>; PADS],
    stick_counted: [bool; PADS],
}

impl Presses {
    /// (a pad pressed something, the keyboard or mouse did) since the last
    /// poll.
    fn poll(
        &mut self,
        pads: &[Option<PadState>; PADS],
        keys: &[KeyState],
        (mouse, travel): (u32, u32),
        at: Instant,
    ) -> (bool, bool) {
        if !std::mem::replace(&mut self.primed, true) {
            self.mouse = mouse;
            self.travel = travel;
        }
        let mut held = [0u64; 4];
        for k in keys {
            held[usize::from(k.virtual_key >> 6)] |= 1 << (k.virtual_key & 63);
        }
        let key = held.iter().zip(&self.keys).any(|(now, before)| now & !before != 0);
        self.keys = held;
        let click = std::mem::replace(&mut self.mouse, mouse) != mouse;
        let mut pad = false;
        for (slot, p) in pads.iter().enumerate() {
            let p = p.unwrap_or_default();
            let triggers = p.left_trigger > TRIGGER_PRESSED || p.right_trigger > TRIGGER_PRESSED;
            pad |= p.buttons & !self.pad_buttons[slot] != 0 || (triggers && !self.pad_triggers[slot]);
            self.pad_buttons[slot] = p.buttons;
            self.pad_triggers[slot] = triggers;
            let pushed = [p.left_x, p.left_y, p.right_x, p.right_y].iter().any(|v| v.abs() > STICK_PUSHED);
            if pushed {
                let since = *self.stick_since[slot].get_or_insert(at);
                if !self.stick_counted[slot] && at.saturating_duration_since(since) >= STICK_HELD {
                    self.stick_counted[slot] = true;
                    pad = true;
                }
            } else {
                self.stick_since[slot] = None;
                self.stick_counted[slot] = false;
            }
        }
        let moved = travel.wrapping_sub(self.travel) >= MOUSE_MOVED;
        if moved || pad {
            self.travel = travel;
        }
        (pad, key || click || moved)
    }
}

/// One poll, as the hold sees it.
#[derive(Clone, Copy, Default)]
struct Seen {
    /// A host pad is connected.
    any_pad: bool,
    /// A pad pressed something since the last poll.
    pad: bool,
    /// A key or the mouse (button, wheel, motion) did.
    keyboard_mouse: bool,
    /// F10 or the pipeline hold owns input.
    blocked: bool,
}

#[derive(Default)]
pub(super) struct DropPause {
    presses: Presses,
    last: Option<Used>,
    had_pad: bool,
    held: bool,
}

impl DropPause {
    /// One poll of the host's pads, keys and mouse activity (button-down
    /// count and travel, [`super::mouse::activity`]; before
    /// F10 or the pipeline hold blanks them): whether the keyboard's stand-in
    /// pad is held back.
    pub(super) fn poll(
        &mut self,
        pads: &[Option<PadState>; PADS],
        keys: &[KeyState],
        mouse: (u32, u32),
        blocked: bool,
        at: Instant,
    ) -> bool {
        let (pad, keyboard_mouse) = self.presses.poll(pads, keys, mouse, at);
        self.step(Seen {
            any_pad: pads.iter().any(Option::is_some),
            pad,
            keyboard_mouse,
            blocked,
        })
    }

    fn step(&mut self, seen: Seen) -> bool {
        if !seen.blocked {
            if seen.keyboard_mouse {
                self.last = Some(Used::KeyboardMouse);
            } else if seen.pad {
                self.last = Some(Used::Pad);
            }
        }
        let lost = self.had_pad && !seen.any_pad;
        let found = !self.had_pad && seen.any_pad;
        self.had_pad = seen.any_pad;
        if self.held {
            if found {
                tracing::info!("input: a pad connected after the pad in use dropped out");
                self.held = false;
            } else if self.last == Some(Used::KeyboardMouse) {
                tracing::info!("input: keyboard or mouse pressed after the pad dropped out: the stand-in pad connects");
                self.held = false;
            }
        } else if lost {
            if seen.blocked {
                tracing::info!("input: the pad in use is gone while F10 or the pipeline hold owns input: the stand-in pad connects");
            } else if self.last != Some(Used::Pad) {
                tracing::info!(last = ?self.last, "input: a pad is gone, not the device used last: the stand-in pad connects");
            } else {
                tracing::info!(
                    "input: the pad in use is gone: the title has no gamepad (its own controller-disconnected screen) \
                     until a key, a mouse button or a pad"
                );
                self.held = true;
            }
        }
        self.held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAD_PRESS: Seen = Seen {
        any_pad: true,
        pad: true,
        keyboard_mouse: false,
        blocked: false,
    };
    const PAD_IDLE: Seen = Seen { pad: false, ..PAD_PRESS };
    const GONE: Seen = Seen {
        any_pad: false,
        pad: false,
        keyboard_mouse: false,
        blocked: false,
    };
    const KEY: Seen = Seen { keyboard_mouse: true, ..GONE };

    #[test]
    fn the_pad_in_use_going_holds_the_stand_in_back_until_a_key_or_click() {
        let mut p = DropPause::default();
        assert!(!p.step(PAD_PRESS));
        assert!(!p.step(PAD_IDLE));
        assert!((0..1000).all(|_| p.step(GONE)), "held while nothing is pressed");
        // The press that ends it reaches the title on the stand-in.
        assert!(!p.step(KEY));
        assert!(!p.step(GONE));
    }

    #[test]
    fn the_pad_coming_back_ends_it_and_another_drop_holds_again() {
        let mut p = DropPause::default();
        p.step(PAD_PRESS);
        assert!(p.step(GONE));
        assert!(!p.step(PAD_IDLE), "the pad is back: the title's to take");
        // Still the device used last: going again holds again.
        assert!(p.step(GONE));
        assert!(!p.step(PAD_IDLE));
        // The keyboard used since, the pad idle: its drop holds nothing.
        assert!(!p.step(Seen { keyboard_mouse: true, ..PAD_IDLE }));
        assert!(!p.step(GONE));
        // Pressed again, it is the pad in use again.
        assert!(!p.step(PAD_IDLE));
        assert!(!p.step(PAD_PRESS));
        assert!(p.step(GONE));
    }

    #[test]
    fn no_hold_for_an_idle_pad_a_pad_never_pressed_or_a_drop_under_f10() {
        // Never pressed (and nothing else was).
        let mut p = DropPause::default();
        p.step(PAD_IDLE);
        assert!(!p.step(GONE));
        // Pressed, then the keyboard played on.
        let mut p = DropPause::default();
        p.step(PAD_PRESS);
        p.step(Seen { keyboard_mouse: true, ..PAD_IDLE });
        assert!(!p.step(GONE));
        // Gone while F10 or the pipeline hold owns input.
        let mut p = DropPause::default();
        p.step(PAD_PRESS);
        assert!(!p.step(Seen { blocked: true, ..GONE }));
        assert!(!p.step(GONE));
        // Starting with no pad holds nothing.
        let mut p = DropPause::default();
        assert!(!p.step(GONE));
    }

    #[test]
    fn presses_under_f10_do_not_say_which_device_is_in_use() {
        // Keys typed in F10, then the pad goes once it closed: still the pad in use.
        let mut p = DropPause::default();
        p.step(PAD_PRESS);
        p.step(Seen { keyboard_mouse: true, blocked: true, ..PAD_IDLE });
        assert!(p.step(GONE));
        // The pad pressed only in F10 while the keyboard plays: not in use.
        let mut p = DropPause::default();
        p.step(Seen { keyboard_mouse: true, ..PAD_IDLE });
        p.step(Seen { pad: true, blocked: true, ..PAD_IDLE });
        assert!(!p.step(GONE));
    }

    fn t0() -> Instant {
        static T0: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
        *T0
    }

    fn at(ms: u64) -> Instant {
        t0() + Duration::from_millis(ms)
    }

    fn key(vk: u8) -> KeyState {
        KeyState { virtual_key: vk, ..Default::default() }
    }

    fn pad(buttons: u32, left_x: f32) -> Option<PadState> {
        Some(PadState { buttons, left_x, ..Default::default() })
    }

    #[test]
    fn every_key_click_and_pad_press_is_an_edge_of_its_own() {
        let mut p = Presses::default();
        let none = [None; PADS];
        assert_eq!(p.poll(&none, &[key(b'W')], (0, 0), t0()), (false, true));
        assert_eq!(p.poll(&none, &[key(b'W')], (0, 0), t0()), (false, false), "held is no new press");
        // A second key over a held one, then up and down again.
        assert_eq!(p.poll(&none, &[key(b'W'), key(b'A')], (0, 0), t0()), (false, true));
        assert_eq!(p.poll(&none, &[], (0, 0), t0()), (false, false));
        assert_eq!(p.poll(&none, &[key(b'W')], (0, 0), t0()), (false, true));
        // A click while a key is held.
        assert_eq!(p.poll(&none, &[key(b'W')], (1, 0), t0()), (false, true));
        assert_eq!(p.poll(&none, &[key(b'W')], (1, 0), t0()), (false, false));
        // Pad: a button, a second button over it, a stick off rest, drift under the dead zone.
        let pads = |a, x| [None, pad(a, x), None, None];
        assert_eq!(p.poll(&pads(0, 0.1), &[], (1, 0), t0()), (false, false));
        assert_eq!(p.poll(&pads(0x1000, 0.1), &[], (1, 0), t0()), (true, false));
        assert_eq!(p.poll(&pads(0x1000, 0.1), &[], (1, 0), t0()), (false, false));
        assert_eq!(p.poll(&pads(0x3000, 0.1), &[], (1, 0), t0()), (true, false));
        assert_eq!(p.poll(&pads(0, 0.1), &[], (1, 0), t0()), (false, false));
        // A stick drifting past a quarter is no press; pushed past half, it
        // is once held 100 ms, once per push.
        assert_eq!(p.poll(&pads(0, 0.4), &[], (1, 0), at(0)), (false, false));
        assert_eq!(p.poll(&pads(0, 0.9), &[], (1, 0), at(10)), (false, false));
        assert_eq!(p.poll(&pads(0, -0.9), &[], (1, 0), at(60)), (false, false));
        assert_eq!(p.poll(&pads(0, 0.9), &[], (1, 0), at(110)), (true, false));
        assert_eq!(p.poll(&pads(0, 0.9), &[], (1, 0), at(400)), (false, false));
        assert_eq!(p.poll(&pads(0, 0.0), &[], (1, 0), at(410)), (false, false));
        assert_eq!(p.poll(&pads(0, 0.9), &[], (1, 0), at(420)), (false, false));
        assert_eq!(p.poll(&pads(0, 0.0), &[], (1, 0), at(480)), (false, false), "a flick back under 100 ms");
        // A trigger pulled is a press, at once.
        let trigger = |v| [None, Some(PadState { right_trigger: v, ..Default::default() }), None, None];
        assert_eq!(p.poll(&trigger(0.2), &[], (1, 0), at(500)), (false, false));
        assert_eq!(p.poll(&trigger(0.6), &[], (1, 0), at(508)), (true, false));
        assert_eq!(p.poll(&trigger(0.6), &[], (1, 0), at(516)), (false, false));
        // Both in one poll.
        assert_eq!(p.poll(&pads(0x1000, 0.9), &[key(b'E')], (2, 0), t0()), (true, true));
    }

    #[test]
    fn mouse_motion_and_the_wheel_count_as_using_the_mouse() {
        let mut p = Presses::default();
        let none = [None; PADS];
        // The first poll only takes the counts, however large.
        assert_eq!(p.poll(&none, &[], (7, 90_000), t0()), (false, false));
        // A few counts of jitter, even adding up over polls, are not a move...
        assert_eq!(p.poll(&none, &[], (7, 90_005), t0()), (false, false));
        assert_eq!(p.poll(&none, &[], (7, 90_015), t0()), (false, false));
        // ...one more is: a slow aim gets there.
        assert_eq!(p.poll(&none, &[], (7, 90_016), t0()), (false, true));
        assert_eq!(p.poll(&none, &[], (7, 90_016), t0()), (false, false));
        // A wheel message alone, across the counter wrapping.
        let mut p = Presses::default();
        p.poll(&none, &[], (0, u32::MAX - 3), t0());
        assert_eq!(p.poll(&none, &[], (0, (u32::MAX - 3).wrapping_add(super::super::mouse::WHEEL_TRAVEL)), t0()), (false, true));
        // A pad press restarts the count: motion before it says nothing after.
        let pads = |a| [Some(PadState { buttons: a, ..Default::default() }), None, None, None];
        let mut p = Presses::default();
        p.poll(&pads(0), &[], (0, 0), t0());
        assert_eq!(p.poll(&pads(0), &[], (0, 10), t0()), (false, false));
        assert_eq!(p.poll(&pads(0x1000), &[], (0, 12), t0()), (true, false));
        assert_eq!(p.poll(&pads(0x1000), &[], (0, 20), t0()), (false, false));
    }

    #[test]
    fn aiming_with_the_mouse_after_the_pad_then_losing_it_is_no_pause() {
        let mut p = DropPause::default();
        let pad = [Some(PadState { buttons: 0x1000, ..Default::default() }), None, None, None];
        let idle = [Some(PadState::default()), None, None, None];
        assert!(!p.poll(&idle, &[], (0, 0), false, t0()));
        assert!(!p.poll(&pad, &[], (0, 0), false, t0()));
        assert!(!p.poll(&idle, &[], (0, 400), false, t0()), "the mouse aims");
        assert!(!p.poll(&[None; PADS], &[], (0, 400), false, t0()), "the pad goes: no hold");
    }

    #[test]
    fn a_key_pressed_with_the_pad_in_the_same_poll_counts_as_the_keyboard() {
        let mut p = DropPause::default();
        p.step(PAD_PRESS);
        p.step(Seen { pad: true, keyboard_mouse: true, ..PAD_IDLE });
        assert!(!p.step(GONE));
    }
}
