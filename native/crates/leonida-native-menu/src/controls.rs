//! The player's keys: `controls.ini`, the usual engine's file with its two layouts, and what it comes to for this engine.
//!
//! The file names what it changes; the layout it is of has the rest. This engine has another idea of what a row without a line is, so it is told every one
//! ([`Controls::whole`]) and nothing is left for it to fill in.
use std::collections::HashMap;
use std::path::PathBuf;

use crate::files;
use crate::usual::{
    self, CLASSIC_PRESET, CONTROLS, ControlMeta, as_printed, clean_binding, function_keys, function_place, layout_char, normalize_rebind_vk, parse_ini_text, parse_vk, refused_keys, remove_ini_keys,
    upsert_ini_key, vk_name,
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

/// Keys of the layouts that have no row in the menu, and the ones they have without a line (Modern's).
const ROWLESS: [(&str, &str); 5] = [("confirm", "ENTER"), ("cancel", "BACKSPACE"), ("pause", "P"), ("map", "M"), ("melee", "none")];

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
    unread: Option<String>,
}

fn meta(control: &str) -> Option<&'static ControlMeta> {
    CONTROLS.iter().find(|m| m.key == control)
}

fn vks(text: &str) -> Vec<u8> {
    text.split(',').filter_map(|name| parse_vk(name.trim())).collect()
}

fn classic(control: &str) -> Option<&'static str> {
    CLASSIC_PRESET.iter().find(|(key, _)| *key == control).map(|(_, keys)| *keys)
}

/// The names of every line that binds a key of a layout.
fn binding_lines() -> Vec<&'static str> {
    let of = |m: &'static ControlMeta| std::iter::once(m.key).chain(m.aliases.iter().copied());
    CONTROLS.iter().filter(|m| function_place(m.key).is_none()).flat_map(of).chain(ROWLESS.iter().map(|(key, _)| *key)).collect()
}

