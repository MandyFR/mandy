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
/// (On this base: the list of the title's creations, which the game writes in its pipelines folder: it is the
/// book `leonida warm` makes.)
const LIST: &str = "created-pipelines.bin";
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
/// (On this base: the game's own list, in its pipelines folder ([`crate::warm::folder`]); no list is shipped.)
fn shipped() -> Option<PathBuf> {
    let found = crate::warm::folder().ok().map(|dir| dir.join(LIST)).filter(|p| p.is_file());
    if found.is_none() {
        tracing::info!("no pipeline list ({LIST}) in the pipelines folder yet: the first start's precompile does not apply");
    }
    found
}

/// In the cache's pipelines folder, beside the book it records: a second install with a cache of its own makes the
/// list too.
fn note_path() -> Option<PathBuf> {
    // On this base: the game's pipelines folder ([`crate::warm::folder`]).
    Some(crate::warm::folder().ok()?.join(MARK))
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
    // Read by the warm-up; set before it starts its workers. (On this base no recipes are imported: the list is
    // the book, `LEONIDA_PIPELINE_RECIPES` is not set.)
    // SAFETY: no other thread reads the environment during this step (the title has not started).
    unsafe {
        std::env::set_var("LEONIDA_WARM_AUTO_USED", "0");
    }
    // Before anything: a crash or a closed window leaves this line, and counts as a failed attempt ([`due`]).
    note(&path, &format!("started {id}"));
    let made = crate::translate::precompile(vec![from.clone()], None)
        .and_then(|()| crate::warm::run(None, None, false, false, None, false, &[from]));
    match (note_after(&made, crate::warm::was_interrupted()), made) {
        (Some(_), Ok(())) => {
            note(&path, &format!("done {id}"));
            say!("The pipeline list is made: later starts make only what is missing.");
        }
        (Some(_), Err(e)) => {
            note(&path, &format!("failed {id}"));
            say!("The pipeline list's precompile failed ({e:#}); the next start tries again.");
        }
        (None, _) => say!("The pipeline list's precompile was stopped: the next start goes on."),
    }
}

