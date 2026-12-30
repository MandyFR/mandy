//! The player's keys: `controls.ini`, the usual engine's file with its two layouts, and what it comes to for this engine.
//!
//! The file names what it changes; the layout it is of has the rest. This engine has another idea of what a row without a line is, so it is told every one
//! ([`Controls::whole`]) and nothing is left for it to fill in.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use leonida_core::pad::{Letters, US_LETTERS, beside};

use crate::files;
use crate::usual::{
    self, CLASSIC_FLIGHT_210, CLASSIC_PRESET, CONTROLS, ControlMeta, PREVIOUS_CLASSIC_FLIGHT, ROWLESS, as_printed, clean_binding, flies, function_keys, function_place, keys_named, layout_char, lines_on_foot, normalize_rebind_vk, not_on_foot,
    parse_ini_text, parse_vk, placed, refused_keys, remove_ini_keys, say_what_flies, upsert_ini_key, vk_name,
};

/// A set of keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    Classic,
    Modern,
    Custom,
}

/// In the order they are chosen from, with the names of the file and the keys of their texts.
pub(crate) const LAYOUTS: [(Layout, &str, &str); 3] =
    [(Layout::Classic, "classic", "look.layout.classic"), (Layout::Modern, "modern", "look.layout.modern"), (Layout::Custom, "custom", "look.layout.custom")];

/// The keys of the program itself: first person, the trainer, this menu, the figures. 0: none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Functions {
    pub first_person: u8,
    pub trainer: u8,
    pub menu: u8,
    pub panel: u8,
}

pub(crate) struct Controls {
    path: PathBuf,
    text: String,
    entries: HashMap<String, String>,
    /// The lines among them that the file does not have: of the Classic layout it is said to be of.
    filled: HashSet<&'static str>,
    unread: Option<String>,
    /// What the file said when it was last read or written here; none where there was none.
    disk: Option<String>,
    /// The keys the player's keyboard has where a US one has its letters.
    letters: Letters,
}

/// The keys that turn the camera, by the lines this engine reads them from; they have no row.
const LOOK: [(&str, u8); 4] = [("look_up", b'I'), ("look_left", b'J'), ("look_down", b'K'), ("look_right", b'L')];

fn meta(control: &str) -> Option<&'static ControlMeta> {
    CONTROLS.iter().find(|m| m.key == control)
}

fn vks(text: &str) -> Vec<u8> {
    text.split(',').filter_map(|name| parse_vk(name.trim())).collect()
}

fn classic(control: &str) -> Option<&'static str> {
    CLASSIC_PRESET.iter().find(|(key, _)| *key == control).map(|(_, keys)| *keys)
}

/// What a control without a line has, but in the Classic layout.
fn unsaid(control: &str) -> &'static str {
    meta(control).map(|m| m.default_text).or_else(|| ROWLESS.iter().find(|(key, _)| *key == control).map(|(_, keys)| *keys)).unwrap_or("none")
}

/// The controls whose keys make a layout.
fn of_a_layout() -> impl Iterator<Item = &'static str> {
    let rows = CONTROLS.iter().filter(|m| function_place(m.key).is_none() && !m.key.starts_with("online_")).map(|m| m.key);
    rows.chain(ROWLESS.iter().map(|(key, _)| *key))
}

/// What the Classic layout had otherwise in the versions before: of the aircraft's keys, and of the others. The usual engine knows them too
/// (`matches_previous_classic`), and a file that still has them is as good as today's.
const FLIGHT_BEFORE: [&[(&str, &str)]; 3] = [&[], PREVIOUS_CLASSIC_FLIGHT, CLASSIC_FLIGHT_210];
const REST_BEFORE: [&[(&str, &str)]; 4] = [
    &[],
    &[("right_stick_drag", "MOUSE5")],
    &[("right_stick_drag", "MOUSE5"), ("cover", "Q"), ("jump", "MOUSE3, B")],
    &[("right_stick_drag", "MOUSE5"), ("cover", "Q"), ("jump", "none"), ("melee", "MOUSE3, B")],
];

/// The names of every line that binds a key of a layout.
fn binding_lines() -> Vec<&'static str> {
    let of = |m: &'static ControlMeta| std::iter::once(m.key).chain(m.aliases.iter().copied());
    CONTROLS.iter().filter(|m| function_place(m.key).is_none()).flat_map(of).chain(ROWLESS.iter().map(|(key, _)| *key)).collect()
}

impl Controls {
    pub(crate) fn open(path: PathBuf) -> Controls {
        match files::read(&path) {
            Ok(text) => Self::saying(path, text, None),
            Err(e) => Self::saying(path, None, Some(e.to_string())),
        }
    }

    /// The keys of a file that says `disk`, or that nobody could read.
    fn saying(path: PathBuf, disk: Option<String>, unread: Option<String>) -> Controls {
        let text = disk.clone().unwrap_or_default();
        let mut new = Controls { path, entries: parse_ini_text(&text), text, filled: HashSet::new(), unread, disk, letters: US_LETTERS };
        // (A file that is Classic, by its name or as it names no key, says every key of it from now on, as the usual engine writes it.)
        let named = new.entries.contains_key("profile");
        let classic = new.classic_of();
        if classic == Some(false) {
            let lines: Vec<_> = binding_lines().into_iter().filter(|line| !line.starts_with("online")).collect();
            new.has_classic(&lines);
            new.entries.insert("profile".to_owned(), "classic".to_owned());
            new.text = upsert_ini_key(&new.text, "profile", &[], "classic");
        } else if classic.is_some() || new.named() == Some(Layout::Classic) || !named && !binding_lines().iter().any(|line| new.entries.contains_key(*line)) {
            let filled: Vec<_> = CLASSIC_PRESET.iter().filter(|(key, _)| new.line(key).is_none()).collect();
            for (key, keys) in filled {
                new.entries.insert((*key).to_owned(), (*keys).to_owned());
                new.filled.insert(*key);
            }
        }
        new
    }

    /// Whether the file has the keys of the Classic layout: those of today (`true`) or of a version before. A line it lacks counts as it is filled in: any
    /// of them where the file says what it is, else those of the aircraft and the puzzles, which came later.
    fn classic_of(&self) -> Option<bool> {
        let named = self.named();
        if !matches!(named, None | Some(Layout::Classic)) {
            return None;
        }
        let later = |key: &str| key.starts_with("flight_") || key.ends_with("_stick_drag");
        let is = |before: &[(&str, &str)]| {
            let had = |key: &str| before.iter().find(|(k, _)| *k == key).map_or_else(|| classic(key).unwrap_or("none").to_owned(), |(_, keys)| (*keys).to_owned());
            of_a_layout().all(|key| match self.line(key).and_then(clean) {
                Some(keys) => vks(&keys) == vks(&had(key)),
                None => named.is_some() || later(key) || vks(unsaid(key)) == vks(&had(key)),
            })
        };
        let mut before = FLIGHT_BEFORE.iter().flat_map(|flight| REST_BEFORE.iter().map(|rest| [*flight, *rest].concat()));
        before.position(|before| is(&before)).map(|at| at == 0)
    }

    /// The Classic layout instead of `lines`.
    fn has_classic(&mut self, lines: &[&str]) {
        self.text = remove_ini_keys(&self.text, lines);
        self.entries.retain(|key, _| !lines.contains(&key.as_str()));
        self.filled.clear();
        for (key, keys) in CLASSIC_PRESET {
            self.entries.insert((*key).to_owned(), (*keys).to_owned());
            self.text = upsert_ini_key(&self.text, key, &[], keys);
        }
    }

