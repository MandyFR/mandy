//! Keys bound to one of the game's own actions. The game's pad has several actions on one button (LS: sprint, horn, nitrous); these keys give each
//! its own. While such a key is held where its action exists, the game's control for it is held by the program around ([`crate::Host::hold`]), and no
//! line of `bindings.ini` sees the key. (origin: NOTICE.md) The keys are lines
//! of an earlier port's `controls.ini`.
use std::sync::{Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use leonida_native_core::pad::PadControl;

use crate::keys::Keys;
use crate::native_actions::PadLayout;
use crate::pad::{B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, PadState, RIGHT_SHOULDER, RIGHT_STICK, X};
use crate::vehicle::Seat;
use crate::ways::{self, Melee};

/// A key's line, and the control it holds on foot, in a vehicle and in the pilot's seat (the hash of the control's name; 0: none there).
struct Action {
    line: &'static str,
    controls: [u32; 3],
}

const fn action(line: &'static str, foot: u32, vehicle: u32, pilot: u32) -> Action {
    Action { line, controls: [foot, vehicle, pilot] }
}

const ACTIONS: [Action; 21] = [
    action("nitrous", 0, 0x31cb_d5fd, 0),
    action("headlight_mode", 0, 0xde54_e22b, 0),
    action("vehicle_duck", 0, 0x5b36_90f2, 0),
    action("auto_drive", 0, 0x3d02_8483, 0),
    action("cinematic_camera", 0, 0x620a_6c5e, 0),
    action("indicator_left", 0, 0x1036_a436, 0),
    action("indicator_right", 0, 0xc870_b7ed, 0),
    action("radio_next", 0, 0x22e0_f7e7, 0),
    action("radio_previous", 0, 0x9785_ce13, 0),
    action("radio_off", 0, 0xcd5e_4ff4, 0),
    action("exit_vehicle", 0, 0xfefa_b9b4, 0),
    action("holster", 0xb238_fe0b, 0x09ad_d391, 0),
    action("jump_on_foot", 0xd9d0_e1c0, 0, 0),
    action("crouch_on_foot", 0xdb09_6b85, 0, 0),
    action("take_cover", 0xde79_4e3e, 0, 0),
    action("phone", 0x4cf8_71d0, 0, 0),
    action("switch_character", 0x970e_ed9e, 0, 0),
    action("character_wheel", 0x972f_8d1e, 0, 0),
    action("special_ability", FOCUS, 0, 0),
    action("map_key", 0xe31c_6a41, 0xe31c_6a41, 0xe31c_6a41),
    action("skip_cutscene", 0xcdc4_e4e9, 0xcdc4_e4e9, 0xcdc4_e4e9),
];
const NITROUS: usize = 0;

/// On foot these press their button and not the control: it does the same, and answers the prompts that ask for it. The first two are the buttons of the
/// game's own layout "Classic", as `bindings.ini` names them; in another layout of the game's the action is on another button ([`foot_button`]).
const MOVED: [(&str, u32); 2] = [("jump_on_foot", X), ("crouch_on_foot", LEFT_STICK)];
const BUTTON_ONLY: [(&str, u32); 1] = [("take_cover", RIGHT_SHOULDER)];
/// ... and these their button besides the control, which the game was seen to pass over.
const BUTTON_TOO: [(&str, u32); 3] = [("switch_character", DOWN), ("character_wheel", DOWN), ("special_ability", LEFT_STICK | RIGHT_STICK)];

/// The other keys, by their place in [`Bound::others`].
const OTHERS: [&str; 13] = [
    "radio_wheel", "left_stick_drag", "right_stick_drag",
    // (All that flies: the two triggers and the left stick, then the buttons.)
    "flight_throttle_up", "flight_throttle_down", "flight_roll_left", "flight_roll_right", "flight_pitch_down", "flight_pitch_up",
    "flight_yaw_left", "flight_yaw_right", "flight_gear", "flight_fire",
];
const RADIO: usize = 0;
const DRAGS: [usize; 2] = [1, 2];
const PILOT: std::ops::Range<usize> = 3..13;
/// What the lines of a pilot press on the pad, in their order; none for those on the left stick.
const PRESSES: [Option<PadControl>; 10] = {
    use PadControl as C;
    [Some(C::RightTrigger), Some(C::LeftTrigger), None, None, None, None, Some(C::X), Some(C::B), Some(C::LeftStick), Some(C::RightShoulder)]
};

/// The button that does what the line says on foot, in the layout the game has for its pad.
fn foot_button(line: &str, layout: PadLayout) -> Option<u32> {
    let of = |all: &[(&str, u32)]| all.iter().find(|(l, _)| *l == line).map(|(_, bits)| *bits);
    of(&MOVED).map(|bits| crate::mnk::route_bits(layout, bits)).or_else(|| of(&BUTTON_ONLY))
}

struct Bound {
    actions: [Vec<u8>; ACTIONS.len()],
    others: [Vec<u8>; OTHERS.len()],
}

static BOUND: RwLock<Bound> = RwLock::new(Bound { actions: [const { Vec::new() }; ACTIONS.len()], others: [const { Vec::new() }; OTHERS.len()] });
static GAS_AND_NITROUS: Mutex<Option<Instant>> = Mutex::new(None);
/// Nitrous presses LS only once the gas was down for this long with it: sooner it would be the horn.
const NITROUS_AFTER: Duration = Duration::from_millis(60);

/// Whether a line of `controls.ini` is one of these keys'.
pub fn is(line: &str) -> bool {
    ACTIONS.iter().any(|a| a.line == line) || OTHERS.contains(&line)
}

/// Takes the keys from an earlier port's `controls.ini`, whose lines `get` reads.
pub fn bind(get: impl Fn(&str) -> Option<String>) {
    let keys = |line: &str| -> Vec<u8> {
        let said = get(line).or_else(|| if line == "nitrous" { get("n2o").or_else(|| get("nitro")) } else { None }).unwrap_or_default();
        said.split(',').filter_map(crate::mnk::key).collect()
    };
    let bound = Bound { actions: std::array::from_fn(|i| keys(ACTIONS[i].line)), others: std::array::from_fn(|i| keys(OTHERS[i])) };
    *BOUND.write().unwrap_or_else(PoisonError::into_inner) = bound;
}

/// What these keys do in a frame.
#[derive(Default)]
pub(crate) struct Taken {
    /// Keys and buttons of the mouse that nothing else is given.
    pub claimed: Keys,
    buttons: u32,
    nitrous: bool,
    /// RT and LT, and the left stick to the side and forward, of a pilot.
    throttle: [f32; 2],
    roll: f32,
    pitch: f32,
    /// A pilot has keys here that roll to the left, to the right.
    pub rolls: [bool; 2],
    /// The aircraft flies by these keys, all of them: the caps are theirs ([`pilots_keys`]).
    pub flies: bool,
}

/// The keys that fly: in the pilot's seat they do nothing else.
pub(crate) fn that_fly() -> Keys {
    let bound = BOUND.read().unwrap_or_else(PoisonError::into_inner);
    let mut all = Keys::default();
    bound.others[PILOT].iter().flatten().flat_map(|&vk| crate::mnk::key_sides(vk)).for_each(|vk| all.insert(vk));
    all
}

/// Those of them that press a button of the pad.
pub(crate) fn pilots_keys(button: PadControl) -> Vec<u8> {
    let bound = BOUND.read().unwrap_or_else(PoisonError::into_inner);
    PRESSES.iter().zip(&bound.others[PILOT]).filter(|(presses, _)| **presses == Some(button)).flat_map(|(_, keys)| keys).copied().collect()
}

/// Which of the sticks (left, right) the mouse places while a key for that is held.
pub(crate) fn drags(held: impl Fn(u8) -> bool) -> [bool; 2] {
    let bound = BOUND.read().unwrap_or_else(PoisonError::into_inner);
    DRAGS.map(|i| bound.others[i].iter().any(|&vk| held(vk)))
}

/// The control for the focus.
const FOCUS: u32 = 0xcee1_2b50;

/// The button of the mouse that shoots, of the keys `shoots`: unarmed it strikes, with `lmb_melee`.
fn fist(shoots: &[u8]) -> Option<u8> {
    shoots.iter().copied().find(|&vk| crate::mnk::is_mouse_button(vk))
}

/// `held`: whether a key of the frame is. `world`: the game is played, with no menu or map over it. `wheel`: one of the game's wheels is up. `phone`: the
/// phone is, with the keys that select on it. The keys are the pad's then; only a pilot goes on flying.
/// `focus`: the keys `bindings.ini` has for both sticks' buttons. These two are the focus in one of the game's layouts for the pad and something else in
/// another, so on foot such a key holds the control as well. `shoots`: its keys for RT.
pub(crate) fn poll(held: impl Fn(u8) -> bool, focus: &[u8], shoots: &[u8], seat: Seat, world: bool, wheel: bool, phone: Option<&[u8]>) -> Taken {
    let mut taken = Taken::default();
    if !world || phone.is_some() && seat != Seat::AircraftPilot {
        crate::hold(&[]);
        return taken;
    }
    let bound = BOUND.read().unwrap_or_else(PoisonError::into_inner);
    let claims = |taken: &mut Taken, keys: &[u8]| {
        for &vk in keys {
            taken.claimed.insert(vk);
            crate::mnk::key_sides(vk).into_iter().for_each(|side| taken.claimed.insert(side));
        }
        keys.iter().any(|&vk| held(vk))
    };
    let place = match seat {
        Seat::None => 0,
        Seat::AircraftPilot => 2,
        _ => 1,
    };
    let (mut controls, mut buttons, mut nitrous) = (Vec::new(), 0, false);
    let button = |of: &[(&str, u32)], line| of.iter().find(|(l, _)| place == 0 && *l == line).map(|(_, bits)| *bits);
    // (Without the controls a key keeps what `bindings.ini` has it do. On a wheel, they are the wheel's.)
    if !wheel && phone.is_none() && crate::controls_ready() {
        for (i, (action, keys)) in ACTIONS.iter().zip(&bound.actions).enumerate().filter(|(_, (a, _))| a.controls[place] != 0) {
            if !claims(&mut taken, keys) {
                continue;
            }
            nitrous |= i == NITROUS;
            if let Some(bits) = foot_button(action.line, crate::native_actions::pad_layout(Seat::None)).filter(|_| place == 0) {
                buttons |= bits;
                continue;
            }
            controls.push(action.controls[place]);
            buttons |= button(&BUTTON_TOO, action.line).unwrap_or(0);
        }
        if place == 0 && !controls.contains(&FOCUS) && focus.iter().any(|&vk| !taken.claimed.has(vk) && held(vk)) {
            controls.push(FOCUS);
        }
    }
    if place == 1 && claims(&mut taken, &bound.others[RADIO]) {
        buttons |= LEFT;
    }
    // (In on-foot mode the keys do in the pilot's seat what they do on foot.)
    if place == 2 && !crate::mnk::force_on_foot_mode() {
        // Under a wheel the keys of the nose, the rudder and the gear are its buttons. With the phone all goes on, but a key that selects there does not fire.
        let selects = |vk: &u8| phone.is_some_and(|keys| keys.contains(vk));
        let [up, down, left, right, nose_down, nose_up, yaw_left, yaw_right, gear, fire] = std::array::from_fn(|i| {
            let keys = &bound.others[PILOT.start + i];
            match i {
                4..9 if wheel => false,
                9 if keys.iter().any(selects) => claims(&mut taken, &keys.iter().copied().filter(|vk| !selects(vk)).collect::<Vec<_>>()),
                _ => claims(&mut taken, keys),
            }
        });
        let push = |on| f32::from(u8::from(on));
        (taken.throttle, taken.roll, taken.pitch) = ([push(up), push(down)], push(right) - push(left), push(nose_down) - push(nose_up));
        buttons |= [(yaw_left, X), (yaw_right, B), (gear, LEFT_STICK), (fire, RIGHT_SHOULDER)].into_iter().filter(|(on, _)| *on).fold(0, |all, (_, bit)| all | bit);
        taken.rolls = [2, 3].map(|i| !bound.others[PILOT.start + i].is_empty());
        taken.flies = !wheel && phone.is_none() && bound.others[PILOT].iter().any(|keys| !keys.is_empty());
    }
    if place == 1 && wheel && ways::on("wheel_hold") && held(2) {
        buttons |= LEFT_SHOULDER;
    }
    if place == 0 && !wheel && ways::melee() != Melee::Off && let Some(fist) = fist(shoots) && held(fist) && crate::vehicle::unarmed() {
        match ways::melee() {
            Melee::XAndTrigger => buttons |= X,
            melee => {
                taken.claimed.insert(fist);
                buttons |= if melee == Melee::B { B } else { X };
            }
        }
    }
    crate::hold(&controls);
    Taken { buttons, nitrous, ..taken }
}

impl Taken {
    /// `pad` with what these keys press.
    pub(crate) fn over(&self, mut pad: PadState) -> PadState {
        pad.buttons |= self.buttons;
        pad.right_trigger = pad.right_trigger.max(self.throttle[0]);
        pad.left_trigger = pad.left_trigger.max(self.throttle[1]);
        pad.left_x = (pad.left_x + self.roll).clamp(-1.0, 1.0);
        pad.left_y = (pad.left_y + self.pitch).clamp(-1.0, 1.0);
        let mut since = GAS_AND_NITROUS.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.nitrous || pad.right_trigger < 0.5 {
            *since = None;
        } else if since.get_or_insert_with(Instant::now).elapsed() >= NITROUS_AFTER {
            pad.buttons |= LEFT_STICK;
        }
        pad
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_are_the_hashes_of_their_names() {
        let names = [("nitrous", 1, "INPUT_VEH_CAR_BOOST"), ("vehicle_duck", 1, "INPUT_VEH_DUCK"), ("map_key", 0, "INPUT_MAP"), ("phone", 0, "INPUT_PHONE")];
        for (line, place, name) in names {
            let of = ACTIONS.iter().find(|a| a.line == line).unwrap();
            assert_eq!(of.controls[place], crate::native_actions::joaat(name), "{line}");
        }
        assert!(poll(|_| true, &[], &[1], Seat::None, false, false, None).claimed.is_empty());
    }

    /// All ten of a pilot's lines are played here. (The nose, the rudder and the gear were `bindings.ini`'s before, where W and S have another line and so
    /// dropped out of the nose's. What a whole file comes to is in `mnk.rs`, by the table of both engines.)
    #[test]
    fn a_pilots_keys_are_on_the_lines_of_the_usual_engine() {
        if !crate::alone("leonida_native_input::actions::tests::a_pilots_keys_are_on_the_lines_of_the_usual_engine", &[]) {
            return;
        }
        let said = crate::controls_ini::lines(
            "flight_throttle_up = Mouse1, 0x6B\nflight_throttle_down = Mouse2, 0x6D\nflight_yaw_left = Q, Num7\nflight_yaw_right = E, Num9\nflight_pitch_down = W, Num8\n\
            flight_pitch_up = S, Num5\nflight_roll_left = A, Num4\nflight_roll_right = D, Num6\nflight_fire = Space, Num0\nflight_gear = G\n",
        );
        bind(|line| said.get(line).cloned());
        let does = |key: u8| {
            let pad = poll(|vk| vk == key, &[], &[1], Seat::AircraftPilot, true, false, None).over(PadState::default());
            (pad.right_trigger, pad.left_trigger, pad.left_x, pad.left_y, pad.buttons)
        };
        assert_eq!([1, 0x6B].map(does), [(1.0, 0.0, 0.0, 0.0, 0); 2]);
        assert_eq!([2, 0x6D].map(does), [(0.0, 1.0, 0.0, 0.0, 0); 2]);
        assert_eq!([b'A', 0x64].map(does), [(0.0, 0.0, -1.0, 0.0, 0); 2]);
        assert_eq!([b'D', 0x66].map(does), [(0.0, 0.0, 1.0, 0.0, 0); 2]);
        assert_eq!([b'W', 0x68].map(does), [(0.0, 0.0, 0.0, 1.0, 0); 2]);
        assert_eq!([b'S', 0x65].map(does), [(0.0, 0.0, 0.0, -1.0, 0); 2]);
        assert_eq!([b'Q', b'E', b'G', 0x20].map(|key| does(key).4), [X, B, LEFT_STICK, RIGHT_SHOULDER]);
        assert_eq!([PadControl::RightShoulder, PadControl::LeftStick, PadControl::Y].map(pilots_keys), [vec![0x20, 0x60], vec![b'G'], vec![]]);
        // Nobody else has them in that seat, and nobody is kept from them in another.
        let claimed = |seat, wheel, phone: Option<&[u8]>| poll(|_| false, &[], &[1], seat, true, wheel, phone).claimed;
        assert_eq!(claimed(Seat::AircraftPilot, false, None), that_fly());
        assert!([b'W', b'S', b'E', 1].iter().all(|&vk| that_fly().has(vk)));
        for seat in [Seat::None, Seat::Passenger, Seat::Driver, Seat::BoatDriver] {
            assert!([(false, None), (true, None), (false, Some(&[][..]))].iter().all(|&(wheel, phone)| claimed(seat, wheel, phone).is_empty()), "{seat:?}");
        }
        let rolls = |seat| poll(|_| false, &[], &[1], seat, true, false, None).rolls;
        assert_eq!([rolls(Seat::AircraftPilot), rolls(Seat::Driver)], [[true; 2], [false; 2]]);
        // The caps are theirs only while all of them fly.
        let flies = |wheel, phone: Option<&[u8]>| poll(|_| false, &[], &[1], Seat::AircraftPilot, true, wheel, phone).flies;
        assert_eq!([flies(false, None), flies(true, None), flies(false, Some(&[]))], [true, false, false]);
    }

    #[test]
    fn the_fist_is_on_the_button_that_shoots() {
        assert_eq!([&[1, b'X'][..], &[2], &[b'X', 5], b"X", &[]].map(fist), [Some(1), Some(2), Some(5), None, None]);
    }

    #[test]
    fn jumping_and_crouching_press_what_the_games_layout_has_them_on() {
        let on = |layout| ["jump_on_foot", "crouch_on_foot", "take_cover", "phone"].map(|line| foot_button(line, layout));
        assert_eq!(on(PadLayout::default()), [Some(X), Some(LEFT_STICK), Some(RIGHT_SHOULDER), None]);
        // Sprint, crouch, jump and reload of the game's layout "Default".
        assert_eq!(on(PadLayout::with_routes(&[(6, 10), (10, 5), (7, 6), (5, 7)])), [Some(crate::pad::A), Some(B), Some(RIGHT_SHOULDER), None]);
    }
}