impl Controls {
    pub(crate) fn open(path: PathBuf) -> Controls {
        let (text, unread) = match files::read(&path) {
            Ok(text) => (text.unwrap_or_default(), None),
            Err(e) => (String::new(), Some(e.to_string())),
        };
        let mut new = Controls { path, entries: parse_ini_text(&text), text, unread };
        // (A file that is Classic, by its name or as it names no key, says every key of it from now on, as the usual engine writes it.)
        let named = new.entries.contains_key("profile");
        if new.named() == Some(Layout::Classic) || !named && !binding_lines().iter().any(|line| new.entries.contains_key(*line)) {
            let filled: Vec<_> = CLASSIC_PRESET.iter().filter(|(key, _)| new.line(key).is_none()).collect();
            for (key, keys) in filled {
                new.entries.insert((*key).to_owned(), (*keys).to_owned());
            }
        }
        new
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

    /// The keys of a control: `Space, B`, `none`.
    pub(crate) fn keys_of(&self, control: &str) -> String {
        if let Some(place) = function_place(control) {
            let vk = function_keys(&self.entries)[place];
            return if vk == 0 { "none".into() } else { vk_name(vk) };
        }
        let usual = meta(control).map(|m| m.default_text).or_else(|| ROWLESS.iter().find(|(key, _)| *key == control).map(|(_, keys)| *keys)).unwrap_or("none");
        // (A line of which no name is known is as good as none.)
        self.line(control).and_then(clean).or_else(|| clean(usual)).unwrap_or_else(|| "none".into())
    }

    /// The same for the player to read, with the signs of their own keyboard.
    pub(crate) fn shown(&self, control: &str) -> Option<String> {
        Some(self.keys_of(control)).filter(|keys| keys != "none").map(|keys| as_printed(&keys, layout_char))
    }

    /// The layout the keys are of.
    pub(crate) fn layout(&self) -> Layout {
        let same = |of: &dyn Fn(&str) -> &'static str| {
            let controls = CONTROLS.iter().filter(|m| function_place(m.key).is_none() && !m.key.starts_with("online_")).map(|m| m.key);
            controls.chain(ROWLESS.iter().map(|(key, _)| *key)).all(|key| vks(&self.keys_of(key)) == vks(of(key)))
        };
        let modern = |key: &str| meta(key).map(|m| m.default_text).or_else(|| ROWLESS.iter().find(|r| r.0 == key).map(|r| r.1)).unwrap_or("none");
        match self.named() {
            Some(Layout::Custom) => Layout::Custom,
            _ if same(&|key| classic(key).unwrap_or("none")) => Layout::Classic,
            _ if same(&modern) => Layout::Modern,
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
        let flag = |on: bool| u8::from(on);
        text += &format!("sensitivity = {}\ninvert_y = {}\n", self.sensitivity(), flag(self.on("invert_y", false)));
        text += &format!("wheel_invert = {}\nkeyboard_driving = {}\n", flag(self.on("wheel_invert", false)), flag(self.keyboard_driving()));
        for line in ["gas_rise_ms", "gas_fall_ms"] {
            text += &self.entries.get(line).map_or_else(String::new, |ms| format!("{line} = {ms}\n"));
        }
        text + &format!("vehicle_auto_center = {}\n", self.auto_center())
    }

    /// Lines of the file changed, and the file written.
    fn change(&mut self, lines: &[(&str, &[&str], &str)]) -> Result<(), String> {
        for (key, aliases, value) in lines {
            for alias in *aliases {
                self.entries.remove(*alias);
            }
            self.entries.insert((*key).to_owned(), (*value).to_owned());
            self.text = upsert_ini_key(&self.text, key, aliases, value);
        }
        self.write()
    }

    fn write(&self) -> Result<(), String> {
        match &self.unread {
            Some(why) => Err(why.clone()),
            None => files::write(&self.path, &self.text).map_err(|e| e.to_string()),
        }
    }

    pub(crate) fn set(&mut self, line: &str, value: &str) -> Result<(), String> {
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
        let was = self.layout();
        self.said_whole(was);
        self.change(&[(meta.key, meta.aliases, keys)])?;
        // (Another key makes a layout the player's own, but for the program's own keys.)
        if function_place(control).is_none() && self.layout() != was { self.set("profile", "custom") } else { Ok(()) }
    }

    /// Before one key of a layout changes the file says the others: without them it would be of another one.
    fn said_whole(&mut self, layout: Layout) {
        if layout == Layout::Classic {
            for (key, keys) in CLASSIC_PRESET {
                if !self.text.lines().any(|l| l.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))) && self.entries.get(*key).is_some_and(|now| now == keys) {
                    self.text = upsert_ini_key(&self.text, key, &[], keys);
                }
            }
        }
    }

    /// The key the Classic layout gives it.
    pub(crate) fn usual_of(control: &str) -> &'static str {
        classic(control).or_else(|| meta(control).map(|m| m.default_text)).unwrap_or("none")
    }

    pub(crate) fn back_to_usual(&mut self, control: &str) -> Result<(), String> {
        self.put(control, Self::usual_of(control))
    }

    /// Every key as the layout has it; the rest of the file stays.
    pub(crate) fn take(&mut self, layout: Layout) -> Result<(), String> {
        if layout != Layout::Custom {
            let lines = binding_lines();
            self.text = remove_ini_keys(&self.text, &lines);
            self.entries.retain(|key, _| !lines.contains(&key.as_str()));
            if layout == Layout::Classic {
                for (key, keys) in CLASSIC_PRESET {
                    self.entries.insert((*key).to_owned(), (*keys).to_owned());
                    self.text = upsert_ini_key(&self.text, key, &[], keys);
                }
            }
        }
        let name = LAYOUTS.iter().find(|l| l.0 == layout).map_or("custom", |l| l.1);
        self.set("profile", name)
    }

    /// Everything as in a new file.
    pub(crate) fn reset(&mut self) -> Result<(), String> {
        self.text = usual::default_controls_ini_text(true);
        self.entries = parse_ini_text(&self.text);
        self.take(Layout::Classic)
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

    #[test]
    fn the_programs_own_keys_are_function_keys_nobody_else_has() {
        let at = Folder::new("function");
        let c = of(&at, None);
        assert_eq!(c.refused("panel_key", b'W'), Some("look.key.function_only"));
        assert_eq!((c.refused("panel_key", 0x70), c.refused("panel_key", 0x74)), (Some("look.key.taken"), Some("look.key.taken")));
        assert_eq!((c.refused("panel_key", 0x78), c.refused("horn", b'W')), (None, None));
    }
}