    fn named(&self) -> Option<Layout> {
        let name = self.entries.get("profile")?.to_ascii_lowercase();
        if name == "default" { Some(Layout::Modern) } else { LAYOUTS.iter().find(|l| l.1 == name).map(|l| l.0) }
    }

    /// What the file says of a control, by any of its names.
    fn line(&self, control: &str) -> Option<&str> {
        let names = meta(control).map_or(&[][..], |m| m.aliases);
        std::iter::once(control).chain(names.iter().copied()).find_map(|name| self.entries.get(name)).map(String::as_str)
    }

    /// Whether the player's file says the keys of a control.
    fn says(&self, control: &str) -> bool {
        !self.filled.contains(control) && self.line(control).and_then(clean).is_some()
    }

    /// The player's keyboard has these letters; whether that is another one than before. The file stays as it is.
    pub(crate) fn has_keyboard(&mut self, letters: Letters) -> bool {
        std::mem::replace(&mut self.letters, letters) != letters
    }

    /// The letters for the controls on foot that a file of the player's own does not name: at their places, but where one of its lines has that key.
    fn defaults(&self) -> Letters {
        let used: Vec<u8> = of_a_layout().filter(|key| !not_on_foot(key) && !self.says(key)).flat_map(|key| vks(&self.said_of(key))).chain(LOOK.map(|(_, letter)| letter)).collect();
        let named: Vec<_> = lines_on_foot(&[]).into_iter().filter(|line| !self.filled.contains(line)).collect();
        beside(self.letters, |letter| used.contains(&letter), &keys_named(&self.entries, &named))
    }

    /// The keys of a control as they are played: `Space, B`, `none`. Those of a ready-made layout are places on a US keyboard, as are those of a control
    /// that no line names; what the player set is the key they named.
    ///
    /// One of the aircraft's that the file does not say has none that another of its lines there has.
    pub(crate) fn keys_of(&self, control: &str) -> String {
        let keys = self.placed(control);
        if !flies(control) || self.says(control) {
            return keys;
        }
        let said: Vec<u8> = CONTROLS.iter().filter(|m| flies(m.key) && self.says(m.key)).flat_map(|m| vks(&self.placed(m.key))).collect();
        if !vks(&keys).iter().any(|vk| said.contains(vk)) {
            return keys;
        }
        let left: Vec<_> = keys.split(',').map(str::trim).filter(|name| parse_vk(name).is_some_and(|vk| !said.contains(&vk))).collect();
        if left.is_empty() { "none".into() } else { left.join(", ") }
    }

    fn placed(&self, control: &str) -> String {
        let keys = self.said_of(control);
        if function_place(control).is_some() || self.letters == US_LETTERS {
            return keys;
        }
        match self.layout() {
            Layout::Custom if self.says(control) => keys,
            Layout::Custom if !not_on_foot(control) => placed(&keys, &self.defaults()),
            _ => placed(&keys, &self.letters),
        }
    }

