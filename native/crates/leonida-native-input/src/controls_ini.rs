//! The keys a player set in an earlier port (`controls.ini`), taken over the first time there is no `bindings.ini` here: each of its lines that says something
//! this side has too, in its words. Its key for a screenshot has no line here and is asked for as it stands, and what has no line in `bindings.ini` at all
//! (vibration, how hard keys press the triggers, a pad's own buttons) is kept in an earlier port's file ([`keep`]).
use std::collections::HashMap;
use std::path::PathBuf;

use leonida_native_core::text::read as text_of;

use super::mnk::{key, rewrite, with_lines};

/// The first of these that is there: the file named, the one beside an earlier port (whose folder has the game's program in one of its own), the one with
/// the settings.
fn file() -> Option<(PathBuf, String)> {
    let named = std::env::var_os("LEONIDA_NATIVE_CONTROLS_INI").filter(|path| !path.is_empty()).map(PathBuf::from);
    let own = std::env::current_exe().ok();
    let beside = own.iter().flat_map(|exe| exe.ancestors().skip(1).take(3)).map(|folder| folder.join("controls.ini"));
    let settings = std::env::var_os("LEONIDA_NATIVE_DATA_DIR").map(|data| PathBuf::from(data).join("7952987A").join("controls.ini"));
    named.into_iter().chain(beside).chain(settings).find_map(|path| text_of(&path).ok().map(|text| (path, text)))
}

pub(crate) fn lines(text: &str) -> HashMap<String, String> {
    let line = |line: &str| {
        let (name, value) = line.split([';', '#']).next()?.split_once('=')?;
        let (name, value) = (name.trim(), value.trim());
        (!name.is_empty() && !name.starts_with('[') && !value.is_empty()).then(|| (name.to_ascii_lowercase(), value.to_owned()))
    };
    text.trim_start_matches('\u{FEFF}').lines().filter_map(line).collect()
}

/// What [`follow`] was told last: more than the file, which leaves out what is usual.
static FOLLOWED: std::sync::Mutex<Option<HashMap<String, String>>> = std::sync::Mutex::new(None);

/// What the player's file says, by the names of its lines in small letters; nothing without the file.
pub(crate) fn all() -> HashMap<String, String> {
    let mut said = file().map_or_else(HashMap::new, |(_, text)| lines(&text));
    said.extend(FOLLOWED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().flatten().map(|(line, value)| (line.clone(), value.clone())));
    said
}

/// The player's file, or where a first one goes.
pub fn path() -> Option<PathBuf> {
    file().map(|(path, _)| path).or_else(|| std::env::var_os("LEONIDA_NATIVE_DATA_DIR").map(|data| PathBuf::from(data).join("7952987A").join("controls.ini")))
}

/// One line of an earlier port's file, by its name in small letters.
pub fn kept(name: &str) -> Option<String> {
    all().remove(name)
}

/// Puts these lines into an earlier port's file, where they are now or at its end; every other line stays as it is.
pub fn keep(these: &[(&str, &str)]) -> Result<PathBuf, String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let first = || std::env::var_os("LEONIDA_NATIVE_DATA_DIR").map(|data| (PathBuf::from(data).join("7952987A").join("controls.ini"), String::new()));
    let (path, text) = file().or_else(first).ok_or("there is no folder for controls.ini")?;
    // (Is there a file that could not be read, it is not written over.)
    if text.is_empty() && std::fs::metadata(&path).is_ok_and(|file| file.len() > 3) {
        return Err(format!("{} could not be read", path.display()));
    }
    let text = with(&text, these);
    super::mnk::save_atomic(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

fn with(text: &str, these: &[(&str, &str)]) -> String {
    these.iter().fold(text.to_owned(), |text, (name, value)| super::mnk::upsert_ini_key(&text, name, &[], value))
}

pub(crate) fn no_key(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "none" | "unbound")
}

/// The keys of `value` that are known here, as they are written there. None: not one of them is.
pub(crate) fn keys(value: &str) -> Option<Vec<&str>> {
    if no_key(value) {
        return Some(Vec::new());
    }
    let known: Vec<_> = value.split(',').map(str::trim).filter(|name| key(name).is_some()).collect();
    (!known.is_empty()).then_some(known)
}

