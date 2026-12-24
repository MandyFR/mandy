//! Button remapping: what each button of the pad presses in the game instead.
//! Only during gameplay: the title's menus, its map and F1 get the buttons as
//! they are, and F1's own chord is read before this. A button keeps what it
//! pressed until it is let go, whatever is shown or chosen meanwhile.
//!
//! There is a set of choices on foot and one for each seat the game says the
//! player is in: driving a car or a bike, steering a boat, and flying a plane,
//! a helicopter or a blimp ([`Set`]). A button pressed takes
//! the set of the seat it is pressed in. A set none of whose buttons is chosen
//! is the on-foot one, so that remaps made before the sets were go on as they
//! were everywhere. Swimming and a passenger's seat are on foot: the game says
//! nothing else of them.
//!
//! From a GPL-3.0-or-later port (docs/credits.md).

use super::options::{self, ControllerOption};
use super::{PADS, PadState, touchpad::BUTTONS};

/// The buttons' options, in the order of [`BUTTONS`].
pub(crate) const OPTIONS: [ControllerOption; COUNT] = [
    ControllerOption::RemapCross,
    ControllerOption::RemapCircle,
    ControllerOption::RemapSquare,
    ControllerOption::RemapTriangle,
    ControllerOption::RemapL1,
    ControllerOption::RemapR1,
    ControllerOption::RemapL2,
    ControllerOption::RemapR2,
    ControllerOption::RemapL3,
    ControllerOption::RemapR3,
    ControllerOption::RemapUp,
    ControllerOption::RemapDown,
    ControllerOption::RemapLeft,
    ControllerOption::RemapRight,
    ControllerOption::RemapOptions,
    ControllerOption::RemapTouchpad,
];
const COUNT: usize = BUTTONS.len();

/// Where the player is, for which set of choices a button takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Set {
    #[default]
    Foot,
    Drive,
    Boat,
    Fly,
}

impl Set {
    pub(crate) const ALL: [Set; 4] = [Set::Foot, Set::Drive, Set::Boat, Set::Fly];

    /// Its buttons' options, in the order of [`BUTTONS`].
    pub(crate) fn options(self) -> &'static [ControllerOption; COUNT] {
        &SETS[self as usize]
    }
}

/// Each set's options: [`OPTIONS`] on foot, then the seats'.
const SETS: [[ControllerOption; COUNT]; 4] = [
    OPTIONS,
    [
        ControllerOption::RemapDriveCross,
        ControllerOption::RemapDriveCircle,
        ControllerOption::RemapDriveSquare,
        ControllerOption::RemapDriveTriangle,
        ControllerOption::RemapDriveL1,
        ControllerOption::RemapDriveR1,
        ControllerOption::RemapDriveL2,
        ControllerOption::RemapDriveR2,
        ControllerOption::RemapDriveL3,
        ControllerOption::RemapDriveR3,
        ControllerOption::RemapDriveUp,
        ControllerOption::RemapDriveDown,
        ControllerOption::RemapDriveLeft,
        ControllerOption::RemapDriveRight,
        ControllerOption::RemapDriveOptions,
        ControllerOption::RemapDriveTouchpad,
    ],
    [
        ControllerOption::RemapBoatCross,
        ControllerOption::RemapBoatCircle,
        ControllerOption::RemapBoatSquare,
        ControllerOption::RemapBoatTriangle,
        ControllerOption::RemapBoatL1,
        ControllerOption::RemapBoatR1,
        ControllerOption::RemapBoatL2,
        ControllerOption::RemapBoatR2,
        ControllerOption::RemapBoatL3,
        ControllerOption::RemapBoatR3,
        ControllerOption::RemapBoatUp,
        ControllerOption::RemapBoatDown,
        ControllerOption::RemapBoatLeft,
        ControllerOption::RemapBoatRight,
        ControllerOption::RemapBoatOptions,
        ControllerOption::RemapBoatTouchpad,
    ],
    [
        ControllerOption::RemapFlyCross,
        ControllerOption::RemapFlyCircle,
        ControllerOption::RemapFlySquare,
        ControllerOption::RemapFlyTriangle,
        ControllerOption::RemapFlyL1,
        ControllerOption::RemapFlyR1,
        ControllerOption::RemapFlyL2,
        ControllerOption::RemapFlyR2,
        ControllerOption::RemapFlyL3,
        ControllerOption::RemapFlyR3,
        ControllerOption::RemapFlyUp,
        ControllerOption::RemapFlyDown,
        ControllerOption::RemapFlyLeft,
        ControllerOption::RemapFlyRight,
        ControllerOption::RemapFlyOptions,
        ControllerOption::RemapFlyTouchpad,
    ],
];

