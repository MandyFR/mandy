//! Which game and which mods the textures of the cache are of ([`super::gdeflate_bridge`]).
//!
//! What goes into the cache is what the engine read, so what a mod put in a texture's place goes in as well. Every key therefore has in it the files of the
//! mods that were loaded and the game's archives, by name, length and date: with another set of either nothing of the old one is found, and it goes as what
//! was not used for the longest. A mod that changes textures while one plays is another matter, and nothing in a file tells of it but its name: with one that
//! has textures in its name nothing is taken from the cache and nothing goes into it.

use std::path::Path;
use std::sync::OnceLock;

/// Whether textures may come from the cache, and go there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextureGuard {
    /// As the files have them; this goes into every key.
    Clean([u8; 32]),
    Blocked,
}

static STATE: OnceLock<TextureGuard> = OnceLock::new();

/// Once, when the mods are loaded and before the cache is asked for anything. `game` is the folder of the game's files.
pub(super) fn start(game: &Path) {
    let _ = STATE.set(state(leonida_native_usual::mods::files_of_mods(), &archives(game)));
}

pub(crate) fn texture_state() -> TextureGuard {
    STATE.get().copied().unwrap_or(TextureGuard::Blocked)
}

fn state(mods: &[String], archives: &[String]) -> TextureGuard {
    let changes_textures = |of: &String| of.rsplit(['\\', '/']).next().is_some_and(|name| name.contains("textur"));
    if archives.is_empty() || mods.iter().any(changes_textures) {
        return TextureGuard::Blocked;
    }
    let mut hash = blake3::Hasher::new();
    for some in [mods, archives] {
        let mut some: Vec<&String> = some.iter().collect();
        some.sort_unstable();
        hash.update(&(some.len() as u64).to_le_bytes());
        for one in some {
            hash.update(&(one.len() as u64).to_le_bytes());
            hash.update(one.as_bytes());
        }
    }
    TextureGuard::Clean(*hash.finalize().as_bytes())
}

/// The game's archives: their names within its folder (which may move), lengths and dates.
fn archives(game: &Path) -> Vec<String> {
    let (mut found, mut folders) = (Vec::new(), vec![(game.to_owned(), String::new(), 0)]);
    while let Some((folder, within, depth)) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = format!("{within}{}", entry.file_name().to_string_lossy().to_lowercase());
            let Ok(is) = entry.metadata() else { continue };
            if is.is_dir() && depth < 4 {
                folders.push((entry.path(), format!("{name}/"), depth + 1));
            } else if name.ends_with(".rpf") {
                let date = is.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |at| at.as_nanos());
                found.push(format!("{name} {} {date}", is.len()));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(of: &[&str]) -> Vec<String> {
        of.iter().map(|&one| one.to_owned()).collect()
    }

    #[test]
    fn each_set_of_mods_and_archives_has_textures_of_its_own() {
        let game = some(&["a.rpf 1 1", "b.rpf 2 2"]);
        let plain = state(&[], &game);
        assert!(matches!(plain, TextureGuard::Clean(_)));
        assert_eq!(plain, state(&[], &some(&["b.rpf 2 2", "a.rpf 1 1"])));
        let others = [state(&[], &some(&["a.rpf 1 1", "b.rpf 2 3"])), state(&some(&["c:\\mods\\menu.dll 5 5"]), &game), state(&some(&["a.rpf 1 1"]), &some(&["b.rpf 2 2"]))];
        assert!(others.iter().all(|other| *other != plain && *other != TextureGuard::Blocked));
    }

    #[test]
    fn a_mod_that_changes_textures_keeps_the_cache_shut() {
        let game = some(&["a.rpf 1 1"]);
        assert_eq!(state(&some(&["c:\\mods\\my-textures.asi 5 5"]), &game), TextureGuard::Blocked);
        // (A folder of that name says nothing, and with no archive found nobody knows what the textures are of.)
        assert!(matches!(state(&some(&["c:\\textures\\menu.asi 5 5"]), &game), TextureGuard::Clean(_)));
        assert_eq!(state(&[], &[]), TextureGuard::Blocked);
    }

    #[test]
    fn an_archive_that_was_changed_is_another_one() {
        let at = std::env::temp_dir().join(format!("leonida-native-archives-{}", std::process::id()));
        std::fs::create_dir_all(at.join("x")).unwrap();
        std::fs::write(at.join("x").join("One.rpf"), b"1").unwrap();
        std::fs::write(at.join("note.txt"), b"1").unwrap();
        let before = archives(&at);
        std::fs::write(at.join("x").join("One.rpf"), b"12").unwrap();
        let after = archives(&at);
        std::fs::remove_dir_all(&at).unwrap();
        assert!(before.len() == 1 && before[0].starts_with("x/one.rpf 1 ") && after[0].starts_with("x/one.rpf 2 "), "{before:?} {after:?}");
    }
}
