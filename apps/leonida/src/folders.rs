//! The folders a run writes to, tried once at its start.
//!
//! A folder can be there and take no file: read only, on a drive that is full, or kept by an antivirus (Windows' own
//! guards the documents). Each writer went on without a word but the log's: what was played was lost, and the shaders
//! were made again at every start. The player is told on the screen, with the folder (`leonida_gpu::disk`).

use std::path::Path;

use leonida_core::config::try_write;
use leonida_gpu::disk::{Keeps, unwritable};

/// Tries the folder of the `saves` (and the title's own above it, with the settings and the reports), and `caches`.
pub(crate) fn try_all(saves: &Path, caches: &[&Path]) {
    // (The saves' own is made by the title's first one.)
    let saves = [saves.parent(), Some(saves).filter(|dir| dir.is_dir())];
    for (what, dirs) in [(Keeps::Saves, &saves.into_iter().flatten().collect::<Vec<_>>()[..]), (Keeps::Shaders, caches)] {
        if let Some((dir, error)) = first_refused(dirs) {
            unwritable(what, dir, &error);
        }
    }
}

fn first_refused<'a>(dirs: &[&'a Path]) -> Option<(&'a Path, std::io::Error)> {
    dirs.iter().find_map(|dir| Some((*dir, try_write(dir).err()?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_folder_that_takes_no_file_is_found_and_nothing_is_left_behind() {
        let root = std::env::temp_dir().join(format!("leonida-folders-{}", std::process::id()));
        let (good, bad) = (root.join("good"), root.join("bad"));
        std::fs::create_dir_all(&good).unwrap();
        // A file where the folder goes: nothing can be written in it.
        std::fs::write(&bad, b"in the way").unwrap();
        assert!(first_refused(&[&good]).is_none());
        assert_eq!(std::fs::read_dir(&good).unwrap().count(), 0);
        assert_eq!(first_refused(&[&good, &bad]).map(|(dir, _)| dir), Some(bad.as_path()));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