/// What the note gets after a precompile that ended with `made`: `done`, `failed`, or nothing when it was
/// interrupted (the player's stop, Ctrl+C): that attempt leaves its `started` line alone ([`due`]).
fn note_after(made: &anyhow::Result<()>, interrupted: bool) -> Option<&'static str> {
    match (interrupted, made) {
        (true, _) => None,
        (false, Ok(())) => Some("done"),
        (false, Err(_)) => Some("failed"),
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

    /// A precompile the player stopped (or one whose processes were interrupted) is noted neither `done` nor
    /// `failed`: the next start makes it again, and a stop never counts towards giving up. It used to be noted
    /// `done` when the interrupt hit only the workers (the warm-up then returned well).
    #[test]
    fn an_interrupted_precompile_is_noted_neither_done_nor_failed() {
        let well: anyhow::Result<()> = Ok(());
        let badly: anyhow::Result<()> = Err(anyhow::anyhow!("no folder"));
        assert_eq!(note_after(&well, false), Some("done"));
        assert_eq!(note_after(&well, true), None);
        assert_eq!(note_after(&badly, false), Some("failed"));
        assert_eq!(note_after(&badly, true), None);
    }

    /// Leonida (this base): the game and the precompile before it compute the same warm manifest identity, or the
    /// game takes the precompile's manifest for another build's and every pipeline it lists is described again
    /// (hard requirement). Each side runs in a process of its own, set up as in `leonida run` (the settings menu's
    /// choices put in the environment, then the caches: `run::use_caches`) and as in the precompile's processes
    /// (`leonida first-start` and `leonida warm` put the same choices in theirs, `run::menu_env`; then the set-up
    /// of `warm::store_these`, the process that writes the manifest), each with what only it has: the launcher's
    /// `LEONIDA_FIRST_START_TRIED` in the game; `LEONIDA_WARM_AUTO_USED=0`, `LEONIDA_STOP_MARKER` and
    /// `MANDY_LAUNCHER` in the precompile. A precompile process without the menu's choices names another
    /// identity: the check can fail.
    #[test]
    #[ignore = "needs a D3D12 device: cargo test -p leonida the_game_and_the_precompile_name_the_same_manifest -- --ignored"]
    fn the_game_and_the_precompile_name_the_same_manifest() {
        let root = std::env::temp_dir().join(format!("leonida-identity-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (cache, data, game) = (root.join("cache"), root.join("data"), root.join("game d\u{e9}"));
        // The replacement shaders' folder `leonida.exe` has beside it (empty here).
        let replace = root.join("shader-replace");
        for dir in [&cache, &data.join("00000000"), &game, &replace] {
            std::fs::create_dir_all(dir).unwrap();
        }
        // A choice of the settings menu (no title manifest in `game`: the title's id is 0).
        std::fs::write(data.join("00000000").join("menu_style.ini"), "panel_color=petrol\n").unwrap();
        let side = |mode: &str, extra: &[(&str, &str)]| -> String {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command
                .args(["--exact", "first_start::tests::identity_fixture", "--nocapture"])
                .env("FIRST_START_TEST_SIDE", mode)
                .env("LEONIDA_CACHE_DIR", &cache)
                .env("LEONIDA_DATA_DIR", &data)
                .env("LEONIDA_GAME_DIR", &game)
                .env("LEONIDA_SHADER_REPLACE", &replace)
                .env_remove("LEONIDA_PIPELINE_CACHE_DIR")
                .env_remove("LEONIDA_PANEL_COLOR")
                .env_remove("LEONIDA_FIRST_START_TRIED")
                .env_remove("LEONIDA_WARM_AUTO_USED")
                .env_remove("LEONIDA_STOP_MARKER");
            for (key, value) in extra {
                command.env(key, value);
            }
            let out = command.output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{mode}: {text}\n{}", String::from_utf8_lossy(&out.stderr));
            let found = text.lines().find_map(|l| l.strip_prefix("identity "));
            found.unwrap_or_else(|| panic!("{mode}: no identity line in {text}")).trim().to_owned()
        };
        let marker = root.join("stop.flag");
        let marker = marker.to_str().unwrap();
        let step = [("LEONIDA_WARM_AUTO_USED", "0"), ("LEONIDA_STOP_MARKER", marker), ("MANDY_LAUNCHER", "1")];
        let in_game = side("game", &[("LEONIDA_FIRST_START_TRIED", "1")]);
        let in_step = side("step", &step);
        let without_menu = side("step-without-menu", &step);
        let _ = std::fs::remove_dir_all(&root);
        assert_ne!(in_game, "0".repeat(16), "no identity: the executable or the blobs' folder");
        assert_eq!(in_step, in_game, "the precompile's manifest would be another build's for the game");
        assert_ne!(without_menu, in_game, "the menu's choices are in the identity: without them it differs");
    }

    /// A side of [`the_game_and_the_precompile_name_the_same_manifest`], in a process of its own: prints
    /// `identity <first 16 hex>` (`known_pipelines::fingerprint`).
    #[test]
    fn identity_fixture() {
        // (Not a `LEONIDA_` variable: those are in the identity.)
        let Ok(mode) = std::env::var("FIRST_START_TEST_SIDE") else {
            return;
        };
        // As `main` does first in every `leonida.exe` process: the D3D12 runtime asked for, and the log (on stderr:
        // the test shows it when a side fails).
        crate::agility::choose();
        leonida_core::logging::init();
        let game = PathBuf::from(std::env::var_os("LEONIDA_GAME_DIR").unwrap()).join("title.exe");
        let cfg = leonida_core::Config::load().unwrap();
        match mode.as_str() {
            "game" => {
                // `leonida run`'s order: the menu's choices, then the caches.
                let _ = crate::run::menu_choices(&game, None, None);
                let settings = crate::run::settings_path(&cfg, game.parent().unwrap());
                crate::run::use_caches(&cfg, &settings).unwrap();
            }
            "step" | "step-without-menu" => {
                if mode == "step" {
                    crate::run::menu_env(Some(&game));
                }
                // `warm::store_these`'s set-up.
                let dir = crate::warm::folder().unwrap();
                leonida_hle::known_pipelines::use_library(dir);
                leonida_hle::known_pipelines::use_translations(cfg.cache_subdir("shaders").unwrap());
            }
            _ => panic!("{mode}"),
        }
        println!("identity {}", leonida_hle::known_pipelines::fingerprint());
    }
}
