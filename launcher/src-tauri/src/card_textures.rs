//! The textures the card unpacks itself: a cache the native engine fills while one plays (`render/gdeflate_store`). Here are the player's
//! choices for it, what they say to the game, how large it is, and its deletion.
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;

use crate::config::Config;
use crate::{native_engine, process, selfinstall, start_check};

/// `LaunchOptions::card_textures`: none, so many GB at the most, or every one that is seen (about 190 GB).
pub const NO: &str = "no";
/// The package with Microsoft's two DLLs (`src/lib/settings/rules.ts` has the same name), and its folder.
pub const PACKAGE: &str = "dstorage";
const DLLS: [&str; 2] = ["dstorage.dll", "dstoragecore.dll"];
/// The engine's folder for it, in its cache folder.
const STORE: &str = "gdeflate";

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardTextures {
    /// This PC has the native engine, which alone can use them.
    pub there: bool,
    pub folder: PathBuf,
    /// Bytes of the cache on the disk.
    pub bytes: u64,
    /// The drive it is on, and what is free there.
    pub drive: String,
    pub free: Option<u64>,
}

fn store(config: &Config) -> Option<PathBuf> {
    let chosen = &config.launch.card_textures_dir;
    if chosen.is_absolute() { Some(chosen.join(STORE)) } else { native_engine::folder(config).map(|folder| folder.join(STORE)) }
}

/// The files of the cache in `store`: by their names, which nothing else has. What else lies there is not ours.
fn files(store: &Path) -> Vec<PathBuf> {
    let ours = |name: &str| {
        matches!(name, "gdeflate-v1.journal" | "gdeflate-v1.journal.new" | "gdeflate-v1.lock")
            || name.strip_prefix("gdeflate-v1-").and_then(|n| n.strip_suffix(".data")).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let Ok(entries) = fs::read_dir(store) else { return Vec::new() };
    let entries = entries.flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()));
    entries.filter(|entry| entry.file_name().to_str().is_some_and(ours)).map(|entry| entry.path()).collect()
}

fn size(files: &[PathBuf]) -> u64 {
    files.iter().filter_map(|file| fs::metadata(file).ok()).map(|file| file.len()).sum()
}

pub fn look(config: &Config) -> CardTextures {
    let store = store(config);
    let folder = store.clone().unwrap_or_default();
    CardTextures {
        // (Nobody has tried it under Proton.)
        there: cfg!(windows) && native_engine::is_there(&config.paths.leonida_exe),
        bytes: size(&files(&folder)),
        drive: start_check::drive_of(&folder),
        free: selfinstall::free_bytes(&folder),
        folder,
    }
}

/// Deletes the cache, and says how many bytes that were. The folder goes only once it is empty.
pub fn delete(config: &Config) -> Result<u64> {
    let Some(store) = store(config) else { return Ok(0) };
    let files = files(&store);
    let freed = size(&files);
    for file in &files {
        fs::remove_file(file).with_context(|| format!("Deleting {}", file.display()))?;
    }
    let _ = fs::remove_dir(&store);
    Ok(freed)
}

/// What PLAY says to the game: nothing without a choice, nor without Microsoft's DLLs (the game then reads its own files, as ever).
pub fn env(config: &Config, root: &Path) -> Vec<(&'static str, OsString)> {
    let launch = &config.launch;
    if launch.card_textures == NO {
        return Vec::new();
    }
    let dir = process::resolve_runtime_dir(root, &config.paths.game_dir, PACKAGE, DLLS[0]).filter(|dir| dir.join(DLLS[1]).is_file());
    let Some(dir) = dir.and_then(|dir| std::path::absolute(dir).ok()) else { return Vec::new() };
    let mut said = vec![("LEONIDA_NATIVE_GDEFLATE_GB", launch.card_textures.clone().into()), ("LEONIDA_NATIVE_DSTORAGE_DIR", dir.into())];
    if let Some(store) = store(config).filter(|_| launch.card_textures_dir.is_absolute()) {
        said.push(("LEONIDA_NATIVE_GDEFLATE_DIR", store.into()));
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_hears_of_it_only_with_a_choice_and_the_dlls() {
        let (root, game) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut config = Config::default();
        config.paths.game_dir = game.path().into();
        let dlls = root.path().join(PACKAGE);
        fs::create_dir(&dlls).unwrap();
        config.launch.card_textures = "16".into();
        assert!(env(&config, root.path()).is_empty(), "no DLLs");
        fs::write(dlls.join(DLLS[0]), b"x").unwrap();
        assert!(env(&config, root.path()).is_empty(), "one of two");
        fs::write(dlls.join(DLLS[1]), b"x").unwrap();
        assert_eq!(env(&config, root.path()), [("LEONIDA_NATIVE_GDEFLATE_GB", "16".into()), ("LEONIDA_NATIVE_DSTORAGE_DIR", OsString::from(&dlls))]);
        config.launch.card_textures_dir = game.path().into();
        assert_eq!(env(&config, root.path())[2], ("LEONIDA_NATIVE_GDEFLATE_DIR", game.path().join(STORE).into()));
        config.launch.card_textures = NO.into();
        assert!(env(&config, root.path()).is_empty());
    }

    #[test]
    fn only_the_caches_own_files_go() {
        let other = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.launch.card_textures_dir = other.path().into();
        let store = other.path().join(STORE);
        assert_eq!(delete(&config).unwrap(), 0);
        fs::create_dir(&store).unwrap();
        for (name, bytes) in [("gdeflate-v1.journal", 10), ("gdeflate-v1.lock", 0), ("gdeflate-v1-12.data", 100)] {
            fs::write(store.join(name), vec![1; bytes]).unwrap();
        }
        for name in ["mine.txt", "gdeflate-v1-.data", "gdeflate-v1-a.data", "gdeflate-v2-1.data"] {
            fs::write(store.join(name), b"mine").unwrap();
        }
        assert_eq!(look(&config).bytes, 110);
        assert_eq!((delete(&config).unwrap(), look(&config).bytes), (110, 0));
        assert_eq!(fs::read_dir(&store).unwrap().count(), 4, "what is not the cache's stays, and the folder with it");
    }
}
