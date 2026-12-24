//! Keys and pad buttons to [`Input`]s: presses, with Up, Down, Left and
//! Right repeating while held, and which keys the title must not see.
//! Platform-free: the poller (`crate::poll`) feeds it what is held.

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use crate::model::Input;

/// Virtual keys.
pub const VK_BACK: u8 = 0x08;
pub const VK_RETURN: u8 = 0x0D;
pub const VK_LEFT: u8 = 0x25;
pub const VK_UP: u8 = 0x26;
pub const VK_RIGHT: u8 = 0x27;
pub const VK_DOWN: u8 = 0x28;
pub const VK_NUMPAD0: u8 = 0x60;
pub const VK_NUMPAD2: u8 = 0x62;
pub const VK_NUMPAD4: u8 = 0x64;
pub const VK_NUMPAD5: u8 = 0x65;
pub const VK_NUMPAD6: u8 = 0x66;
pub const VK_NUMPAD8: u8 = 0x68;
pub const VK_F4: u8 = 0x73;
/// Either Alt.
pub const VK_MENU: u8 = 0x12;
pub const VK_INSERT: u8 = 0x2D;
pub const VK_ADD: u8 = 0x6B;

/// The key that opens and closes the menu: [`VK_F4`] unless the player chose another (0: none).
static TOGGLE_KEY: AtomicU8 = AtomicU8::new(VK_F4);

/// The player's key for the menu (`controls.ini`, `trainer_key`): a function key, or 0 for none.
pub fn set_toggle_key(vk: u8) {
    TOGGLE_KEY.store(vk, Ordering::Relaxed);
}

pub fn toggle_key() -> u8 {
    TOGGLE_KEY.load(Ordering::Relaxed)
}

/// Its name (`F4`); none without one.
pub fn toggle_name() -> Option<String> {
    function_name(toggle_key())
}

/// The name of a function key.
pub fn function_name(vk: u8) -> Option<String> {
    (0x70..=0x7B).contains(&vk).then(|| format!("F{}", vk - 0x6F))
}

/// The keys the menu reads, and what each asks: the first, in whose place
/// [`toggle_key`] stands, opens and closes; the arrows or the number pad's 8, 2, 4, 6 move; Enter or 5 selects;
/// Backspace or 0 goes back; Insert or + makes the line a favourite.
const KEYS: [(u8, Input); 15] = [
    (VK_F4, Input::Toggle),
    (VK_UP, Input::Up),
    (VK_NUMPAD8, Input::Up),
    (VK_DOWN, Input::Down),
    (VK_NUMPAD2, Input::Down),
    (VK_LEFT, Input::Left),
    (VK_NUMPAD4, Input::Left),
    (VK_RIGHT, Input::Right),
    (VK_NUMPAD6, Input::Right),
    (VK_RETURN, Input::Select),
    (VK_NUMPAD5, Input::Select),
    (VK_BACK, Input::Back),
    (VK_NUMPAD0, Input::Back),
    (VK_INSERT, Input::Favourite),
    (VK_ADD, Input::Favourite),
];

/// The place of `vk` in [`KEYS`], `toggle` in the first one's.
fn place(toggle: u8, vk: u8) -> Option<usize> {
    if vk == toggle {
        return (vk != 0).then_some(0);
    }
    KEYS.iter().skip(1).position(|(key, _)| *key == vk).map(|i| i + 1)
}

/// The keys the menu reads now.
pub fn keys() -> impl Iterator<Item = u8> {
    keys_with(toggle_key())
}

fn keys_with(toggle: u8) -> impl Iterator<Item = u8> {
    KEYS.iter().enumerate().map(move |(i, (vk, _))| if i == 0 { toggle } else { *vk }).filter(|&vk| vk != 0)
}

/// XInput pad buttons.
pub const PAD_UP: u16 = 0x0001;
pub const PAD_DOWN: u16 = 0x0002;
pub const PAD_LEFT: u16 = 0x0004;
pub const PAD_RIGHT: u16 = 0x0008;
/// Menu (Start, Options) and View (Back, Create).
pub const PAD_START: u16 = 0x0010;
pub const PAD_BACK: u16 = 0x0020;
pub const PAD_LB: u16 = 0x0100;
pub const PAD_RB: u16 = 0x0200;
pub const PAD_A: u16 = 0x1000;
pub const PAD_B: u16 = 0x2000;
/// Leonida: X and Y, read by the F1 menu ([`settings_pad`]): the recommended value, the default value. X makes the
/// trainer's line a favourite.
pub const PAD_X: u16 = 0x4000;
pub const PAD_Y: u16 = 0x8000;