/// `usual` (a whole `bindings.ini`) with what an earlier port's file says instead, and how many of its lines changed.
fn taken_over(mandy: &str, usual: &str) -> (String, usize) {
    let said = lines(mandy);
    let mut new = crate::layouts::rows(&said);
    let number = |name: &str| said.get(name).and_then(|value| value.parse::<f32>().ok()).filter(|n| n.is_finite() && *n >= 0.01);
    if let Some(times) = number("sensitivity").or_else(|| number("mouse_sensitivity")) {
        // (An earlier port counts in times of what is usual here.)
        new.push(("AimSensitivity", format!("{:.5}", 0.0015 * times)));
    }
    let switch = |name: &str| said.get(name).map(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"));
    for (line, name) in [("InvertY", "invert_y"), ("KeyboardDriving", "keyboard_driving")] {
        if let Some(on) = switch(name) {
            new.push((line, u8::from(on).to_string()));
        }
    }
    let centre = said.get("vehicle_auto_center").and_then(|value| match value.to_ascii_lowercase().as_str() {
        "auto" | "delay" | "pc" => Some("auto"),
        "0" | "off" | "false" | "no" => Some("off"),
        "1" | "on" | "true" | "yes" => Some("on"),
        _ => None,
    });
    if let Some(centre) = centre {
        new.push(("VehicleAutoCenter", centre.into()));
    }
    if let Some(scale) = number("walk_scale").filter(|n| (0.05..=1.0).contains(n)) {
        new.push(("WalkScale", scale.to_string()));
    }
    let has = |name: &str| usual.lines().find_map(|line| line.split_once(" = ").filter(|(n, _)| *n == name)).map(|(_, value)| value);
    new.retain(|(name, value)| has(name) != Some(value));
    let changed = new.len();
    (with_lines(usual, new), changed)
}

/// Everything a file like an earlier port's `controls.ini` says (its own, or one a player was given), into the `bindings.ini` in use. Keys it does not name are
/// those of the layout it is for; what the file said before stays beside it.
pub fn take_over(mandy: &str) -> Result<PathBuf, String> {
    rewrite(|now| taken_over(mandy, &with_lines(now, crate::layouts::Layout::Usual.lines())).0)
}

/// The menu's keys: `whole` says every line of a `controls.ini`, and all of it counts from now on. `bindings.ini` is only made of it, so what it said
/// before is not kept beside it.
pub fn follow(whole: &str) -> Result<(), String> {
    let said = lines(whole);
    *FOLLOWED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(said.clone());
    crate::actions::bind(|line| said.get(line).cloned());
    crate::ways::sync(|line| said.get(line).cloned());
    crate::gas::follow(&said);
    if !super::mnk::enabled() {
        return Ok(());
    }
    super::mnk::save_edit(|now| Ok(taken_over(whole, &with_lines(now, crate::layouts::Layout::Usual.lines())).0)).map(|_| ())
}

/// The first `bindings.ini` of a player: `usual`, with the keys they have in an earlier port.
pub(crate) fn first_bindings(usual: &str) -> String {
    let Some((path, mandy)) = file() else { return usual.to_owned() };
    let (text, changed) = taken_over(&mandy, usual);
    tracing::info!(file = %path.display(), changed, "mouse and keyboard: Mandy's keys are taken over into the new bindings.ini");
    text
}

static SCREENSHOT: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);

/// The keys for a screenshot: an earlier port's, F12 without a line. (Read once, and after [`screenshot_keys_changed`].)
pub fn screenshot_keys() -> Vec<u8> {
    let mut keys = SCREENSHOT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    keys.get_or_insert_with(|| screenshot_in(&file().map(|(_, text)| text).unwrap_or_default())).clone()
}

