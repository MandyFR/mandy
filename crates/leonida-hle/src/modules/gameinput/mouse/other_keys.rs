//! The keys a player set in another port of the game, taken over from its
//! `bindings.ini`: F1's keys page, "Import keys from another port".
//!
//! Several ports keep their keys in a file of that name, one `Action = key, key`
//! a line, the pad's buttons by theirs (`A`, `LB`) and a few actions of their
//! own beside them. [`read`] makes this side's `controls.ini` lines of one:
//! name by name ([`SAME`], [`BUTTONS`], [`ONE_KEY`] and the aircraft's in
//! [`flight`]), the keys in this file's words ([`key`]). What has no line here is
//! told by its name in that file, never guessed.
//!
//! - The pad's `A`, `B`, `X` and `LS` do not mean the same in both. Such a port
//!   can send them on to whatever button does that in the game's own scheme
//!   (`AutoPadLayout`): with it on, its `A` is the key that runs. Here a control
//!   presses the button it names, so they go to the ones that do the same under
//!   the game's Default scheme, as this side's Classic PC layout has them
//!   ([`ROUTED`]).
//! - Some of these ports name the title's own actions too (`INPUT_RELOAD = R`),
//!   each with keys apart from the pad's buttons. Those of [`NATIVE`] and the
//!   aircraft's ([`native_flight`]) are added to the control that does the same.
//!   Their `Scheme = classic` says which of the game's schemes the buttons are
//!   meant for: they are sent on as above.
//! - A file that names the four ways to move is a whole layout: it replaces
//!   every key, and an action it leaves without one has none here either. One
//!   that does not names a few keys: only these change.
//! - A mouse's speed there (`AimSensitivity`) is the radians the camera turns by
//!   for a count of the mouse, added at the same place of the title with the
//!   same formula as here (`crate::mousehook`); `sensitivity` is a factor on
//!   that angle. So the one becomes the other by a division. Their other speed
//!   (`Sensitivity`), of the stick the mouse stands in for, is another thing and
//!   is left.
//!
//! The file is somebody else's: it is looked for in fixed places ([`find`]), read
//! up to [`MOST_BYTES`], and nothing in it is a path or is run. The `controls.ini`
//! there was is copied first ([`COPY`]); without that copy nothing is changed.

use super::*;

/// The file's name in those ports.
pub(crate) const FILE: &str = "bindings.ini";
/// What the player's own `controls.ini` is kept as beside it, and the one before
/// that.
pub(crate) const COPY: &str = "controls.before-import.ini";
const OLDER_COPY: &str = "controls.before-import.older.ini";
/// More than any such file has.
const MOST_BYTES: u64 = 256 << 10;
/// The most folders of the user's data looked into.
const MOST_FOLDERS: usize = 1024;

/// A key as those files name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Vk(u8),
    /// A turn of the wheel, which binds nothing here.
    Wheel,
}

impl Key {
    fn vk(self) -> Option<u8> {
        match self {
            Key::Vk(vk) => Some(vk),
            Key::Wheel => None,
        }
    }
}

/// The key named `word`: this file's names ([`parse_vk`]), and those it lacks.
fn key(word: &str) -> Option<Key> {
    let word = word.trim().to_ascii_uppercase();
    if let Some(hex) = word.strip_prefix("0X") {
        // (`from_str_radix` takes a sign.)
        let digits = !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
        return match digits.then(|| u8::from_str_radix(hex, 16).ok()).flatten()? {
            0 | 0xFF => None,
            // Their numbers for the two ways of the wheel.
            0x0E | 0x0F => Some(Key::Wheel),
            vk => Some(Key::Vk(vk)),
        };
    }
    let vk = match word.as_str() {
        "WHEELUP" | "WHEELDOWN" => return Some(Key::Wheel),
        "MB4" => 0x05,
        "MB5" => 0x06,
        "BKSP" => 0x08,
        "APOSTROPHE" => 0xDE,
        _ => parse_vk(&word)?,
    };
    Some(Key::Vk(vk))
}

fn unbound(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "" | "none" | "unbound" | "off")
}

/// The left and the right key of one that names both, else the key twice.
fn sides(vk: u8) -> [u8; 2] {
    match vk {
        0x10..=0x12 => [0xA0 + (vk - 0x10) * 2, 0xA1 + (vk - 0x10) * 2],
        _ => [vk, vk],
    }
}

/// An action's name as it is compared: they write `RightStickMouse` and
/// `right_stick_mouse` alike.
fn plain(name: &str) -> String {
    let name: String = name.trim().chars().filter(|c| *c != '_').map(|c| c.to_ascii_lowercase()).collect();
    let other_words = [
        ("yawleft", "aircraftyawleft"),
        ("yawright", "aircraftyawright"),
        ("landinggear", "aircraftgear"),
        ("aircraftpitchdown", "aircraftpitchforward"),
        ("aircraftpitchup", "aircraftpitchback"),
        ("stickmouse", "rightstickmouse"),
        ("mousesensitivity", "aimsensitivity"),
        ("inputvehhandbrake", "handbrake"),
        ("inputvehhorn", "horn"),
        ("inputvehheadlightnext", "headlights"),
    ];
    other_words.iter().find(|(from, _)| *from == name).map_or(name, |(_, to)| (*to).to_owned())
}

/// Their actions and the control here that does the same, one for one.
const SAME: &[(&str, &str)] = &[
    ("moveup", "move_up"),
    ("movedown", "move_down"),
    ("moveleft", "move_left"),
    ("moveright", "move_right"),
    ("y", "enter_vehicle"),
    ("lb", "weapon_wheel"),
    ("rb", "cover"),
    ("rs", "look_behind"),
    ("menu", "menu"),
    ("view", "view"),
    ("dpadup", "dpad_up"),
    ("dpaddown", "dpad_down"),
    ("dpadleft", "dpad_left"),
    ("dpadright", "dpad_right"),
    ("focus", "focus"),
    ("horn", "horn"),
    ("headlights", "headlights"),
    ("walk", "walk"),
];

/// The four buttons that may be sent on, each with the control that presses it
/// here.
const BUTTONS: [(&str, &str); 4] = [("a", "sprint"), ("b", "reload"), ("x", "jump"), ("ls", "crouch")];
/// The same with their `AutoPadLayout`: runs (L3), reloads and hits (X), jumps
/// (A), crouches (B) under the game's Default scheme.
const ROUTED: [(&str, &str); 4] = [("a", "crouch"), ("b", "jump"), ("x", "sprint"), ("ls", "reload")];

/// Enter confirms and Backspace goes back in a menu whatever their buttons are
/// sent on to: they have lines of their own here.
const APART: [(&str, u8, &str); 2] = [("a", 0x0D, "confirm"), ("b", 0x08, "cancel")];

/// Their actions with one key here, and the mouse button that does it whatever
/// is bound (0: none).
const ONE_KEY: [(&str, &str, u8); 4] =
    [("rt", "shoot_key", 0x01), ("lt", "aim_key", 0x02), ("handbrake", "handbrake", 0), ("rightstickmouse", "right_stick_mouse", 0)];