/// The pad buttons the menu reads while open (and keeps from the title).
pub const PAD_MENU: u16 = PAD_UP | PAD_DOWN | PAD_LEFT | PAD_RIGHT | PAD_A | PAD_B | PAD_X;

/// Held this long, a key starts repeating, then at this rate, and faster
/// still once held a while.
const DELAY: Duration = Duration::from_millis(320);
const RATE: Duration = Duration::from_millis(75);
const FAST_AFTER: Duration = Duration::from_millis(1600);
const FAST_RATE: Duration = Duration::from_millis(35);
/// A second open or close this soon after one is a bounce.
const TOGGLE_GAP: Duration = Duration::from_millis(200);

/// What is held: keyboard keys and pad buttons, as [`Input`]s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held(u8);

impl Held {
    fn bit(input: Input) -> u8 {
        1 << match input {
            Input::Toggle => 0,
            Input::Up => 1,
            Input::Down => 2,
            Input::Left => 3,
            Input::Right => 4,
            Input::Select => 5,
            Input::Back => 6,
            Input::Favourite => 7,
        }
    }

    pub fn with(mut self, input: Input) -> Held {
        self.0 |= Held::bit(input);
        self
    }

    pub fn has(self, input: Input) -> bool {
        self.0 & Held::bit(input) != 0
    }

    /// The inputs of the keys in `down` (virtual keys held).
    pub fn of_keys(down: impl IntoIterator<Item = u8>) -> Held {
        down.into_iter().fold(Held::default(), |held, vk| {
            match place(toggle_key(), vk) {
                Some(i) => held.with(KEYS[i].1),
                None => held,
            }
        })
    }

    /// The inputs of pad `buttons`: the d-pad moves, A selects, B goes
    /// back and X makes a favourite. The pad's chord that opens and closes the menu (LB + RB, then
    /// Menu held) is read by the runtime on every pad (`crate::pad_toggle`),
    /// not here.
    pub fn of_pad(buttons: u16) -> Held {
        let mut held = Held::default();
        for (bit, input) in [
            (PAD_UP, Input::Up),
            (PAD_DOWN, Input::Down),
            (PAD_LEFT, Input::Left),
            (PAD_RIGHT, Input::Right),
            (PAD_A, Input::Select),
            (PAD_B, Input::Back),
            (PAD_X, Input::Favourite),
        ] {
            if buttons & bit != 0 {
                held = held.with(input);
            }
        }
        held
    }

    pub fn union(self, other: Held) -> Held {
        Held(self.0 | other.0)
    }
}

const ALL: [Input; 8] = [
    Input::Toggle,
    Input::Up,
    Input::Down,
    Input::Left,
    Input::Right,
    Input::Select,
    Input::Back,
    Input::Favourite,
];

fn repeats(input: Input) -> bool {
    matches!(input, Input::Up | Input::Down | Input::Left | Input::Right)
}

/// Turns what is held, sampled over time, into presses.
#[derive(Debug, Default)]
pub struct Keys {
    held: Held,
    /// When each input went down and when it last fired.
    since: [Option<(Instant, Instant)>; 8],
    last_toggle: Option<Instant>,
}

impl Keys {
    /// What `held` (sampled at `now`) asks for since the last sample.
    pub fn step(&mut self, held: Held, now: Instant) -> Vec<Input> {
        let mut out = Vec::new();
        for (i, &input) in ALL.iter().enumerate() {
            let (was, is) = (self.held.has(input), held.has(input));
            match (was, is) {
                (false, true) => {
                    self.since[i] = Some((now, now));
                    if input == Input::Toggle {
                        if self.last_toggle.is_some_and(|t| now - t < TOGGLE_GAP) {
                            continue;
                        }
                        self.last_toggle = Some(now);
                    }
                    out.push(input);
                }
                (true, true) if repeats(input) => {
                    let Some((down, fired)) = self.since[i] else {
                        continue;
                    };
                    let held_for = now - down;
                    let rate = if held_for >= FAST_AFTER {
                        FAST_RATE
                    } else {
                        RATE
                    };
                    let due = if fired == down {
                        down + DELAY
                    } else {
                        fired + rate
                    };
                    if now >= due {
                        self.since[i] = Some((down, now));
                        out.push(input);
                    }
                }
                (_, false) => self.since[i] = None,
                _ => {}
            }
        }
        self.held = held;
        out
    }
}

