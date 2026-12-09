//! Leonida: the first start with the shipped pipeline list (`pipeline-recipes.bin`) makes every pipeline of it
//! before the game, whatever started `leonida.exe` (the launcher, a play script or the exe alone): the shaders of the
//! player's own archive are translated, the recipes go into the player's book and every pipeline is made, then the
//! title runs. Nothing skips it. Once it has ended well for this list, `recipes-done.txt` in
//! the cache's pipelines folder notes the list, and later starts go on as before (the play scripts' precompile makes only
//! what is missing). One the player closed or that was cut short (a crash, the PC off) is taken up again at the next
//! start, whatever the number of times. One that failed twice for the same list with an error (a driver that cannot
//! make the pipelines) is not tried a third time: the game starts, and says so.
//!
//! RTX 4070, empty cache (2026-12-09): about 33 min, then 23.6 frames a second against 12.8 and no pipeline made in
//! the game.

use std::path::{Path, PathBuf};

use crate::out::say;

/// The shipped list's file name.
const LIST: &str = "pipeline-recipes.bin";
/// The note of lists made (`done <id>`) and of attempts that failed (`failed <id>`), one a line.
const MARK: &str = "recipes-done.txt";
/// Failed attempts for one list after which the game starts without it.
const TRIES: usize = 2;

/// What a start does with the list `id` given the note's text.
#[derive(Debug, PartialEq, Eq)]
enum Due {
    /// Made for this list already.
    Done,
    /// To make now.
    Make,
    /// Failed `TRIES` times for this list: the game starts without it.
    GaveUp,
}

/// Each attempt writes `started <id>` before it begins, `done <id>` once it ended well and `failed <id>` when the
/// precompile returned an error. Only `failed` counts towards giving up: an attempt the player closed (the window,
/// the launcher's Stop) leaves its `started` alone and is simply made again, so closing it twice never lets the game
/// start without the list (it did: two closes on a 4070, 2026-12-09).
fn due(note: &str, id: &str) -> Due {
    let mut tried = 0;
    for line in note.lines() {
        match line.split_once(' ') {
            Some(("done", x)) if x.trim() == id => return Due::Done,
            Some(("failed", x)) if x.trim() == id => tried += 1,
            _ => {}
        }
    }
    if tried >= TRIES { Due::GaveUp } else { Due::Make }
}

/// The shipped list: beside the exe, or in the source tree's `d3d12` folder a built exe sits two folders below
/// (`d3d12\target\release\leonida.exe`).
fn shipped() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let near = [dir.join(LIST), dir.join("..").join("..").join(LIST)];
    let found = near.iter().find(|p| p.is_file()).cloned();
    if found.is_none() {
        tracing::info!(beside = %dir.display(), "no shipped pipeline list ({LIST}) beside the exe or in its source tree: the first start's precompile does not apply");
    }
    found
}

/// In the cache's pipelines folder, beside the book it records: a second install with a cache of its own makes the
/// list too.
fn note_path() -> Option<PathBuf> {
    let cfg = leonida_core::Config::load().ok()?;
    Some(cfg.cache_subdir("shaders").ok()?.with_file_name("pipelines").join(MARK))
}

fn list_id(file: &Path) -> Option<String> {
    let bytes = std::fs::read(file).ok()?;
    Some(blake3::hash(&bytes).to_hex().to_string())
}