/// The title's own names of actions and the control here that does the same under
/// the game's Default scheme.
const NATIVE: &[(&str, &str)] = &[
    ("INPUT_RELOAD", "jump"),
    ("INPUT_JUMP", "sprint"),
    ("INPUT_SPRINT", "crouch"),
    ("INPUT_DUCK", "reload"),
    ("INPUT_ENTER", "enter_vehicle"),
    ("INPUT_COVER", "cover"),
    ("INPUT_SELECT_WEAPON", "weapon_wheel"),
    ("INPUT_LOOK_BEHIND", "look_behind"),
    ("INPUT_PHONE", "dpad_up"),
    ("INPUT_CHARACTER_WHEEL", "dpad_down"),
    ("INPUT_CONTEXT", "dpad_right"),
    ("INPUT_DETONATE", "dpad_right"),
    ("INPUT_FRONTEND_PAUSE", "menu"),
    ("INPUT_NEXT_CAMERA", "view"),
    ("INPUT_SWITCH_CAMERA", "view"),
    ("INPUT_SPECIAL_ABILITY", "focus"),
];
/// The aircraft's by those names, with which key of the line: an axis has the one
/// of its plus and the one of its minus.
const NATIVE_FLIGHT: &[(&str, &str, Option<usize>)] = &[
    ("flight_throttle_up", "INPUT_VEH_FLY_THROTTLE_UP", None),
    ("flight_throttle_down", "INPUT_VEH_FLY_THROTTLE_DOWN", None),
    ("flight_yaw_left", "INPUT_VEH_FLY_YAW_LEFT", None),
    ("flight_yaw_right", "INPUT_VEH_FLY_YAW_RIGHT", None),
    ("flight_pitch_up", "AXIS INPUT_VEH_FLY_PITCH_UD", Some(0)),
    ("flight_pitch_down", "AXIS INPUT_VEH_FLY_PITCH_UD", Some(1)),
    ("flight_roll_right", "AXIS INPUT_VEH_FLY_ROLL_LR", Some(0)),
    ("flight_roll_left", "AXIS INPUT_VEH_FLY_ROLL_LR", Some(1)),
    ("flight_fire", "INPUT_VEH_FLY_ATTACK", None),
];

/// What the aircraft's keys come from.
const AIRCRAFT: [&str; 8] = [
    "aircraftyawleft",
    "aircraftyawright",
    "aircraftpitchforward",
    "aircraftpitchback",
    "aircraftrollleft",
    "aircraftrollright",
    "aircraftfire",
    "aircraftgear",
];

/// Their actions that have no control here.
const NOT_HERE: [&str; 9] =
    ["sprint", "quickthrow", "switchshoulder", "dive", "vehicleaim", "lookup", "lookdown", "lookleft", "lookright"];
/// Of these, the keys that do it here all the same, unasked.
const FIXED_HERE: [(&str, u8); 4] = [("lookup", b'I'), ("lookdown", b'K'), ("lookleft", b'J'), ("lookright", b'L')];

/// Their actions that have one key: the first of a line, and the last line.
const FIRST_ONLY: [&str; 13] = [
    "horn", "headlights", "walk", "handbrake", "rightstickmouse", "quickthrow", "switchshoulder", "dive", "vehicleaim",
    "aircraftyawleft", "aircraftyawright", "aircraftgear", "aircraftfire",
];

/// What a file of theirs has for an action it does not name, once it is a whole
/// layout: the actions with a key of their own there.
const UNSAID: &[(&str, &[u8])] = &[
    ("focus", &[0x14]),
    ("handbrake", &[0x20]),
    ("rightstickmouse", &[0x12]),
    ("headlights", b"H"),
    ("horn", b"N"),
    ("aircraftyawleft", b"Q"),
    ("aircraftyawright", b"E"),
    ("aircraftpitchforward", &[0x10]),
    ("aircraftpitchback", &[0x11]),
    ("aircraftgear", b"G"),
];

/// The keys their own layout gives. A file that has them all, and does not say,
/// has its buttons sent on too.
const STOCK: &[(&str, &[u8])] = &[
    ("moveup", b"W"),
    ("movedown", b"S"),
    ("moveleft", b"A"),
    ("moveright", b"D"),
    ("rt", &[0x01]),
    ("lt", &[0x02]),
    ("a", &[0x10, 0x0D]),
    ("b", &[b'R', 0x08]),
    ("x", &[0x20, b'X']),
    ("y", b"F"),
    ("lb", &[0x09]),
    ("rb", &[b'Q', 0x06]),
    ("ls", &[0x11]),
    ("rs", &[b'C', 0x04]),
    ("menu", &[0x1B]),
    ("view", b"V"),
    ("dpadup", &[0x26]),
    ("dpaddown", &[0x28]),
    ("dpadleft", &[0x25]),
    ("dpadright", &[b'E', 0x27]),
    ("focus", &[0x14, 0x05]),
    ("lookup", b"I"),
    ("lookdown", b"K"),
    ("lookleft", b"J"),
    ("lookright", b"L"),
    ("sprint", &[]),
];
/// Of the same, those whose key is the same where the file does not name them
/// ([`UNSAID`] has the others).
const STOCK_UNSAID: &[(&str, &[u8])] =
    &[("quickthrow", b"G"), ("switchshoulder", b"X"), ("dive", &[0x11]), ("vehicleaim", &[0x02])];

/// What is taken from such a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Plan {
    /// It replaces every key, not those of `binds` alone.
    whole: bool,
    /// Lines of `controls.ini`, as [`clean_binding`] writes them.
    binds: Vec<(&'static str, String)>,
    /// The mouse's speed, up and down inverted, and how far the stick goes with
    /// the key that walks.
    sensitivity: Option<f32>,
    invert_y: Option<bool>,
    walk_scale: Option<f32>,
    /// The keys taken, each of an action of the file's.
    pub(crate) keys: usize,
    /// What the file has that this side does not: the actions by their names in
    /// it, with the key where only that one is left out.
    pub(crate) left: Vec<String>,
    /// Lines, or keys of a line, that name nothing.
    pub(crate) unread: usize,
}

/// The lines of one file.
#[derive(Default)]
struct Lines {
    /// By [`plain`] name: the name as written, and the keys.
    actions: HashMap<String, (String, Vec<Key>)>,
    options: HashMap<String, String>,
    unread: usize,
    /// The lines by the title's own names of its actions.
    native: HashMap<String, Vec<Key>>,
}

impl Lines {
    fn of(text: &str) -> Lines {
        let mut lines = Lines::default();
        for line in text.trim_start_matches('\u{FEFF}').lines() {
            // (They write it as a remark.)
            if let Some((name, scheme)) = line.trim_start_matches(['#', ' ']).split_once('=')
                && plain(name) == "scheme"
            {
                lines.options.insert("scheme".to_owned(), scheme.trim().to_owned());
                continue;
            }
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with('[') && line.ends_with(']') {
                continue;
            }
            match line.split_once('=') {
                Some((name, value)) => lines.take(name.trim(), value),
                None => lines.unread += 1,
            }
        }
        lines
    }

    fn take(&mut self, name: &str, value: &str) {
        let action = plain(name);
        // ("@ INPUT_X": where the title is to hear it.)
        let value = value.split('@').next().unwrap_or("");
        let known = |list: &[&str]| list.contains(&action.as_str());
        let is_action = SAME.iter().chain(&BUTTONS).any(|(a, _)| *a == action)
            || ONE_KEY.iter().any(|(a, ..)| *a == action)
            || known(&AIRCRAFT)
            || known(&NOT_HERE);
        let upper = name.to_ascii_uppercase();
        let is_native = ["INPUT_", "AXIS ", "ALIAS "].iter().any(|start| upper.starts_with(start));
        if !is_action && !is_native {
            self.options.insert(action, value.trim().to_owned());
            return;
        }
        let first_only = known(&FIRST_ONLY);
        let mut keys: Vec<Key> = Vec::new();
        for word in value.split(',') {
            match key(word) {
                Some(key) => keys.push(key),
                // ("none, W": the title's own keys taken off first.)
                None if unbound(word) || !is_action => {}
                None => self.unread += 1,
            }
        }
        if !is_action {
            self.native.insert(upper.split_whitespace().collect::<Vec<_>>().join(" "), keys);
            return;
        }
        let entry = self.actions.entry(action).or_insert_with(|| (name.to_owned(), Vec::new()));
        if first_only {
            keys.truncate(1);
            entry.1.clear();
        }
        for key in keys {
            if !entry.1.contains(&key) {
                entry.1.push(key);
            }
        }
    }

