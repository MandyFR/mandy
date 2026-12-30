//! The pad's own function ([`mnk_pad`]) where a test says the player is, and the start itself by the player's file. Each in a process of its own: the file
//! and the pictures are of the whole process.
use super::*;
use crate::pretend::{self, Place};
use crate::vehicle::Seat;

/// Runs the ignored test `name` of this file alone, with a player's file that says `file`.
fn alone(name: &str, file: &str, variable: Option<&str>) {
    let ini = std::env::temp_dir().join(format!("leonida-{name}-{}.ini", std::process::id()));
    std::fs::write(&ini, file).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", "--ignored", &format!("modules::gameinput::mouse::at_the_wheel::{name}")]).env("LEONIDA_CONTROLS_INI", &ini).env_remove("LEONIDA_KEYBOARD_DRIVING");
    if let Some(variable) = variable {
        child.env("LEONIDA_KEYBOARD_DRIVING", variable);
    }
    let run = child.output().unwrap();
    let _ = std::fs::remove_file(&ini);
    let (said, why) = (String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
    assert!(run.status.success() && said.contains("1 passed"), "{file}\n{said}{why}");
}

const ROAD: Place = Place { seat: Seat::Driver, cinematic: false, wheel: false, phone: false, map: false };

fn pad(place: Place, keys: &[u8]) -> PadState {
    MODE_IN_TEST.set(Some(ControlsMode::Auto));
    pretend::put(Some(place));
    let keys: Vec<_> = keys.iter().map(|&virtual_key| KeyState { virtual_key, ..Default::default() }).collect();
    let pad = mnk_pad(&keys);
    pretend::put(None);
    pad
}

#[test]
#[ignore = "run by the test below, alone in its process"]
fn alone_a_wheel_open_and_the_pictures() {
    // With a wheel open Ctrl is B and Shift L3, and nobody leans; on the road they lean.
    for (vk, bit, lean) in [(0xA2, B, -1.0), (0xA0, LEFT_STICK, 1.0)] {
        let (open, road) = (pad(Place { wheel: true, ..ROAD }, &[vk]), pad(ROAD, &[vk]));
        assert_eq!((open.buttons & bit, open.left_y), (bit, 0.0), "{vk:#x} with a wheel open");
        assert_eq!((road.buttons & bit, road.left_y), (0, lean), "{vk:#x} on the road");
    }
    // The pictures are the wheel's on the road and in the cinematic camera, and those on foot everywhere else.
    let cfg = load_config();
    let on_foot = Place { seat: Seat::None, ..ROAD };
    let elsewhere = [on_foot, Place { seat: Seat::Passenger, ..ROAD }, Place { wheel: true, ..ROAD }, Place { phone: true, ..ROAD }, Place { map: true, ..ROAD }];
    let places = elsewhere.map(|place| (place, Wheel::Elsewhere)).into_iter().chain([(Place { cinematic: true, ..ROAD }, Wheel::Cinematic)]);
    for (place, at) in places {
        pad(place, &[]);
        assert!(!wheel_captions(&cfg, at).show(), "{place:?}: other pictures than {at:?}'s are shown");
        pad(ROAD, &[]);
        assert!(!wheel_captions(&cfg, Wheel::Road).show(), "back on the road after {place:?}");
    }
}

#[test]
fn a_wheel_open_and_the_pictures_by_the_pad_itself() {
    alone("alone_a_wheel_open_and_the_pictures", "profile = classic\n", None);
}

#[test]
#[ignore = "run by the test below, alone in its process"]
fn alone_the_keys_drive() {
    assert!(keyboard_driving_wanted());
}

#[test]
#[ignore = "run by the test below, alone in its process"]
fn alone_the_keys_do_not_drive() {
    assert!(!keyboard_driving_wanted());
}

/// By the start itself: a Classic file the Native engine changed drives, one that says less does not, and nor does Classic where the variable says so.
#[test]
fn the_start_says_whether_the_keys_drive() {
    let line = |(key, keys): &(&str, &str)| format!("{key} = {}\n", if *key == "look_behind" { "N" } else { keys });
    let changed: String = CLASSIC_PRESET.iter().map(line).collect();
    alone("alone_the_keys_drive", &format!("profile = custom\n{changed}"), None);
    alone("alone_the_keys_do_not_drive", "profile = custom\njump = J\n", None);
    alone("alone_the_keys_do_not_drive", "profile = classic\n", Some("0"));
}

/// A key that is the radio's at the wheel is not what it is on foot as well, with a wheel open neither; and no click is a brake, even where no key is one.
#[test]
fn the_wheels_own_keys_stay_that_and_no_click_brakes() {
    let mut cfg = build_bindings(&preset_entries(Profile::Classic));
    cfg.radio_vks = vec![0x10];
    let shift = [KeyState { virtual_key: 0xA0, ..Default::default() }];
    let (mut buttons, mut left_y) = (eval_buttons(&cfg, &shift, 0, true, false, false), 1.0);
    wheel_overrides(&cfg, &shift, &mut buttons, &mut left_y);
    assert_eq!((buttons, left_y), (LEFT, 0.0), "the radio, and not L3 too");
    let cfg = build_bindings(&parse_ini_text("move_down = none\naim_key = Mouse2\n"));
    let brake = driving_keys_of(&cfg).into_iter().find(|(of, _)| *of == leonida_core::pad::PadControl::LeftTrigger).unwrap().1;
    assert!(brake.is_empty(), "{brake:?}");
}
