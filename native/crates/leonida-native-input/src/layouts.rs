//! Whole layouts of the keys: the usual one, and the two others an earlier port has. (Its names, keys and rules are `gameinput/mouse.rs`', GPL-3.0-or-later.)
//!
//! An earlier port has a row for each thing a player does, `bindings.ini` a line for each button of a pad; [`MADE_OF`] says which rows make up a line. In a
//! layout of an earlier port's a key presses the button it is set to, whatever layout the game has for pads (`AutoPadLayout = 0`), and what flies an
//! aircraft are its own rows (`actions.rs`), none of the lines [`FLIES`].
use std::collections::HashMap;
use std::path::PathBuf;

use crate::controls_ini::{keys, no_key};
use crate::mnk::{CONTROLS, DEFAULT_BINDINGS_INI, has_the_keys_of, is_mouse_button, key, rewrite, with_lines};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// What a new `bindings.ini` has; an earlier port's file calls it `an earlier port`.
    Usual,
    Classic,
    Modern,
    /// Whatever the player made of one of them.
    Custom,
}

/// Rows of an earlier port's, with their keys.
type Rows = &'static [(&'static str, &'static str)];

/// An earlier port's own layout. (Which rows a player changed is seen by it.)
const MANDY: Rows = &[
    ("move_up", "W"), ("move_down", "S"), ("move_left", "A"), ("move_right", "D"),
    ("look_up", "none"), ("look_down", "none"), ("look_left", "none"), ("look_right", "none"),
    ("shoot_key", "Mouse1"), ("aim_key", "Mouse2"), ("sprint", "Shift"), ("reload", "R"), ("jump", "Space"),
    ("enter_vehicle", "F"), ("weapon_wheel", "Tab"), ("cover", "Q"), ("crouch", "Ctrl"), ("look_behind", "Mouse3"),
    ("view", "V"), ("menu", "Esc"), ("dpad_up", "Up"), ("dpad_down", "Down"), ("dpad_left", "Left"), ("dpad_right", "Right"),
    ("handbrake", "Space"), ("focus", "none"), ("right_stick_mouse", "none"), ("confirm", "Enter"), ("cancel", "Backspace"),
    ("interact", "none"), ("map", "none"), ("pause", "none"),
];

const CLASSIC: Rows = &[
    ("move_up", "W"), ("move_down", "S"), ("move_left", "A"), ("move_right", "D"),
    ("look_up", "I"), ("look_down", "K"), ("look_left", "J"), ("look_right", "L"),
    ("walk", "G"), ("sprint", "Shift"), ("jump", "Space, B"), ("crouch", "Ctrl"), ("reload", "Backspace"),
    ("enter_vehicle", "F, E"), ("interact", "none"), ("weapon_wheel", "Tab"), ("cover", "Q, Mouse3"), ("look_behind", "C"),
    ("focus", "CapsLock"), ("confirm", "Enter"), ("cancel", "Backspace"), ("view", "V, M"), ("menu", "Esc"), ("pause", "P"), ("map", "none"),
    ("dpad_up", "Up, T"), ("dpad_down", "Down"), ("dpad_left", "Left"), ("dpad_right", "Right"),
    ("aim_key", "Z"), ("shoot_key", "X"), ("handbrake", "Space"), ("right_stick_mouse", "Alt"), ("horn", "G"), ("headlights", "H"),
];

/// What an earlier port's rows have without a line.
const MODERN: Rows = &[
    ("move_up", "W"), ("move_down", "S"), ("move_left", "A"), ("move_right", "D"),
    ("look_up", "I"), ("look_down", "K"), ("look_left", "J"), ("look_right", "L"),
    ("sprint", "Shift"), ("jump", "Space"), ("reload", "R"), ("enter_vehicle", "F"), ("interact", "E"), ("confirm", "Enter"), ("cancel", "Backspace"),
    ("weapon_wheel", "Tab"), ("cover", "Q"), ("crouch", "Ctrl"), ("look_behind", "C"), ("focus", "CapsLock"), ("view", "V"),
    ("menu", "Esc"), ("pause", "P"), ("map", "M"), ("dpad_up", "Up"), ("dpad_down", "Down"), ("dpad_left", "Left"), ("dpad_right", "Right"),
    ("shoot_key", "X"), ("aim_key", "Z"), ("handbrake", "Space"), ("right_stick_mouse", "Alt"),
];