    /// The left or right click (`Mouse1`, `Mouse2`) where it shoots or aims by itself: not where the control is on a button of the mouse, nor where another
    /// one on foot has the click.
    fn click_of(&self, control: &str) -> Option<&'static str> {
        let (name, click, other) = match control {
            "shoot_key" => ("Mouse1", 1, "aim_key"),
            "aim_key" => ("Mouse2", 2, "shoot_key"),
            _ => return None,
        };
        let own = |control: &str| vks(&self.keys_of(control));
        let elsewhere = keys_named(&self.entries, &lines_on_foot(&["shoot_key", "aim_key", "confirm", "cancel"]));
        let free = !own(control).iter().any(|vk| matches!(vk, 1 | 2 | 4..=6)) && !own(other).contains(&click) && !elsewhere.contains(&click);
        free.then_some(name)
    }

    /// The keys of a control as the file has them, or the layout: by the names of a US keyboard where they are places.
    fn said_of(&self, control: &str) -> String {
        if let Some(place) = function_place(control) {
            let vk = function_keys(&self.entries)[place];
            return if vk == 0 { "none".into() } else { vk_name(vk) };
        }
        // (A line of which no name is known is as good as none.)
        self.line(control).and_then(clean).or_else(|| clean(unsaid(control))).unwrap_or_else(|| "none".into())
    }

    /// The same for the player to read, with the signs of their own keyboard.
    pub(crate) fn shown(&self, control: &str) -> Option<String> {
        let keys = Some(self.keys_of(control)).filter(|keys| keys != "none");
        let all: Vec<String> = self.click_of(control).map(str::to_owned).into_iter().chain(keys).collect();
        (!all.is_empty()).then(|| as_printed(&all.join(", "), layout_char))
    }

    /// The layout the keys are of.
    pub(crate) fn layout(&self) -> Layout {
        let same = |of: &dyn Fn(&str) -> &'static str| of_a_layout().all(|key| vks(&self.said_of(key)) == vks(of(key)));
        match self.named() {
            Some(Layout::Custom) => Layout::Custom,
            _ if same(&|key| classic(key).unwrap_or("none")) => Layout::Classic,
            _ if same(&unsaid) => Layout::Modern,
            _ => Layout::Custom,
        }
    }

    /// Whether a switch of the file is on; `usual` without a line.
    pub(crate) fn on(&self, line: &str, usual: bool) -> bool {
        self.entries.get(line).map_or(usual, |v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
    }

    pub(crate) fn sensitivity(&self) -> f32 {
        let said = self.entries.get("sensitivity").or_else(|| self.entries.get("mouse_sensitivity"));
        said.and_then(|v| v.parse().ok()).filter(|v: &f32| v.is_finite() && *v >= 0.01).unwrap_or(1.0)
    }

    pub(crate) fn number(&self, line: &str) -> Option<f32> {
        self.entries.get(line)?.parse().ok().filter(|v: &f32| v.is_finite())
    }

    /// `auto`, `1` or `off`.
    pub(crate) fn auto_center(&self) -> &'static str {
        match self.entries.get("vehicle_auto_center").map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("1" | "on" | "true" | "yes") => "1",
            Some("0" | "off" | "false" | "no") => "off",
            _ => "auto",
        }
    }

    /// On, but with the Modern keys.
    pub(crate) fn keyboard_driving_by_default(&self) -> bool {
        self.layout() != Layout::Modern
    }

    pub(crate) fn keyboard_driving(&self) -> bool {
        self.on("keyboard_driving", self.keyboard_driving_by_default())
    }

    pub(crate) fn functions(&self) -> Functions {
        let [first_person, trainer, menu, panel] = function_keys(&self.entries);
        Functions { first_person, trainer, menu, panel }
    }

    /// Every line this engine reads, none left to its own idea of what is usual.
    pub(crate) fn whole(&self) -> String {
        // (By number where its names are not enough for the key: the number pad's signs.)
        let known = |keys: String| {
            let one = |name: &str| match parse_vk(name.trim()) {
                Some(vk @ 0x6A..=0x6F) => format!("0x{vk:02X}"),
                _ => name.trim().to_owned(),
            };
            keys.split(',').map(one).collect::<Vec<_>>().join(", ")
        };
        let mut text = String::from("profile = custom\n");
        let controls = CONTROLS.iter().filter(|m| function_place(m.key).is_none()).map(|m| m.key);
        for key in controls.chain(ROWLESS.iter().map(|(key, _)| *key)) {
            text += &format!("{key} = {}\n", known(self.keys_of(key)));
        }
        let look = if self.layout() == Layout::Custom { self.defaults() } else { self.letters };
        for (key, letter) in LOOK {
            text += &format!("{key} = {}\n", vk_name(look[usize::from(letter - b'A')]));
        }
        let flag = |on: bool| u8::from(on);
        text += &format!("sensitivity = {}\ninvert_y = {}\n", self.sensitivity(), flag(self.on("invert_y", false)));
        text += &format!("wheel_invert = {}\nkeyboard_driving = {}\n", flag(self.on("wheel_invert", false)), flag(self.keyboard_driving()));
        for line in ["gas_rise_ms", "gas_fall_ms"] {
            text += &self.entries.get(line).map_or_else(String::new, |ms| format!("{line} = {ms}\n"));
        }
        text + &format!("vehicle_auto_center = {}\n", self.auto_center())
    }

    /// Before anything is changed: what the file says now, which somebody may have edited since, or a key that writes there by itself. All of it is kept,
    /// and counts from now on. One that cannot be read just now, or is empty and was not, is somebody's who is writing it: nothing is written over it then.
    fn follow_the_file(&mut self) {
        let empty = |text: &String| text.trim().is_empty();
        match files::read(&self.path) {
            Err(e) => self.unread = Some(e.to_string()),
            Ok(Some(now)) if empty(&now) && self.disk.as_ref().is_some_and(|was| !empty(was)) => self.unread = Some("it is empty just now".into()),
            Ok(now) if now == self.disk || now.is_none() => self.unread = None,
            Ok(now) => {
                tracing::info!("menu: controls.ini was changed outside the game: its lines are kept");
                let letters = self.letters;
                *self = Self::saying(std::mem::take(&mut self.path), now, None);
                self.letters = letters;
            }
        }
    }

    /// Lines of the file changed, and the file written.
    fn change(&mut self, lines: &[(&str, &[&str], &str)]) -> Result<(), String> {
        self.note(lines);
        self.write()
    }

    /// Lines of the file changed; it is not written yet.
    fn note(&mut self, lines: &[(&str, &[&str], &str)]) {
        for (key, aliases, value) in lines {
            for alias in *aliases {
                self.entries.remove(*alias);
            }
            self.entries.insert((*key).to_owned(), (*value).to_owned());
            self.filled.remove(*key);
            self.text = upsert_ini_key(&self.text, key, aliases, value);
        }
    }

    fn write(&mut self) -> Result<(), String> {
        if let Some(why) = &self.unread {
            return Err(why.clone());
        }
        files::write(&self.path, &self.text).map_err(|e| e.to_string())?;
        // (Only once it is written: after a write that failed the file is still the one before.)
        self.disk = Some(self.text.clone());
        Ok(())
    }

    pub(crate) fn set(&mut self, line: &str, value: &str) -> Result<(), String> {
        self.follow_the_file();
        self.change(&[(line, &[], value)])
    }

    /// Why a control cannot have the key: the key of a text.
    pub(crate) fn refused(&self, control: &str, vk: u8) -> Option<&'static str> {
        function_place(control)?;
        if !usual::of_function_keys(vk) {
            return Some("look.key.function_only");
        }
        let others = CONTROLS.iter().filter(|m| m.key != control).any(|m| vks(&self.keys_of(m.key)).contains(&vk));
        (refused_keys(vk) || others).then_some("look.key.taken")
    }

    /// The control has this key alone from now on, or none.
    pub(crate) fn bind(&mut self, control: &str, vk: Option<u8>) -> Result<(), String> {
        let name = vk.map_or_else(|| "none".to_owned(), |vk| vk_name(normalize_rebind_vk(vk)));
        self.put(control, &name)
    }

    /// The same with the keys as the file names them.
    pub(crate) fn put(&mut self, control: &str, keys: &str) -> Result<(), String> {
        let meta = meta(control).ok_or("nobody knows it")?;
        self.follow_the_file();
        let (was, drives) = (self.layout(), self.keyboard_driving());
        self.said_whole(was, function_place(control).is_none());
        if flies(control) {
            say_what_flies(&mut self.text, &mut self.entries, &self.letters);
            let said = parse_ini_text(&self.text);
            self.filled.retain(|key| !said.contains_key(*key));
        }
        self.note(&[(meta.key, meta.aliases, keys)]);
        // (Another key makes a layout the player's own, but for the program's own keys.)
        if function_place(control).is_none() && self.layout() != was {
            self.becomes_the_players(drives);
        }
        // (Once, with all of it: where that fails, the next change has the whole.)
        self.write()
    }

    /// The layout is the player's own from now on, and the keys drive as they did: for the usual engine a layout of that kind without the line has them not.
    fn becomes_the_players(&mut self, drives: bool) {
        if !self.entries.contains_key("keyboard_driving") {
            self.note(&[("keyboard_driving", &[], if drives { "1" } else { "0" })]);
        }
        self.note(&[("profile", &[], "custom")]);
    }

    /// Before one key of a layout changes the file says the others: without them it would be of another one. Where the layout ends with it (`here`), they
    /// are said as they are on the player's keyboard: from then on the lines are keys and no places. The two of a session go with them if the file has them.
    ///
    /// In a layout of the player's own that is what no line says and is at another place here: it goes round the keys that lines name, and would move with
    /// them. (Not what is done in a seat, a puzzle or a session: that goes round nothing.)
    fn said_whole(&mut self, layout: Layout, here: bool) {
        let on = if here { self.letters } else { US_LETTERS };
        let lines: Vec<(&str, &str)> = match layout {
            Layout::Classic => CLASSIC_PRESET.to_vec(),
            Layout::Modern => of_a_layout().map(|key| (key, unsaid(key))).collect(),
            Layout::Custom => {
                let moves = |key: &str| !not_on_foot(key) && !self.says(key) && placed(&self.said_of(key), &on) != self.said_of(key);
                let played: Vec<_> = of_a_layout().filter(|key| here && (self.filled.contains(key) || moves(key))).map(|key| (key, self.keys_of(key))).collect();
                return played.iter().for_each(|(key, keys)| self.say(key, keys));
            }
        };
        let moved = |keys: &str| placed(keys, &on) != keys;
        // (One line of the aircraft's in a file, and it is the whole of them for the usual engine.)
        let flies = lines.iter().any(|(key, keys)| key.starts_with("flight") && moved(keys));
        let session = ["online_chat", "online_accept"].into_iter().filter_map(|key| Some((key, self.line(key).and_then(clean)?))).filter(|(_, keys)| moved(keys)).collect::<Vec<_>>();
        for (key, keys) in lines {
            let unsaid = || !parse_ini_text(&self.text).contains_key(key) && self.entries.get(key).is_some_and(|now| now == keys);
            if moved(keys) || flies && key.starts_with("flight") || layout == Layout::Classic && unsaid() {
                self.say(key, &placed(keys, &on));
            }
        }
        for (key, keys) in session {
            self.say(key, &placed(&keys, &on));
        }
    }

    /// The file says these keys of a control; it is not written yet.
    fn say(&mut self, key: &str, keys: &str) {
        let aliases = meta(key).map_or(&[][..], |m| m.aliases);
        for alias in aliases {
            self.entries.remove(*alias);
        }
        self.text = upsert_ini_key(&self.text, key, aliases, keys);
        self.entries.insert(key.to_owned(), keys.to_owned());
        self.filled.remove(key);
    }

    /// The key the Classic layout gives it.
    pub(crate) fn usual_of(control: &str) -> &'static str {
        classic(control).or_else(|| meta(control).map(|m| m.default_text)).unwrap_or("none")
    }

    pub(crate) fn back_to_usual(&mut self, control: &str) -> Result<(), String> {
        self.follow_the_file();
        let keys = placed(Self::usual_of(control), &self.letters);
        // (There already, by its place: the layout stays what it is.)
        if self.letters != US_LETTERS && vks(&self.keys_of(control)) == vks(&keys) {
            return Ok(());
        }
        self.put(control, &keys)
    }

    /// Every key as the layout has it; the rest of the file stays.
    pub(crate) fn take(&mut self, layout: Layout) -> Result<(), String> {
        self.follow_the_file();
        self.has_layout(layout)
    }

    fn has_layout(&mut self, layout: Layout) -> Result<(), String> {
        if layout == Layout::Custom {
            let drives = self.keyboard_driving();
            self.said_whole(self.layout(), true);
            self.becomes_the_players(drives);
            return self.write();
        } else {
            let lines = binding_lines();
            if layout == Layout::Classic {
                self.has_classic(&lines);
            } else {
                self.text = remove_ini_keys(&self.text, &lines);
                self.entries.retain(|key, _| !lines.contains(&key.as_str()));
                self.filled.clear();
            }
        }
        let name = LAYOUTS.iter().find(|l| l.0 == layout).map_or("custom", |l| l.1);
        self.change(&[("profile", &[], name)])
    }

    /// Everything as in a new file.
    pub(crate) fn reset(&mut self) -> Result<(), String> {
        // (Whatever it says goes, but not where somebody is writing it.)
        self.follow_the_file();
        self.text = usual::default_controls_ini_text(true);
        self.entries = parse_ini_text(&self.text);
        self.has_layout(Layout::Classic)
    }
}

