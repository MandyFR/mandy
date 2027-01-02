//! A mod's own settings, in the launcher: the `.ini` files that came with it, and the one it made for itself.
//!
//! - Only the value the player changed is written (`mods/ini.rs`): the rest of the file stays byte for byte.
//! - A file that changed since it was shown is left alone, and the player is told.
//! - The launcher's record then says that the file is the player's: a mod whose settings were changed is not a damaged one, an update leaves them, and so
//!   does a removal.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub use super::ini::Entry;
use super::{
    import, ini, load_manifest, place, safe_relative, save_manifest, slashed,
    switch::{self, native, of_vise},
    within,
};

/// The most files one mod's settings are shown of.
const MOST_FILES: usize = 24;

/// A settings file of a mod, as it is now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Sheet {
    /// Its place in the mods folder.
    pub path: String,
    /// Its SHA-256: [`save`] writes only while the file is still this one.
    pub sha256: String,
    pub entries: Vec<ini::Entry>,
}

fn is_ini(name: &str) -> bool {
    name.len() > 4 && name.to_ascii_lowercase().ends_with(".ini")
}

/// The `.ini` files of the mod that the game loads by `files`: those of its record, the one beside each file under its name, and those right in the folder of
/// that name. VISE's own go by its name too.
fn inis(dir: &Path, files: &[String]) -> Result<Vec<String>> {
    let manifest = load_manifest(dir)?;
    let mut out: Vec<String> = Vec::new();
    let mut add = |name: String| {
        if is_ini(&name) && !out.iter().any(|known| known.eq_ignore_ascii_case(&name)) {
            out.push(name);
        }
    };
    let record = manifest.mods.values().find(|one| one.files.iter().any(|file| files.iter().any(|name| name.eq_ignore_ascii_case(&file.path))));
    record.iter().flat_map(|one| &one.files).for_each(|file| add(file.path.clone()));
    // (What another mod's record has is that mod's.)
    let others = |name: &str| {
        let others = manifest.mods.values().filter(|one| record.is_none_or(|own| !std::ptr::eq(own, *one)));
        others.flat_map(|one| &one.files).any(|file| file.path.eq_ignore_ascii_case(name))
    };
    for name in files.iter().filter(|name| native(name) || of_vise(name)) {
        let rel = safe_relative(name)?;
        let (folder, stem) = (rel.parent().map(Path::to_owned).unwrap_or_default(), rel.file_stem().unwrap_or_default().to_owned());
        let vise = name.eq_ignore_ascii_case(switch::VISE_CORE).then(|| folder.join("vise.ini"));
        let beside = [Some(folder.join(&stem).with_extension("ini")).filter(|_| !stem.to_string_lossy().contains('.')), vise];
        let inside = fs::read_dir(dir.join(folder.join(&stem))).into_iter().flatten().flatten().map(|file| folder.join(&stem).join(file.file_name()));
        let mut inside: Vec<PathBuf> = inside.collect();
        inside.sort();
        beside.into_iter().flatten().chain(inside).map(|rel| slashed(&rel)).filter(|name| !others(name)).for_each(&mut add);
    }
    Ok(out)
}