/// Whether `set` has choices of its own: else it is the on-foot set.
pub(crate) fn own_set(set: Set, chosen: impl Fn(ControllerOption) -> bool) -> bool {
    set == Set::Foot || set.options().iter().any(|&option| chosen(option))
}

const L2: usize = 6;
const R2: usize = 7;

/// A trigger below this is let go.
const REST: f32 = 0.05;
/// A trigger that presses a button does so from the first on, until it is back
/// under the second.
const PRESS: f32 = 0.5;
const LIFT: f32 = 0.3;

/// What each button presses on foot: itself where nothing valid is chosen.
fn chosen() -> [usize; COUNT] {
    chosen_in(Set::Foot)
}

/// What each button presses in `set`, or on foot while it has nothing chosen.
fn chosen_in(set: Set) -> [usize; COUNT] {
    let set = if own_set(set, |option| options::chosen(option).is_some()) { set } else { Set::Foot };
    std::array::from_fn(|own| match options::chosen(set.options()[own]) {
        Some(to) if (1.0..=COUNT as f32).contains(&to) => to.round() as usize - 1,
        _ => own,
    })
}

/// Whether a set other than the on-foot one has choices: only then is the
/// seat looked up.
fn sets_apart() -> bool {
    Set::ALL[1..].iter().any(|&set| own_set(set, |option| options::chosen(option).is_some()))
}

