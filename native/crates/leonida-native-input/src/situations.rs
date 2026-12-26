//! What each button of a pad presses in the game instead, on foot, at a wheel, in a boat and in the air (F1, Keys, "Pad buttons"): the usual engine's
//! rules, by its own source as it stands.
//!
//! This comes after what `bind_<button>` of the settings gives a button everywhere: what a player chose for a way of moving is about the button as the
//! game would get it.
use crate::pad::{A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PADS, PadState, RIGHT, RIGHT_SHOULDER, RIGHT_STICK, UP, VIEW, X, Y};
use crate::vehicle::Seat;

#[allow(dead_code, clippy::all, reason = "another crate's source")]
#[path = "../../../../crates/leonida-hle/src/modules/gameinput/options.rs"]
mod options;
#[allow(dead_code, clippy::all, reason = "another crate's source")]
#[path = "../../../../crates/leonida-hle/src/modules/gameinput/remap.rs"]
mod remap;

/// What the source above asks of its neighbours: the pad's buttons in the menu's order, with L2 and R2, and a speaker, which is another's matter here.
mod touchpad {
    use super::*;

    pub(super) const BUTTONS: [(u32, bool, bool); 16] = [
        (A, false, false),
        (B, false, false),
        (X, false, false),
        (Y, false, false),
        (LEFT_SHOULDER, false, false),
        (RIGHT_SHOULDER, false, false),
        (0, true, false),
        (0, false, true),
        (LEFT_STICK, false, false),
        (RIGHT_STICK, false, false),
        (UP, false, false),
        (DOWN, false, false),
        (LEFT, false, false),
        (RIGHT, false, false),
        (MENU, false, false),
        (VIEW, false, false),
    ];
}
mod speaker {
    pub(super) fn unmute() {}
}

use remap::{Remap, Set};

/// The ways of moving and the buttons, as the menu's file names them: `pad_drive_l1`.
const WAYS: [(&str, Set); 4] = [("foot", Set::Foot), ("drive", Set::Drive), ("boat", Set::Boat), ("fly", Set::Fly)];
const NAMES: [&str; 16] = ["cross", "circle", "square", "triangle", "l1", "r1", "l2", "r2", "l3", "r3", "up", "down", "left", "right", "options", "touchpad"];

fn option(key: &str) -> Option<options::ControllerOption> {
    let (way, button) = key.strip_prefix("pad_")?.split_once('_')?;
    let set = WAYS.iter().find(|w| w.0 == way)?.1;
    Some(set.options()[NAMES.iter().position(|name| *name == button)?])
}

/// Whether there is such a button and way of moving.
pub fn is(key: &str) -> bool {
    option(key).is_some()
}

/// The button of the menu's `key` presses this one from its next press on, 1 to 16 in the menu's order; none: itself. False: there is no such key.
pub fn press_instead(key: &str, other: Option<f32>) -> bool {
    let option = option(key);
    if let Some(option) = option {
        options::set(option, other);
    }
    option.is_some()
}

/// Which of them counts where the player sits. (A passenger is on foot: the game says nothing else of one.)
fn way(seat: Seat) -> Set {
    match seat {
        Seat::Driver => Set::Drive,
        Seat::BoatDriver => Set::Boat,
        Seat::AircraftPilot => Set::Fly,
        Seat::None | Seat::Passenger => Set::Foot,
    }
}

/// What is kept from one frame to the next.
#[derive(Default)]
pub(crate) struct Turn(Remap);

impl Turn {
    /// The pad of a frame as the game gets it: `real` is what it holds, `games` what there is of that for the game, `out` whether something of ours has it.
    pub(crate) fn pad(&mut self, real: &PadState, games: PadState, out: bool) -> PadState {
        self.of(real, games, out, crate::vehicle::plays, crate::vehicle::seat)
    }

    fn of(&mut self, real: &PadState, games: PadState, out: bool, plays: impl Fn() -> bool, seat: impl FnOnce() -> Seat) -> PadState {
        let wanted = remap::wanted(|| way(seat()));
        self.0.apply(real, (!out).then_some(games), out, plays, &wanted).unwrap_or(games)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menus_keys_are_buttons_of_a_way_of_moving() {
        assert!(WAYS.iter().flat_map(|w| NAMES.map(|name| format!("pad_{}_{name}", w.0))).all(|key| is(&key)));
        assert!(!is("pad_swim_cross") && !is("pad_foot_start") && !press_instead("foot_cross", None));
        // The option of each is its own.
        let mut all: Vec<_> = WAYS.iter().flat_map(|w| NAMES.map(|name| option(&format!("pad_{}_{name}", w.0)).unwrap() as usize)).collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 64);
    }

    #[test]
    fn a_seat_has_its_way_of_moving() {
        let ways = [Seat::None, Seat::Passenger, Seat::Driver, Seat::BoatDriver, Seat::AircraftPilot].map(way);
        assert_eq!(ways, [Set::Foot, Set::Foot, Set::Drive, Set::Boat, Set::Fly]);
    }
}
