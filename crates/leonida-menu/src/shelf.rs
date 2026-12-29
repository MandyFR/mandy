//! What the player keeps in the trainer from one run to the next: favourite items, what was spawned last, named
//! positions and the settings the Lua mods keep. A small text file beside the title's `settings.ini` (`trainer.txt`), a line each; without one (a
//! test, a preview) it is kept for the run only.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::model::{Id, Item, Kind};

/// The most of each kept; a favourite or a position more is refused, the oldest spawn goes.
const FAVOURITES: usize = 60;
const RECENT: usize = 15;
pub const POSITIONS: usize = 40;
/// The settings one mod keeps, and those of all of them.
const MOD_SETTINGS: usize = 32;
const ALL_SETTINGS: usize = 400;
/// The longest name of a setting and the longest value, in bytes.
const SETTING: usize = 40;
/// The longest name of a position, in characters.
pub const NAME: usize = 24;

/// A setting a mod keeps: `mod` is its folder's name.
#[derive(Clone, Debug, PartialEq)]
struct Setting {
    of: String,
    name: String,
    value: String,
}

/// A position kept by the player.
#[derive(Clone, Debug, PartialEq)]
pub struct Position {
    pub name: String,
    pub at: [f32; 3],
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Shelf {
    favourites: Vec<String>,
    /// The last spawned first.
    recent: Vec<String>,
    /// The last saved last.
    positions: Vec<Position>,
    settings: Vec<Setting>,
}

impl Shelf {
    /// Lines that do not read are left out: the file can be edited by hand.
    fn parse(text: &str) -> Shelf {
        let mut shelf = Shelf::default();
        for line in text.lines() {
            let Some((what, rest)) = line.trim().split_once(' ') else { continue };
            match what {
                "favourite" if shelf.favourites.len() < FAVOURITES && !shelf.favourites.iter().any(|f| f == rest) => {
                    shelf.favourites.push(rest.to_owned());
                }
                "recent" if shelf.recent.len() < RECENT => shelf.recent.push(rest.to_owned()),
                "position" if shelf.positions.len() < POSITIONS => shelf.positions.extend(position(rest)),
                "mod" if shelf.settings.len() < ALL_SETTINGS => shelf.settings.extend(setting(rest)),
                _ => {}
            }
        }
        shelf
    }

    fn text(&self) -> String {
        let mut out = String::from("# Mandy Trainer: favourites, last spawned, positions (x y z name), settings of the mods (name value mod).\n");
        for id in &self.favourites {
            out += &format!("favourite {id}\n");
        }
        for id in &self.recent {
            out += &format!("recent {id}\n");
        }
        for Position { name, at: [x, y, z] } in &self.positions {
            out += &format!("position {x} {y} {z} {name}\n");
        }
        for Setting { of, name, value } in &self.settings {
            out += &format!("mod {name} {value} {of}\n");
        }
        out
    }

    /// Whether `id` is a favourite after this.
    fn flip(&mut self, id: &str) -> Result<bool, String> {
        if let Some(i) = self.favourites.iter().position(|f| f == id) {
            self.favourites.remove(i);
            return Ok(false);
        }
        if self.favourites.len() >= FAVOURITES {
            return Err("Too many favourites: take one off first.".into());
        }
        self.favourites.push(id.to_owned());
        Ok(true)
    }

    fn spawned(&mut self, id: &str) {
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.to_owned());
        self.recent.truncate(RECENT);
    }

    fn set(&mut self, of: &str, name: &str, value: &str) -> Result<(), String> {
        let new = setting(&format!("{name} {value} {of}"))
            .filter(|s| (s.of.as_str(), s.name.as_str(), s.value.as_str()) == (of, name, value))
            .ok_or_else(|| format!("a name and a value of at most {SETTING} characters, without spaces"))?;
        if let Some(there) = self.settings.iter_mut().find(|s| s.of == of && s.name == name) {
            *there = new;
            return Ok(());
        }
        if self.settings.iter().filter(|s| s.of == of).count() >= MOD_SETTINGS || self.settings.len() >= ALL_SETTINGS {
            return Err(format!("at most {MOD_SETTINGS} settings are kept for a mod"));
        }
        self.settings.push(new);
        Ok(())
    }