    fn has(&self, action: &str) -> bool {
        self.actions.contains_key(action)
    }

    fn keys(&self, action: &str) -> &[Key] {
        self.actions.get(action).map_or(&[], |(_, keys)| keys)
    }

    fn vks(&self, action: &str) -> Vec<u8> {
        self.keys(action).iter().filter_map(|key| key.vk()).collect()
    }

    /// Whether an action of the file's has the key `vk`.
    fn uses(&self, vk: u8) -> bool {
        self.actions.values().any(|(_, keys)| keys.contains(&Key::Vk(vk)))
    }

    fn flag(&self, option: &str) -> Option<bool> {
        match self.options.get(option)?.to_ascii_lowercase().as_str() {
            "1" | "on" | "true" | "yes" => Some(true),
            "0" | "off" | "false" | "no" => Some(false),
            _ => None,
        }
    }

    fn number(&self, option: &str) -> Option<f32> {
        self.options.get(option)?.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0)
    }

    /// The name an action is written by in the file.
    fn written<'a>(&'a self, action: &'a str) -> &'a str {
        self.actions.get(action).map_or(action, |(name, _)| name)
    }

    /// Whether their port sends the four buttons on: as the file says, else where
    /// the keys are its own; never where one of the four has no key. (The first
    /// of [`UNSAID`] has another key in the layout.)
    fn routed(&self) -> bool {
        let is = |(action, keys): &(&str, &[u8])| self.vks(action) == *keys;
        let own_keys = || {
            STOCK.iter().all(is) && UNSAID.iter().skip(1).chain(STOCK_UNSAID).all(|line| !self.has(line.0) || is(line))
        };
        let classic = || self.options.get("scheme").is_some_and(|scheme| scheme.eq_ignore_ascii_case("classic"));
        BUTTONS.iter().all(|(action, _)| !self.vks(action).is_empty())
            && self.flag("autopadlayout").unwrap_or_else(|| classic() || own_keys())
    }
}

/// A [`Plan`] being made.
struct Making {
    plan: Plan,
    /// This program's own keys, which no control takes from it.
    ours: [u8; 4],
    /// The keys counted, by the action of the file they are of.
    counted: Vec<(String, u8)>,
}

impl Making {
    fn count(&mut self, from: &str, vk: u8) {
        if !self.counted.iter().any(|(action, key)| action == from && *key == vk) {
            self.counted.push((from.to_owned(), vk));
        }
    }

    /// The line of `control`, of `keys` of the file's action `from`: `most` of
    /// them, and none of this program's own.
    fn line(&mut self, control: &'static str, from: &str, keys: &[u8], most: usize) {
        let mut names: Vec<String> = Vec::new();
        for &vk in keys {
            if self.ours.contains(&vk) || names.len() == most {
                let left = format!("{from}: {}", vk_name(vk));
                if !self.plan.left.contains(&left) {
                    self.plan.left.push(left);
                }
            } else {
                names.push(vk_name(vk));
                self.count(from, vk);
            }
        }
        let text = if names.is_empty() { "none".to_owned() } else { names.join(", ") };
        self.plan.binds.push((control, text));
    }

    /// Adds the key `vk` of the title's action `from` to the line of `control`. A key that already does another thing on
    /// foot is told instead: there it does this one only where the title asks for it, here it would do both at once.
    fn add(&mut self, control: &'static str, from: &str, vk: u8) {
        let name = vk_name(vk);
        let on_foot = |control: &str| !control.starts_with("flight") && !["horn", "headlights", "handbrake"].contains(&control);
        let has = |line: &(&str, String)| line.1.split(", ").any(|key| key == name);
        if self.plan.binds.iter().any(|line| line.0 == control && has(line)) {
            return;
        }
        if self.ours.contains(&vk) || self.plan.binds.iter().any(|line| on_foot(line.0) && has(line)) {
            self.plan.left.push(format!("{from}: {name}"));
            return;
        }
        self.count(from, vk);
        match self.plan.binds.iter_mut().find(|line| line.0 == control) {
            Some((_, keys)) if keys != "none" => *keys += &format!(", {name}"),
            Some((_, keys)) => *keys = name,
            None => self.plan.binds.push((control, name)),
        }
    }
}

