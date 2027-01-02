//! When a mod spoils the game: which mods were on in the last game that ended well, and whether the last one ended with an error while mods were on.
//!
//! "Play without mods" is a launch option (`config.rs`, `without_mods`): PLAY then says `LEONIDA_NO_MODS=1`, which both engines obey, and no file moves.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::{
    import, load_manifest,
    switch::{self, Moves},
    title_of, title_of_id,
};

/// In the launcher's folder.
const FILE: &str = "mods-recovery.json";
/// A game shorter than this says nothing good of its mods.
const LONG_ENOUGH: u64 = 60;

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default)]
struct Notes {
    /// By mods folder, the mods that were on in the last game that ended well (their files, in small letters).
    good: BTreeMap<PathBuf, BTreeSet<String>>,
    /// The mods folders whose last game ended with an error while mods were on.
    failed: BTreeSet<PathBuf>,
}

/// What the page shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    /// The last game ended with an error while mods were on, and the player was not asked about it yet.
    pub failed: bool,
    /// The mod that came in last, or was updated last, of those that are on.
    pub last: Option<Newest>,
    /// None when no game ended well yet.
    pub good: Option<Difference>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Newest {
    pub name: String,
    /// The files the game loads it by.
    pub files: Vec<String>,
}

/// How the mods that are on differ from those of the last game that ended well.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Difference {
    /// To be turned on and off for it, by the mods' names.
    pub on: Vec<String>,
    pub off: Vec<String>,
    /// No longer in the folder.
    pub gone: Vec<String>,
}