/// The line for them in an earlier port's file is another.
pub fn screenshot_keys_changed() {
    *SCREENSHOT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

fn screenshot_in(mandy: &str) -> Vec<u8> {
    const F12: u8 = 0x7b;
    let said = lines(mandy);
    let known = said.get("screenshot").or_else(|| said.get("screen_shot")).and_then(|value| keys(value));
    known.map_or_else(|| vec![F12], |names| names.into_iter().filter_map(key).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mnk::DEFAULT_BINDINGS_INI as USUAL;

    fn line<'a>(text: &'a str, name: &str) -> &'a str {
        text.lines().find_map(|line| line.split_once(" = ").filter(|(n, _)| *n == name)).unwrap_or_else(|| panic!("no {name}")).1
    }

    #[test]
    fn only_the_lines_that_were_changed_are_others() {
        let old = "# mine\r\njump = Space\r\nlt_strength = 60 # half\r\n";
        assert_eq!(with(old, &[("lt_strength", "55"), ("rt_strength", "80")]), "# mine\r\njump = Space\r\nlt_strength = 55\r\nrt_strength = 80\r\n");
        assert_eq!(lines(&with("", &[("vibrate_game", "0")]))["vibrate_game"], "0");
    }

    #[test]
    fn mandys_keys_stand_in_the_new_file() {
        let mandy = "\u{FEFF}; mine\n[keys]\nsprint = LShift ; run\nmelee = Mouse4\nenter_vehicle=G\nPAUSE = P\nshoot_key = X\ncover = none\nhorn = nonsense\n\
            sensitivity = 2\ninvert_y = 1\nkeyboard_driving = 0\nvehicle_auto_center = 0\nwalk = LAlt\nwalk_scale = 0.3\n";
        let (text, _) = taken_over(mandy, USUAL);
        assert_eq!(["A", "X", "Y", "Menu", "RT", "RB", "Walk"].map(|n| line(&text, n)), ["LShift, Enter", "Space, Mouse4", "G", "Esc, P, M", "Mouse1, X", "Mouse5", "LAlt"], "no line has Mouse5, which takes cover by itself");
        assert_eq!(["Horn", "MoveUp", "B"].map(|n| line(&text, n)), ["N", "W", "R, Backspace"], "what it does not say, or not so that it is known");
        assert_eq!(["AimSensitivity", "InvertY", "KeyboardDriving", "VehicleAutoCenter", "AutoPadLayout", "WalkScale"].map(|n| line(&text, n)), ["0.00300", "1", "0", "off", "0", "0.3"]);
        assert_eq!(text.lines().count(), USUAL.lines().count() + 1, "WalkScale has no line in the usual file");
    }

    /// What the usual engine's Classic layout says in full: each key is on the button it presses there, whatever this side has as usual.
    #[test]
    fn a_file_that_says_every_line_is_followed_to_the_letter() {
        let whole = "profile = custom\nmove_up = W\nsprint = Space\nconfirm = Enter\njump = B\nmelee = none\nreload = Ctrl\ncancel = Backspace\ncrouch = Shift\nmenu = Esc\npause = P\n\
            map = none\ninteract = none\ndpad_right = Right\nflight_yaw_left = Q, Num7\nkeyboard_driving = 1\nvehicle_auto_center = 1\nwheel_invert = 0\n";
        let (text, _) = taken_over(whole, USUAL);
        assert_eq!(["A", "X", "B", "LS", "Menu", "DpadRight"].map(|n| line(&text, n)), ["Space, Enter", "B", "Ctrl, Backspace", "Shift", "Esc, P", "Right, 4"]);
        assert_eq!(["AutoPadLayout", "VehicleAutoCenter"].map(|n| line(&text, n)), ["0", "on"]);
        // (The same again changes nothing.)
        assert_eq!(taken_over(whole, &text), (text.clone(), 0));
    }

    /// What `bindings.ini` said of the aircraft goes with the first start, as all its keys do: one set of keys flies and not two. The rest of the file stays.
    #[test]
    fn nothing_that_flies_is_left_in_bindings_ini() {
        let old = "# mine\nMoveUp = Z\nAircraftPitchForward = O\nAircraftPitchBack = N\nYawLeft = J\nLandingGear = P\nInvertY = 1\n";
        let whole = "profile = custom\nmove_up = W\nflight_pitch_down = W, Num8\nflight_pitch_up = S, Num5\nflight_yaw_left = Q, Num7\nflight_gear = G\n";
        let (text, _) = taken_over(whole, &with_lines(old, crate::layouts::Layout::Usual.lines()));
        assert_eq!(["AircraftPitchForward", "AircraftPitchBack", "AircraftYawLeft", "AircraftYawRight", "AircraftGear"].map(|n| line(&text, n)), ["none"; 5]);
        assert_eq!((line(&text, "MoveUp"), line(&text, "InvertY")), ("W", "1"));
        assert!(text.starts_with("# mine\n") && !text.contains("YawLeft = J") && !text.contains("LandingGear"), "{text}");
    }

    #[test]
    fn mandys_own_layout_changes_nothing_but_what_the_player_did() {
        let (text, changed) = taken_over("profile = mandy\nlook_behind = Mouse3\nfocus = none\nsprint = SHIFT\n", USUAL);
        assert_eq!((text.as_str(), changed), (USUAL, 0));
        let (text, changed) = taken_over("profile = mandy\ncover = Mouse5\n", USUAL);
        assert_eq!((line(&text, "RB"), line(&text, "AutoPadLayout"), changed), ("Mouse5", "0", 2));
    }

    /// `[` and `]` set the mouse's speed and F8 the vehicle's camera: the lines asked to be kept say at the next start what the keys left.
    #[test]
    fn what_a_live_key_set_is_so_at_the_next_start() {
        let started = |asked: crate::Asked| {
            let crate::Asked::Keep(line, value) = asked else { panic!("{asked:?}") };
            taken_over(&format!("profile = classic\nsensitivity = 1\nvehicle_auto_center = auto\n{line} = {value}\n"), USUAL).0
        };
        for rad in [0.0015f32, 0.001725, 0.0015 / 1.15, 0.00012, 0.02] {
            let after: f32 = line(&started(crate::mnk::kept_sensitivity(rad)), "AimSensitivity").parse().unwrap();
            assert!((after / rad - 1.0).abs() < 0.05, "{rad} is {after}");
        }
        use crate::vehicle::AutoCenterMode;
        for (mode, said) in [(AutoCenterMode::On, "on"), (AutoCenterMode::Auto, "auto"), (AutoCenterMode::Off, "off")] {
            assert_eq!(line(&started(crate::mnk::kept_auto_center(mode)), "VehicleAutoCenter"), said);
        }
    }

    #[test]
    fn a_file_without_keys_is_the_classic_layout_as_mandy_reads_it() {
        let (text, _) = taken_over("sensitivity = 2\n", USUAL);
        assert_eq!(["Y", "Walk", "QuickThrow", "AimSensitivity"].map(|n| line(&text, n)), ["F, E", "G", "none", "0.00300"]);
    }

    #[test]
    fn the_key_for_a_screenshot_is_mandys() {
        assert_eq!(screenshot_in(""), [0x7b]);
        assert_eq!(screenshot_in("screenshot = F9, Num5"), [0x78, 0x65]);
        assert!(screenshot_in("screenshot = none").is_empty());
    }
}