    /// A position with a name already there takes its place; no name gives the first free number.
    fn keep(&mut self, name: &str, at: [f32; 3]) -> Result<String, String> {
        let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NAME).collect();
        let name = if name.is_empty() {
            (1..).map(|n| format!("Position {n}")).find(|n| !self.positions.iter().any(|p| p.name == *n)).unwrap_or_default()
        } else {
            name
        };
        self.positions.retain(|p| p.name != name);
        if self.positions.len() >= POSITIONS {
            return Err("Too many positions: delete one first.".into());
        }
        self.positions.push(Position { name: name.clone(), at });
        Ok(name)
    }
}

/// `<name> <value> <mod>`; only the last may have spaces.
fn setting(text: &str) -> Option<Setting> {
    let mut parts = text.splitn(3, ' ');
    let mut word = || {
        parts.next().filter(|w| (1..=SETTING).contains(&w.len()) && !w.contains(|c: char| c.is_whitespace() || c.is_control()))
    };
    let (name, value) = (word()?.to_owned(), word()?.to_owned());
    let of = parts.next()?.trim();
    (!of.is_empty() && !of.contains(char::is_control)).then(|| Setting { of: of.to_owned(), name, value })
}

/// `<x> <y> <z> <name>`.
fn position(text: &str) -> Option<Position> {
    let mut parts = text.splitn(4, ' ');
    let mut at = [0.0f32; 3];
    for c in &mut at {
        *c = parts.next()?.parse().ok()?;
    }
    let name: String = parts.next()?.trim().chars().take(NAME).collect();
    (at.iter().all(|c| c.is_finite() && c.abs() < 1.0e6) && !name.is_empty()).then_some(Position { name, at })
}

static SHELF: Mutex<Option<Shelf>> = Mutex::new(None);
static FILE: OnceLock<PathBuf> = OnceLock::new();

/// The runtime says where it is kept, once, before the menu starts; what is there is read. A file there that does
/// not read is said, and never written over: what changes is then kept for this run only.
pub fn open(file: &Path) -> Result<(), String> {
    let shelf = load(file).map_err(|e| format!("{} was not read ({e}).", file.display()))?;
    if FILE.set(file.to_owned()).is_ok() {
        *SHELF.lock().unwrap_or_else(|e| e.into_inner()) = Some(shelf);
    }
    Ok(())
}

/// What `file` holds, nothing without one.
fn load(file: &Path) -> std::io::Result<Shelf> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(Shelf::parse(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Shelf::default()),
        Err(e) => Err(e),
    }
}

