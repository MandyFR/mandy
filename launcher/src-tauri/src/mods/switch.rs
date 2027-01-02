//! Turning a mod off without removing it: `<name>.dll` becomes `<name>.dll.disabled`, which the game does not load, and
//! back. Every move starts from a fresh reading of the mods folder; nothing is ever replaced, and what was moved goes
//! back when something fails on the way.
//!
//! Adapted from a GPL-3.0-or-later launcher (docs/credits.md).

use std::{
    collections::HashMap,
    fs, io,
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;

/// A `.dll` or `.asi` of the mods folder, under the name the game would load it by.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub name: String,
    pub enabled: bool,
    pub size: u64,
    /// It is there twice, on and off: which one is meant is not known, so neither is moved.
    pub conflict: bool,
    #[serde(skip)]
    pub path: PathBuf,
}

/// A file or folder name Windows takes as it is written.
pub fn safe_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control)
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        && !["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|rest| matches!(rest, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
        })
}

#[cfg(windows)]
fn is_reparse_point(attributes: u32) -> bool {
    attributes & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT, including junctions
}

// symlink_metadata also sees dangling links, which must never count as free names.
fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("Checking {}", path.display())),
    };
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        is_reparse_point(meta.file_attributes())
    };
    #[cfg(not(windows))]
    let linked = meta.is_symlink();
    ensure!(!linked, "Linked paths cannot be managed: {}", path.display());
    Ok(Some(meta))
}

/// Checks each ancestor before descending; `false` for a folder that is not there.
fn check_dir(dir: &Path) -> Result<bool> {
    ensure!(dir.is_absolute() && dir.parent().is_some(), "Choose a local folder, not a drive root");
    #[cfg(windows)]
    ensure!(
        matches!(dir.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_))),
        "Choose a local drive path"
    );
    for part in dir.components() {
        match part {
            Component::Prefix(_) | Component::RootDir => (),
            Component::Normal(name) if name.to_str().is_some_and(safe_name) => (),
            _ => bail!("Unsafe folder path: {}", dir.display()),
        }
    }
    let ancestors: Vec<_> = dir.ancestors().collect();
    for path in ancestors.into_iter().rev() {
        let Some(meta) = metadata(path)? else {
            return Ok(false);
        };
        ensure!(meta.is_dir(), "{} is not a directory", path.display());
    }
    Ok(true)
}

fn loaded_name(name: &str) -> (&str, bool) {
    match name.rsplit_once('.') {
        Some((base, suffix)) if suffix.eq_ignore_ascii_case("off") || suffix.eq_ignore_ascii_case("disabled") => (base, false),
        _ => (name, true),
    }
}

/// Whether the game loads a file of this name, right in the mods folder, as a mod.
pub fn native(name: &str) -> bool {
    !name.contains(['/', '\\'])
        && Path::new(name).extension().is_some_and(|e| ["dll", "asi"].iter().any(|kind| e.eq_ignore_ascii_case(kind)))
}

/// Whether `name` is what makes the game load a Lua mod: the `mod.json` of a folder of the mods folder.
pub fn lua(name: &str) -> bool {
    name.split_once('/').is_some_and(|(folder, file)| !folder.is_empty() && file.eq_ignore_ascii_case("mod.json"))
}

/// The folder of the mods folder that VISE has to itself, and its library there: the game starts it from there, with the plugins and scripts beside it
/// (`apps/leonida/src/mod_files.rs`, `start_the_menu_host`).
pub const VISE: &str = "vise/";
pub const VISE_CORE: &str = "vise/vise_core.dll";

/// Whether `name` is VISE, or a plugin or a script it runs.
pub fn of_vise(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let right_in = |folder: &str, kind: &str| lower.strip_prefix(folder).is_some_and(|file| !file.contains('/') && file.len() > kind.len() && file.ends_with(kind));
    lower == VISE_CORE || right_in("vise/plugins/", ".asi") || right_in("vise/scripts/", ".luau")
}

/// A file of the mods folder the game loads a mod by: without it, the mod's other files do nothing.
pub fn loadable(name: &str) -> bool {
    native(name) || lua(name) || of_vise(name)
}

