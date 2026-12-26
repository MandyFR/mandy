//! All settings in one file, to give away or keep, and taken from one: the usual engine's format (its source, read as it stands: `build.rs`), so a file of
//! either engine is the other's too. What this engine has nothing for is kept in the player's files all the same: they are the usual engine's as well.
use std::path::Path;

use leonida_core::i18n::{format, text as t};
use leonida_game::settings::SETTINGS;

use crate::controls::LAYOUTS;
use crate::menu::Menu;
use crate::rows::{Item, Own};
use crate::usual::{CONTROLS, GAS_RAMP_MAX_MS, MAX_SENS, MIN_SENS, OPACITIES, SEES, SIZES, STARTS, Store, clean_binding, decode_controls, function_place};

mod taken {
    #![allow(clippy::all, dead_code, reason = "another crate's source")]
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    include!(concat!(env!("OUT_DIR"), "/share.rs"));
}

pub(crate) use taken::{FILE_NAME, picking};
use taken::{CONTROLS_SECTION, Entry, HEADER, Line, MAX_BYTES, MENU_SECTION, SETTINGS_SECTION, absolute_clean, entry, excluded, flag, last_line_wins, looks_like_path, not_kept, parse, render};

/// What came of a file: how many values were taken, left out, and not known.
#[derive(Default, Debug, PartialEq)]
struct Came {
    taken: usize,
    left: usize,
    unknown: usize,
}