fn load(base: &Path) -> Notes {
    fs::read(base.join(FILE)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn save(base: &Path, notes: &Notes) -> Result<()> {
    crate::settings::atomic_write(&base.join(FILE), &serde_json::to_vec_pretty(notes)?)
}

/// The mods of `dir` that are on, as a game that begins now loads them.
pub fn on_now(dir: &Path) -> BTreeSet<String> {
    let items = switch::all(dir).unwrap_or_default();
    items.into_iter().filter(|item| item.enabled).map(|item| item.name.to_lowercase()).collect()
}

/// A game with the mods `on` ended: with an error, or well after `played` seconds. What a game without mods did says nothing of them.
pub fn ended(base: &Path, dir: &Path, on: &BTreeSet<String>, failed: bool, played: Option<u64>) {
    let mut notes = load(base);
    if failed && !on.is_empty() {
        notes.failed.insert(dir.to_owned());
    } else if !failed && played.is_some_and(|secs| secs >= LONG_ENOUGH) {
        notes.failed.remove(dir);
        notes.good.insert(dir.to_owned(), on.clone());
    } else {
        return;
    }
    if let Err(error) = save(base, &notes) {
        eprintln!("could not note how the game ended: {error:#}");
    }
}

/// The player answered: nothing is offered for the last game any more.
pub fn answered(base: &Path, dir: &Path) -> Result<()> {
    let mut notes = load(base);
    if notes.failed.remove(dir) { save(base, &notes) } else { Ok(()) }
}

pub fn summary(base: &Path, dir: &Path) -> Summary {
    let notes = load(base);
    let good = notes.good.get(dir).map(|good| {
        let items = switch::all(dir).unwrap_or_default();
        let there: BTreeSet<String> = items.iter().map(|item| item.name.to_lowercase()).collect();
        let named = |on: bool| {
            let changed = items.iter().filter(|item| item.enabled != on && good.contains(&item.name.to_lowercase()) == on);
            let names: BTreeSet<String> = changed.map(|item| title_of(dir, &item.name)).collect();
            names.into_iter().collect()
        };
        Difference { on: named(true), off: named(false), gone: good.difference(&there).cloned().collect() }
    });
    Summary { failed: notes.failed.contains(dir), last: newest(dir), good }
}

fn newest(dir: &Path) -> Option<Newest> {
    let manifest = load_manifest(dir).ok()?;
    let there = manifest.mods.iter().filter(|(_, one)| one.at > 0 && !import::is_off(dir, one));
    let (id, one) = there.filter(|(_, one)| one.files.iter().any(|file| dir.join(&file.path).is_file() && switch::loadable(&file.path))).max_by_key(|(_, one)| one.at)?;
    let files = one.files.iter().map(|file| file.path.clone()).filter(|name| switch::loadable(name) && dir.join(name).is_file()).collect();
    Some(Newest { name: title_of_id(dir, id), files })
}

/// The files of the mods folder that going back to the last good game turns on or off.
pub fn touched(base: &Path, dir: &Path) -> Result<Vec<String>> {
    Ok(steps(base, dir)?.into_iter().map(|(name, _)| name).collect())
}

fn steps(base: &Path, dir: &Path) -> Result<Vec<(String, (PathBuf, PathBuf))>> {
    let notes = load(base);
    let good = notes.good.get(dir).context("No game ended well yet")?;
    let mut steps = Vec::new();
    for item in switch::all(dir)? {
        if let Some(step) = switch::step(dir, &item, good.contains(&item.name.to_lowercase()))? {
            steps.push((item.name, step));
        }
    }
    Ok(steps)
}

/// Turns on the mods of the last game that ended well, and the others off: all of them or none. One that is gone stays gone.
pub fn back_to_good(base: &Path, dir: &Path) -> Result<()> {
    let moves: Moves = steps(base, dir)?.into_iter().map(|(_, step)| step).collect();
    switch::apply(&moves, || Ok(()))
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            install, load_manifest, save_manifest,
            tests::{Served, entry, file_asset},
        },
        *,
    };

    fn world(files: &[&str]) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let (base, dir) = (temp.path().join("launcher"), temp.path().join("mods"));
        fs::create_dir_all(&dir).unwrap();
        files.iter().for_each(|name| fs::write(dir.join(name), name).unwrap());
        (temp, base, dir)
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_mods_of_the_last_good_game_come_back() {
        let (_temp, base, dir) = world(&["a.dll", "B.asi", "c.dll", "off.dll.disabled"]);
        assert_eq!(summary(&base, &dir), Summary::default());
        assert!(back_to_good(&base, &dir).is_err());
        // Too short a game says nothing.
        ended(&base, &dir, &on_now(&dir), false, Some(5));
        assert_eq!(summary(&base, &dir).good, None);
        ended(&base, &dir, &on_now(&dir), false, Some(600));
        assert_eq!(summary(&base, &dir).good, Some(Difference::default()));

        fs::write(dir.join("new.dll"), "new").unwrap();
        fs::remove_file(dir.join("c.dll")).unwrap();
        switch::set(&dir, &names(&["B.asi"]), false).unwrap();
        ended(&base, &dir, &on_now(&dir), true, Some(600));
        let wanted = Difference { on: names(&["B.asi"]), off: names(&["new.dll"]), gone: names(&["c.dll"]) };
        assert_eq!(summary(&base, &dir), Summary { failed: true, last: None, good: Some(wanted) });
        assert_eq!(touched(&base, &dir).unwrap().into_iter().collect::<BTreeSet<_>>(), BTreeSet::from(["B.asi".into(), "new.dll".into()]));
        back_to_good(&base, &dir).unwrap();
        assert_eq!(on_now(&dir), BTreeSet::from(["a.dll".into(), "b.asi".into()]));
        assert!(dir.join("new.dll.disabled").is_file() && dir.join("off.dll.disabled").is_file());
    }

    #[test]
    fn an_error_is_offered_about_once_and_only_when_mods_were_on() {
        let (_temp, base, dir) = world(&["a.dll"]);
        ended(&base, &dir, &BTreeSet::new(), true, None);
        assert!(!summary(&base, &dir).failed, "no mod was on");
        ended(&base, &dir, &on_now(&dir), true, None);
        assert!(summary(&base, &dir).failed);
        assert!(!summary(&base, &dir.join("other")).failed, "another mods folder");
        answered(&base, &dir).unwrap();
        assert!(!summary(&base, &dir).failed);
        ended(&base, &dir, &on_now(&dir), true, None);
        ended(&base, &dir, &on_now(&dir), false, Some(60));
        assert!(!summary(&base, &dir).failed, "a good game since");
    }

    #[test]
    fn the_newest_mod_is_the_last_one_in_that_is_on() {
        let (_temp, base, dir) = world(&["mine.dll"]);
        for (at, id) in [(20, "first"), (30, "second"), (10, "third")] {
            let file = format!("{id}.dll");
            let sample = entry(id, vec![file_asset(&file, id.as_bytes(), &file), file_asset("x.txt", b"x", &format!("{id}/x.txt"))]);
            install(&sample, &dir, &mut Served::new(&[(&file, id.as_bytes()), ("x.txt", b"x")]).fetch()).unwrap();
            let mut manifest = load_manifest(&dir).unwrap();
            assert!(manifest.mods[id].at > 1_700_000_000, "an install says when");
            manifest.mods.get_mut(id).unwrap().at = at;
            save_manifest(&dir, &manifest).unwrap();
        }
        let last = || summary(&base, &dir).last.map(|one| (one.name, one.files));
        assert_eq!(last(), Some(("second".into(), names(&["second.dll"]))));
        switch::set(&dir, &names(&["second.dll"]), false).unwrap();
        assert_eq!(last(), Some(("first".into(), names(&["first.dll"]))));
    }
}