/// What `text`, a file of that name, gives this side; none where it is no such
/// file (no action known, or none with a key). `radians`: the angle a count of the
/// mouse turns the camera by here with `sensitivity = 1`, none where the mouse does
/// not turn it so. `ours`: the keys of this program's own ([`FUNCTION_KEYS`]).
pub(crate) fn read(text: &str, radians: Option<f32>, ours: [u8; 4]) -> Option<Plan> {
    let mut lines = Lines::of(text);
    if lines.actions.values().all(|(_, keys)| keys.is_empty()) {
        return None;
    }
    let whole = ["moveup", "movedown", "moveleft", "moveright"].iter().all(|way| !lines.vks(way).is_empty());
    let routed = lines.routed();
    if whole {
        // (The horn's N gives way to another action's there.)
        let horn = !lines.uses(b'N');
        for (action, keys) in UNSAID.iter().filter(|(action, _)| *action != "horn" || horn) {
            // (With the title's own names, the aircraft's are by these.)
            if !lines.has(action) && (lines.native.is_empty() || !AIRCRAFT.contains(action)) {
                let keys = keys.iter().map(|&vk| Key::Vk(vk)).collect();
                lines.actions.insert((*action).to_owned(), ((*action).to_owned(), keys));
            }
        }
    }
    let lines = lines;
    let named = |action: &str| whole || lines.has(action);
    let mut made = Making { plan: Plan { whole, unread: lines.unread, ..Plan::default() }, ours, counted: Vec::new() };

    // The key that walks may be one side of the one that puts the mouse on the stick, which keeps the other; it is
    // off where that leaves nothing.
    let (mut walk, mut stick) = (lines.vks("walk"), lines.vks("rightstickmouse"));
    if let (Some(&a), Some(&b)) = (walk.first(), stick.first())
        && sides(a).iter().any(|side| sides(b).contains(side))
    {
        match sides(b) {
            [left, right] if left != right && sides(a) == [a, a] => stick = vec![if a == left { right } else { left }],
            _ => {
                made.plan.left.push(format!("{}: {}", lines.written("walk"), vk_name(a)));
                walk.clear();
            }
        }
    }

    for &(action, control) in SAME.iter().filter(|(action, _)| named(action)) {
        let keys = if action == "walk" { walk.clone() } else { lines.vks(action) };
        made.line(control, lines.written(action), &keys, usize::MAX);
    }
    for (action, control) in if routed { ROUTED } else { BUTTONS } {
        if !named(action) {
            continue;
        }
        let mut keys = lines.vks(action);
        if let Some(&(_, own, line)) = APART.iter().find(|(a, ..)| *a == action) {
            if keys.contains(&own) {
                keys.retain(|&vk| vk != own);
                made.line(line, lines.written(action), &[own], 1);
            } else {
                // Not that button's there. A menu still goes by it, unless it is another action's.
                let text = if lines.uses(own) { "none".to_owned() } else { vk_name(own) };
                made.plan.binds.push((line, text));
            }
        }
        made.line(control, lines.written(action), &keys, usize::MAX);
    }
    for (action, control, mouse) in ONE_KEY.into_iter().filter(|(action, ..)| named(action)) {
        let mut keys = if action == "rightstickmouse" { stick.clone() } else { lines.vks(action) };
        if mouse != 0 && keys.contains(&mouse) {
            keys.retain(|&vk| vk != mouse);
            made.count(lines.written(action), mouse);
        }
        made.line(control, lines.written(action), &keys, 1);
    }
    let flown = if lines.native.is_empty() { flight(&lines, whole) } else { native_flight(&lines, whole) };
    for (control, action, keys) in flown {
        made.line(control, lines.written(action), &keys, usize::MAX);
    }
    for &(native, control) in NATIVE {
        for vk in lines.native.get(native).into_iter().flatten().filter_map(|key| key.vk()) {
            made.add(control, native, vk);
        }
    }
    if whole {
        // Of this side alone: a layout that says nothing of them has none.
        for control in ["interact", "radio_wheel", "left_stick_drag", "right_stick_drag", "pause", "map", "melee"] {
            made.plan.binds.push((control, "none".to_owned()));
        }
    }

    let Making { mut plan, counted, .. } = made;
    plan.keys = counted.len();
    for action in NOT_HERE {
        let same = FIXED_HERE.iter().any(|&(a, vk)| a == action && lines.keys(action) == [Key::Vk(vk)]);
        if !same && !lines.keys(action).is_empty() {
            plan.left.push(lines.written(action).to_owned());
        }
    }
    let wheel = lines.actions.iter().filter(|(action, (_, keys))| keys.contains(&Key::Wheel) && !NOT_HERE.contains(&action.as_str()));
    let mut wheel: Vec<String> = wheel.map(|(_, (name, _))| format!("{name}: Wheel")).collect();
    wheel.sort_unstable();
    plan.left.append(&mut wheel);
    let taken = |name: &str| NATIVE.iter().any(|(native, _)| *native == name) || NATIVE_FLIGHT.iter().any(|(_, native, _)| *native == name);
    let others = lines.native.keys().filter(|name| !taken(name)).count();
    if others > 0 {
        plan.left.push(format!("INPUT_ (x{others})"));
    }

    // (With `NativeAim = 0` their mouse turns the camera by the stick.)
    let theirs = lines.number("aimsensitivity").filter(|_| lines.flag("nativeaim") != Some(false));
    match (theirs, radians) {
        (Some(theirs), Some(ours)) => {
            let factor = (theirs.clamp(0.00005, 0.05) / ours).clamp(MIN_SENS, MAX_SENS);
            // (As the file keeps it.)
            plan.sensitivity = Some((factor * 100.0).round() / 100.0);
        }
        (Some(_), None) => plan.left.push("AimSensitivity".to_owned()),
        (None, _) if lines.options.contains_key("sensitivity") => plan.left.push("Sensitivity".to_owned()),
        (None, _) => {}
    }
    plan.invert_y = lines.flag("inverty");
    if !walk.is_empty() {
        let share = lines.options.get("walkscale").and_then(|v| match v.strip_suffix('%') {
            Some(percent) => percent.trim().parse::<f32>().ok().map(|p| p / 100.0),
            None => v.parse::<f32>().ok(),
        });
        // (0.3 there where the file does not say; 0.4 here.)
        plan.walk_scale = Some(share.filter(|s| s.is_finite()).unwrap_or(0.3).clamp(0.1, 0.95));
    }
    Some(plan)
}

/// The aircraft's keys by this side's controls, each with the action they come from.
///
/// There a pilot's gas is the triggers' (the mouse's buttons) and the nose goes by
/// the keys that move, until both ways of the pitch have keys: then the moves are
/// the gas. Here each has a line. Roll and fire have keys of their own there only
/// with `AircraftBumperYaw`; without, the moves to the sides roll and the button
/// that fires is RB.
///
/// Of a file that is no `whole` layout, the lines it has.
fn flight(lines: &Lines, whole: bool) -> Vec<(&'static str, &'static str, Vec<u8>)> {
    let own = lines.flag("aircraftbumperyaw") == Some(true);
    // The keys that look about, as a second stick, in place of these with a keyboard without a numpad.
    let by_look = own && lines.flag("aircrafttenkeyless") == Some(true);
    let [forward, back] = if by_look { ["lookup", "lookdown"] } else { ["aircraftpitchforward", "aircraftpitchback"] };
    let [left, right] = if by_look { ["lookleft", "lookright"] } else { ["aircraftrollleft", "aircraftrollright"] };
    let both = |a: &str, b: &str| !lines.vks(a).is_empty() && !lines.vks(b).is_empty();

    let mut from: Vec<(&'static str, &'static str)> =
        vec![("flight_yaw_left", "aircraftyawleft"), ("flight_yaw_right", "aircraftyawright"), ("flight_gear", "aircraftgear")];
    if both(forward, back) {
        from.extend([("flight_pitch_down", forward), ("flight_pitch_up", back)]);
        if whole {
            from.extend([("flight_throttle_up", "moveup"), ("flight_throttle_down", "movedown")]);
        }
    } else if whole {
        from.extend([("flight_pitch_down", "moveup"), ("flight_pitch_up", "movedown")]);
        from.extend([("flight_throttle_up", "rt"), ("flight_throttle_down", "lt")]);
    }
    if own && both(left, right) {
        from.extend([("flight_roll_left", left), ("flight_roll_right", right)]);
    } else if whole {
        from.extend([("flight_roll_left", "moveleft"), ("flight_roll_right", "moveright")]);
    }
    let named = from.into_iter().filter(|(_, action)| whole || lines.has(action));
    let mut out: Vec<_> = named.map(|(control, action)| (control, action, lines.vks(action))).collect();

    let fire = lines.vks("aircraftfire");
    if own && !fire.is_empty() {
        out.push(("flight_fire", "aircraftfire", fire));
    } else if whole {
        // RB's keys that do not steer; the first of the jump's where none is left, as there.
        let steers = |vk: &u8| out.iter().any(|(.., keys)| keys.contains(vk));
        let free = |action: &str| lines.vks(action).into_iter().filter(|vk| !steers(vk)).collect::<Vec<u8>>();
        let (action, keys) = match free("rb") {
            keys if keys.is_empty() => ("x", free("x").into_iter().take(1).collect()),
            keys => ("rb", keys),
        };
        out.push(("flight_fire", action, keys));
    }
    out
}

