//! The player's two files the menu writes beside the keys': `settings.ini`, the options, and `menu_style.ini`, the menu's own and the start options. Both are
//! the usual engine's, with its words: whichever engine plays next reads what was chosen here.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use leonida_game::settings::{SETTINGS, Setting, size};

use crate::file::File;
use crate::usual::decode_controls;

/// What was read of a file: its text (none: there is none), or why nobody knows it.
pub(crate) fn read(path: &Path) -> std::io::Result<Option<String>> {
    let mut tries = 0;
    loop {
        match std::fs::read(path) {
            Ok(bytes) => return Ok(Some(decode_controls(&bytes).trim_start_matches('\u{FEFF}').to_owned())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            // (Somebody may just be writing it.)
            Err(_) if tries < 10 => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(e),
        }
        tries += 1;
    }
}

/// Puts `text` in the file's place: all of it is there afterwards, or what was there before.
pub(crate) fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent().filter(|f| !f.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder)?;
    }
    let new = path.with_extension(format!("ini.{}.new", std::process::id()));
    let done = std::fs::write(&new, text).and_then(|()| {
        let mut tries = 0;
        loop {
            match std::fs::rename(&new, path) {
                Err(_) if tries < 10 => std::thread::sleep(Duration::from_millis(20)),
                done => return done,
            }
            tries += 1;
        }
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

/// `key = value` lines, whatever section they are in.
pub(crate) fn pairs(text: &str) -> BTreeMap<String, String> {
    let of = |line: &str| {
        let (key, value) = line.trim_start_matches('\u{FEFF}').split_once('=')?;
        Some((key.trim().to_owned(), value.trim().to_owned()))
    };
    text.lines().filter_map(of).filter(|(key, value)| !key.is_empty() && !value.is_empty()).collect()
}

/// The choice of an option that `text` names, as `settings.ini` takes it; `Some(None)`: its default; none: it has no such choice.
pub(crate) fn choice(def: &Setting, text: &str) -> Option<Option<usize>> {
    if text.eq_ignore_ascii_case("default") {
        return Some(None);
    }
    let by_number = || text.parse::<f64>().ok().and_then(|n| def.choices.iter().position(|c| (c.value - n).abs() < 1e-4));
    let short = [("4k", (3840, 2160)), ("2160p", (3840, 2160)), ("1440p", (2560, 1440)), ("1080p", (1920, 1080)), ("936p", (1664, 936)), ("720p", (1280, 720))];
    let by_name = || {
        let (_, (w, h)) = short.iter().find(|(name, _)| def.key == "resolution" && text.eq_ignore_ascii_case(name))?;
        def.choices.iter().position(|c| c.value == size(*w, *h))
    };
    def.choices.iter().position(|c| c.text.eq_ignore_ascii_case(text)).or_else(by_number).or_else(by_name).map(Some)
}

/// `settings.ini`.
pub(crate) struct Options {
    path: PathBuf,
    /// Why it was not read: nothing is written to it then.
    unread: Option<String>,
}

impl Options {
    /// The file, and what it says of each option, in their order.
    pub(crate) fn open(path: PathBuf) -> (Options, Vec<Option<usize>>) {
        let (text, unread) = match read(&path) {
            Ok(text) => (text.unwrap_or_default(), None),
            Err(e) => (String::new(), Some(e.to_string())),
        };
        let file = File::parse(&text);
        let of = |def: &Setting| file.entries().filter(|e| e.key == def.key).filter_map(|e| choice(def, e.value)).last().flatten();
        (Options { path, unread }, SETTINGS.iter().map(of).collect())
    }

    /// Writes these options, `none` at their defaults: only their lines change, in the file as it is by now (the launcher writes it too).
    pub(crate) fn keep(&self, these: &[(&'static Setting, Option<usize>)]) -> Result<(), String> {
        if let Some(why) = &self.unread {
            return Err(why.clone());
        }
        let before = read(&self.path).map_err(|e| e.to_string())?;
        let mut file = File::parse(&before.unwrap_or_else(crate::file::default_text));
        for (def, pick) in these {
            file.set(def.key, pick.map_or("default", |i| def.choices[i].text), def.page);
        }
        write(&self.path, &file.text()).map_err(|e| e.to_string())
    }
}

/// `menu_style.ini`.
pub(crate) struct Style {
    path: PathBuf,
    values: BTreeMap<String, String>,
}

impl Style {
    pub(crate) fn open(path: PathBuf) -> Style {
        let values = read(&path).ok().flatten().map(|text| pairs(&text)).unwrap_or_default();
        Style { path, values }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub(crate) fn number(&self, key: &str) -> Option<u8> {
        self.get(key)?.parse().ok()
    }

    /// One value, `none` to take it out. The file is read first: the launcher changes values of it too.
    pub(crate) fn set(&mut self, key: &str, to: Option<&str>) -> Result<(), String> {
        let now = read(&self.path).map_err(|e| e.to_string())?;
        if let Some(now) = now {
            self.values = pairs(&now);
        }
        match to {
            Some(to) => _ = self.values.insert(key.to_owned(), to.to_owned()),
            None => _ = self.values.remove(key),
        }
        let text: String = self.values.iter().map(|(k, v)| format!("{k} = {v}\n")).collect();
        write(&self.path, &text).map_err(|e| e.to_string())
    }
}

/// A folder of a test's own, gone with it.
#[cfg(test)]
pub(crate) struct Folder(pub(crate) PathBuf);

#[cfg(test)]
impl Folder {
    pub(crate) fn new(name: &str) -> Folder {
        let at = std::env::temp_dir().join(format!("leonida-native-menu-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).unwrap();
        Folder(at)
    }
}

#[cfg(test)]
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(key: &str) -> usize {
        SETTINGS.iter().position(|d| d.key == key).unwrap()
    }

    #[test]
    fn one_line_changes_and_what_the_player_wrote_stays() {
        let at = Folder::new("options");
        let path = at.0.join("settings.ini");
        std::fs::write(&path, "\u{FEFF}; mine\n[picture]\nupscaler_mode = quality ; I like it\nnobody_knows = 3\n").unwrap();
        let (options, picks) = Options::open(path.clone());
        let mode = &SETTINGS[place("upscaler_mode")];
        assert_eq!(picks[place("upscaler_mode")].map(|i| mode.choices[i].text), Some("quality"));
        options.keep(&[(mode, Some(0)), (&SETTINGS[place("motion_blur")], Some(0))]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, "; mine\n[picture]\nupscaler_mode = native ; I like it\nnobody_knows = 3\nmotion_blur = off\n");
        options.keep(&[(mode, None)]).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("upscaler_mode = default ; I like it"));
    }

    #[test]
    fn a_first_file_is_the_usual_engines_with_every_option() {
        let at = Folder::new("first");
        let path = at.0.join("deeper").join("settings.ini");
        let (options, picks) = Options::open(path.clone());
        assert!(picks.iter().all(Option::is_none));
        options.keep(&[(&SETTINGS[place("taa")], Some(0))]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(SETTINGS.iter().all(|d| text.contains(&format!("\n{} = ", d.key))) && text.contains("\ntaa = 0\n"));
    }

    #[test]
    fn the_launchers_changes_of_the_menus_file_stay() {
        let at = Folder::new("style");
        let path = at.0.join("menu_style.ini");
        let mut style = Style::open(path.clone());
        assert_eq!(style.get("see"), None);
        style.set("see", Some("40")).unwrap();
        std::fs::write(&path, "see = 40\nconsole = series-s\n").unwrap();
        style.set("menu_size", Some("120")).unwrap();
        assert_eq!((style.get("console"), style.number("menu_size")), (Some("series-s"), Some(120)));
        style.set("see", None).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "console = series-s\nmenu_size = 120\n");
    }

    #[test]
    fn sizes_have_short_names() {
        let def = &SETTINGS[place("resolution")];
        assert_eq!(choice(def, "1440p").flatten().map(|i| def.choices[i].text), Some("2560x1440"));
        assert_eq!((choice(def, "default"), choice(def, "nonsense")), (Some(None), None));
    }
}