fn read<T>(look: impl FnOnce(&Shelf) -> T) -> T {
    look(SHELF.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// Changes the shelf and writes it if it did change. A file that cannot be written is said, the change kept for
/// this run.
fn change<T>(make: impl FnOnce(&mut Shelf) -> Result<T, String>) -> Result<T, String> {
    let mut held = SHELF.lock().unwrap_or_else(|e| e.into_inner());
    let shelf = held.get_or_insert_default();
    let before = shelf.clone();
    let made = make(shelf)?;
    if *shelf != before
        && let Some(file) = FILE.get()
    {
        // Beside it first: a write cut short does not lose what was there.
        let new = file.with_extension("txt.new");
        std::fs::write(&new, shelf.text())
            .and_then(|()| std::fs::rename(&new, file))
            .map_err(|e| format!("Kept for this run only: {} was not written ({e}).", file.display()))?;
    }
    Ok(made)
}

/// The item `id` of Leonida's pages (not the mods', nor the lists made as they open).
fn item(id: &str) -> Option<&'static Item> {
    static ITEMS: OnceLock<HashMap<Id, Item>> = OnceLock::new();
    ITEMS
        .get_or_init(|| {
            crate::tree::pages()
                .into_iter()
                .flat_map(|p| p.items)
                .filter(|i| i.kind != Kind::Section)
                .map(|i| (i.id, i))
                .collect()
        })
        .get(id)
}

/// The value the mod `of` keeps under `name`.
pub fn kept_for_mod(of: &str, name: &str) -> Option<String> {
    read(|s| s.settings.iter().find(|s| s.of == of && s.name == name).map(|s| s.value.clone()))
}

/// Keeps `value` under `name` for the mod `of`, for the next runs too.
pub fn keep_for_mod(of: &str, name: &str, value: &str) -> Result<(), String> {
    change(|s| s.set(of, name, value))
}

pub fn is_favourite(id: &str) -> bool {
    read(|s| s.favourites.iter().any(|f| f == id))
}

/// Makes the item a favourite, or no longer; a line for the menu.
pub fn flip_favourite(id: &str) -> Result<String, String> {
    item(id).ok_or("This line cannot be a favourite.")?;
    let now = change(|s| s.flip(id))?;
    Ok(if now { "Added to the favourites." } else { "Taken off the favourites." }.into())
}

/// Remembers `id` as the last spawned.
pub fn spawned(id: &str) {
    // A file that cannot be written does not matter here: the spawn went well.
    let _ = change(|s| {
        s.spawned(id);
        Ok(())
    });
}

/// The favourites, then what was spawned last under a heading: the items of their page.
pub fn favourites(recent: Item) -> Vec<Item> {
    let (mut all, last): (Vec<Item>, Vec<Item>) = read(|s| {
        let items = |ids: &[String]| ids.iter().filter_map(|id| item(id)).cloned().collect();
        (items(&s.favourites), items(&s.recent))
    });
    if !last.is_empty() {
        all.push(recent);
        all.extend(last);
    }
    all
}

/// Keeps `at` under `name` (the first free number without one); the name it has.
pub fn keep_position(name: &str, at: [f32; 3]) -> Result<String, String> {
    change(|s| s.keep(name, at))
}

pub fn positions() -> Vec<Position> {
    read(|s| s.positions.clone())
}

/// The name typed on the page that saves a position, as it is kept: the keys type capitals.
static TYPED: Mutex<String> = Mutex::new(String::new());

pub fn type_name(typed: &str) {
    let mut letters = typed.trim().chars();
    let name = letters.next().map_or_else(String::new, |first| format!("{first}{}", letters.as_str().to_lowercase()));
    *TYPED.lock().unwrap_or_else(|e| e.into_inner()) = name;
}

pub fn typed_name() -> String {
    TYPED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Takes the `n`th position off; its name.
pub fn forget_position(n: usize) -> Result<String, String> {
    change(|s| if n < s.positions.len() { Ok(s.positions.remove(n).name) } else { Err("No such position.".into()) })
}

/// `text` for good, once each: the items' ids and labels are static, the positions' are the player's. Bounded by
/// the names given in a run.
pub fn lasting(text: &str) -> &'static str {
    static KEPT: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(there) = kept.iter().find(|t| **t == text) {
        return there;
    }
    let new: &'static str = Box::leak(text.to_owned().into_boxed_str());
    kept.push(new);
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_file_reads_as_empty() {
        let file = std::env::temp_dir().join(format!("leonida-shelf-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        assert!(load(&file).is_ok_and(|s| s == Shelf::default()));
        // A file saved in another encoding by hand.
        std::fs::write(&file, b"position 1 2 3 caf\xe9\n").unwrap();
        assert!(load(&file).is_err());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn the_file_reads_as_written_and_bad_lines_are_left_out() {
        let mut s = Shelf::default();
        s.flip("player.god").unwrap();
        s.spawned("spawn.v.a");
        s.spawned("ped.m.b");
        s.spawned("spawn.v.a");
        assert_eq!(s.recent, ["spawn.v.a", "ped.m.b"]);
        assert_eq!(s.keep("  On  the roof ", [1.5, -2.25, 30.0]).unwrap(), "On the roof");
        assert_eq!(s.keep("", [0.0, 1.0, 2.0]).unwrap(), "Position 1");
        assert_eq!(s.keep("", [0.0, 1.0, 2.0]).unwrap(), "Position 2");
        assert_eq!(Shelf::parse(&s.text()), s);
        let odd = Shelf::parse("position 1 2\nposition a b c d\nposition 1 2 3 \nposition NaN 2 3 x\nwhat\n\nfavourite x\nfavourite x");
        assert_eq!((odd.positions.len(), odd.favourites.len()), (0, 1));
    }

    #[test]
    fn a_name_again_moves_the_position_and_a_number_is_used_again() {
        let mut s = Shelf::default();
        s.keep("home", [1.0; 3]).unwrap();
        s.keep("home", [2.0; 3]).unwrap();
        assert_eq!(s.positions, [Position { name: "home".into(), at: [2.0; 3] }]);
        s.keep("", [0.0; 3]).unwrap();
        s.keep("", [0.0; 3]).unwrap();
        s.positions.remove(1);
        assert_eq!(s.keep("", [0.0; 3]).unwrap(), "Position 1");
        for n in s.positions.len()..POSITIONS {
            s.keep(&format!("p{n}"), [0.0; 3]).unwrap();
        }
        assert!(s.keep("more", [0.0; 3]).is_err());
        assert!(s.keep("home", [3.0; 3]).is_ok(), "one already there is moved even when full");
    }

    #[test]
    fn a_mods_settings_read_as_written_and_are_bounded() {
        let mut s = Shelf::default();
        s.set("My Dash", "unit", "mph").unwrap();
        s.set("My Dash", "scale", "1.2").unwrap();
        s.set("other", "unit", "km/h").unwrap();
        s.set("My Dash", "unit", "km/h").unwrap();
        assert_eq!(Shelf::parse(&s.text()), s);
        assert_eq!(s.settings.iter().map(|s| s.value.as_str()).collect::<Vec<_>>(), ["km/h", "1.2", "km/h"]);
        // Nothing that would read as another line, or not at all.
        let long = "x".repeat(SETTING + 1);
        for (of, name, value) in
            [("m", "a b", "1"), ("m", "a", "1 2"), ("m", "a", ""), ("m", "", "1"), ("m", "a", "1\nfavourite x"), ("", "a", "1"), ("m\nx", "a", "1"), ("m", "a", long.as_str())]
        {
            assert!(s.set(of, name, value).is_err(), "{of:?} {name:?} {value:?}");
        }
        assert_eq!(s.settings.len(), 3);
        for n in 0..MOD_SETTINGS {
            s.set("many", &n.to_string(), "1").unwrap();
        }
        assert!(s.set("many", "more", "1").is_err());
        assert!(s.set("many", "0", "2").is_ok(), "one already there is changed even when full");
        assert_eq!(Shelf::parse("mod a\nmod a b\nmod a b \n").settings, []);
    }

    #[test]
    fn a_favourite_flips_and_unknown_items_cannot_be_one() {
        let mut s = Shelf::default();
        assert_eq!((s.flip("a"), s.flip("a")), (Ok(true), Ok(false)));
        for n in 0..FAVOURITES {
            s.flip(&n.to_string()).unwrap();
        }
        assert!(s.flip("a").is_err());
        assert!(flip_favourite("teleport.slot.0").is_err());
        assert!(item("player.god").is_some());
        type_name("HOME OF MINE ");
        assert_eq!(typed_name(), "Home of mine");
        assert_eq!(lasting("one").as_ptr(), lasting("one").as_ptr());
    }
}
