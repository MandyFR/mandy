//! The pipelines the game draws with, for a PC that has no list of its own yet.
//!
//! The title creates some 95,000 pipelines and draws with 5,000 or 6,000 of them. Which ones is learned in play
//! (`early-pipelines.txt`), and the next start has them ready: the precompile gives them to the driver from their blobs
//! (`warm::driver_blobs`), and the game makes them while it loads. The first world of a new player, or of a cache made
//! anew, had none of it. On an RTX 3060 every pipeline was then made at its first draw, 2,453 of them at 115 ms each
//! though their blobs were there, and the picture stood for 33 s, then for 10, 4 and 3 s; from the third run on they
//! took 14 ms.
//!
//! The PCs draw with the same ones: of what one drew with, the lists of the others held 88 to 97 % (four PCs,
//! 23 December 2026). So their lists together (`drawn-pipelines.txt`, the keys that are in
//! the shipped recipes) stand in until the PC has its own: put in its list, to which the game adds what it meets.
//!
//! A key is a hash of the title's description of a pipeline, as in the shipped recipes: nothing of the game's is in it.

use std::collections::BTreeSet;
use std::path::Path;

use crate::out::say;

/// The keys, one to a line, sorted.
const SHIPPED: &str = include_str!("../drawn-pipelines.txt");
/// The list the game keeps of the pipelines it drew with (`leonida-gpu`, `pipeline/library.rs`).
const LIST: &str = "early-pipelines.txt";

/// Puts the shipped keys in the list in `pipelines` while it holds fewer than a run that reached the world leaves
/// (`warm::USED_LIST_MIN`), and says so. Before anything reads it, under the first start's lock. `LEONIDA_DRAWN_FIRST=0`
/// leaves it as it is.
pub(crate) fn stand_in(pipelines: &Path) {
    if !leonida_core::switch::on_by_default("LEONIDA_DRAWN_FIRST") {
        return;
    }
    let path = pipelines.join(LIST);
    let own = std::fs::read_to_string(&path).unwrap_or_default();
    let Some(list) = with_shipped(&own) else { return };
    match crate::warm::replace_whole(&path, &list) {
        Ok(()) => say!(
            "The pipelines this game draws with are not known on this PC yet: the {} other PCs drew with are made ready first.",
            SHIPPED.lines().count()
        ),
        Err(e) => say!("The list of the pipelines the game draws with was not written ({e}): they are made as it meets them."),
    }
}

/// `own` with the shipped keys; `None` where it is a list of its own already.
fn with_shipped(own: &str) -> Option<String> {
    let own: BTreeSet<&str> = own.lines().map(str::trim).filter(|key| !key.is_empty()).collect();
    if own.len() >= crate::warm::USED_LIST_MIN {
        return None;
    }
    let all: Vec<&str> = own.into_iter().chain(SHIPPED.lines()).collect::<BTreeSet<_>>().into_iter().collect();
    Some(all.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_keys_are_of_the_shipped_recipes() {
        let keys: Vec<&str> = SHIPPED.lines().collect();
        assert!((5_000..12_000).contains(&keys.len()), "{}", keys.len());
        assert!(keys.is_sorted_by(|a, b| a < b), "sorted, each once");
        assert!(keys.iter().all(|key| key.len() == 32 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))));
        // A key the recipes do not hold is one no precompile makes: a list for another build of the game.
        let recipes = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../pipeline-recipes.bin")).unwrap();
        let mut rest = &recipes[8..];
        let mut known = std::collections::HashSet::new();
        while let Some((len, after)) = rest.split_first_chunk::<4>() {
            let (entry, after) = after.split_at(u32::from_le_bytes(*len) as usize);
            // Its origin and tags, then the key.
            known.insert(entry[3..19].iter().map(|b| format!("{b:02x}")).collect::<String>());
            rest = after;
        }
        let strange = keys.iter().filter(|&&key| !known.contains(key)).count();
        assert_eq!(strange, 0, "of {} recipes", known.len());
    }

    #[test]
    fn a_pc_without_a_list_of_its_own_gets_the_shipped_one_once() {
        let dir = std::env::temp_dir().join(format!("leonida-drawn-first-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join(LIST);
        stand_in(&dir);
        let written = std::fs::read_to_string(&list).unwrap();
        assert!(written.lines().eq(SHIPPED.lines()));
        // What the PC drew with before it was cut short stays.
        std::fs::write(&list, "zz-own\n\n").unwrap();
        stand_in(&dir);
        let written = std::fs::read_to_string(&list).unwrap();
        assert_eq!(written.lines().count(), SHIPPED.lines().count() + 1);
        assert!(written.lines().any(|key| key == "zz-own"));
        // A list a run made is the PC's own: left as it is.
        let own: String = (0..crate::warm::USED_LIST_MIN).map(|n| format!("{n:032x}\n")).collect();
        std::fs::write(&list, &own).unwrap();
        stand_in(&dir);
        assert_eq!(std::fs::read_to_string(&list).unwrap(), own);
        // No folder to write in is no end to the start.
        stand_in(&dir.join("not there"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