/// The aircraft's keys by the title's own names. In a `whole` layout those it does not have are the Classic PC layout's,
/// but for a key it uses. None where it has none of them.
fn native_flight(lines: &Lines, whole: bool) -> Vec<(&'static str, &'static str, Vec<u8>)> {
    let said = |&(control, native, one): &(&'static str, &'static str, Option<usize>)| {
        let keys = lines.native.get(native)?;
        let keys: Vec<u8> = keys.iter().enumerate().filter(|(i, _)| one.is_none_or(|one| one == *i)).filter_map(|(_, key)| key.vk()).collect();
        (!keys.is_empty()).then_some((control, native, keys))
    };
    let mut out: Vec<_> = NATIVE_FLIGHT.iter().filter_map(said).collect();
    if out.is_empty() || !whole {
        return out;
    }
    let used: Vec<u8> = out.iter().flat_map(|(.., keys)| keys.clone()).collect();
    for (control, keys) in CLASSIC_PRESET.iter().filter(|(control, _)| control.starts_with("flight")) {
        if !out.iter().any(|(said, ..)| said == control) {
            let keys = keys.split(',').filter_map(|key| parse_vk(key.trim())).filter(|vk| !used.contains(vk)).collect();
            out.push((control, control, keys));
        }
    }
    out
}

/// Writes `plan` into a `controls.ini`'s text and entries.
fn put_in(plan: &Plan, raw_text: &mut String, entries: &mut HashMap<String, String>, letters: &Letters) {
    if !plan.whole && plan.binds.iter().any(|(key, _)| flies(key)) {
        say_what_flies(raw_text, entries, letters);
    }
    if plan.whole {
        // (The two keys of an online session are no part of a layout made elsewhere.)
        let names: Vec<&str> = binding_key_names().into_iter().filter(|name| !name.starts_with("online")).collect();
        *raw_text = remove_ini_keys(raw_text, &names);
        entries.retain(|key, _| !names.contains(&key.as_str()));
    }
    for (key, value) in &plan.binds {
        put_line(raw_text, entries, key, value);
    }
    for (key, value) in [("sensitivity", plan.sensitivity), ("walk_scale", plan.walk_scale)] {
        if let Some(value) = value {
            put_line(raw_text, entries, key, &format!("{value:.2}"));
        }
    }
    if let Some(on) = plan.invert_y {
        put_line(raw_text, entries, "invert_y", if on { "1" } else { "0" });
    }
}

/// One line of a `controls.ini`, whatever its aliases said.
fn put_line(raw_text: &mut String, entries: &mut HashMap<String, String>, key: &str, value: &str) {
    let aliases: &[&str] = match key {
        "sensitivity" => &["mouse_sensitivity"],
        _ => CONTROLS.iter().find(|c| c.key == key).map_or(&[], |c| c.aliases),
    };
    for alias in aliases {
        entries.remove(*alias);
    }
    *raw_text = upsert_ini_key(raw_text, key, aliases, value);
    entries.insert(key.to_owned(), value.to_owned());
}

/// Copies the `controls.ini` at `path` beside itself as [`COPY`]; the copy there
/// was, of another text, is kept once more. Nothing to do where there is none.
fn keep_a_copy(path: &Path) -> Result<(), String> {
    let now = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let copy = path.with_file_name(COPY);
    match std::fs::read(&copy) {
        Ok(before) if before == now => return Ok(()),
        Ok(_) => std::fs::rename(&copy, path.with_file_name(OLDER_COPY)).map_err(|e| format!("{OLDER_COPY}: {e}"))?,
        Err(_) => {}
    }
    std::fs::write(&copy, now).map_err(|e| format!("{COPY}: {e}"))
}

fn own_file() -> PathBuf {
    store().lock().unwrap_or_else(|e| e.into_inner()).path.clone()
}

/// The folder this side's `controls.ini` is in, where a file can be put to be
/// taken.
pub(crate) fn own_folder() -> PathBuf {
    own_file().parent().map(Path::to_path_buf).unwrap_or_default()
}

/// Takes the keys of `plan`, live, and saves `controls.ini`, the one there was
/// copied first: nothing changes where it cannot be.
pub(crate) fn take(plan: &Plan) -> Result<PathBuf, String> {
    keep_a_copy(&own_file())?;
    mutate_and_save(|s| take_into(s, plan))
}

fn take_into(s: &mut LiveStore, plan: &Plan) {
    say_the_keys_here(s);
    put_in(plan, &mut s.raw_text, &mut s.entries, &s.letters);
    s.sens = plan.sensitivity.unwrap_or(s.sens);
    s.invert_y = plan.invert_y.unwrap_or(s.invert_y);
    if let Some(scale) = plan.walk_scale {
        WALK_SCALE_BITS.store(scale.to_bits(), Ordering::Relaxed);
    }
    mark_custom(s);
}

/// The text of the file at `path`, if it is one and no larger than such a file.
fn text_of(path: &Path) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MOST_BYTES + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MOST_BYTES).then(|| decode_controls(&bytes))
}

/// The first of the folders `near` with such a file, else the one of `far` that
/// was changed last: there only a whole layout counts, as those ports write
/// it, since another program may have a file of that name.
fn find_in(near: &[PathBuf], far: &[PathBuf], radians: Option<f32>, ours: [u8; 4]) -> Option<(PathBuf, Plan)> {
    let open = |folder: &PathBuf| {
        let path = folder.join(FILE);
        let plan = read(&text_of(&path)?, radians, ours)?;
        Some((path, plan))
    };
    let changed = |(path, _): &(PathBuf, Plan)| std::fs::metadata(path).and_then(|m| m.modified()).ok();
    near.iter().find_map(open).or_else(|| far.iter().filter_map(open).filter(|(_, plan)| plan.whole).max_by_key(changed))
}