/// An earlier port's names for one row: the first that is in the file counts.
type Names = &'static [&'static str];

/// A line of `bindings.ini`, and the rows of an earlier port's that make it up.
const MADE_OF: &[(&str, &[Names])] = &[
    ("MoveUp", &[&["move_up", "moveup"]]),
    ("MoveDown", &[&["move_down", "movedown"]]),
    ("MoveLeft", &[&["move_left", "moveleft"]]),
    ("MoveRight", &[&["move_right", "moveright"]]),
    ("A", &[&["sprint", "a"], &["confirm"]]),
    ("B", &[&["reload", "b"], &["cancel"]]),
    ("X", &[&["jump", "x"], &["melee"]]),
    ("Y", &[&["enter_vehicle", "y"]]),
    ("LB", &[&["weapon_wheel", "lb"]]),
    ("RB", &[&["cover", "rb"]]),
    ("LS", &[&["crouch", "ls"]]),
    ("RS", &[&["look_behind", "rs"]]),
    ("LT", &[&["aim_key", "lt"]]),
    ("RT", &[&["shoot_key", "rt"]]),
    ("Menu", &[&["menu", "start"], &["pause"], &["map"]]),
    ("View", &[&["view", "back", "select"]]),
    ("DpadUp", &[&["dpad_up", "dpadup"]]),
    ("DpadDown", &[&["dpad_down", "dpaddown"]]),
    ("DpadLeft", &[&["dpad_left", "dpadleft"]]),
    ("DpadRight", &[&["interact"], &["dpad_right", "dpadright"]]),
    ("LookUp", &[&["look_up", "lookup"]]),
    ("LookDown", &[&["look_down", "lookdown"]]),
    ("LookLeft", &[&["look_left", "lookleft"]]),
    ("LookRight", &[&["look_right", "lookright"]]),
    ("Focus", &[&["focus"]]),
    ("Walk", &[&["walk"]]),
    ("Handbrake", &[&["handbrake", "driverhandbrake"]]),
    ("RightStickMouse", &[&["right_stick_mouse", "rightstickmouse"]]),
    ("Horn", &[&["horn"]]),
    ("Headlights", &[&["headlights"]]),
];

/// The lines that take one key.
const ONE_KEY: &[&str] = &["Handbrake", "RightStickMouse", "Horn", "Headlights"];

/// The lines of what is done in a seat only.
const IN_A_SEAT: &[&str] = &["Handbrake", "Horn", "Headlights"];

/// The lines of the aircraft in the usual `bindings.ini`.
const FLIES: [&str; 5] = ["AircraftYawLeft", "AircraftYawRight", "AircraftPitchForward", "AircraftPitchBack", "AircraftGear"];

/// The two triggers: the line, its row, and the click that presses it by itself.
const CLICKS: [(&str, Names, &str); 2] = [("LT", &["aim_key", "lt"], "Mouse2"), ("RT", &["shoot_key", "rt"], "Mouse1")];

/// Keys that press the pad's cross in an earlier port's layouts without a row that says so, and the buttons of the mouse that look behind, open the weapon
/// wheel and take cover there.
const UNSAID: &[(&str, &str)] =
    &[("DpadUp", "1"), ("DpadDown", "2"), ("DpadLeft", "3"), ("DpadRight", "4"), ("RS", "Mouse3"), ("LB", "Mouse4"), ("RB", "Mouse5")];
/// Those the Classic layout has for its puzzles, which no row here says ([`crate::actions`] has them).
const FOR_PUZZLES: [&str; 2] = ["Mouse4", "Mouse5"];

