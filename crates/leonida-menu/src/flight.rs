//! Which way the player asks to go, for the free flight (`apps/leonida`, `game_actions/flight.rs`): the sticks and
//! triggers as the title gets them, so the keyboard's movement keys count as the player bound them, and the keys and
//! buttons that only the flight reads (up, down, faster).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// The left stick (right, up), then the left and right triggers.
static AXES: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
/// What is held is for a menu of the title's.
static ELSEWHERE: AtomicBool = AtomicBool::new(false);

/// Told by the runtime at each read of the host's pads and keys (`leonida-hle`, `gameinput`): what the title gets, the
/// strongest of every pad; nothing while a settings menu has the input. `elsewhere`: the title's pause menu or map is
/// open, behind which the world goes on with a friend in the session: nobody asks to go anywhere then.
pub fn set_axes(axes: [f32; 4], elsewhere: bool) {
    ELSEWHERE.store(elsewhere, Ordering::Relaxed);
    for (held, now) in AXES.iter().zip(axes) {
        held.store(now.to_bits(), Ordering::Relaxed);
    }
}

/// What is asked: each way from -1 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wish {
    pub ahead: f32,
    pub right: f32,
    pub up: f32,
    pub faster: bool,
}

/// What the sticks rest at is not a wish.
const REST: f32 = 0.2;

fn wish_of([x, y, brake, gas]: [f32; 4], driving: bool, up: bool, down: bool, faster: bool) -> Wish {
    let held = |v: f32| if v.is_finite() && v.abs() > REST { v.clamp(-1.0, 1.0) } else { 0.0 };
    // In a vehicle the keyboard's forward and back are its triggers; on foot those aim and shoot.
    let pedals = if driving { held(gas) - held(brake) } else { 0.0 };
    Wish {
        ahead: (held(y) + pedals).clamp(-1.0, 1.0),
        right: held(x),
        up: f32::from(i8::from(up) - i8::from(down)),
        faster,
    }
}

/// What is asked now; `driving`: the player is in a vehicle.
pub fn wish(driving: bool) -> Wish {
    if ELSEWHERE.load(Ordering::Relaxed) {
        return Wish::default();
    }
    let axes = [0, 1, 2, 3].map(|i| f32::from_bits(AXES[i].load(Ordering::Relaxed)));
    // With the menu open its buttons are the menu's, and the keys type while it searches.
    let pad = if crate::is_open() { 0 } else { crate::host_pad_buttons().unwrap_or(0) };
    #[cfg(windows)]
    let key = {
        let reads = crate::poll::focused() && !crate::knobs::keyboard_elsewhere() && !crate::typing();
        move |vk: u8| reads && crate::poll::down(vk)
    };
    #[cfg(not(windows))]
    let key = |_: u8| false;
    use crate::input::{PAD_A, PAD_B, PAD_X};
    let held = |vk: u8, button: u16| key(vk) || pad & button != 0;
    // Space, Ctrl and Shift.
    wish_of(axes, driving, held(0x20, PAD_X), held(0x11, PAD_B), held(0x10, PAD_A))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_menu_of_the_titles_is_given_flies_nobody() {
        set_axes([0.0, 1.0, 0.0, 0.0], true);
        assert_eq!(wish(false), Wish::default());
        set_axes([0.0, 1.0, 0.0, 0.0], false);
        assert_eq!(wish(false).ahead, 1.0);
        set_axes([0.0; 4], false);
    }

    #[test]
    fn the_pedals_count_in_a_vehicle_alone_and_a_stick_at_rest_is_nothing() {
        let axes = [0.1, -0.15, 0.0, 1.0];
        assert_eq!(wish_of(axes, false, false, false, false), Wish::default());
        assert_eq!(wish_of(axes, true, true, false, true), Wish { ahead: 1.0, right: 0.0, up: 1.0, faster: true });
        assert_eq!(wish_of([1.0, 1.0, 0.0, 1.0], true, true, true, false), Wish { ahead: 1.0, right: 1.0, up: 0.0, faster: false });
        assert_eq!(wish_of([f32::NAN, -1.0, 1.0, 0.0], true, false, true, false), Wish { ahead: -1.0, right: 0.0, up: -1.0, faster: false });
    }
}