/// [`scan`], and the mods in folders the launcher knows (`in_folders`: Lua mods by their `mod.json`, VISE and what it runs): those the
/// player keeps there without it are switched in the game's own menu or by hand, as before.
pub fn all(dir: &Path) -> Result<Vec<Item>> {
    let mut items = scan(dir)?;
    for name in super::import::in_folders(dir) {
        let Some((folder, _)) = name.rsplit_once('/') else { continue };
        // One whose folder leads elsewhere by now is left alone, and does not stop the others.
        if !check_dir(&dir.join(folder)).unwrap_or(false) {
            continue;
        }
        let (on, off) = (dir.join(&name), parked(dir, &name));
        let enabled = on.is_file();
        let Some(path) = (if enabled { Some(on) } else { off.clone() }) else { continue };
        let Ok(Some(size)) = metadata(&path).map(|meta| meta.map(|meta| meta.len())) else { continue };
        items.push(Item { name, enabled, size, conflict: enabled && off.is_some(), path });
    }
    Ok(items)
}

/// The mods of folder `dir`, on or off; none when it is not there.
pub fn scan(dir: &Path) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    let mut counts = HashMap::new();
    if !check_dir(dir)? {
        return Ok(items);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(file) = entry.file_name().into_string() else {
            continue;
        };
        let (name, enabled) = loaded_name(&file);
        if !native(name) || !safe_name(name) {
            continue;
        }
        let path = entry.path();
        let meta = metadata(&path)?.context("Mod disappeared during scan. Refresh the list.")?;
        if !meta.is_file() {
            continue;
        }
        *counts.entry(name.to_lowercase()).or_insert(0_usize) += 1;
        items.push(Item { name: name.into(), enabled, path, size: meta.len(), conflict: false });
    }
    for item in &mut items {
        item.conflict = counts[&item.name.to_lowercase()] > 1;
    }
    items.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(items)
}

/// Where `name` of folder `dir` is when it is off.
pub fn parked(dir: &Path, name: &str) -> Option<PathBuf> {
    if !loadable(name) {
        return None;
    }
    ["disabled", "off"].iter().map(|suffix| dir.join(format!("{name}.{suffix}"))).find(|path| path.is_file())
}

// std::fs::rename can overwrite a destination created between the check and the
// move. Use the OS's no-replace operation even under the launcher's command lock.
#[cfg(windows)]
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both buffers are live and NUL-terminated. Zero flags disallow
    // replacement and cross-volume copies.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let named = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other);
    let (old, new) = (named(from)?, named(to)?);
    // SAFETY: both strings are live and NUL-terminated.
    if unsafe { libc::renameat2(libc::AT_FDCWD, old.as_ptr(), libc::AT_FDCWD, new.as_ptr(), libc::RENAME_NOREPLACE) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    // A disk that cannot say "no replacement": a second name is never made over a file either.
    if matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) {
        fs::hard_link(from, to)?;
        return fs::remove_file(from);
    }
    Err(error)
}

#[cfg(target_os = "macos")]
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let named = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other);
    let (old, new) = (named(from)?, named(to)?);
    // SAFETY: both strings are live and NUL-terminated.
    if unsafe { libc::renamex_np(old.as_ptr(), new.as_ptr(), libc::RENAME_EXCL) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

pub fn move_file(from: &Path, to: &Path) -> Result<()> {
    for path in [from, to] {
        ensure!(
            check_dir(path.parent().context("Missing parent folder")?)?,
            "Folder disappeared. Refresh and try again."
        );
    }
    ensure!(metadata(from)?.is_some_and(|m| m.is_file()), "File disappeared. Refresh and try again.");
    ensure!(metadata(to)?.is_none(), "{} already exists", to.display());
    rename_new(from, to)
        .with_context(|| format!("Moving {} to {}. Close the game and refresh.", from.display(), to.display()))
}

pub type Moves = Vec<(PathBuf, PathBuf)>;

/// The move that turns `item` of `dir` on or off; `None` when it is so already.
pub fn step(dir: &Path, item: &Item, on: bool) -> Result<Option<(PathBuf, PathBuf)>> {
    ensure!(!item.conflict, "{} is there twice, on and off: delete one of the two", item.name);
    let to = if on { dir.join(&item.name) } else { dir.join(format!("{}.disabled", item.name)) };
    Ok((item.enabled != on).then(|| (item.path.clone(), to)))
}

#[derive(Debug)]
pub struct RollbackFailed(pub String);

impl std::fmt::Display for RollbackFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Rollback failed: {}", self.0)
    }
}