/// Lines with keys that neither [`MADE_OF`] nor [`crate::actions`] has: those of a session, the picture's, and the older names of the nitrous.
const KEYS_TOO: &[&str] = &["online_chat", "onlinechat", "online_accept", "onlineaccept", "screenshot", "screen_shot", "n2o", "nitro"];

/// Whether a line of an earlier port's file names keys. The value of any other may look like one all the same: `keyboard_driving = 1` is not the key 1.
fn names_keys(line: &str) -> bool {
    MADE_OF.iter().flat_map(|(_, parts)| *parts).any(|names| names.contains(&line)) || crate::actions::is(line) || KEYS_TOO.contains(&line)
}

/// An earlier port's file, as `controls_ini` reads one.
type Said = HashMap<String, String>;

fn said_of<'a>(said: &'a Said, names: Names) -> Option<Vec<&'a str>> {
    names.iter().find_map(|&name| said.get(name)).and_then(|value| keys(value))
}

fn row_of(rows: Rows, names: Names) -> Option<Vec<&'static str>> {
    rows.iter().find(|(row, _)| names.contains(row)).and_then(|(_, value)| keys(value))
}

fn same(a: &[&str], b: &[&str]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| key(a) == key(b))
}

/// The lines of `bindings.ini` for what `said` has, and `rows` where it has nothing. A line none of them speaks of is left out: it is as usual.
fn composed(said: &Said, rows: Rows) -> Vec<(&'static str, String)> {
    let mut all: Vec<(&str, Vec<&str>)> = Vec::new();
    let keys_of = |names: Names| said_of(said, names).or_else(|| row_of(rows, names));
    // (The mouse's two buttons are the triggers' in every layout of an earlier port's: but not where another control on foot has the button, and a trigger that
    // is on a button of the mouse is on that one. Enter's and Backspace's rows are the menus', where a click takes nothing away.)
    let click_of = |line: &str| {
        let &(_, own, click) = CLICKS.iter().find(|(of, ..)| *of == line)?;
        let on_foot = MADE_OF.iter().filter(|(line, _)| !IN_A_SEAT.contains(line)).flat_map(|(_, parts)| *parts);
        let mut others = on_foot.filter(|names| ![own[0], "confirm", "cancel"].contains(&names[0]));
        let elsewhere = others.any(|names| keys_of(names).is_some_and(|keys| keys.iter().any(|name| key(name) == key(click))));
        let on_the_mouse = keys_of(own).is_some_and(|keys| keys.iter().any(|name| key(name).is_some_and(is_mouse_button)));
        (!elsewhere && !on_the_mouse).then_some(click)
    };
    for &(line, parts) in MADE_OF {
        let found: Vec<_> = parts.iter().filter_map(|names| keys_of(names)).collect();
        if found.is_empty() {
            continue;
        }
        let mut on: Vec<&str> = click_of(line).into_iter().collect();
        for name in found.into_iter().flatten() {
            if !on.iter().any(|has| key(has) == key(name)) {
                on.push(name);
            }
        }
        all.push((line, on));
    }
    // (One the player has given to anything else stays with that.)
    let unsaid = UNSAID.iter().filter(|(_, name)| rows != CLASSIC || !FOR_PUZZLES.contains(name));
    for &(line, name) in unsaid {
        let named = said.iter().filter(|(line, _)| names_keys(line)).filter_map(|(_, value)| keys(value)).flatten();
        let taken = named.chain(all.iter().flat_map(|(_, on)| on.iter().copied())).any(|has| key(has) == key(name));
        if !taken && let Some((_, on)) = all.iter_mut().find(|(has, _)| *has == line) {
            on.push(name);
        }
    }
    let on = |line: &str| all.iter().find(|(name, _)| *name == line).map(|(_, on)| on.clone()).unwrap_or_default();
    let is_on = |lines: &[&str], name: &str| lines.iter().flat_map(|line| on(line)).any(|has| key(has) == key(name));
    let mut lines = Vec::new();
    for (line, on) in &all {
        let text = if ONE_KEY.contains(line) { on.first().copied().unwrap_or("none").to_owned() } else { on.join(", ") };
        lines.push((*line, if text.is_empty() { "none".into() } else { text }));
    }
    // What only this side has gives way where the key is for something else in the same moment.
    for line in ["QuickThrow", "SwitchShoulder"] {
        if is_on(&["Walk", "LT", "RT"], usual(line)) {
            lines.push((line, "none".into()));
        }
    }
    // At the wheel the button that aims on foot aims from the car, but where it does something else there.
    let radio = said_of(said, &["radio_wheel"]).unwrap_or_default();
    let at_the_wheel = |name: &str| is_on(&["Horn", "Handbrake", "Headlights"], name) || radio.iter().any(|has| key(has) == key(name));
    let aims = on("LT").into_iter().find(|name| key(name).is_some_and(is_mouse_button)).filter(|name| !at_the_wheel(name));
    lines.push(("VehicleAim", aims.unwrap_or("none").to_owned()));
    lines.push(("AutoPadLayout", "0".into()));
    lines.extend(FLIES.map(|line| (line, "none".into())));
    lines
}

