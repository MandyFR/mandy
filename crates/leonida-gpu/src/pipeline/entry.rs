//! The compute pipelines a run dispatched with, in the order it asked for them
//! (`entry-computes.txt` beside the blobs): the next start makes them in that order,
//! ahead of every other one ([`super::make`], its queue).
//!
//! The title's first frame of the world asks for its compute pipelines one after the
//! other and waits for each in full, as what a dispatch leaves out is lost. With their
//! blobs there that is some milliseconds. Without (a new version translates a shader
//! another way, a new driver) each is a compile of 4 to 6 s: on an RTX 3060 Ti one frame
//! stood for four of them in a row, 22 s, until Windows' "not responding" had the game
//! closed. They were in the queue since the menu, among hundreds the title had created
//! before them and no frame was waiting for.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

const FILE: &str = "entry-computes.txt";
/// The most kept: more than a run dispatches with.
const MOST: usize = 2048;
/// Fewer say nothing of the world: a run that ended in the menu.
const LEAST: usize = 64;
/// Written once none was new for so long (ms).
const SETTLED_MS: u64 = 10_000;

/// This run's, in the order asked for.
struct Asked {
    keys: Vec<String>,
    /// When the last was new (host ms), and how many the file has of them.
    at_ms: u64,
    written: usize,
}

static ASKED: Mutex<Asked> = Mutex::new(Asked { keys: Vec::new(), at_ms: 0, written: 0 });

/// The list earlier runs left: each key's place.
fn left() -> &'static HashMap<String, u32> {
    static LEFT: OnceLock<HashMap<String, u32>> = OnceLock::new();
    LEFT.get_or_init(|| {
        let text = super::library::folder().and_then(|dir| std::fs::read_to_string(dir.join(FILE)).ok());
        places(text.as_deref().unwrap_or(""))
    })
}

fn places(text: &str) -> HashMap<String, u32> {
    let keys = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(MOST);
    let mut out = HashMap::new();
    for (place, key) in (0..).zip(keys) {
        out.entry(key.to_owned()).or_insert(place);
    }
    out
}

/// The place of the compute pipeline with `key` among those earlier runs asked for first.
pub(super) fn place(key: &str) -> Option<u32> {
    left().get(key).copied()
}

/// A dispatch asked for the compute pipeline with `key` for the first time in this run.
pub(super) fn asked(key: &str) {
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if asked.keys.len() < MOST {
        asked.keys.push(key.to_owned());
        asked.at_ms = crate::host::now_ms();
    }
}

/// Writes the list once it has settled (asked four times a second, off the title's threads).
pub(super) fn save(now_ms: u64) {
    let keys = {
        let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        if !due(asked.keys.len(), asked.written, now_ms.saturating_sub(asked.at_ms)) {
            return;
        }
        asked.written = asked.keys.len();
        asked.keys.clone()
    };
    let Some(dir) = super::library::folder() else { return };
    if let Err(e) = write(&dir, &list(&keys, left())) {
        tracing::warn!("pipelines: {FILE} could not be written ({e}): the next start makes the compute pipelines in the title's order");
    }
}

fn due(asked: usize, written: usize, settled_ms: u64) -> bool {
    asked >= LEAST && asked > written && settled_ms >= SETTLED_MS
}

/// This run's `keys`, and behind them those of the earlier list (`left`) it did not ask for.
fn list(keys: &[String], left: &HashMap<String, u32>) -> String {
    let new: HashSet<&str> = keys.iter().map(String::as_str).collect();
    let mut rest: Vec<(&u32, &String)> = left.iter().filter(|(key, _)| !new.contains(key.as_str())).map(|(k, p)| (p, k)).collect();
    rest.sort_unstable();
    let all = keys.iter().chain(rest.into_iter().map(|(_, key)| key)).take(MOST);
    all.map(|key| format!("{key}\n")).collect()
}

fn write(dir: &Path, text: &str) -> std::io::Result<()> {
    let staged = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
    std::fs::write(&staged, text)?;
    std::fs::rename(&staged, dir.join(FILE)).inspect_err(|_| {
        let _ = std::fs::remove_file(&staged);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(of: &[&str]) -> Vec<String> {
        of.iter().map(|k| (*k).to_owned()).collect()
    }

    #[test]
    fn this_runs_order_goes_ahead_of_the_one_before() {
        let left = places("c\n\nb\n a \nb\n");
        assert_eq!([left["c"], left["b"], left["a"]], [0, 1, 2]);
        let text = list(&keys(&["d", "a"]), &left);
        assert_eq!(text, "d\na\nc\nb\n");
        assert_eq!(places(&text)["d"], 0);
        assert!(places("").is_empty());
        let many: Vec<String> = (0..MOST + 5).map(|n| n.to_string()).collect();
        assert_eq!(list(&many, &left).lines().count(), MOST);
    }

    #[test]
    fn a_run_that_saw_no_world_writes_nothing() {
        assert!(!due(LEAST - 1, 0, 60_000));
        assert!(!due(LEAST, 0, SETTLED_MS - 1));
        assert!(due(LEAST, 0, SETTLED_MS));
        assert!(!due(LEAST, LEAST, 60_000), "nothing new");
        assert!(due(LEAST + 1, LEAST, SETTLED_MS));
    }

    #[test]
    fn the_list_is_written_whole_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a\nb\n").unwrap();
        write(dir.path(), "b\n").unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join(FILE)).unwrap(), "b\n");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing beside it");
        assert!(write(&dir.path().join("none"), "a\n").is_err());
    }
}