/// The file `name` of the mods folder; none when it is not there, is no plain file in that folder, or is too large for settings.
fn bytes_of(dir: &Path, name: &str) -> Option<Vec<u8>> {
    let path = dir.join(safe_relative(name).ok()?);
    let is = fs::symlink_metadata(&path).ok()?;
    let inside = within(&fs::canonicalize(path.parent()?).ok()?, &fs::canonicalize(dir).ok()?);
    (is.is_file() && inside && is.len() <= ini::MOST_BYTES).then(|| fs::read(&path).ok())?
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The settings of the mod the game loads by `files`; one that is not plain `.ini`, or has no value in it, is left out.
pub fn read(dir: &Path, files: &[String]) -> Result<Vec<Sheet>> {
    let sheet = |path: String| {
        let bytes = bytes_of(dir, &path)?;
        let entries = ini::read(&bytes).filter(|entries| !entries.is_empty())?;
        Some(Sheet { path, sha256: sha(&bytes), entries })
    };
    Ok(inis(dir, files)?.into_iter().filter_map(sheet).take(MOST_FILES).collect())
}

/// Writes `changes` into the file `path` of the mod the game loads by `files`, while it is still the one with the SHA-256 `seen`.
pub fn save(dir: &Path, files: &[String], path: &str, seen: &str, changes: &[ini::Entry]) -> Result<()> {
    const SINCE: &str = "[mod-since] The file changed since it was shown: nothing was written";
    ensure!(inis(dir, files)?.iter().any(|name| name == path), SINCE);
    let old = bytes_of(dir, path).context(SINCE)?;
    ensure!(sha(&old) == seen, SINCE);
    let new = ini::write(&old, changes)?;
    if new == old {
        return Ok(());
    }
    let mut manifest = load_manifest(dir)?;
    let mut lines = manifest.mods.values_mut().flat_map(|one| &mut one.files);
    let line = lines.find(|file| file.path.eq_ignore_ascii_case(path) && !file.setting);
    let noted = line.map(|line| line.setting = true).is_some();
    if noted {
        // (Before the file: one that is the player's and as it came is no harm.)
        save_manifest(dir, &manifest)?;
    }
    crate::settings::atomic_write(&dir.join(safe_relative(path)?), &new)
}

/// Whether the mod has settings that can be shown: looked at for every mod on the page, so the files themselves are not read.
pub fn has(dir: &Path, files: &[String]) -> bool {
    let there = |name: &String| safe_relative(name).is_ok_and(|rel| fs::symlink_metadata(place(dir, &rel)).is_ok_and(|is| is.is_file() && is.len() > 0));
    inis(dir, files).is_ok_and(|names| names.iter().any(there))
}

/// Whether an update leaves the file `name` as it is when the player changed it.
pub fn stays(name: &str) -> bool {
    is_ini(name) && import::is_setting(name)
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            Mod, State, install, remove, report_for,
            tests::{Served, entry, file_asset},
        },
        *,
    };

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn paths(dir: &Path, files: &[&str]) -> Vec<String> {
        read(dir, &names(files)).unwrap().into_iter().map(|sheet| sheet.path).collect()
    }

    fn with(sheet: &Sheet, key: &str, value: &str) -> Vec<ini::Entry> {
        let entry = sheet.entries.iter().find(|entry| entry.key == key).unwrap();
        vec![ini::Entry { value: value.into(), ..entry.clone() }]
    }

    #[test]
    fn a_mods_settings_are_those_it_came_with_and_those_it_made() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let put = |name: &str, text: &str| {
            fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
            fs::write(dir.join(name), text).unwrap();
        };
        let files = [("Tool.asi", &b"tool"[..]), ("options.ini", b"a=1\n"), ("other.ini", b"b=1\n"), ("Other.dll", b"other")];
        let asset = |at: usize| file_asset(files[at].0, files[at].1, files[at].0);
        for sample in [entry("tool", vec![asset(0), asset(1)]), entry("other", vec![asset(3), asset(2)])] {
            install(&sample, dir, &mut Served::new(&files).fetch()).unwrap();
        }
        put("Tool.ini", "c=1\n");
        put("Tool/more.ini", "d=1\n");
        put("Tool/binary.ini", "d=1\0");
        put("Tool/deep/er.ini", "e=1\n");
        put("Mine.dll", "mine");
        put("mine.ini", "; nothing\n");
        put("vise/vise_core.dll", "vise");
        put("vise/vise.ini", "f=1\n");
        put("vise/plugins/Map.asi", "map");
        put("vise/plugins/map.ini", "g=1\n");
        assert_eq!(paths(dir, &["Tool.asi"]), ["options.ini", "Tool.ini", "Tool/more.ini"]);
        // The name of another mod's file is that mod's.
        assert_eq!(paths(dir, &["Other.dll"]), ["other.ini"]);
        assert!(paths(dir, &["Mine.dll"]).is_empty());
        assert_eq!(paths(dir, &["vise/vise_core.dll"]), ["vise/vise.ini"]);
        assert!(has(dir, &names(&["Tool.asi"])) && !has(dir, &names(&["Nobody.dll"])));
        assert!(read(dir, &names(&["../Tool.asi"])).is_ok_and(|sheets| sheets.is_empty()), "not a mod of the folder");
    }

    #[test]
    fn a_change_is_written_while_the_file_is_the_one_that_was_shown() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let text = "; my notes\r\n[Main]\r\nspeed = 1 ; slow\r\n";
        fs::write(dir.join("Tool.dll"), "tool").unwrap();
        fs::write(dir.join("Tool.ini"), text).unwrap();
        let files = names(&["Tool.dll"]);
        let sheet = read(dir, &files).unwrap().remove(0);
        let change = with(&sheet, "speed", "2.5");
        save(dir, &files, &sheet.path, &sheet.sha256, &change).unwrap();
        assert_eq!(fs::read_to_string(dir.join("Tool.ini")).unwrap(), text.replace('1', "2.5"));
        // The game, or the player, wrote to it meanwhile.
        let error = save(dir, &files, &sheet.path, &sheet.sha256, &change).unwrap_err();
        assert!(error.to_string().starts_with("[mod-since]"), "{error}");
        fs::write(dir.join("else.ini"), text).unwrap();
        for other in ["else.ini", "../Tool.ini", "Tool.dll"] {
            assert!(save(dir, &files, other, &sheet.sha256, &change).is_err(), "{other}");
        }
        assert_eq!(fs::read_to_string(dir.join("else.ini")).unwrap(), text);
    }

    /// A settings file the mod came with is the player's once they changed it.
    #[test]
    fn changed_settings_are_no_damage_and_stay_through_an_update() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let version = |tag: &str, body: &[u8], text: &[u8]| Mod {
            version: tag.into(),
            ..entry("tool", vec![file_asset("Tool.dll", body, "Tool.dll"), file_asset("Tool.ini", text, "Tool.ini")])
        };
        let (v1, v2) = (version("v1", b"one", b"speed=1\n"), version("v2", b"two", b"speed=5\n"));
        let put = |sample: &Mod, body: &[u8], text: &[u8]| install(sample, dir, &mut Served::new(&[("Tool.dll", body), ("Tool.ini", text)]).fetch()).unwrap();
        let state = |sample: &Mod| report_for(std::slice::from_ref(sample), dir).unwrap().mods[0].state;
        let text = || fs::read_to_string(dir.join("Tool.ini")).unwrap();
        put(&v1, b"one", b"speed=1\n");
        // Nobody changed it: the new version's comes.
        put(&v2, b"two", b"speed=5\n");
        assert_eq!(text(), "speed=5\n");
        put(&v1, b"one", b"speed=1\n");

        let files = names(&["Tool.dll"]);
        let sheet = read(dir, &files).unwrap().remove(0);
        save(dir, &files, &sheet.path, &sheet.sha256, &with(&sheet, "speed", "3")).unwrap();
        assert_eq!(state(&v1), State::Installed);
        put(&v2, b"two", b"speed=5\n");
        assert_eq!((state(&v2), text()), (State::Installed, "speed=3\n".to_owned()));
        assert_eq!(remove("tool", dir).unwrap(), ["Tool.ini"]);
        assert_eq!(text(), "speed=3\n");

        // Changed by hand, a repair makes the mod whole and leaves it.
        fs::remove_file(dir.join("Tool.ini")).unwrap();
        put(&v1, b"one", b"speed=1\n");
        fs::write(dir.join("Tool.ini"), "speed=4\n").unwrap();
        assert_eq!(state(&v1), State::Changed);
        put(&v1, b"one", b"speed=1\n");
        assert_eq!((state(&v1), text()), (State::Installed, "speed=4\n".to_owned()));
    }
}
