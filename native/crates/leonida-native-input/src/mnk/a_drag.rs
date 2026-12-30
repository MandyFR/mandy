//! A key held for the mouse to place a stick (`left_stick_drag`, `right_stick_drag`), as the frame's own function takes it, by the player's file.
use super::*;
use crate::native_actions::TriggerContext;
use crate::pretend::Place;

const MINE: &str = "profile = custom\nkeyboard_driving = 1\nmove_up = W\nmove_down = S\nmove_left = A\nmove_right = D\nsprint = Space\nhandbrake = Space\n\
    reload = Ctrl\nheadlights = H\nleft_stick_drag = Mouse4\nright_stick_drag = R, Mouse5\nright_stick_mouse = Alt\n";
const ALT: u8 = 0xA4;
/// The keys that place the right stick, and the one for the left.
const RIGHT: [u8; 2] = [b'R', 6];
const LEFT_ONE: u8 = 5;

/// Whether this is `test`'s own process, where [`MINE`] is the player's file.
fn alone(test: &str) -> bool {
    let ini = std::env::temp_dir().join(format!("mandy-{test}-{}.ini", std::process::id()));
    if !crate::alone(&format!("{}::{test}", module_path!()), &[("LEONIDA_NATIVE_MNK", &"1"), ("LEONIDA_NATIVE_MNK_BINDINGS", &ini), (UNWATCHED, &"1")]) {
        std::fs::remove_file(ini).unwrap();
        return false;
    }
    crate::controls_ini::follow(MINE).unwrap();
    true
}

fn at(seat: Seat) -> Place {
    let (phone, ui, stick, triggers) = (Phone::Away, UiMode::None, StickContext::Idle, TriggerContext::Idle);
    Place { seat, cinematic: false, wheel: false, phone, ui, unarmed: false, stick, triggers }
}

/// The pad with these keys down, in the frame after they went down, in which the mouse is pushed to the right.
fn pad(place: Place, vks: &[u8]) -> PadState {
    crate::pretend::put(Some(place));
    let frame = |vks: &[u8]| {
        let down = vks.iter().copied().collect::<Keys>().and(keys::games());
        sample(Some(1 as HWND), false, keys::frame(down, keys::LAST), down.buttons()).expect("mouse and keyboard on").pad
    };
    keys::forget_all();
    (*mouse(), *wheel()) = (Mouse::default(), Wheel::default());
    crate::native_actions::clear_wheel();
    frame(&[]);
    frame(vks);
    crate::pretend::push([60, 0]);
    frame(vks)
}

/// All that is no stick.
fn pressed(pad: PadState) -> (u32, f32, f32) {
    (pad.buttons, pad.left_trigger, pad.right_trigger)
}

/// Who presses R out of habit, to reload, keeps the gas, the brake, the wheel and the handbrake, as in the usual engine; the mouse places the stick all the
/// same.
#[test]
fn a_key_for_a_stick_leaves_the_keys_at_the_wheel() {
    if !alone("a_key_for_a_stick_leaves_the_keys_at_the_wheel") {
        return;
    }
    for seat in [Seat::Driver, Seat::BoatDriver, Seat::AircraftPilot] {
        let place = at(seat);
        for keys in [&b"W"[..], b"S", b"WA", b"D", b" ", b"WD "] {
            let without = pad(place, keys);
            assert_ne!(without, pad(place, &[]), "{seat:?}: {keys:?} does something");
            for key in RIGHT {
                let with = pad(place, &[keys, &[key]].concat());
                assert_eq!((pressed(with), with.left_x, with.left_y), (pressed(without), without.left_x, without.left_y), "{seat:?}: {keys:?} with {key:#x}");
                assert!(with.right_x > 0.0 && with.right_y == 0.0, "{seat:?}: {with:?}");
            }
            // (The left stick is the mouse's then, and no longer the wheel's.)
            let with = pad(place, &[keys, &[LEFT_ONE]].concat());
            assert_eq!(pressed(with), pressed(without), "{seat:?}: {keys:?} with {LEFT_ONE:#x}");
            assert!(with.left_x > 0.0 && with.left_y == 0.0, "{seat:?}: {with:?}");
        }
    }
    let gas = |seat, key| pad(at(seat), &[b'W', key]).right_trigger;
    assert_eq!([RIGHT[0], RIGHT[1], LEFT_ONE].map(|key| [gas(Seat::Driver, key), gas(Seat::BoatDriver, key)]), [[1.0; 2]; 3]);
    // So do the game's own actions.
    for keys in [&b"H"[..], &[b'H', b'R']] {
        pad(at(Seat::Driver), keys);
        assert_eq!(crate::native_actions::slots_now(), ["VEH_HEADLIGHT"], "{keys:?}");
    }
}

/// `[`, `]` and F8, pressed in the window, ask the program to keep what they set.
#[test]
fn the_live_keys_ask_for_their_lines() {
    if !alone("the_live_keys_ask_for_their_lines") {
        return;
    }
    crate::pretend::put(Some(at(Seat::None)));
    crate::mouselook::set_captured(1 as HWND, true);
    let asked = |vk: usize| {
        let _ = window_message(1 as HWND, wm::WM_KEYDOWN, vk, 0);
        crate::pretend::asked().into_iter().map(|what| format!("{what:?}")).collect::<Vec<_>>()
    };
    assert_eq!(asked(0xDD), [r#"Keep("sensitivity", "1.150")"#]);
    assert_eq!(asked(0xDB), [r#"Keep("sensitivity", "1.000")"#]);
    let camera = asked(0x77);
    assert!(camera.len() == 1 && camera[0].starts_with(r#"Keep("vehicle_auto_center""#), "{camera:?}");
}

/// On foot, and in a puzzle of a vehicle's that the game says is there, the keys are those on foot, with half a trigger on O. So they are in any vehicle
/// with Alt, which is for that.
#[test]
fn on_foot_in_a_puzzle_and_with_alt_the_keys_are_those_on_foot() {
    if !alone("on_foot_in_a_puzzle_and_with_alt_the_keys_are_those_on_foot") {
        return;
    }
    let seats = [Seat::Driver, Seat::BoatDriver, Seat::AircraftPilot];
    let puzzle = |seat| Place { stick: StickContext::Minigame, ..at(seat) };
    let in_puzzles = [RIGHT[0], RIGHT[1]].into_iter().flat_map(|key| seats.map(|seat| (puzzle(seat), key)).into_iter().chain([(at(Seat::None), key), (puzzle(Seat::None), key)]));
    for (place, key) in in_puzzles.chain(seats.map(|seat| (at(seat), ALT))).chain([(at(Seat::None), ALT)]) {
        let forward = pad(place, &[b'W', key]);
        assert_eq!((pressed(forward), forward.left_x, forward.left_y), ((0, 0.0, 0.0), 0.0, 1.0), "{place:?} with {key:#x}");
        assert!(forward.right_x > 0.0, "{place:?} with {key:#x}: {forward:?}");
        assert_eq!(pressed(pad(place, &[b'O', key])), (0, 0.0, 0.5), "{place:?} with {key:#x}");
        assert_eq!(pressed(pad(place, &[1, key])), (0, 0.0, 1.0), "{place:?} with {key:#x}");
    }
    for place in seats.map(puzzle).into_iter().chain([at(Seat::None)]) {
        let with = pad(place, &[b'W', LEFT_ONE]);
        assert_eq!((pressed(with), with.left_y), ((0, 0.0, 0.0), 0.0), "{place:?}");
        assert!(with.left_x > 0.0, "{place:?}: {with:?}");
    }
}