/// Looks for another port's file: beside this side's `controls.ini` first and
/// beside the program (where a player puts one), then where such ports write it:
/// the game's folder, its data's, and each folder of the user's local data, one
/// deep.
pub(crate) fn find() -> Option<(PathBuf, Plan)> {
    let mut near = vec![own_folder()];
    if let Some(bin) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        near.push(bin.to_path_buf());
        near.extend(bin.parent().map(Path::to_path_buf));
    }
    let mut far: Vec<PathBuf> = crate::modules::files::mounted_at('G').into_iter().collect();
    far.extend(crate::runtime::title().settings_file().parent().map(Path::to_path_buf));
    if let Some(folders) = std::env::var_os("LOCALAPPDATA").and_then(|local| std::fs::read_dir(local).ok()) {
        let folders = folders.flatten().filter(|f| f.file_type().is_ok_and(|t| t.is_dir()));
        far.extend(folders.take(MOST_FOLDERS).map(|f| f.path()));
    }
    let ours = std::array::from_fn(function_vk);
    let found = find_in(&near, &far, crate::mousehook::radians_per_count(), ours);
    match &found {
        Some((path, plan)) => tracing::info!(
            path = %path.display(),
            keys = plan.keys,
            whole = plan.whole,
            sensitivity = plan.sensitivity,
            unread = plan.unread,
            not_here = %plan.left.join("; "),
            "keys of another port: found"
        ),
        None => tracing::info!("keys of another port: no {FILE} beside controls.ini, in the game's folders or in the user's data"),
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys of another port, taken by a player on another keyboard than a US one: those it does not name stay under their fingers.
    #[test]
    fn what_the_other_file_does_not_name_stays_at_its_place() {
        use super::super::tests::{AZERTY_LETTERS, store_of, ways};
        for text in ["profile = classic\n", "profile = modern\n", "profile = custom\njump = J\n"] {
            let mut s = store_of(text, AZERTY_LETTERS);
            assert_eq!(ways(&s), "Z Q S D", "{text}");
            take_into(&mut s, &plan_of("Horn = K\n"));
            s.rebuild();
            for s in [&s, &store_of(&s.raw_text, AZERTY_LETTERS)] {
                assert_eq!((s.profile, ways(s).as_str(), s.bindings.left_trigger_vk, s.bindings.horn_vks.as_slice()), (Profile::Custom, "Z Q S D", b'W', &b"K"[..]), "{text}");
            }
        }
    }

    /// A file with one aircraft key: the others were unsaid, and are said where they are on the player's keyboard.
    #[test]
    fn the_aircraft_keys_that_were_unsaid_are_said_at_their_places() {
        let (mut raw, mut entries) = (String::new(), HashMap::new());
        let azerty = *b"QBCDEFGHIJKLMNOPARSTUVZXYW";
        put_in(&plan_of("AircraftGear = K\n"), &mut raw, &mut entries, &azerty);
        let of = |key: &str| entries[key].as_str();
        assert_eq!([of("flight_gear"), of("flight_pitch_down"), of("flight_roll_left"), of("flight_yaw_left")], ["K", "Z, NUM8", "Q, NUM4", "A, NUM7"]);
        assert_eq!(parse_ini_text(&raw), entries);
    }

    /// A whole layout as those ports write it by themselves.
    const THEIRS: &str = "\
# a comment
Sensitivity = 0.135
NativeAim = 1
AimSensitivity = 0.0012
InvertY = 1
AutoPadLayout = 1
KeyboardDriving = 1
Headlights = H
QuickThrow = G
SwitchShoulder = X
Dive = Ctrl
VehicleAim = Mouse2
Horn = N
Handbrake = Space
AircraftYawLeft = Q
AircraftYawRight = E
AircraftPitchForward = Shift
AircraftPitchBack = Ctrl
AircraftGear = G
Focus = CapsLock, Mouse4
RightStickMouse = Alt
MoveUp = W
MoveDown = S
MoveLeft = A
MoveRight = D
Sprint = none
RT = Mouse1
LT = Mouse2
A = Shift, Enter
B = R, Backspace
X = Space, X
Y = F
LB = Tab
RB = Q, Mouse5
LS = Ctrl
RS = C, Mouse3
Menu = Esc
View = V
DpadUp = Up
DpadDown = Down
DpadLeft = Left
DpadRight = E, Right
LookUp = I
LookDown = K
LookLeft = J
LookRight = L
";
    const WASD: &str = "MoveUp = W\nMoveDown = S\nMoveLeft = A\nMoveRight = D\n";
    /// F7, F4, F1 and F3, as they are by themselves.
    const OURS: [u8; 4] = [0x76, 0x73, 0x70, 0x72];

    fn plan_of(text: &str) -> Plan {
        read(text, Some(0.0015), OURS).expect("a file of keys")
    }

    /// `before`, a `controls.ini`, once the file `text` is taken.
    fn entries_after(text: &str, before: &str) -> HashMap<String, String> {
        let (mut raw, mut entries) = (before.to_owned(), parse_ini_text(before));
        put_in(&plan_of(text), &mut raw, &mut entries, &US_LETTERS);
        // The text says what the entries say: it is what the next start reads.
        assert_eq!(parse_ini_text(&raw), entries);
        // Every line reads as this side writes them.
        assert!(not_keys(&entries).is_empty(), "{:?}", not_keys(&entries));
        entries
    }

    fn after(text: &str, before: &str) -> Bindings {
        build_bindings(&entries_after(text, before))
    }

    fn bits(b: &Bindings, vk: u8) -> u32 {
        b.buttons.iter().filter(|(key, _)| *key == vk).fold(0, |all, (_, bit)| all | bit)
    }

    /// Whoever turned it off has it off with another port's keys too, and who had it on has it on.
    #[test]
    fn whether_the_keys_drive_stays_as_it_was() {
        use super::super::tests::started;
        for (before, drives) in [("profile = classic\nkeyboard_driving = 0\n", false), ("profile = classic\n", true), ("profile = modern\n", false)] {
            let mut s = started(before);
            take_into(&mut s, &plan_of(THEIRS));
            assert_eq!(started(&s.raw_text).keyboard_driving, drives, "{before}:\n{}", s.raw_text);
        }
    }

    #[test]
    fn their_own_layout_does_here_what_it_does_there() {
        let entries = entries_after(THEIRS, "profile = classic\nsprint = Z\nonline_chat = F9\nstick_drag_range = 300\n");
        let b = build_bindings(&entries);
        // Runs, jumps, crouches, reloads and hits under the game's Default scheme.
        let foot = [(0x10, LEFT_STICK), (0x20, A), (b'X', A), (0x11, B), (b'R', X)];
        // Enter and Backspace stay what they are in a menu.
        let rest = [(0x0D, A), (0x08, B), (b'F', Y), (0x09, LEFT_SHOULDER), (b'Q', RIGHT_SHOULDER), (0x06, RIGHT_SHOULDER)];
        let more = [(b'C', RIGHT_STICK), (0x04, RIGHT_STICK), (0x1B, MENU), (b'V', VIEW), (b'E', RIGHT), (0x27, RIGHT), (0x26, UP)];
        for (vk, bit) in foot.into_iter().chain(rest).chain(more) {
            assert_eq!(bits(&b, vk), bit, "{}", vk_name(vk));
        }
        // Keys only this side's own layouts have.
        assert_eq!([b'P', b'M', b'Z', b'B'].map(|vk| bits(&b, vk)), [0; 4]);
        assert_eq!((&b.move_up[..], &b.move_left[..], &b.focus_vks[..]), (&b"W"[..], &b"A"[..], &[0x14, 0x05][..]));
        assert_eq!((b.right_trigger_vk, b.left_trigger_vk), (0, 0), "the mouse's buttons shoot and aim by themselves");
        assert_eq!((b.handbrake_vk, b.right_stick_mouse_vk), (0x20, 0x12));
        assert_eq!((&b.horn_vks[..], &b.headlights_vks[..]), (&b"N"[..], &b"H"[..]));
        assert_eq!((b.walk_vks.len(), b.radio_vks.len(), b.right_drag_vks.len()), (0, 0, 0));
        // At the stick: the nose by Shift and Ctrl, the gas by the keys that move, RB's key that does not steer fires.
        let f = &b.flight;
        assert_eq!((&f.yaw_left[..], &f.yaw_right[..], &f.gear[..]), (&b"Q"[..], &b"E"[..], &b"G"[..]));
        assert_eq!((&f.pitch_down[..], &f.pitch_up[..]), (&[0x10][..], &[0x11][..]));
        assert_eq!((&f.throttle_up[..], &f.throttle_down[..]), (&b"W"[..], &b"S"[..]));
        assert_eq!((&f.roll_left[..], &f.roll_right[..], &f.fire[..]), (&b"A"[..], &b"D"[..], &[0x06][..]));
        // What is no key of theirs stays the player's.
        assert_eq!((entries["online_chat"].as_str(), entries["stick_drag_range"].as_str()), ("F9", "300"));
        assert_eq!((entries["sensitivity"].as_str(), entries["invert_y"].as_str()), ("0.80", "1"));

        let plan = plan_of(THEIRS);
        assert_eq!(plan.left, ["QuickThrow", "SwitchShoulder", "Dive", "VehicleAim"]);
        // Every key of the file but those of these four and of the four that look about, which are here already.
        assert_eq!((plan.whole, plan.keys, plan.unread), (true, 37, 0));
        // Where the mouse does not turn the camera itself, no speed, and that is said.
        let plan = read(THEIRS, None, OURS).unwrap();
        assert_eq!((plan.sensitivity, plan.left.last().map(String::as_str)), (None, Some("AimSensitivity")));
    }

    #[test]
    fn the_four_buttons_are_themselves_where_that_port_does_not_send_them_on() {
        let said = |line: &str| THEIRS.replace("AutoPadLayout = 1\n", line);
        let of = |text: &str| [0x10, 0x20, 0x11, b'R'].map(|vk| bits(&after(text, ""), vk));
        let (on, off) = ([LEFT_STICK, A, B, X], [A, X, LEFT_STICK, B]);
        assert_eq!(of(&said("auto_pad_layout = no\n")), off);
        // Not said: with its own keys they are sent on, with one of the player's they are not.
        assert_eq!(of(&said("")), on);
        assert_eq!(of(&said("").replace("View = V", "View = M")), off);
        assert_eq!(of(&said("").replace("Horn = N", "Horn = B")), off);
        assert_eq!(of(&said("").replace("Horn = N\n", "")), on);
        // Said, whatever the keys; but never with one of the four without any.
        assert_eq!(of(&THEIRS.replace("View = V", "View = M")), on);
        assert_eq!(of(&THEIRS.replace("LS = Ctrl", "LS = none")), [A, X, 0, B]);
    }

    #[test]
    fn keys_are_read_by_every_name_they_have_there() {
        let words = [
            ("mb4", 0x05), ("XButton2", 0x06), ("Bksp", 0x08), ("apostrophe", 0xDE), ("0x41", 0x41), ("0xE2", 0xE2), (" LAlt ", 0xA4),
            ("Num7", 0x67), ("f9", 0x78), ("period", 0xBE), ("5", b'5'), ("Pgup", 0x21),
        ];
        for (word, code) in words {
            assert_eq!(key(word), Some(Key::Vk(code)), "{word}");
        }
        assert_eq!(["WheelUp", "wheeldown", "0x0E"].map(key), [Some(Key::Wheel); 3]);
        assert_eq!(["0x", "0x+41", "0x00", "0xFF", "0x141", "Banana", ""].map(key), [None; 7]);
    }

    #[test]
    fn what_does_not_read_costs_nothing_but_itself() {
        let text = "\u{FEFF}[keys]\r\nMoveUp = Z\r\nMoveDown = S, Banana\r\nMoveLeft = Q\r\nMoveRight = D\r\nthis is no line\r\n\
                    Y = 0x46\r\nLB = WheelUp, Tab\r\nWalk = LAlt\r\nWalkScale = 25%\r\nRT = Mouse1, K, L\r\nSomething = else\r\n";
        let entries = entries_after(text, "");
        let b = build_bindings(&entries);
        assert_eq!((&b.move_up[..], &b.move_down[..], &b.move_left[..]), (&b"Z"[..], &b"S"[..], &b"Q"[..]));
        assert_eq!((bits(&b, b'F'), bits(&b, 0x09), b.right_trigger_vk), (Y, LEFT_SHOULDER, b'K'));
        assert_eq!((&b.walk_vks[..], entries["walk_scale"].as_str()), (&[0xA4][..], "0.25"));
        // A whole layout: a button without a line has no key, and what has one of its own there has it here.
        assert_eq!((entries["sprint"].as_str(), entries["focus"].as_str(), entries["horn"].as_str()), ("none", "CapsLock", "N"));
        // A menu still goes by Enter and Backspace.
        assert_eq!((bits(&b, 0x0D), bits(&b, 0x08)), (A, B));
        let plan = plan_of(text);
        assert_eq!((plan.unread, plan.left), (2, vec!["RT: L".to_owned(), "LB: Wheel".to_owned()]));
    }

    #[test]
    fn enter_and_backspace_are_another_action_s_where_the_file_says_so() {
        let b = after(&format!("{WASD}A = Space\nY = Enter\nMenu = Esc, Backspace\n"), "");
        assert_eq!([0x20, 0x0D, 0x08].map(|vk| bits(&b, vk)), [A, Y, MENU]);
    }

    #[test]
    fn the_key_that_walks_and_the_one_of_the_stick_share_alt_as_there() {
        let of = |walk: &str, stick: &str| {
            let text = format!("{WASD}Walk = {walk}\nRightStickMouse = {stick}\n");
            let b = after(&text, "");
            (b.walk_vks.first().copied(), b.right_stick_mouse_vk, plan_of(&text).left)
        };
        assert_eq!(of("LAlt", "Alt"), (Some(0xA4), 0xA5, vec![]));
        assert_eq!(of("RAlt", "Alt"), (Some(0xA5), 0xA4, vec![]));
        assert_eq!(of("Alt", "Alt"), (None, 0x12, vec!["Walk: Alt".to_owned()]));
        assert_eq!(of("G", "G"), (None, b'G', vec!["Walk: G".to_owned()]));
        assert_eq!(of("LCtrl", "Alt"), (Some(0xA2), 0x12, vec![]));
    }

    #[test]
    fn a_file_of_a_few_keys_changes_those_alone() {
        let before = "profile = custom\nmove_up = Z\njump = J\ncover = Q\nflight_gear = 5\n";
        let entries = entries_after("X = F\nHandbrake = none\nYawLeft = 1\n", before);
        let line = |key: &str| entries.get(key).map(String::as_str);
        assert_eq!([line("move_up"), line("cover"), line("flight_gear")], [Some("Z"), Some("Q"), Some("5")]);
        assert_eq!([line("jump"), line("handbrake"), line("flight_yaw_left")], [Some("F"), Some("none"), Some("1")]);
        assert_eq!([line("sprint"), line("pause"), line("sensitivity")], [None; 3]);
        // The aircraft's keys nobody had written down are not lost by the one that is.
        let had = build_bindings(&HashMap::new()).flight;
        let f = after("X = F\nYawLeft = 1\n", "").flight;
        assert_eq!((&f.yaw_left[..], &f.yaw_right, &f.roll_left, &f.fire), (&b"1"[..], &had.yaw_right, &had.roll_left, &had.fire));
        assert!(had.any());
    }

    #[test]
    fn the_title_s_own_names_are_read_too() {
        let text = format!(
            "# Scheme = default\n{WASD}A = Space, Enter\nB = Ctrl, Backspace\nX = F\nY = E\nLS = Shift\nView = M\nRB = Q\n\
             INPUT_RELOAD = R\nINPUT_SWITCH_CAMERA = none, V @ INPUT_AIM\nINPUT_DETONATE = F\nINPUT_DIVE = none, Ctrl\n\
             INPUT_VEH_HANDBRAKE = none, Space\nINPUT_VEH_HEADLIGHT_NEXT = H\nINPUT_SELECT_NEXT_WEAPON = WheelDown\n\
             INPUT_VEH_FLY_THROTTLE_UP = none, W\nINPUT_VEH_FLY_THROTTLE_DOWN = none, S\nINPUT_VEH_FLY_YAW_LEFT = none, A\n\
             INPUT_VEH_FLY_YAW_RIGHT = none, D\nINPUT_VEH_FLY_ATTACK = none, Mouse1\nAxis INPUT_VEH_FLY_PITCH_UD = Num5, Num8\n\
             Axis INPUT_VEH_FLY_ROLL_LR = Num6, Num4\nSensitivity = 1.000\n"
        );
        let b = after(&text, "");
        // The buttons as they are named, and the keys of an action by the button that does it.
        assert_eq!([0x20, 0x11, b'F', 0x10].map(|vk| bits(&b, vk)), [A, B, X, LEFT_STICK]);
        assert_eq!([b'R', b'V', b'M'].map(|vk| bits(&b, vk)), [X, VIEW, VIEW]);
        assert_eq!((b.handbrake_vk, &b.headlights_vks[..]), (0x20, &b"H"[..]));
        let f = &b.flight;
        assert_eq!((&f.throttle_up[..], &f.throttle_down[..], &f.yaw_left[..], &f.yaw_right[..]), (&b"W"[..], &b"S"[..], &b"A"[..], &b"D"[..]));
        assert_eq!((&f.pitch_up[..], &f.pitch_down[..]), (&[0x65][..], &[0x68][..]));
        assert_eq!((&f.roll_right[..], &f.roll_left[..], &f.fire[..]), (&[0x66][..], &[0x64][..], &[0x01][..]));
        assert_eq!(&f.gear[..], b"G", "not said: this side's own");
        // F already hits; two lines that have no control here.
        let plan = plan_of(&text);
        assert_eq!((plan.left, plan.unread), (["INPUT_DETONATE: F", "INPUT_ (x2)", "Sensitivity"].map(str::to_owned).to_vec(), 0));
        // One of them alone is one key changed.
        let few = entries_after("INPUT_VEH_FLY_YAW_LEFT = Z\nY = F\n", "flight_gear = 5\nflight_yaw_right = 6\n");
        assert_eq!(["flight_yaw_left", "flight_yaw_right", "flight_gear"].map(|key| few[key].as_str()), ["Z", "6", "5"]);
        // Meant for the game's other scheme: what runs there runs here.
        let classic = format!("# Scheme = classic\n{WASD}A = Shift, Enter\nB = F, Backspace\nX = Space\nLS = Ctrl\nINPUT_RELOAD = R\n");
        let b = after(&classic, "");
        assert_eq!([0x10, 0x20, 0x11, b'F', b'R'].map(|vk| bits(&b, vk)), [LEFT_STICK, A, B, X, X]);
    }

    #[test]
    fn the_mouse_s_speed_is_the_same_angle_for_a_count() {
        let speed = |lines: &str, radians| read(&format!("Y = F\n{lines}"), radians, OURS).unwrap().sensitivity;
        assert_eq!(speed("AimSensitivity = 0.0015", Some(0.0015)), Some(1.0));
        assert_eq!(speed("MouseSensitivity = 0.003\nNativeAim = 1", Some(0.0015)), Some(2.0));
        assert_eq!(speed("AimSensitivity = 0.003", Some(0.001)), Some(3.0));
        assert_eq!(speed("AimSensitivity = 0.003\nNativeAim = 0", Some(0.0015)), None);
        assert_eq!([speed("Sensitivity = 0.2", Some(0.0015)), speed("AimSensitivity = fast", Some(0.0015))], [None; 2]);
    }

    #[test]
    fn a_plane_with_keys_of_its_own_for_roll_and_fire() {
        let text = format!("{THEIRS}AircraftBumperYaw = 1\nAircraftRollLeft = Num4\nAircraftRollRight = Num6\nAircraftFire = Space\n");
        let f = after(&text, "").flight;
        assert_eq!((&f.roll_left[..], &f.roll_right[..], &f.fire[..]), (&[0x64][..], &[0x66][..], &[0x20][..]));
        // Not turned on, these lines do nothing there either.
        let f = after(&text.replace("AircraftBumperYaw = 1", "AircraftBumperYaw = 0"), "").flight;
        assert_eq!((&f.roll_left[..], &f.fire[..]), (&b"A"[..], &[0x06][..]));
        // One way of the pitch without a key: the moves are the nose, the triggers the gas.
        let f = after(&THEIRS.replace("AircraftPitchBack = Ctrl", "AircraftPitchBack = none"), "").flight;
        assert_eq!((&f.pitch_down[..], &f.pitch_up[..], &f.throttle_up[..]), (&b"W"[..], &b"S"[..], &[0x01][..]));
    }

    #[test]
    fn a_key_of_this_program_s_own_is_left_to_it() {
        let plan = plan_of("View = F1, V\n");
        assert_eq!((plan.binds, plan.left), (vec![("view", "V".to_owned())], vec!["View: F1".to_owned()]));
    }

    #[test]
    fn no_file_of_keys_is_none() {
        for text in ["", "[video]\nwidth = 1920\nMenu = \nA = none\n", &"\u{0}".repeat(5000)] {
            assert_eq!(read(text, None, OURS), None);
        }
    }

    /// Files on disk: the one beside controls.ini first, else the newest of the whole ones; one too large is none. The
    /// copy of what there was is kept, and the one before it.
    #[test]
    fn the_file_is_found_and_the_player_s_own_kept() {
        let dir = std::env::temp_dir().join(format!("leonida-other-keys-{}", std::process::id()));
        let folder = |name: &str, text: &str| {
            let folder = dir.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(FILE), text).unwrap();
            folder
        };
        let (near, old) = (folder("near", "Y = F\n"), folder("old", &format!("{WASD}Y = G\n")));
        std::thread::sleep(std::time::Duration::from_millis(30));
        let new = folder("new", &format!("{WASD}Y = H\n"));
        std::thread::sleep(std::time::Duration::from_millis(30));
        let few = folder("few", "Menu = Esc\n");
        let large = folder("large", &format!("Y = K\n{}", "#".repeat(MOST_BYTES as usize)));
        let other = folder("other", "volume = 3\n");
        let key_of = |near: &[&PathBuf], far: &[&PathBuf]| {
            let list = |of: &[&PathBuf]| of.iter().map(|p| (*p).clone()).collect::<Vec<_>>();
            let (_, plan) = find_in(&list(near), &list(far), None, OURS)?;
            plan.binds.iter().find(|(key, _)| *key == "enter_vehicle").map(|(_, keys)| keys.clone())
        };
        assert_eq!(key_of(&[&dir, &near], &[&old, &new]).as_deref(), Some("F"));
        assert_eq!(key_of(&[&dir], &[&new, &other, &old, &few]).as_deref(), Some("H"));
        assert_eq!(key_of(&[&large, &other], &[&few]), None);

        let ini = dir.join("controls.ini");
        let text = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
        keep_a_copy(&ini).unwrap();
        assert_eq!(text(COPY), None, "nothing to keep");
        for (now, copies) in [("one", [Some("one"), None]), ("one", [Some("one"), None]), ("two", [Some("two"), Some("one")])] {
            std::fs::write(&ini, now).unwrap();
            keep_a_copy(&ini).unwrap();
            assert_eq!([text(COPY), text(OLDER_COPY)], copies.map(|c| c.map(str::to_owned)));
        }
        // A copy that cannot be made: said, so that nothing is changed.
        std::fs::remove_file(dir.join(COPY)).unwrap();
        std::fs::create_dir(dir.join(COPY)).unwrap();
        assert!(keep_a_copy(&ini).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// After an import, "Reset every key" and a ready-made layout leave nothing of it.
    #[test]
    fn a_layout_chosen_after_it_replaces_all_of_it() {
        let plan = plan_of(&THEIRS.replace("View = V", "View = F10"));
        for profile in [Profile::Classic, Profile::Modern] {
            let (mut raw, mut entries) = (String::new(), HashMap::new());
            put_in(&plan, &mut raw, &mut entries, &US_LETTERS);
            assert!(!matches_preset(&entries, profile));
            apply_profile_to(&mut raw, &mut entries, profile);
            assert!(matches_preset(&entries, profile) && matches_preset(&parse_ini_text(&raw), profile), "{profile:?}");
        }
    }
}