impl std::error::Error for RollbackFailed {}

/// Makes the moves, then `save`; when one of them fails, what was moved goes back, last one first.
pub fn apply(moves: &Moves, save: impl FnOnce() -> Result<()>) -> Result<()> {
    let mut applied = 0;
    let result = (|| {
        for (from, to) in moves {
            move_file(from, to)?;
            applied += 1;
        }
        save()
    })();
    if let Err(error) = result {
        let mut failures = Vec::new();
        for (from, to) in moves[..applied].iter().rev() {
            if let Err(e) = move_file(to, from) {
                failures.push(format!("{e:#}"));
            }
        }
        if !failures.is_empty() {
            return Err(error.context(RollbackFailed(failures.join("; "))));
        }
        return Err(error);
    }
    Ok(())
}

/// Turns the mods `names` of `dir` on or off, all of them or none.
pub fn set(dir: &Path, names: &[String], on: bool) -> Result<()> {
    let items = all(dir)?;
    let mut moves = Vec::new();
    for name in names {
        let item = items
            .iter()
            .find(|item| item.name.eq_ignore_ascii_case(name))
            .context("Mod no longer listed. Refresh and try again.")?;
        moves.extend(step(dir, item, on)?);
    }
    apply(&moves, || Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_move_or_config_write_rolls_back_in_reverse_order() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let moves = vec![
            (dir.join("one.asi.off"), dir.join("one.asi")),
            (dir.join("two.dll"), dir.join("two.dll.disabled")),
        ];
        for (from, _) in &moves {
            fs::write(from, b"live")?;
        }
        fs::write(&moves[1].1, b"other")?;
        assert!(apply(&moves, || panic!("unexpected save")).is_err());
        assert_eq!(fs::read(&moves[1].1)?, b"other");
        fs::remove_file(&moves[1].1)?;
        assert!(apply(&moves, || bail!("disk full")).is_err());
        for (from, to) in moves {
            assert_eq!(fs::read(from)?, b"live");
            assert!(!to.exists());
        }
        Ok(())
    }

    #[test]
    fn failed_reverse_move_preserves_both_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let from = temp.path().join("one.dll");
        let to = from.with_extension("dll.disabled");
        fs::write(&from, b"live")?;
        let error = apply(&vec![(from.clone(), to.clone())], || {
            fs::write(&from, b"other")?;
            bail!("failed save")
        })
        .unwrap_err();
        assert!(error.is::<RollbackFailed>());
        assert_eq!(fs::read(from)?, b"other");
        assert_eq!(fs::read(to)?, b"live");
        Ok(())
    }

    #[test]
    fn mods_are_turned_off_and_on_again_all_or_none() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        for file in ["Menu.asi", "hook.dll", "readme.txt", "old.dll.off"] {
            fs::write(dir.join(file), file)?;
        }
        fs::create_dir(dir.join("folder.dll"))?;
        let there = |dir: &Path| -> Result<Vec<(String, bool)>> {
            Ok(scan(dir)?.into_iter().map(|item| (item.name, item.enabled)).collect())
        };
        assert_eq!(there(dir)?, [("Menu.asi".into(), true), ("hook.dll".into(), true), ("old.dll".into(), false)]);
        set(dir, &["menu.ASI".into(), "hook.dll".into()], false)?;
        assert!(dir.join("Menu.asi.disabled").exists() && dir.join("hook.dll.disabled").exists());
        assert_eq!(parked(dir, "hook.dll").unwrap(), dir.join("hook.dll.disabled"));
        // One of the two is not there: the other stays as it is.
        assert!(set(dir, &["hook.dll".into(), "gone.dll".into()], true).is_err());
        assert!(parked(dir, "hook.dll").is_some());
        set(dir, &["Menu.asi".into(), "hook.dll".into(), "old.dll".into()], true)?;
        assert!(there(dir)?.iter().all(|(_, on)| *on));
        // On and off at once: nothing is moved.
        fs::write(dir.join("hook.dll.disabled"), b"another")?;
        assert!(set(dir, &["hook.dll".into()], false).is_err());
        assert_eq!(fs::read(dir.join("hook.dll"))?, b"hook.dll");
        assert!(scan(&dir.join("absent"))?.is_empty());
        Ok(())
    }
}