/// What each button presses now, once a poll. `set` says where the player is,
/// asked only while the sets differ.
pub(super) fn wanted(set: impl FnOnce() -> Set) -> [usize; COUNT] {
    /// The set last used, for the log.
    static LAST: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    if !sets_apart() {
        return chosen();
    }
    let set = set();
    if LAST.swap(set as u8, std::sync::atomic::Ordering::Relaxed) != set as u8 {
        tracing::info!(?set, "remap: the buttons of this seat");
    }
    chosen_in(set)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Held {
    #[default]
    No,
    /// Down, pressing this one of [`BUTTONS`] until it is let go.
    As(usize),
    /// Down since F1 was open: a button given another press does nothing until
    /// it is let go.
    Passed,
}

#[derive(Default)]
pub(super) struct Remap {
    held: [Held; COUNT],
    /// Whether L2 and R2 are pulled far enough to press a button.
    pulled: [bool; 2],
}

/// One [`Remap`] for each pad, so that a button held on one is not another's.
#[derive(Default)]
pub(super) struct PadRemaps {
    host: [Remap; PADS],
}

impl PadRemaps {
    /// The host's `pads` as the title gets them. `given`: whether it gets any
    /// input; `menu`: whether F1 is open.
    pub(super) fn apply(
        &mut self,
        wanted: &[usize; COUNT],
        pads: &mut [Option<PadState>; PADS],
        given: bool,
        menu: bool,
        gameplay: impl Fn() -> bool,
    ) {
        for (pad, remap) in pads.iter_mut().zip(&mut self.host) {
            let real = pad.unwrap_or_default();
            let next = remap.apply(&real, given.then_some(real), menu, &gameplay, wanted);
            if let (Some(pad), Some(next)) = (pad, next) {
                *pad = next;
            }
        }
    }
}

impl Remap {
    /// `pad` as the title gets it. `real` is what the pad holds, `pad` what F1
    /// left of it, none while the title gets no input: `menu` if F1 is open.
    /// `wanted` is what each button presses ([`wanted`]).
    pub(super) fn apply(
        &mut self,
        real: &PadState,
        pad: Option<PadState>,
        menu: bool,
        gameplay: impl Fn() -> bool,
        wanted: &[usize; COUNT],
    ) -> Option<PadState> {
        let level = |pad: &PadState, at: usize| if at == L2 { pad.left_trigger } else { pad.right_trigger };
        let down = |pad: &PadState, at: usize| {
            let (buttons, l2, r2) = BUTTONS[at];
            if l2 || r2 { level(pad, at) > REST } else { pad.buttons & buttons != 0 }
        };
        for at in 0..COUNT {
            if !down(real, at) {
                self.held[at] = Held::No;
            } else if menu {
                self.held[at] = Held::Passed;
            } else if let Some(pad) = &pad {
                if !down(pad, at) {
                    // F1 closed with it.
                    self.held[at] = Held::Passed;
                } else if self.held[at] == Held::No {
                    let to = wanted[at];
                    self.held[at] = Held::As(if to == at || !gameplay() { at } else { to });
                }
            }
        }
        for (at, pulled) in [L2, R2].into_iter().zip(&mut self.pulled) {
            *pulled = level(real, at) >= if *pulled { LIFT } else { PRESS };
        }
        let presses = |at: usize| match self.held[at] {
            Held::As(to) => Some(to),
            Held::No | Held::Passed => (wanted[at] == at).then_some(at),
        };
        let own = (0..COUNT).all(|at| presses(at) == Some(at));
        let raw = pad?;
        if own {
            return pad;
        }
        let mut out = raw;
        for at in (0..COUNT).filter(|&at| presses(at) != Some(at)) {
            match at {
                L2 => out.left_trigger = 0.0,
                R2 => out.right_trigger = 0.0,
                _ => out.buttons &= !BUTTONS[at].0,
            }
        }
        for at in 0..COUNT {
            let Some(to) = presses(at).filter(|&to| to != at && down(&raw, at)) else { continue };
            let trigger = at == L2 || at == R2;
            let (buttons, l2, r2) = BUTTONS[to];
            if !trigger || l2 || r2 || self.pulled[at - L2] {
                out.buttons |= buttons;
            }
            // A trigger for the other keeps how far it is pulled.
            let pull = if trigger { level(&raw, at) } else { 1.0 };
            if l2 {
                out.left_trigger = out.left_trigger.max(pull);
            }
            if r2 {
                out.right_trigger = out.right_trigger.max(pull);
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{A, B, LEFT_SHOULDER, MENU, VIEW, X, Y};
    use super::*;

    /// The tests share the choices.
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let guard = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        alone_again();
        guard
    }

    fn give(from: usize, to: f32) {
        options::set(OPTIONS[from], Some(to));
    }

    fn pad(buttons: u32) -> PadState {
        PadState { buttons, ..Default::default() }
    }

    fn pulled(left: f32, right: f32) -> PadState {
        PadState { left_trigger: left, right_trigger: right, ..Default::default() }
    }

    impl Remap {
        fn play(&mut self, real: PadState) -> PadState {
            self.apply(&real, Some(real), false, || true, &chosen()).unwrap()
        }

        fn play_in(&mut self, set: Set, real: PadState) -> PadState {
            self.apply(&real, Some(real), false, || true, &wanted(|| set)).unwrap()
        }

        fn title_menu(&mut self, real: PadState) -> PadState {
            self.apply(&real, Some(real), false, || false, &chosen()).unwrap()
        }

        fn f1(&mut self, real: PadState) {
            assert_eq!(self.apply(&real, None, true, || unreachable!(), &chosen()), None);
        }
    }

    #[test]
    fn nothing_chosen_or_nonsense_changes_nothing_and_looks_nothing_up() {
        let _alone = alone();
        let mut remap = Remap::default();
        let full = PadState { buttons: 0x3fff, left_trigger: 0.04, right_trigger: 0.7, left_x: 0.2, ..Default::default() };
        for value in [None, Some(0.0), Some(-3.0), Some(17.0), Some(1e9), Some(f32::NAN), Some(f32::INFINITY)] {
            for option in OPTIONS {
                options::set(option, value);
            }
            assert_eq!(remap.apply(&full, Some(full), false, || unreachable!(), &wanted(|| unreachable!())), Some(full), "{value:?}");
        }
        alone_again();
    }

    fn alone_again() {
        for set in Set::ALL {
            for &option in set.options() {
                options::set(option, None);
            }
        }
    }

    #[test]
    fn each_seat_has_its_own_buttons_and_follows_on_foot_until_one_is_chosen() {
        let _alone = alone();
        // Before any set has its own: on-foot remaps everywhere, seat never asked.
        give(0, 3.0);
        let mut remap = Remap::default();
        assert_eq!(remap.apply(&pad(A), Some(pad(A)), false, || true, &wanted(|| unreachable!())).unwrap().buttons, X);
        assert_eq!(remap.play(pad(0)), pad(0));
        // Driving has its own: the handbrake (Cross's) on Square, Circle's on
        // Cross. On foot Cross still presses Square; boats still follow on foot.
        options::set(Set::Drive.options()[2], Some(1.0));
        options::set(Set::Drive.options()[0], Some(2.0));
        assert_eq!(remap.play_in(Set::Drive, pad(X)).buttons, A);
        assert_eq!(remap.play_in(Set::Drive, pad(0)), pad(0));
        assert_eq!(remap.play_in(Set::Drive, pad(A)).buttons, B);
        assert_eq!(remap.play_in(Set::Drive, pad(0)), pad(0));
        assert_eq!(remap.play_in(Set::Foot, pad(X)).buttons, X);
        assert_eq!(remap.play_in(Set::Foot, pad(0)), pad(0));
        assert_eq!(remap.play_in(Set::Boat, pad(A)).buttons, X);
        assert_eq!(remap.play_in(Set::Boat, pad(0)), pad(0));
        // A button held while the seat changes keeps what it pressed.
        assert_eq!(remap.play_in(Set::Foot, pad(A)).buttons, X);
        assert_eq!(remap.play_in(Set::Drive, pad(A)).buttons, X);
        assert_eq!(remap.play_in(Set::Drive, pad(0)), pad(0));
        assert_eq!(remap.play_in(Set::Drive, pad(A)).buttons, B);
        alone_again();
        // The seats' sets.
        assert_eq!(Set::ALL.map(|set| set.options()[0]), [
            ControllerOption::RemapCross, ControllerOption::RemapDriveCross, ControllerOption::RemapBoatCross,
            ControllerOption::RemapFlyCross,
        ]);
    }

    #[test]
    fn every_button_can_be_every_other() {
        let _alone = alone();
        for (from, &(buttons, l2, r2)) in BUTTONS.iter().enumerate() {
            for (to, &(expected, to_l2, to_r2)) in BUTTONS.iter().enumerate() {
                alone_again();
                give(from, to as f32 + 1.0);
                let pull = |on: bool| if on { 1.0 } else { 0.0 };
                let real = PadState { buttons, left_trigger: pull(l2), right_trigger: pull(r2), left_y: -0.5, ..Default::default() };
                let want = PadState { buttons: expected, left_trigger: pull(to_l2), right_trigger: pull(to_r2), left_y: -0.5, ..Default::default() };
                let mut remap = Remap::default();
                assert_eq!(remap.play(real), want, "{} to {}", from, to);
                assert_eq!(remap.play(pad(0)), pad(0));
            }
        }
        alone_again();
    }

    #[test]
    fn two_buttons_swap_and_two_can_press_the_same() {
        let _alone = alone();
        give(0, 2.0);
        give(1, 1.0);
        let mut remap = Remap::default();
        assert_eq!(remap.play(pad(A)).buttons, B);
        assert_eq!(remap.play(pad(A | B)).buttons, A | B);
        assert_eq!(remap.play(pad(B)).buttons, A);
        // Square as well presses cross: it stays down until both are up.
        give(2, 1.0);
        assert_eq!(remap.play(pad(B | X)).buttons, A);
        assert_eq!(remap.play(pad(X)).buttons, A);
        assert_eq!(remap.play(pad(0)).buttons, 0);
        alone_again();
    }

    #[test]
    fn triggers_keep_their_travel_and_press_buttons_once() {
        let _alone = alone();
        // L2 and R2 swapped.
        give(L2, 8.0);
        give(R2, 7.0);
        let mut remap = Remap::default();
        assert_eq!(remap.play(pulled(0.3, 0.9)), pulled(0.9, 0.3));
        // R2 as square: no chatter about the middle.
        alone_again();
        give(R2, 3.0);
        let mut remap = Remap::default();
        let seen = [0.1, 0.45, 0.55, 0.45, 0.35, 0.25, 0.45, 0.6, 0.0].map(|r| remap.play(pulled(0.0, r)));
        assert_eq!(seen.map(|p| p.buttons), [0, 0, X, X, X, 0, 0, X, 0]);
        assert!(seen.iter().all(|p| p.right_trigger == 0.0));
        alone_again();
    }

    #[test]
    fn a_hold_keeps_its_press_into_the_games_menus_and_back() {
        let _alone = alone();
        give(1, 15.0); // Circle is Options.
        let mut remap = Remap::default();
        assert_eq!(remap.play(pad(B)).buttons, MENU);
        // The pause menu opened by it: no circle out of nowhere, no stuck press.
        assert_eq!(remap.title_menu(pad(B)).buttons, MENU);
        assert_eq!(remap.title_menu(pad(0)).buttons, 0);
        // There circle is circle, also while the menu closes with it held.
        assert_eq!(remap.title_menu(pad(B)).buttons, B);
        assert_eq!(remap.play(pad(B)).buttons, B);
        assert_eq!(remap.play(pad(0)).buttons, 0);
        assert_eq!(remap.play(pad(B)).buttons, MENU);
        alone_again();
    }

    #[test]
    fn a_hold_through_f1_does_nothing_until_it_is_let_go() {
        let _alone = alone();
        give(0, 3.0); // Cross is square.
        let mut remap = Remap::default();
        assert_eq!(remap.play(pad(A | Y)).buttons, X | Y);
        remap.f1(pad(A | Y));
        assert_eq!(remap.play(pad(A | Y)).buttons, Y, "only the remapped one waits");
        assert_eq!(remap.play(pad(0)).buttons, 0);
        assert_eq!(remap.play(pad(A)).buttons, X);
        // Pressed in F1 and held while it closes.
        remap.play(pad(0));
        remap.f1(pad(0));
        remap.f1(pad(A));
        assert_eq!(remap.play(pad(A)).buttons, 0);
        assert_eq!(remap.play(pad(0)).buttons, 0);
        // The chord that closes it, stripped from what the title gets, also
        // after one of the two is up.
        give(14, 1.0);
        give(15, 2.0);
        remap.f1(pad(VIEW | MENU));
        assert_eq!(remap.apply(&pad(VIEW | MENU), Some(pad(0)), false, || true, &chosen()), Some(pad(0)));
        assert_eq!(remap.play(pad(MENU)).buttons, 0);
        assert_eq!(remap.play(pad(0)).buttons, 0);
        assert_eq!(remap.play(pad(MENU)).buttons, A);
        alone_again();
    }

    #[test]
    fn a_change_while_a_button_is_held_waits_for_the_next_press() {
        let _alone = alone();
        let mut remap = Remap::default();
        assert_eq!(remap.play(pad(LEFT_SHOULDER)).buttons, LEFT_SHOULDER);
        give(4, 1.0);
        assert_eq!(remap.play(pad(LEFT_SHOULDER)).buttons, LEFT_SHOULDER);
        remap.play(pad(0));
        assert_eq!(remap.play(pad(LEFT_SHOULDER)).buttons, A);
        options::set(OPTIONS[4], None);
        assert_eq!(remap.play(pad(LEFT_SHOULDER)).buttons, A);
        assert_eq!(remap.play(pad(0)).buttons, 0);
        assert_eq!(remap.play(pad(LEFT_SHOULDER)).buttons, LEFT_SHOULDER);
        alone_again();
    }

    #[test]
    fn a_lost_pad_lets_go_and_a_short_hold_up_changes_nothing() {
        let _alone = alone();
        give(0, 3.0);
        give(L2, 8.0);
        let mut remap = Remap::default();
        let held = PadState { buttons: A, left_trigger: 1.0, ..Default::default() };
        let seen = PadState { buttons: X, right_trigger: 1.0, ..Default::default() };
        assert_eq!(remap.play(held), seen);
        // Pipelines compile: no input for a moment, then the same hold.
        assert_eq!(remap.apply(&held, None, false, || unreachable!(), &chosen()), None);
        assert_eq!(remap.play(held), seen);
        // Disconnected, and back with the buttons down: a new press.
        assert_eq!(remap.play(pad(0)), pad(0));
        assert_eq!(remap.play(held), seen);
        assert_eq!(remap.play(pad(0)), pad(0));
        alone_again();
    }

    #[test]
    fn a_hold_on_one_pad_is_not_anothers() {
        let _alone = alone();
        give(0, 3.0); // Cross is square.
        let mut remaps = PadRemaps::default();
        let mut poll = |held: [Option<u32>; 2], given, menu| {
            let mut pads = [None; PADS];
            (pads[0], pads[1]) = (held[0].map(pad), held[1].map(pad));
            remaps.apply(&chosen(), &mut pads, given, menu, || true);
            [0, 1].map(|slot| pads[slot].map(|pad| pad.buttons))
        };
        assert_eq!(poll([Some(0), Some(0)], true, false), [Some(0), Some(0)]);
        // F1 closes with the first pad's cross held: that one waits, the
        // other's presses.
        poll([Some(A), Some(0)], false, true);
        assert_eq!(poll([Some(A), Some(A)], true, false), [Some(0), Some(X)]);
        // One that went and is there again starts afresh.
        assert_eq!(poll([None, Some(A)], true, false), [None, Some(X)]);
        assert_eq!(poll([Some(A), Some(A)], true, false), [Some(X), Some(X)]);
        // No input for the title: what the pads hold is left as it is.
        assert_eq!(poll([Some(A), Some(A)], false, false), [Some(A), Some(A)]);
        alone_again();
    }
}