/// What a line of a file is to change.
enum Change {
    /// An option, by its place, and its choice.
    Option(usize, Option<usize>),
    /// A row, and its value as its setter counts it.
    Row(Item, usize),
    /// A line of the keys' file.
    Line(&'static str, String),
    Layout(usize),
    Keys(&'static str, String),
}

impl Menu {
    /// Everything the menu has now.
    fn entries(&self) -> Vec<Entry> {
        let mut out: Vec<Entry> = SETTINGS.iter().zip(&self.picks).map(|(def, pick)| entry(SETTINGS_SECTION, def.key, pick.map_or("default", |i| def.choices[i].text))).collect();
        // (How the menu looks and the console only where they were chosen, but for how much one sees through it.)
        out.push(entry(MENU_SECTION, "see", self.sees().to_string()));
        for key in ["menu_size", "menu_opacity", "console"] {
            out.extend(self.style.get(key).map(|value| entry(MENU_SECTION, key, value)));
        }
        let starts = STARTS.iter().enumerate().filter(|(_, start)| start.store == Store::Menu && !not_kept(start.key));
        out.extend(starts.map(|(i, start)| entry(MENU_SECTION, start.key, start.values[self.start_value(i).0].0)));
        let c = &self.controls;
        let flag = |on: bool| if on { "1" } else { "0" };
        let layout = c.layout();
        let mut line = |key: &str, value: String| out.push(entry(CONTROLS_SECTION, key, value));
        line("profile", LAYOUTS.iter().find(|l| l.0 == layout).map_or("custom", |l| l.1).into());
        line("enabled", flag(c.on("enabled", true)).into());
        line("sensitivity", format!("{:.2}", c.sensitivity()));
        line("invert_y", flag(c.on("invert_y", false)).into());
        line("wheel_invert", flag(c.on("wheel_invert", false)).into());
        line("vehicle_auto_center", c.auto_center().into());
        line("keyboard_driving", flag(c.keyboard_driving()).into());
        line("gas_rise_ms", format!("{:.0}", c.number("gas_rise_ms").unwrap_or(0.0)));
        // (A layout is its name; only one of the player's own has every key. The program's keys are of none.)
        for m in CONTROLS.iter().filter(|m| layout == crate::controls::Layout::Custom || function_place(m.key).is_some()) {
            line(m.key, c.keys_of(m.key));
        }
        out.retain(|e| !excluded(&e.key));
        out
    }

    /// Writes them beside `settings.ini` and shows the file.
    pub(crate) fn export(&mut self) {
        let entries = self.entries();
        let path = self.folder().join(FILE_NAME);
        self.place.note = Some(match crate::files::write(&path, &render(&entries)) {
            Ok(()) => {
                let full = absolute_clean(&path);
                if !cfg!(test) {
                    taken::show_in_explorer(&full);
                }
                format("share.exported", &[&entries.len(), &taken::shorten_tail(&full.to_string_lossy(), 48)])
            }
            Err(e) => format("share.export_failed", &[&e]),
        });
    }

    /// Asks which file, in a window of Windows' own on a thread of its own.
    pub(crate) fn ask_for_file(&mut self) {
        let asked = taken::start_picker(Some(absolute_clean(self.folder())));
        self.place.note = Some(t(if asked { "share.choose" } else { "share.dialog_busy" }).to_owned());
    }

    /// The file was chosen meanwhile, or none: whether there is something new to show. (Whoever has the menu asks now and then.)
    pub fn turn(&mut self) -> bool {
        let Some(picked) = taken::take_picked() else { return false };
        self.place.note = Some(match picked {
            Ok(None) => t("share.cancelled").to_owned(),
            Err(e) => format("share.dialog_failed", &[&e]),
            Ok(Some(path)) => self.import(&path),
        });
        true
    }

    /// Takes the settings of a file. What came of it, for the player.
    pub(crate) fn import(&mut self, path: &Path) -> String {
        let read = || {
            let long = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
            if long > MAX_BYTES {
                return Err("the file is too large to be a settings file".to_owned());
            }
            parse(&decode_controls(&std::fs::read(path).map_err(|e| e.to_string())?))
        };
        let lines = match read() {
            Ok(lines) => lines,
            Err(why) => return format("share.import_failed", &[&why]),
        };
        let (came, done) = self.takes(&lines);
        tracing::info!("menu: {}: {came:?}", path.display());
        if let Err(why) = done {
            return format("look.native.not_kept", &[&"controls.ini", &why]);
        }
        let mut note = format("share.imported", &[&came.taken, &came.left, &came.unknown]);
        if self.all_waiting() > 0 {
            note += &format!(" {}", t("share.restart"));
        }
        note
    }

    fn takes(&mut self, lines: &[Line]) -> (Came, Result<(), String>) {
        let mut came = Came::default();
        // (The colours of the player's own stay in the list of looks.)
        self.keep_colours();
        let (mut options, mut keys, mut done) = (Vec::new(), false, Ok(()));
        // (A layout first: it puts away the keys there were.)
        let mut lines = last_line_wins(lines);
        lines.sort_by_key(|l| (l.section != CONTROLS_SECTION || l.key != "profile", l.number));
        for l in lines.into_iter().filter(|l| l.section != HEADER) {
            if excluded(&l.key) || looks_like_path(&l.value) {
                came.left += 1;
                continue;
            }
            let Some(change) = change(l) else {
                came.unknown += 1;
                continue;
            };
            let Some(change) = change.filter(|change| !matches!(change, Change::Option(o, _) if self.fixed(Item::Opt(*o)).is_some()) && !matches!(change, Change::Row(item, _) if self.fixed(*item).is_some())) else {
                came.left += 1;
                continue;
            };
            came.taken += 1;
            let kept = match change {
                Change::Option(o, pick) => {
                    options.push((o, pick));
                    continue;
                }
                Change::Row(item, raw) => {
                    self.take_raw(item, raw);
                    if item == Item::Own(Own::Console) {
                        // (Said by its name also where it is the one there is: it was chosen.)
                        self.keep("console", Some(if raw == 0 { "series-s" } else { "series-x" }));
                    }
                    continue;
                }
                Change::Line(line, value) => self.controls.set(line, &value),
                Change::Layout(layout) => self.controls.take(LAYOUTS[layout].0),
                Change::Keys(control, keys) => self.controls.put(control, &keys),
            };
            keys = true;
            done = done.and(kept);
        }
        self.change(&options);
        if keys {
            done = self.keys_changed(done);
        }
        (came, done)
    }
}

/// What a line changes: none, nobody knows it; `Some(None)`: it has no such value.
fn change(l: &Line) -> Option<Option<Change>> {
    let share = |values: &[u8]| l.value.parse::<u8>().ok().and_then(|v| values.iter().position(|&x| x == v));
    Some(match l.section.as_str() {
        SETTINGS_SECTION => {
            let key = leonida_game::settings::renamed_key(&l.key).unwrap_or(&l.key);
            let o = Menu::option(key)?;
            crate::files::choice(&SETTINGS[o], &l.value).map(|pick| Change::Option(o, pick))
        }
        MENU_SECTION => {
            let own = |own, at: Option<usize>| at.map(|at| Change::Row(Item::Own(own), at));
            match l.key.as_str() {
                "see" => own(Own::See, share(&SEES)),
                "menu_size" => own(Own::MenuSize, share(&SIZES)),
                "menu_opacity" => own(Own::MenuOpacity, share(&OPACITIES)),
                // (The PS5 Pro's picture is an option, and comes with those.)
                "console" => ["series-s", "series-x"].iter().position(|c| l.value.eq_ignore_ascii_case(c)).map(|at| Change::Row(Item::Own(Own::Console), at)),
                key => {
                    let i = STARTS.iter().position(|s| s.key == key && s.store == Store::Menu && !not_kept(key))?;
                    // (Older files say a default of then by its name.)
                    let value = match (key, l.value.to_ascii_lowercase().as_str()) {
                        ("fg_backend", "ngx") | ("mfg_unlocker", "0") => Some(0),
                        (_, value) => STARTS[i].values.iter().position(|v| v.0.eq_ignore_ascii_case(value)),
                    };
                    value.map(|raw| Change::Row(Item::Start(i), raw))
                }
            }
        }
        CONTROLS_SECTION => match l.key.as_str() {
            "profile" => LAYOUTS.iter().position(|layout| l.value.eq_ignore_ascii_case(layout.1)).map(Change::Layout),
            key @ ("enabled" | "invert_y" | "wheel_invert" | "keyboard_driving") => {
                let line = ["enabled", "invert_y", "wheel_invert", "keyboard_driving"].into_iter().find(|line| *line == key)?;
                flag(&l.value).map(|on| Change::Line(line, u8::from(on).to_string()))
            }
            "sensitivity" => l.value.parse::<f32>().ok().filter(|v| (MIN_SENS..=MAX_SENS).contains(v)).map(|v| Change::Line("sensitivity", format!("{v:.2}"))),
            "gas_rise_ms" => l.value.parse::<u16>().ok().filter(|ms| *ms <= GAS_RAMP_MAX_MS).map(|ms| Change::Line("gas_rise_ms", ms.to_string())),
            "vehicle_auto_center" => Some(l.value.to_ascii_lowercase()).filter(|v| matches!(v.as_str(), "auto" | "1" | "on" | "0" | "off")).map(|v| Change::Line("vehicle_auto_center", v)),
            key => {
                let control = CONTROLS.iter().find(|m| m.key == key)?;
                clean_binding(&l.value).map(|keys| Change::Keys(control.key, keys))
            }
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Folder;
    use crate::tests::Heard;

    fn menu(at: &Folder) -> Menu {
        Menu::new(&at.0, at.0.join("controls.ini"), Box::new(Heard::default()))
    }

    fn line(menu: &Menu, key: &str) -> Option<String> {
        menu.entries().into_iter().find(|e| e.key == key).map(|e| e.value)
    }

    #[test]
    fn what_is_given_away_is_taken_as_it_was() {
        let _one = crate::tests::one();
        let (one, other) = (Folder::new("share-from"), Folder::new("share-to"));
        std::fs::write(one.0.join("settings.ini"), "upscaler_mode = quality\nupscaler = xess\ncolor_cine = 0.5\npicture_preset = ps5-pro\npipeline_cache_dir = C:\\mine\n").unwrap();
        std::fs::write(one.0.join("menu_style.ini"), "console = series-x\nmenu_size = 120\npad_drive_cross = 3\nstream_budget = 3000\nds_speaker = 0\n").unwrap();
        std::fs::write(one.0.join("controls.ini"), "profile = custom\nhorn = N\nsensitivity = 2.5\npanel_key = F9\n").unwrap();
        let mut from = menu(&one);
        from.export();
        let text = std::fs::read_to_string(one.0.join(FILE_NAME)).unwrap();
        for not in ["C:", "stream_budget", "pipeline_cache_dir"] {
            assert!(!text.contains(not), "{not}:\n{text}");
        }
        let mut to = menu(&other);
        let said = to.import(&one.0.join(FILE_NAME));
        assert_eq!(to.entries(), from.entries(), "{said}");
        // The player's files have all of it, also what this engine has nothing for: they are the usual engine's too.
        let again = menu(&other);
        assert_eq!(again.entries(), from.entries());
        for (key, value) in [("upscaler", "xess"), ("color_cine", "0.5"), ("picture_preset", "ps5-pro"), ("horn", "N"), ("panel_key", "F9"), ("pad_drive_cross", "3"), ("sensitivity", "2.50")] {
            assert_eq!(line(&again, key).as_deref(), Some(value), "{key}");
        }
        assert_eq!(line(&again, "stream_budget"), None);
    }

    #[test]
    fn a_file_that_is_none_changes_nothing_and_a_line_nobody_knows_is_counted() {
        let _one = crate::tests::one();
        let at = Folder::new("share-bad");
        let mut menu = menu(&at);
        let before = menu.entries();
        let path = at.0.join("given.ini");
        std::fs::write(&path, "[settings]\nupscaler_mode = quality\n").unwrap();
        menu.import(&path);
        assert_eq!(menu.entries(), before, "without its head it is no such file");
        std::fs::write(&path, "[leonida-settings]\nversion = 1\n[settings]\nupscaler_mode = quality\nupscaler_mode = balanced\ntaa = maybe\nnobody = 1\ncard_budget = 4096\n[menu]\nsee = 31\nconsole = C:\\x\n").unwrap();
        let (came, done) = menu.takes(&parse(&std::fs::read_to_string(&path).unwrap()).unwrap());
        assert_eq!((came, done), (Came { taken: 1, left: 4, unknown: 1 }, Ok(())));
        assert_eq!(line(&menu, "upscaler_mode").as_deref(), Some("balanced"), "the last line of a key counts");
        assert!(menu.import(&at.0.join("nowhere.ini")).contains("nowhere") || !at.0.join("nowhere.ini").exists());
    }
}