/// F4 with Alt down is the window's, which it closes, and not the menu's: it opened as the game ended. It stays the
/// window's until F4 is let go of, with Alt let go of first or not. Adapted from a GPL-3.0-or-later port
/// (docs/credits.md).
#[derive(Debug, Default)]
pub struct WindowKeys {
    closing: bool,
}

impl WindowKeys {
    /// Whether F4 is the menu's in this sample.
    pub fn leaves_f4(&mut self, f4: bool, alt: bool) -> bool {
        self.closing = f4 && (self.closing || alt);
        !self.closing
    }
}

/// Which keys the title must not see: all of the menu's while it is open,
/// and after it closes those still held from then until they are let go
/// (the Enter or Backspace that closed it does not reach the title).
#[derive(Debug, Default)]
pub struct Withheld {
    mask: u16,
}

impl Withheld {
    /// The mask (bit `i`: `KEYS[i]`) for keys `down` with the menu `open`.
    pub fn update(&mut self, open: bool, down: impl Fn(u8) -> bool) -> u16 {
        let held = keys().filter(|&vk| down(vk)).filter_map(|vk| place(toggle_key(), vk)).fold(0u16, |m, i| m | 1 << i);
        self.mask = if open {
            (1u16 << KEYS.len()) - 1
        } else {
            self.mask & held
        };
        self.mask
    }
}

/// Whether `vk` is withheld under `mask`.
pub fn withheld(mask: u16, vk: u8) -> bool {
    place(toggle_key(), vk).is_some_and(|i| mask & (1 << i) != 0)
}

/// Leonida: what the F1 settings menu (`leonida-gpu`, `host/menu.rs`)
/// takes from a pad, as the keys it stands for: View + Menu or LB + RB +
/// View open and close it (F1; the trainer menu has LB + RB + Menu), the
/// d-pad moves and changes (the arrows), A confirms (Enter), B closes
/// (Esc), LB and RB turn the page (Shift+Tab, Tab). No combination of ours
/// uses RB with the d-pad: players reported it switches the character in
/// game. Not called in this tree (the F1 menu reads the pad in `leonida-hle`).
pub mod settings_pad {
    use super::{
        PAD_A, PAD_B, PAD_BACK, PAD_DOWN, PAD_LB, PAD_LEFT, PAD_RB, PAD_RIGHT, PAD_START, PAD_UP,
        PAD_X, PAD_Y,
    };

    /// The combinations that open and close the menu: View + Menu, LB + RB + View.
    pub const TOGGLES: [u16; 2] = [PAD_BACK | PAD_START, PAD_LB | PAD_RB | PAD_BACK];

    pub const VK_TAB: u16 = 0x09;
    pub const VK_RETURN: u16 = 0x0D;
    pub const VK_ESCAPE: u16 = 0x1B;
    pub const VK_LEFT: u16 = 0x25;
    pub const VK_UP: u16 = 0x26;
    pub const VK_RIGHT: u16 = 0x27;
    pub const VK_DOWN: u16 = 0x28;
    pub const VK_F1: u16 = 0x70;
    /// The previous page: no key of its own on the keyboard (Shift+Tab), so a code of the menu's.
    pub const PREVIOUS_PAGE: u16 = 0x1_09;
    /// Leonida: the row picked set to the value recommended for this card: R on the keyboard, X on the pad.
    pub const RECOMMENDED: u16 = 0x52;
    /// Leonida: the row picked set back to its default: D on the keyboard, Y on the pad.
    pub const DEFAULT_VALUE: u16 = 0x44;