fn clean(keys: &str) -> Option<String> {
    let known: Vec<_> = keys.split(',').map(str::trim).filter(|name| parse_vk(name).is_some()).collect();
    clean_binding(if known.is_empty() { keys.to_owned() } else { known.join(",") }.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Folder;

    fn of(at: &Folder, text: Option<&str>) -> Controls {
        let path = at.0.join("controls.ini");
        if let Some(text) = text {
            std::fs::write(&path, text).unwrap();
        }
        Controls::open(path)
    }

    #[test]
    fn without_a_file_the_keys_are_the_classic_ones() {
        let at = Folder::new("classic");
        let c = of(&at, None);
        assert_eq!(c.layout(), Layout::Classic);
        let keys = ["sprint", "crouch", "reload", "enter_vehicle", "flight_throttle_up", "pause", "map", "menu_key"].map(|k| c.keys_of(k));
        assert_eq!(keys, ["Space", "Shift", "Ctrl", "F, E", "Mouse1, NumAdd", "P", "none", "F1"]);
        assert_eq!(c.functions(), Functions { first_person: 0x76, trainer: 0x73, menu: 0x70, panel: 0x72 });
        assert!(c.keyboard_driving());
        let whole = c.whole();
        for line in ["sprint = Space", "crouch = Shift", "flight_throttle_up = Mouse1, 0x6B", "map = none", "sensitivity = 1", "keyboard_driving = 1", "vehicle_auto_center = auto"] {
            assert!(whole.lines().any(|l| l == line), "{line}:\n{whole}");
        }
    }

    #[test]
    fn a_file_of_the_players_is_what_it_says() {
        let at = Folder::new("custom");
        let c = of(&at, Some("; mine\n[keys]\nprofile = custom\nA = LShift, nonsense\nhorn = \nmenu_key = F10\nsensitivity = 1.5\nvehicle_auto_center = 0\n"));
        assert_eq!((c.layout(), c.keys_of("sprint"), c.keys_of("horn"), c.keys_of("crouch")), (Layout::Custom, "LShift".into(), "none".into(), "Ctrl".into()));
        assert_eq!((c.functions().menu, c.sensitivity(), c.auto_center()), (0x79, 1.5, "off"));
        let c = of(&at, Some("profile = modern\n"));
        assert_eq!((c.layout(), c.keys_of("sprint"), c.keyboard_driving()), (Layout::Modern, "Shift".into(), false));
    }

    #[test]
    fn another_key_makes_the_layout_the_players_own_and_a_layout_takes_all() {
        let at = Folder::new("bind");
        let mut c = of(&at, Some("# mine\nsensitivity = 2\n"));
        c.bind("menu_key", Some(0x7A)).unwrap();
        assert_eq!(c.layout(), Layout::Classic, "the program's own keys are of no layout");
        c.bind("horn", Some(b'N')).unwrap();
        c.bind("cover", None).unwrap();
        let again = Controls::open(at.0.join("controls.ini"));
        assert_eq!((again.layout(), again.keys_of("horn"), again.keys_of("cover"), again.keys_of("sprint")), (Layout::Custom, "N".into(), "none".into(), "Space".into()));
        assert_eq!((again.functions().menu, again.sensitivity()), (0x7A, 2.0));
        assert!(again.text.starts_with("# mine\n"));
        c.back_to_usual("horn").unwrap();
        assert_eq!(c.keys_of("horn"), "G");
        for (layout, sprint) in [(Layout::Modern, "Shift"), (Layout::Classic, "Space")] {
            c.take(layout).unwrap();
            let again = Controls::open(at.0.join("controls.ini"));
            assert_eq!((again.layout(), again.keys_of("sprint"), again.functions().menu), (layout, sprint.into(), 0x7A));
        }
        c.reset().unwrap();
        assert_eq!((c.layout(), c.sensitivity(), c.functions().menu), (Layout::Classic, 1.0, 0x70));
    }

    /// What `leonida_core::pad::letters_in_layout` gives on other keyboards.
    const AZERTY: Letters = *b"QBCDEFGHIJKLMNOPARSTUVZXYW";
    const QWERTZ: Letters = *b"ABCDEFGHIJKLMNOPQRSTUVWXZY";
    const DVORAK: Letters = *b"AXJE\xBEUIDCHTNMBRL\xDEPOYGK\xBCQF\xBA";

    fn on(at: &Folder, text: Option<&str>, letters: Letters) -> Controls {
        let mut c = of(at, text);
        c.has_keyboard(letters);
        c
    }

    /// The keys of `controls`, as the menu shows them and as the engine is told them, which are the same.
    fn told<const N: usize>(c: &Controls, controls: [&str; N]) -> [String; N] {
        let whole = parse_ini_text(&c.whole());
        controls.map(|control| {
            let keys = c.keys_of(control);
            assert_eq!(vks(&whole[control]), vks(&keys), "{control}");
            keys
        })
    }

    #[test]
    fn a_ready_made_layout_is_by_the_place_of_its_keys() {
        let at = Folder::new("place");
        const WAYS: [&str; 6] = ["move_up", "move_left", "move_down", "move_right", "cover", "aim_key"];
        // Every line of the Classic layout in the file, as F1 writes it.
        let mut every = CLASSIC_PRESET.iter().fold(String::new(), |text, (key, keys)| text + &format!("{key} = {keys}\n"));
        every += "profile = classic\n";
        for text in [None, Some(every.as_str())] {
            let _ = std::fs::remove_file(at.0.join("controls.ini"));
            let c = on(&at, text, AZERTY);
            assert_eq!((c.layout(), told(&c, WAYS)), (Layout::Classic, ["Z", "Q", "S", "D", "A, Mouse3", "W"].map(String::from)));
            assert_eq!(told(&c, ["view", "flight_yaw_left", "flight_pitch_down"]), ["V, M", "A, Num7", "Z, Num8"]);
        }
        assert_eq!(std::fs::read_to_string(at.0.join("controls.ini")).unwrap(), every, "the file keeps the names of a US keyboard");
        let c = on(&at, Some("profile = modern\n"), QWERTZ);
        assert_eq!((c.layout(), told(&c, WAYS)), (Layout::Modern, ["W", "A", "S", "D", "Q", "Y"].map(String::from)));
        assert_eq!(told(&c, ["online_chat"]), ["Z"]);
        // Signs are keys as good as letters, and the keys that turn the camera have their places too.
        let c = on(&at, Some("profile = modern\n"), DVORAK);
        assert_eq!(told(&c, WAYS), ["Comma", "A", "O", "E", "Quote", "Semicolon"]);
        let whole = parse_ini_text(&c.whole());
        assert_eq!(["look_up", "look_left", "look_down", "look_right"].map(|key| whole[key].as_str()), ["C", "H", "T", "N"]);
    }

    #[test]
    fn the_players_own_lines_are_the_keys_they_name_and_the_rest_goes_round_them() {
        let at = Folder::new("own");
        let c = on(&at, Some("profile = custom\nmove_up = W\nmove_left = A\ncover = Q\naim_key = Z\n"), AZERTY);
        assert_eq!(told(&c, ["move_up", "move_left", "cover", "aim_key"]), ["W", "A", "Q", "Z"]);
        let c = on(&at, Some("move_up = Z\nmove_left = Q\n"), AZERTY);
        assert_eq!(told(&c, ["move_up", "move_left", "cover", "aim_key"]), ["Z", "Q", "A", "W"]);
        // Z is another control's: forward keeps its letter, and what would have had that one its own.
        let c = on(&at, Some("interact = Z\n"), AZERTY);
        assert_eq!(told(&c, ["interact", "move_up", "aim_key", "cover"]), ["Z", "W", "Z", "A"]);
    }

    #[test]
    fn another_key_for_one_control_leaves_the_others_where_they_are() {
        let at = Folder::new("others");
        let all = |c: &Controls| CONTROLS.iter().filter(|m| m.key != "jump").map(|m| (m.key, vks(&c.keys_of(m.key)))).collect::<Vec<_>>();
        for letters in [US_LETTERS, AZERTY, QWERTZ, DVORAK] {
            for text in ["profile = classic\n", "profile = modern\n"] {
                let mut c = on(&at, Some(text), letters);
                let before = all(&c);
                c.bind("jump", Some(b'J')).unwrap();
                // As it is played on, and as the file is read at the next start.
                for c in [&c, &{ let mut c = Controls::open(at.0.join("controls.ini")); c.has_keyboard(letters); c }] {
                    assert_eq!((c.layout(), c.keys_of("jump").as_str()), (Layout::Custom, "J"));
                    assert_eq!(all(c), before, "{letters:?} {text}");
                }
            }
        }
        // The keys drive as they did, which the file says from then on: the usual engine takes a layout of the player's own without the line for no.
        for (text, drives) in [("profile = classic\n", "1"), ("profile = modern\n", "0"), ("profile = classic\nkeyboard_driving = 0\n", "0")] {
            for bound in [true, false] {
                let mut c = on(&at, Some(text), US_LETTERS);
                if bound { c.bind("jump", Some(b'J')) } else { c.take(Layout::Custom) }.unwrap();
                let said = parse_ini_text(&std::fs::read_to_string(at.0.join("controls.ini")).unwrap());
                assert_eq!((said["profile"].as_str(), said["keyboard_driving"].as_str()), ("custom", drives), "{text} {bound}");
            }
        }
        // The key of the menu is of no layout: the lines stay places.
        let mut c = on(&at, Some("profile = classic\n"), AZERTY);
        c.bind("menu_key", Some(0x7A)).unwrap();
        assert_eq!((c.layout(), c.keys_of("move_up").as_str()), (Layout::Classic, "Z"));
        // The layout called one's own keeps the keys there are.
        c.take(Layout::Custom).unwrap();
        assert_eq!((c.layout(), told(&c, ["move_up", "cover"])), (Layout::Custom, ["Z", "A, Mouse3"].map(String::from)));
    }

    #[test]
    fn a_classic_file_of_an_older_version_is_classic() {
        let at = Folder::new("older");
        let drag = [("right_stick_drag", "MOUSE5")];
        let before_drag = [&drag[..], &[("cover", "Q"), ("jump", "MOUSE3, B")]].concat();
        let melee = [&drag[..], &[("cover", "Q"), ("jump", "none"), ("melee", "MOUSE3, B")]].concat();
        for flight in [&[][..], PREVIOUS_CLASSIC_FLIGHT, CLASSIC_FLIGHT_210] {
            for other in [&[][..], &drag, &before_drag, &melee] {
                let mut entries: Vec<(&str, &str)> = CLASSIC_PRESET.to_vec();
                for (key, keys) in flight.iter().chain(other) {
                    entries.retain(|(k, _)| k != key);
                    entries.push((key, keys));
                }
                for (named, chat) in [("profile = classic\n", ""), ("", ""), ("profile = classic\n", "online_chat = P\n")] {
                    let text = entries.iter().fold(format!("sensitivity = 2\n{named}{chat}"), |text, (key, keys)| text + &format!("{key} = {keys}\n"));
                    let c = on(&at, Some(&text), AZERTY);
                    assert_eq!((c.layout(), told(&c, ["move_up", "move_left", "cover", "flight_throttle_up"])), (Layout::Classic, ["Z", "Q", "A, Mouse3", "Mouse1, NumAdd"].map(String::from)), "{text}");
                    assert_eq!((c.keys_of("online_chat").as_str(), c.sensitivity()), (if chat.is_empty() { "Y" } else { "P" }, 2.0));
                    assert_eq!(std::fs::read_to_string(at.0.join("controls.ini")).unwrap(), text, "the file stays until something is changed");
                }
                // One key of the player's own among them, and it is their own file.
                let text = entries.iter().filter(|(key, _)| *key != "horn").fold("profile = classic\nhorn = N\n".to_owned(), |text, (key, keys)| text + &format!("{key} = {keys}\n"));
                let c = on(&at, Some(&text), AZERTY);
                assert_eq!((c.layout(), told(&c, ["move_up", "horn"])), (Layout::Custom, ["W", "N"].map(String::from)));
            }
        }
        // And one change of it leaves all the rest where it is.
        let old = CLASSIC_FLIGHT_210.iter().fold("profile = classic\n".to_owned(), |text, (key, keys)| text + &format!("{key} = {keys}\n"));
        let mut c = on(&at, Some(&old), AZERTY);
        c.bind("jump", Some(b'J')).unwrap();
        let c = on(&at, None, AZERTY);
        assert_eq!(told(&c, ["jump", "move_up", "cover", "flight_throttle_up", "flight_pitch_down"]), ["J", "Z", "A, Mouse3", "Mouse1, NumAdd", "Z, Num8"]);
    }

    #[test]
    fn what_the_file_does_not_say_is_by_its_place() {
        let at = Folder::new("unsaid");
        const SOME: [&str; 9] = ["move_up", "move_left", "move_down", "move_right", "cover", "aim_key", "sprint", "jump", "flight_pitch_down"];
        let played = ["Z", "Q", "S", "D", "A, Mouse3", "W", "Space", "J", "Z, Num8"].map(String::from);
        let text = "profile = classic\njump = J\n";
        let mut c = on(&at, Some(text), AZERTY);
        assert_eq!((c.layout(), told(&c, SOME)), (Layout::Custom, played.clone()));
        // What the player named goes first.
        assert_eq!(told(&on(&at, Some("profile = classic\njump = Z\n"), AZERTY), ["jump", "move_up", "cover"]), ["Z", "W", "A, Mouse3"]);
        // One more key, that of another control even, and nothing else moves; the same with the layout called one's own.
        c = on(&at, Some(text), AZERTY);
        c.bind("interact", Some(b'A')).unwrap();
        for c in [&c, &on(&at, None, AZERTY)] {
            assert_eq!((told(c, SOME), c.keys_of("interact").as_str()), (played.clone(), "A"));
        }
        c = on(&at, Some(text), AZERTY);
        c.take(Layout::Custom).unwrap();
        for c in [&c, &on(&at, None, AZERTY)] {
            assert_eq!((c.layout(), told(c, SOME)), (Layout::Custom, played.clone()));
        }
        // The program's own keys leave the lines alone.
        c = on(&at, Some(text), AZERTY);
        c.bind("menu_key", Some(0x7A)).unwrap();
        assert_eq!(told(&on(&at, None, AZERTY), SOME), played);
    }

    #[test]
    fn a_key_of_a_file_with_few_lines_moves_no_other() {
        let at = Folder::new("few");
        const SOME: [&str; 9] = ["move_up", "move_left", "move_down", "move_right", "cover", "aim_key", "sprint", "jump", "flight_pitch_down"];
        for (letters, given) in [(AZERTY, *b"AQWZ"), (QWERTZ, *b"YZXW"), (DVORAK, *b"AOET")] {
            for vk in given {
                let mut c = on(&at, Some("profile = custom\njump = J\n"), letters);
                let before = told(&c, SOME);
                for key in [vk, b'N'] {
                    c.bind("reload", Some(key)).unwrap();
                    for c in [&c, &on(&at, None, letters)] {
                        assert_eq!((told(c, SOME), c.keys_of("reload")), (before.clone(), vk_name(key)), "{}", vk_name(vk));
                    }
                }
            }
        }
        let mut c = on(&at, Some("profile = custom\njump = J\n"), US_LETTERS);
        c.bind("reload", Some(b'A')).unwrap();
        assert_eq!(std::fs::read_to_string(at.0.join("controls.ini")).unwrap(), "profile = custom\njump = J\nreload = A\n");
    }

    #[test]
    fn the_keys_of_a_session_stay_too_when_another_one_changes() {
        let at = Folder::new("session");
        for (layout, lines) in [("classic", "online_chat = Y\nonline_accept = U\n"), ("modern", "online_chat = Y\n"), ("classic", "")] {
            let mut c = on(&at, Some(&format!("profile = {layout}\n{lines}")), QWERTZ);
            assert_eq!(told(&c, ["online_chat", "online_accept", "aim_key"]), ["Z", "U", "Y"]);
            c.bind("jump", Some(b'J')).unwrap();
            for c in [&c, &on(&at, None, QWERTZ)] {
                assert_eq!(told(c, ["online_chat", "online_accept", "aim_key", "jump"]), ["Z", "U", "Y", "J"], "{layout} {lines}");
            }
        }
    }

    /// One line of the aircraft's in a file and it is the whole of them for the usual engine: after any change the file has none of them, or all ten.
    #[test]
    fn one_aircraft_key_changed_leaves_the_others() {
        let at = Folder::new("flies");
        let all: Vec<&str> = CLASSIC_PRESET.iter().map(|(key, _)| *key).filter(|key| key.starts_with("flight")).collect();
        assert_eq!(all.len(), 10);
        for letters in [US_LETTERS, AZERTY, QWERTZ, DVORAK] {
            for text in ["", "profile = modern\n", "profile = custom\njump = J\n", "profile = modern\nflight_mouse = 1\n"] {
                for (control, key) in [("flight_gear", "J"), ("flight_gear", "none"), ("reload", "K")] {
                    let mut c = on(&at, Some(text), letters);
                    let before: Vec<_> = all.iter().map(|key| vks(&c.keys_of(key))).collect();
                    c.put(control, key).unwrap();
                    let written = parse_ini_text(&c.text);
                    let lines = all.iter().filter(|key| written.contains_key(**key)).count();
                    assert!(lines == 10 || lines == 0 && control == "reload", "{lines} lines, {control} = {key}:\n{}", c.text);
                    for c in [&c, &on(&at, None, letters)] {
                        for (of, had) in all.iter().zip(&before) {
                            assert_eq!(vks(&c.keys_of(of)), if *of == control { vks(key) } else { had.clone() }, "{of}, {control} = {key}:\n{}", c.text);
                        }
                    }
                }
            }
        }
    }

    /// The lines that are said then are the player's own: they stay where they are on another keyboard. And one that is empty in the file is said like the rest.
    #[test]
    fn the_aircraft_lines_that_were_said_are_the_players() {
        let at = Folder::new("said");
        let modern: String = of_a_layout().filter(|key| !key.starts_with("flight")).map(|key| format!("{key} = {}\n", unsaid(key))).collect();
        let mut c = on(&at, Some(&format!("{modern}profile = classic\n")), US_LETTERS);
        c.put("flight_gear", "A").unwrap();
        c.has_keyboard(AZERTY);
        for c in [&c, &on(&at, None, AZERTY)] {
            assert_eq!(told(c, ["flight_yaw_left", "flight_gear"]), ["Q, Num7", "A"], "{}", c.text);
        }
        let classic: String = CLASSIC_PRESET.iter().map(|(key, keys)| if *key == "flight_fire" { format!("{key} =\n") } else { format!("{key} = {keys}\n") }).collect();
        let mut c = on(&at, Some(&format!("{classic}profile = classic\n")), US_LETTERS);
        c.put("flight_gear", "J").unwrap();
        assert_eq!(parse_ini_text(&c.text).get("flight_fire").map(|keys| vks(keys)), Some(vks("SPACE, NUM0")), "{}", c.text);
    }

    /// The usual engine's tests read this table too (`gameinput/mouse.rs`, by the same name): these files have the same keys in both. (Not every file: with some
    /// of the aircraft's lines, those of a session, or `profile = classic` over a few lines, the two still differ.) One key given to a control moves none of the
    /// others, now or at the next start.
    #[test]
    fn a_file_has_the_same_keys_in_both_engines() {
        let at = Folder::new("both");
        let mut rows = include_str!("../../../../crates/leonida-hle/src/modules/gameinput/mouse/same_keys.tsv").lines().map(|row| row.split('\t').collect::<Vec<_>>());
        let controls = rows.next().expect("the controls").split_off(2);
        let keys = |c: &Controls| -> Vec<String> {
            let whole = parse_ini_text(&c.whole());
            let of = |control: &&str| match *control {
                "camera" => LOOK.iter().flat_map(|(line, _)| vks(&whole[*line])).collect(),
                control => vks(&whole[control]),
            };
            let names = |vks: Vec<u8>| if vks.is_empty() { "none".to_owned() } else { vks.into_iter().map(vk_name).collect::<Vec<_>>().join("+") };
            controls.iter().map(of).map(names).collect()
        };
        let mut seen = 0;
        for row in rows {
            let (text, name) = (row[0].replace('|', "\n"), row[1]);
            let letters = [("US", US_LETTERS), ("AZERTY", AZERTY), ("QWERTZ", QWERTZ), ("Dvorak", DVORAK)].into_iter().find(|(of, _)| *of == name).expect("a keyboard").1;
            assert_eq!(keys(&on(&at, Some(&text), letters)), row[2..], "{name}:\n{text}");
            for key in ["A", "Q", "W", "Z", "Y"] {
                let mut c = on(&at, Some(&text), letters);
                c.put("reload", key).unwrap();
                for c in [&c, &on(&at, None, letters)] {
                    for ((control, had), has) in controls.iter().zip(&row[2..]).zip(keys(c)).filter(|((control, _), _)| **control != "camera") {
                        assert_eq!(if *control == "reload" { key } else { had }, has, "{control}, reload = {key}, {name}:\n{text}");
                    }
                }
            }
            seen += 1;
        }
        assert_eq!(seen, 160, "the rows of the table");
    }

    /// What flies by the player's file and keyboard, as this menu shows it and hands it over: `told` of the table that the tests of both engines read
    /// (`gameinput/mouse.rs` and the native engine's `mnk.rs`, by the same name).
    #[test]
    fn a_key_flies_the_same_in_both_engines() {
        let at = Folder::new("pilot");
        let rows = include_str!("../../../../crates/leonida-hle/src/modules/gameinput/mouse/pilot_keys.tsv").lines().skip(1);
        let mut seen = 0;
        for row in rows {
            let mut cells = row.split('\t');
            let [text, name, told] = std::array::from_fn(|_| cells.next().expect("a cell"));
            let letters = [("US", US_LETTERS), ("AZERTY", AZERTY), ("QWERTZ", QWERTZ)].into_iter().find(|(of, _)| *of == name).expect("a keyboard").1;
            let c = on(&at, Some(&text.replace('|', "\n")), letters);
            let whole = parse_ini_text(&c.whole());
            for (line, keys) in told.split('|').map(|line| line.split_once(" = ").expect("a line")) {
                assert_eq!(whole.get(line).map(String::as_str), Some(keys), "{line}, {name}: {text}");
                assert!(!flies(line) || vks(&c.keys_of(line)) == vks(keys), "{line} is shown as {}, {name}: {text}", c.keys_of(line));
            }
            seen += 1;
        }
        assert_eq!(seen, 23, "the rows of the table");
    }

    /// What F1 writes after these changes are files of the table, so that both engines' tests fly by them: the nose on N and O, the way out of 2.2.5 for a
    /// keyboard without a number pad, and the throttle on W and S again, by the four rows that the guide names (`docs/controls-and-input.md`).
    #[test]
    fn the_keys_that_players_are_told_are_files_of_the_table() {
        let at = Folder::new("rows");
        let files: Vec<&str> = include_str!("../../../../crates/leonida-hle/src/modules/gameinput/mouse/pilot_keys.tsv").lines().filter_map(|row| row.split('\t').next()).collect();
        let nose = [("flight_pitch_up", "N"), ("flight_pitch_down", "O")];
        let before = |[gas, down, up]: [&'static str; 3]| [("flight_throttle_up", gas), ("flight_throttle_down", "S"), ("flight_pitch_down", down), ("flight_pitch_up", up)];
        let (us, french) = (before(["W", "I", "K"]), before(["Z", "Num8", "Num5"]));
        for (layout, letters, keys) in [("classic", US_LETTERS, &nose[..]), ("classic", AZERTY, &nose), ("modern", US_LETTERS, &nose), ("classic", US_LETTERS, &us), ("classic", AZERTY, &french)] {
            let mut c = on(&at, Some(&format!("profile = {layout}\n")), letters);
            let rest = ["flight_yaw_left", "flight_yaw_right", "flight_roll_left", "flight_roll_right", "flight_fire", "flight_gear", "move_up", "sprint"];
            let was = told(&c, rest);
            for (row, key) in keys {
                c.bind(row, parse_vk(key)).unwrap();
            }
            assert!(files.contains(&c.text.trim_end().replace('\n', "|").as_str()), "{}", c.text);
            for c in [&c, &on(&at, None, letters)] {
                assert_eq!((told(c, rest), c.layout()), (was.clone(), Layout::Custom), "all else stays");
                assert!(keys.iter().all(|(row, key)| c.keys_of(row) == *key), "{}", c.text);
            }
        }
    }

    /// A file with some of the aircraft's lines (up to 2.2.4 F1 wrote the one that was changed): what it does not say has the usual keys, but for those that
    /// the player's lines have. W for the throttle is not the nose as well.
    #[test]
    fn the_aircraft_lines_a_player_wrote_go_before_the_usual_keys() {
        let at = Folder::new("some");
        const SOME: [&str; 6] = ["flight_throttle_up", "flight_throttle_down", "flight_pitch_down", "flight_pitch_up", "flight_roll_left", "flight_gear"];
        let has = |text: &str, letters| told(&on(&at, Some(text), letters), SOME);
        for profile in ["custom", "classic", "modern"] {
            let text = format!("profile = {profile}\nflight_throttle_up = W\nflight_throttle_down = S, F\n");
            assert_eq!(has(&text, US_LETTERS), ["W", "S, F", "Num8", "Num5", "A, Num4", "G"], "{profile}");
            assert_eq!(has(&text, AZERTY), ["W", "S, F", "Z, Num8", "Num5", "Q, Num4", "G"], "{profile}");
        }
        assert_eq!(has("flight_pitch_down = O\nflight_pitch_up = N\n", US_LETTERS), ["Mouse1, NumAdd", "Mouse2, NumSubtract", "O", "N", "A, Num4", "G"]);
        assert_eq!(has("flight_fire = G\n", US_LETTERS)[5], "none", "nothing is left of it");
        // One line alone. (The native engine's `a_player_with_one_aircraft_line_flies` has these.)
        assert_eq!(has("profile = custom\nflight_pitch_up = N\n", US_LETTERS), ["Mouse1, NumAdd", "Mouse2, NumSubtract", "W, Num8", "N", "A, Num4", "G"]);
        assert_eq!(has("profile = custom\nflight_throttle_up = W\n", US_LETTERS), ["W", "Mouse2, NumSubtract", "Num8", "S, Num5", "A, Num4", "G"]);
        // Lines on foot take nothing from the air.
        assert_eq!(has("move_up = S\nreload = W\n", US_LETTERS)[2..4], ["W, Num8", "S, Num5"]);
    }

    /// Edited with the game open, by the player or by a key of the input's that writes there itself, the file keeps its lines, whatever changes another one.
    #[test]
    fn what_was_edited_outside_stays_when_a_line_is_changed_here() {
        let at = Folder::new("edited");
        let path = at.0.join("controls.ini");
        let said = || std::fs::read_to_string(&path).unwrap();
        type Change = fn(&mut Controls) -> Result<(), String>;
        let changes: [(Change, &str, &str); 7] = [
            (|c| c.set("sensitivity", "1.150"), "sensitivity", "1.150"),
            (|c| c.set("vehicle_auto_center", "off"), "vehicle_auto_center", "off"),
            (|c| c.bind("look_behind", Some(b'N')), "look_behind", "N"),
            (|c| c.back_to_usual("walk"), "walk", "G"),
            (|c| c.take(Layout::Custom), "profile", "custom"),
            (|c| c.take(Layout::Modern), "profile", "modern"),
            (|c| c.set("menu_key", "F9"), "menu_key", "F9"),
        ];
        for (change, line, value) in changes {
            let mut c = of(&at, Some("; mine\nprofile = classic\nsensitivity = 1.00\n"));
            std::fs::write(&path, "; mine, and more\r\nprofile = classic\r\nsensitivity = 1.30 ; faster\r\nlt_strength = 55\r\nwalk = none\r\nmy_own = 1\r\n").unwrap();
            change(&mut c).unwrap();
            let entries = parse_ini_text(&said());
            assert_eq!(entries[line], value, "{line}:\n{}", said());
            assert_eq!((entries["lt_strength"].as_str(), entries["my_own"].as_str()), ("55", "1"), "{line}:\n{}", said());
            assert!(said().starts_with("; mine, and more\r\n") && (line == "sensitivity" || said().contains("sensitivity = 1.30 ; faster")), "{line}:\n{}", said());
            // The engine is told of it with the change.
            assert_eq!((c.sensitivity() - 1.3).abs() < 1e-3, line != "sensitivity", "{line}");
            assert_eq!(parse_ini_text(&c.whole())["sensitivity"], c.sensitivity().to_string());
        }
        // A key edited there is the one that is played, on the player's keyboard, and another one changed here leaves it.
        let mut c = on(&at, Some("profile = classic\n"), AZERTY);
        std::fs::write(&path, "profile = custom\njump = J\nmove_up = Z\n").unwrap();
        c.bind("reload", Some(b'K')).unwrap();
        assert_eq!(["jump", "reload", "move_up", "move_left"].map(|key| c.keys_of(key)), ["J", "K", "Z", "Q"]);
        assert!(said().contains("jump = J") && said().contains("reload = K"));
    }

    /// One that somebody holds so that it may be replaced and not read is not replaced.
    #[test]
    fn a_file_that_may_be_replaced_and_not_read_is_not_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        const MAY_DELETE: u32 = 4;
        let at = Folder::new("replaced");
        let path = at.0.join("controls.ini");
        const EDITED: &str = "profile = classic\nmy_own = 1\n";
        let mut c = of(&at, Some("profile = classic\n"));
        std::fs::write(&path, EDITED).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(MAY_DELETE).open(&path).unwrap();
        assert!(c.set("sensitivity", "1.150").is_err());
        drop(held);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), EDITED);
    }

    /// The first key changed while the file cannot be written: what comes with it is not lost, so the next change that is written says all of it. Without the
    /// two lines the keys would drive from then on, by themselves.
    #[test]
    fn a_change_that_cannot_be_written_now_is_whole_later() {
        use std::os::windows::fs::OpenOptionsExt;
        let at = Folder::new("held");
        let path = at.0.join("controls.ini");
        type Change = fn(&mut Controls) -> Result<(), String>;
        let changes: [(&str, Change, &str, &str); 4] = [
            ("modern", |c| c.bind("jump", Some(b'J')), "jump", "J"),
            ("classic", |c| c.bind("jump", Some(b'J')), "jump", "J"),
            ("modern", |c| c.take(Layout::Custom), "profile", "custom"),
            ("classic", |c| c.take(Layout::Custom), "profile", "custom"),
        ];
        for (layout, change, line, value) in changes {
            let mut c = of(&at, Some(&format!("profile = {layout}\n")));
            let drives = c.keyboard_driving();
            assert_eq!(drives, layout == "classic");
            {
                // (Others may read it, and nobody may write it.)
                let _held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
                assert!(change(&mut c).is_err());
            }
            assert_eq!((c.layout(), c.keyboard_driving()), (Layout::Custom, drives), "{layout}, {line}");
            c.set("sensitivity", "1.150").unwrap();
            let said = parse_ini_text(&std::fs::read_to_string(&path).unwrap());
            assert_eq!([line, "profile", "keyboard_driving"].map(|key| said.get(key).map(String::as_str)), [Some(value), Some("custom"), Some(if drives { "1" } else { "0" })], "{layout}, {line}");
        }
    }

    /// Nobody writes over a file that cannot be read just now, or that is empty where it was not: somebody may be writing it.
    #[test]
    fn a_file_nobody_can_read_now_is_not_written_over() {
        use std::os::windows::fs::OpenOptionsExt;
        let at = Folder::new("unread");
        let path = at.0.join("controls.ini");
        const TEXT: &str = "profile = classic\nsensitivity = 1.00\n";
        let mut c = of(&at, Some(TEXT));
        {
            let _alone = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
            assert!(c.set("invert_y", "1").is_err() && c.set("sensitivity", "1.150").is_err());
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), TEXT);
        // It can be read again and is as it was: the next change is kept, and with it what could not be.
        c.set("sensitivity", "1.300").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "profile = classic\nsensitivity = 1.300\ninvert_y = 1\n");
        for empty in ["", "\r\n", "\u{FEFF}"] {
            let mut c = of(&at, Some(TEXT));
            std::fs::write(&path, empty).unwrap();
            assert!(c.set("sensitivity", "1.150").is_err() && c.bind("jump", Some(b'J')).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), empty);
            std::fs::write(&path, "profile = modern\n").unwrap();
            c.set("sensitivity", "1.150").unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "profile = modern\nsensitivity = 1.150\n");
        }
        // One that was empty from the start, and one that is gone, are written.
        let mut c = of(&at, Some(""));
        c.set("sensitivity", "1.150").unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("sensitivity = 1.150"));
        std::fs::remove_file(&path).unwrap();
        c.set("invert_y", "1").unwrap();
        let said = std::fs::read_to_string(&path).unwrap();
        assert!(said.contains("sensitivity = 1.150") && said.contains("invert_y = 1"), "{said}");
    }

    #[test]
    fn a_key_back_as_usual_is_the_one_at_its_place() {
        let at = Folder::new("usual");
        let mut c = on(&at, Some("move_up = K\nprofile = custom\n"), AZERTY);
        c.back_to_usual("move_up").unwrap();
        assert_eq!((c.keys_of("move_up").as_str(), c.layout()), ("Z", Layout::Custom));
        // One that is there already changes nothing.
        let mut c = on(&at, Some("profile = classic\n"), AZERTY);
        c.back_to_usual("move_up").unwrap();
        assert_eq!((c.keys_of("move_up").as_str(), c.layout()), ("Z", Layout::Classic));
    }

    #[test]
    fn another_keyboard_gives_its_keys_and_leaves_the_file() {
        let at = Folder::new("keyboard");
        let mut c = of(&at, Some("profile = classic\n"));
        assert!(!c.has_keyboard(US_LETTERS), "the one it has");
        assert!(c.has_keyboard(AZERTY));
        assert_eq!(c.keys_of("move_up"), "Z");
        assert!(c.has_keyboard(US_LETTERS));
        assert_eq!(c.keys_of("move_up"), "W");
        assert_eq!(std::fs::read_to_string(at.0.join("controls.ini")).unwrap(), "profile = classic\n");
    }

    #[test]
    fn the_clicks_stand_with_the_keys_that_shoot_and_aim() {
        let at = Folder::new("clicks");
        let shown = |text: &str| ["shoot_key", "aim_key"].map(|key| of(&at, Some(text)).shown(key).unwrap_or_else(|| "none".into()));
        assert_eq!(shown("profile = classic\n"), ["Mouse1, X", "Mouse2, Z"]);
        assert_eq!(shown("shoot_key = none\n"), ["Mouse1", "Mouse2, Z"]);
        assert_eq!(shown("shoot_key = Mouse2\naim_key = Mouse1\n"), ["Mouse2", "Mouse1"]);
        assert_eq!(shown("jump = Mouse1\nshoot_key = none\n"), ["none", "Mouse2, Z"]);
        assert_eq!(shown("horn = Mouse1\nconfirm = Enter, Mouse2\n"), ["Mouse1, X", "Mouse2, Z"]);
    }

    #[test]
    fn the_programs_own_keys_are_function_keys_nobody_else_has() {
        let at = Folder::new("function");
        let c = of(&at, None);
        assert_eq!(c.refused("panel_key", b'W'), Some("look.key.function_only"));
        assert_eq!((c.refused("panel_key", 0x70), c.refused("panel_key", 0x74)), (Some("look.key.taken"), Some("look.key.taken")));
        assert_eq!((c.refused("panel_key", 0x78), c.refused("horn", b'W')), (None, None));
    }
}