fn usual(line: &str) -> &'static str {
    CONTROLS.iter().find(|m| m.key == line).map_or("none", |m| m.default_text)
}

/// The lines that an earlier port's file makes different from the usual `bindings.ini` (or the same: who writes them looks). Which layout the file is for is
/// told as an earlier port tells it: by its `profile`; without one, no keys at all are the Classic layout.
pub(crate) fn rows(said: &Said) -> Vec<(&'static str, String)> {
    let any = MADE_OF.iter().flat_map(|(_, parts)| *parts).any(|names| said_of(said, names).is_some());
    match said.get("profile").and_then(|name| Layout::parse(name)) {
        Some(Layout::Usual) => {
            let changed: Said = MADE_OF.iter().flat_map(|(_, parts)| *parts)
                .filter(|names| said_of(said, names).is_some_and(|is| !same(&is, &row_of(MANDY, names).unwrap_or_default())))
                .flat_map(|names| names.iter().filter_map(|&name| said.get_key_value(name)))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            if changed.is_empty() {
                return Vec::new();
            }
            let mut lines = composed(&changed, MANDY);
            lines.retain(|(line, _)| {
                let parts = MADE_OF.iter().find(|(name, _)| name == line).map(|(_, parts)| *parts);
                !FLIES.contains(line) && parts.is_none_or(|parts| parts.iter().any(|names| said_of(&changed, names).is_some()))
            });
            lines
        }
        Some(Layout::Classic) => composed(said, CLASSIC),
        None if !any => composed(said, CLASSIC),
        _ => composed(said, MODERN),
    }
}

impl Layout {
    pub const ALL: [Self; 4] = [Self::Usual, Self::Classic, Self::Modern, Self::Custom];

    /// As an earlier port's files name it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Usual => "mandy",
            Self::Classic => "classic",
            Self::Modern => "modern",
            Self::Custom => "custom",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        if text == "default" { Some(Self::Modern) } else { Self::ALL.into_iter().find(|l| l.as_str() == text) }
    }

    /// Every line of `bindings.ini` with a key, as this layout has it.
    pub(crate) fn lines(self) -> Vec<(&'static str, String)> {
        let own = match self {
            Self::Usual | Self::Custom => Vec::new(),
            Self::Classic => composed(&Said::new(), CLASSIC),
            Self::Modern => composed(&Said::new(), MODERN),
        };
        let mut all: Vec<(&str, String)> = CONTROLS.iter().map(|m| (m.key, m.default_text.to_owned())).collect();
        all.push(("AutoPadLayout", "1".into()));
        for (line, value) in &mut all {
            if let Some((_, new)) = own.iter().find(|(name, _)| name == line) {
                value.clone_from(new);
            }
        }
        all
    }
}

/// The layout the keys in use are of.
pub fn layout() -> Layout {
    let is = |layout: &Layout| has_the_keys_of(&with_lines(DEFAULT_BINDINGS_INI, layout.lines()));
    [Layout::Usual, Layout::Classic, Layout::Modern].into_iter().find(is).unwrap_or(Layout::Custom)
}