fn note(path: &Path, line: &str) {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Before the title: makes the shipped list's pipelines when this list has not been made here yet (see the module).
/// `game` is the title's executable; its folder holds `shaders.rpf`.
pub(crate) fn ensure(game: &Path) {
    let Some(list) = shipped() else { return };
    let (Some(id), Some(path)) = (list_id(&list), note_path()) else { return };
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    match due(&text, &id) {
        Due::Done => return,
        Due::GaveUp => {
            say!("The pipeline list's precompile failed twice on this PC: the game starts without it (some pipelines are made while playing).");
            return;
        }
        Due::Make => {}
    }
    say!("First start with this pipeline list: every pipeline is made now, before the game (about 30 min on an RTX 4070). It is done once.");
    let folder = game.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let archive = folder.join("shaders.rpf");
    let from = if archive.is_file() { archive } else { folder };
    // Read by the warm-up's recipes step; set before it starts its workers.
    // SAFETY: no other thread reads the environment during this step (the title has not started).
    unsafe {
        std::env::set_var("LEONIDA_PIPELINE_RECIPES", &list);
        std::env::set_var("LEONIDA_WARM_AUTO_USED", "0");
    }
    // Before anything: a crash or a closed window leaves this line, and counts as a failed attempt ([`due`]).
    note(&path, &format!("started {id}"));
    let made = crate::translate::precompile(vec![from.clone()], None)
        .and_then(|()| crate::warm::run(None, None, false, false, None, false, &[from]));
    match made {
        Ok(()) => {
            note(&path, &format!("done {id}"));
            say!("The pipeline list is made: later starts make only what is missing.");
        }
        Err(e) => {
            note(&path, &format!("failed {id}"));
            say!("The pipeline list's precompile failed ({e:#}); the next start tries again.");
        }
    }
}

/// `leonida first-start <game exe>`: the step itself, in a process of its own.
pub(crate) fn run(game: &Path) -> anyhow::Result<()> {
    ensure(game);
    Ok(())
}

/// Before the title in `run`: when the list is due, `leonida first-start` makes it in a child process and this
/// one waits. The title's process keeps its address space as the title wants it (`title_range::keep` and the
/// libraries the precompile loads would otherwise race for the same low addresses).
pub(crate) fn before_title(game: &Path) {
    // A play script that ran `leonida first-start` just before says so: one attempt a start.
    if std::env::var_os("LEONIDA_FIRST_START_TRIED").is_some() {
        return;
    }
    let Some(list) = shipped() else { return };
    let (Some(id), Some(path)) = (list_id(&list), note_path()) else { return };
    if due(&std::fs::read_to_string(&path).unwrap_or_default(), &id) != Due::Make {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    // Its lines go where this run's go: from the launcher (through the play script, which runs this same step
    // first and shows its progress in the launcher's output) they are in the launcher, never in a window of their own.
    let mut child = std::process::Command::new(exe);
    child.arg("first-start").arg(game);
    match child.status() {
        Ok(_) => {}
        Err(e) => say!("The pipeline list's precompile could not be started ({e}); the game starts without it."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_made_once_and_given_up_after_two_failures() {
        assert_eq!(due("", "a"), Due::Make);
        assert_eq!(due("done b\n", "a"), Due::Make, "another list");
        assert_eq!(due("failed a\n", "a"), Due::Make);
        assert_eq!(due("failed a\nfailed a\n", "a"), Due::GaveUp);
        assert_eq!(due("failed a\nfailed b\n", "a"), Due::Make);
        assert_eq!(due("failed a\ndone a\n", "a"), Due::Done);
        assert_eq!(due("done a\r\n", "a"), Due::Done, "a line ending of Windows");
        assert_eq!(due("nonsense\n", "a"), Due::Make);
        // An attempt that crashed or was closed leaves only its `started` line.
        assert_eq!(due("started a\n", "a"), Due::Make);
        assert_eq!(due("started a\nstarted a\n", "a"), Due::Make, "closed twice: made again");
        assert_eq!(due("started a\nstarted a\nstarted a\nfailed a\n", "a"), Due::Make, "one error");
        assert_eq!(due("started a\nfailed a\nstarted a\nfailed a\n", "a"), Due::GaveUp, "two errors");
        assert_eq!(due("started a\ndone a\n", "a"), Due::Done);
        assert_eq!(due("started b\nstarted b\n", "a"), Due::Make, "another list's attempts");
    }
}