    /// The keys held for pad `buttons`: one of [`TOGGLES`] is F1 alone.
    pub fn held(buttons: u16) -> Vec<u16> {
        if TOGGLES.iter().any(|&chord| buttons & chord == chord) {
            return vec![VK_F1];
        }
        [
            (PAD_UP, VK_UP),
            (PAD_DOWN, VK_DOWN),
            (PAD_LEFT, VK_LEFT),
            (PAD_RIGHT, VK_RIGHT),
            (PAD_A, VK_RETURN),
            (PAD_B, VK_ESCAPE),
            (PAD_LB, PREVIOUS_PAGE),
            (PAD_X, RECOMMENDED),
            (PAD_Y, DEFAULT_VALUE),
        ]
        .into_iter()
        .filter(|(bit, _)| buttons & bit != 0)
        .map(|(_, vk)| vk)
        .collect()
    }

    /// RB turns the page when it is let go without View or Menu pressed
    /// while it was held, so LB + RB + View (the combination that closes
    /// the menu) turns no page. Right or Left with it is the d-pad's own.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct Bumper {
        down: bool,
        chord: bool,
    }

    impl Bumper {
        /// The next page's Tab, once, when RB alone is let go.
        pub fn step(&mut self, buttons: u16) -> Option<u16> {
            let down = buttons & PAD_RB != 0;
            let was = std::mem::replace(&mut self.down, down);
            if down {
                self.chord |= buttons & (PAD_BACK | PAD_START) != 0;
                if !was {
                    self.chord = buttons & (PAD_BACK | PAD_START) != 0;
                }
                return None;
            }
            (was && !std::mem::take(&mut self.chord)).then_some(VK_TAB)
        }
    }
}

/// The character key `vk` types on the search page: A to Z, the digits over the letters and space. The number
/// pad's digits move the cursor, they type nothing.
pub fn typed(vk: u8) -> Option<char> {
    match vk {
        b'A'..=b'Z' | b'0'..=b'9' => Some(char::from(vk)),
        0x20 => Some(' '),
        _ => None,
    }
}

/// The character keys pressed, once each, while the search page is open; those pressed then stay
/// withheld from the title until let go.
#[derive(Debug, Default)]
pub struct Typed {
    /// Held at the last sample, and pressed while typing.
    down: u64,
    ours: u64,
}

impl Typed {
    /// The keys gone down since the last sample, when `active`; `down` says whether a key is held.
    pub fn step(&mut self, active: bool, down: impl Fn(u8) -> bool) -> Vec<u8> {
        // Not typing and nothing of ours held: no key is read. Every key counts as held, so one
        // already down when the search page opens is no press until it is let go.
        if !active && self.ours == 0 {
            self.down = u64::MAX;
            return Vec::new();
        }
        let mut pressed = Vec::new();
        for vk in 0x20u8..0x60 {
            let Some(_) = typed(vk) else { continue };
            let bit = 1u64 << (vk - 0x20);
            let is = down(vk);
            if is && self.down & bit == 0 && active {
                pressed.push(vk);
                self.ours |= bit;
            }
            if is {
                self.down |= bit;
            } else {
                self.down &= !bit;
                self.ours &= !bit;
            }
        }
        pressed
    }

    /// Whether a key pressed while typing is still held.
    pub fn any_held(&self) -> bool {
        self.ours != 0
    }
}

#[cfg(test)]
mod typing_tests {
    use super::*;