/// Every key as `layout` has it, at once; other options stay. What the file said before stays beside it. (`Custom` is what there is.)
pub fn set_layout(layout: Layout) -> Result<PathBuf, String> {
    if layout == Layout::Custom {
        return crate::mnk::bindings_path().ok_or_else(|| "bindings.ini not active".into());
    }
    let path = rewrite(|now| with_lines(now, layout.lines()))?;
    tracing::info!(layout = layout.as_str(), "mouse and keyboard: another layout");
    Ok(path)
}

/// The labels of the other controls that have `vk` too, for a page that sets keys.
pub fn also_on(control_key: &str, vk: u8) -> Vec<&'static str> {
    let has = |line: &str| {
        let on = crate::mnk::format_binding(line);
        !no_key(&on) && on.split(',').any(|name| key(name.trim()) == Some(vk))
    };
    CONTROLS.iter().filter(|m| !m.key.eq_ignore_ascii_case(control_key) && has(m.key)).map(|m| m.label).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(layout: Layout, line: &str) -> String {
        layout.lines().into_iter().find(|(name, _)| *name == line).unwrap_or_else(|| panic!("no {line}")).1
    }

    #[test]
    fn every_line_and_key_of_a_layout_is_known() {
        for (line, _) in MADE_OF {
            assert!(CONTROLS.iter().any(|m| m.key == *line), "{line}");
        }
        for (row, value) in [MANDY, CLASSIC, MODERN].into_iter().flatten() {
            assert!(MADE_OF.iter().flat_map(|(_, parts)| *parts).any(|names| names.contains(row)), "{row}");
            assert!(no_key(value) || value.split(',').all(|name| key(name).is_some()), "{row} = {value}");
        }
    }

    #[test]
    fn the_usual_layout_is_the_usual_file() {
        assert_eq!(with_lines(DEFAULT_BINDINGS_INI, Layout::Usual.lines()), DEFAULT_BINDINGS_INI);
    }

    #[test]
    fn the_classic_layout() {
        let is = |line| of(Layout::Classic, line);
        assert_eq!(["A", "B", "X", "Y"].map(is), ["Shift, Enter", "Backspace", "Space, B", "F, E"]);
        assert_eq!(["LT", "RT", "Menu", "View", "RB"].map(is), ["Mouse2, Z", "Mouse1, X", "Esc, P", "V, M", "Q, Mouse3"]);
        assert_eq!(["Horn", "Walk", "QuickThrow", "SwitchShoulder", "AutoPadLayout"].map(is), ["G", "G", "none", "none", "0"]);
        assert_eq!((FLIES.map(is), is("Dive")), (["none"; 5].map(String::from), "Ctrl".into()), "what flies are the rows of its own");
    }

    #[test]
    fn the_modern_layout() {
        let is = |line| of(Layout::Modern, line);
        assert_eq!(["B", "DpadRight", "Menu", "RS", "Walk", "Horn", "QuickThrow"].map(is), ["R, Backspace", "E, Right, 4", "Esc, P, M", "C, Mouse3", "none", "N", "G"]);
    }

    /// The left click shoots and the right one aims by themselves. A control on foot that has one has it alone, and either trigger on a button of the mouse
    /// is on that one.
    #[test]
    fn a_click_is_where_the_player_put_it() {
        let lines = |text: &str| {
            let said: Said = text.split(';').filter_map(|line| line.split_once('=')).map(|(name, value)| (name.trim().into(), value.trim().into())).collect();
            let all = composed(&said, MODERN);
            ["RT", "LT", "VehicleAim"].map(|line| all.iter().find(|(name, _)| *name == line).expect("a line").1.clone())
        };
        assert_eq!(lines(""), ["Mouse1, X", "Mouse2, Z", "Mouse2"]);
        assert_eq!(lines("shoot_key = K; aim_key = none"), ["Mouse1, K", "Mouse2", "Mouse2"]);
        // Swapped, at the wheel too.
        assert_eq!(lines("shoot_key = Mouse2; aim_key = Mouse1"), ["Mouse2", "Mouse1", "Mouse1"]);
        assert_eq!(lines("shoot_key = Mouse2"), ["Mouse2", "Z", "none"]);
        assert_eq!(lines("shoot_key = Mouse4"), ["Mouse4", "Mouse2, Z", "Mouse2"]);
        for control in ["jump", "melee", "sprint", "walk", "focus", "cover"] {
            assert_eq!(lines(&format!("{control} = Mouse1")), ["X", "Mouse2, Z", "Mouse2"], "{control}");
            assert_eq!(lines(&format!("{control} = Mouse2"))[1..], ["Z", "none"], "{control}");
        }
        assert_eq!(lines("jump = Mouse1; shoot_key = none")[0], "none");
        // Those of the menus take nothing away, nor those that are asked in a seat only.
        for control in ["confirm", "cancel", "horn", "headlights", "handbrake", "flight_gear"] {
            assert_eq!(lines(&format!("{control} = Mouse1")), ["Mouse1, X", "Mouse2, Z", "Mouse2"], "{control}");
        }
        // One of the wheel's has the button that would aim from the car, there.
        for control in ["horn", "headlights", "handbrake", "radio_wheel"] {
            assert_eq!(lines(&format!("{control} = Mouse2")), ["Mouse1, X", "Mouse2, Z", "none"], "{control}");
            assert_eq!(lines(&format!("{control} = Mouse1; shoot_key = Mouse2; aim_key = Mouse1")), ["Mouse2", "Mouse1", "none"], "{control}");
        }
    }

    /// A number that a session's line has, or another one's that is no row's, is not the cross as well.
    #[test]
    fn a_number_that_a_line_names_is_that_lines_alone() {
        let right = |line: &str| {
            let said: Said = [(line.to_owned(), "4".to_owned())].into();
            composed(&said, MODERN).into_iter().find(|(name, _)| *name == "DpadRight").expect("a line").1
        };
        assert_eq!(right("a_line_of_tomorrow"), "E, Right, 4");
        for line in KEYS_TOO {
            assert_eq!(right(line), "E, Right", "{line}");
        }
    }

    /// The middle button looks behind, the two at the side are the weapon wheel and the cover by themselves, as in the usual engine: but not where a line of the
    /// player's or of the layout has the button.
    #[test]
    fn the_middle_and_side_buttons_do_what_they_do_where_no_line_has_them() {
        let lines = |text: &str| {
            let said: Said = text.split(';').filter_map(|line| line.split_once('=')).map(|(name, value)| (name.trim().into(), value.trim().into())).collect();
            let all = composed(&said, MODERN);
            ["RS", "LB", "RB"].map(|line| all.iter().find(|(name, _)| *name == line).expect("a line").1.clone())
        };
        assert_eq!(lines(""), ["C, Mouse3", "Tab, Mouse4", "Q, Mouse5"]);
        assert_eq!(lines("look_behind = N; weapon_wheel = none"), ["N, Mouse3", "Mouse4", "Q, Mouse5"]);
        for control in ["jump", "melee", "focus", "walk", "aim_key", "horn", "handbrake", "left_stick_drag", "right_stick_drag", "right_stick_mouse", "flight_fire", "radio_wheel"] {
            assert_eq!(lines(&format!("{control} = Mouse4")), ["C, Mouse3", "Tab", "Q, Mouse5"], "{control}");
        }
        assert_eq!(lines("cover = Q, Mouse3; left_stick_drag = Mouse4; right_stick_drag = R, Mouse5"), ["C", "Tab", "Q, Mouse3"], "Classic's own");
        assert_eq!(["RS", "LB", "RB"].map(|line| of(Layout::Classic, line)), ["C", "Tab", "Q, Mouse3"], "the two at the side are for its puzzles");
    }

    #[test]
    fn a_layouts_name() {
        assert_eq!(["mandy", " Classic", "default", "none"].map(Layout::parse), [Some(Layout::Usual), Some(Layout::Classic), Some(Layout::Modern), None]);
    }
}