    #[test]
    fn typed_keys_fire_once_while_active_and_stay_withheld_until_let_go() {
        assert_eq!((typed(b'Q'), typed(b'7'), typed(0x20), typed(VK_NUMPAD5)), (Some('Q'), Some('7'), Some(' '), None));
        let mut t = Typed::default();
        assert!(t.step(false, |vk| vk == b'W').is_empty());
        assert!(!t.any_held());
        assert!(t.step(true, |vk| vk == b'W').is_empty(), "held before typing began");
        let mut t = Typed::default();
        assert_eq!(t.step(true, |vk| vk == b'W'), [b'W']);
        assert!(t.step(true, |vk| vk == b'W').is_empty());
        assert!(t.step(false, |vk| vk == b'W').is_empty() && t.any_held());
        t.step(false, |_| false);
        assert!(!t.any_held());
        assert!(t.step(false, |_| panic!("no key is read while not typing")).is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(t: Instant, n: u64) -> Instant {
        t + Duration::from_millis(n)
    }

    #[test]
    fn f4_with_alt_is_the_windows_until_it_is_let_go() {
        let (mut w, mut k, t) = (WindowKeys::default(), Keys::default(), Instant::now());
        let mut at = 0;
        // The menu's presses for F4 and Alt down or not, a sample each.
        let mut sample = |f4: bool, alt: bool| {
            at += 300;
            let ours = w.leaves_f4(f4, alt);
            let down = [VK_F4].into_iter().filter(|_| f4 && ours);
            k.step(Held::of_keys(down), ms(t, at)).len()
        };
        // F4 alone opens the menu.
        assert_eq!([sample(true, false), sample(true, false), sample(false, false)], [1, 0, 0]);
        // Alt, then F4, Alt let go of first: nothing. The next F4 alone opens it again.
        assert_eq!([sample(false, true), sample(true, true), sample(true, false), sample(false, false)], [0; 4]);
        assert_eq!(sample(true, false), 1);
        // Alt pressed while F4 is held already: no second press when it is let go of.
        assert_eq!([sample(true, true), sample(true, false), sample(false, false)], [0; 3]);
    }

    #[test]
    fn the_menu_reads_the_players_key_in_the_place_of_f4() {
        const F9: u8 = 0x78;
        let input = |toggle, vk| place(toggle, vk).map(|i| KEYS[i].1);
        assert_eq!((input(VK_F4, VK_F4), input(VK_F4, F9)), (Some(Input::Toggle), None));
        assert_eq!((input(F9, F9), input(F9, VK_F4)), (Some(Input::Toggle), None), "F4 is the title's, or a mod's");
        assert_eq!(input(F9, VK_UP), Some(Input::Up));
        assert!(keys_with(F9).any(|vk| vk == F9) && !keys_with(F9).any(|vk| vk == VK_F4));
        // None: nothing opens it, and no key 0 is asked for.
        assert_eq!((input(0, 0), input(0, VK_F4)), (None, None));
        assert_eq!(keys_with(0).count(), KEYS.len() - 1);
        let names = [0x70, VK_F4, 0x7B, 0, VK_UP].map(function_name);
        assert_eq!(names.map(Option::unwrap_or_default), ["F1", "F4", "F12", "", ""]);
    }

    #[test]
    fn a_press_fires_once_and_a_hold_repeats() {
        let (mut k, t) = (Keys::default(), Instant::now());
        let down = Held::default().with(Input::Down);
        assert_eq!(k.step(down, t), [Input::Down]);
        assert!(k.step(down, ms(t, 100)).is_empty());
        assert!(k.step(down, ms(t, 300)).is_empty());
        assert_eq!(k.step(down, ms(t, 330)), [Input::Down]);
        assert!(k.step(down, ms(t, 380)).is_empty());
        assert_eq!(k.step(down, ms(t, 410)), [Input::Down]);
        // Faster after a while.
        assert_eq!(k.step(down, ms(t, 1700)), [Input::Down]);
        assert_eq!(k.step(down, ms(t, 1740)), [Input::Down]);
        assert!(k.step(Held::default(), ms(t, 1750)).is_empty());
        assert_eq!(k.step(down, ms(t, 1760)), [Input::Down]);
    }

    #[test]
    fn select_back_and_toggle_do_not_repeat_and_toggle_debounces() {
        let (mut k, t) = (Keys::default(), Instant::now());
        let sel = Held::default().with(Input::Select);
        assert_eq!(k.step(sel, t), [Input::Select]);
        assert!(k.step(sel, ms(t, 2000)).is_empty());
        let tog = Held::default().with(Input::Toggle);
        let none = Held::default();
        assert_eq!(k.step(tog, ms(t, 3000)), [Input::Toggle]);
        k.step(none, ms(t, 3020));
        // A bounce.
        assert!(k.step(tog, ms(t, 3040)).is_empty());
        k.step(none, ms(t, 3100));
        assert_eq!(k.step(tog, ms(t, 3300)), [Input::Toggle]);
    }

    #[test]
    fn keys_and_pad_map_to_inputs() {
        let h = Held::of_keys([VK_NUMPAD8, VK_RETURN, b'W']);
        assert!(h.has(Input::Up) && h.has(Input::Select) && !h.has(Input::Down));
        assert!(Held::of_keys([VK_F4]).has(Input::Toggle));
        assert!(Held::of_keys([VK_NUMPAD0]).has(Input::Back));
        // RB with the d-pad (players reported it switches the character in
        // game): no toggle, the d-pad moves.
        let p = Held::of_pad(PAD_RB | PAD_LEFT);
        assert!(!p.has(Input::Toggle) && p.has(Input::Left));
        assert!(!Held::of_pad(PAD_RB | PAD_RIGHT).has(Input::Toggle));
        // No combination on the pad toggles here: the runtime reads the chord.
        for buttons in [PAD_LB | PAD_RB | PAD_START, PAD_BACK | PAD_START, PAD_LB | PAD_RB | PAD_BACK] {
            assert_eq!(Held::of_pad(buttons), Held::default(), "{buttons:#x}");
        }
        let p = Held::of_pad(PAD_LEFT | PAD_A);
        assert!(p.has(Input::Left) && p.has(Input::Select));
    }

    #[test]
    fn keys_stay_withheld_until_let_go_after_closing() {
        let mut w = Withheld::default();
        let enter = |vk: u8| vk == VK_RETURN;
        let m = w.update(true, enter);
        assert!(withheld(m, VK_UP) && withheld(m, VK_RETURN) && withheld(m, VK_F4));
        assert!(!withheld(m, b'W'));
        // Closed with Enter still down: only Enter stays withheld.
        let m = w.update(false, enter);
        assert!(withheld(m, VK_RETURN) && !withheld(m, VK_UP));
        let m = w.update(false, |_| false);
        assert_eq!(m, 0);
        // Pressed again with the menu closed: the title sees it.
        assert_eq!(w.update(false, enter), 0);
    }

    #[test]
    fn the_settings_menu_reads_the_pad_as_its_keys() {
        use super::settings_pad::*;
        assert_eq!(held(PAD_BACK | PAD_START), [VK_F1], "View + Menu opens and closes, alone");
        assert_eq!(held(PAD_LB | PAD_RB | PAD_BACK | PAD_UP), [VK_F1], "LB + RB + View too");
        assert_eq!(
            held(PAD_RB | PAD_RIGHT),
            [VK_RIGHT],
            "RB with Right is the game's: Right alone in the menu"
        );
        assert_eq!(held(PAD_RB | PAD_LEFT), [VK_LEFT]);
        assert!(held(PAD_LB | PAD_RB | PAD_START).iter().all(|&vk| vk != VK_F1), "the trainer's");
        assert_eq!(held(PAD_UP | PAD_A), [VK_UP, VK_RETURN]);
        assert_eq!(held(PAD_B), [VK_ESCAPE]);
        assert_eq!(held(PAD_LB), [PREVIOUS_PAGE]);
        assert_eq!(
            held(PAD_X | PAD_Y),
            [RECOMMENDED, DEFAULT_VALUE],
            "X and Y: as R and D"
        );
        assert!(held(PAD_RB).is_empty(), "RB turns the page when let go");
        assert!(held(0).is_empty());
    }

    #[test]
    fn rb_turns_the_page_when_let_go_alone() {
        use super::settings_pad::*;
        let mut b = Bumper::default();
        assert_eq!(b.step(PAD_RB), None);
        assert_eq!(b.step(0), Some(VK_TAB));
        assert_eq!(b.step(0), None, "once");
        // With View (LB + RB + View closes the menu): no page.
        assert_eq!(b.step(PAD_RB), None);
        assert_eq!(b.step(PAD_LB | PAD_RB | PAD_BACK), None);
        assert_eq!(b.step(PAD_RB), None);
        assert_eq!(b.step(0), None);
        // With the d-pad's Right: the page turns all the same.
        assert_eq!(b.step(PAD_RB | PAD_RIGHT), None);
        assert_eq!(b.step(0), Some(VK_TAB));
        // And the next press alone turns it again.
        b.step(PAD_RB);
        assert_eq!(b.step(0), Some(VK_TAB));
    }
}
