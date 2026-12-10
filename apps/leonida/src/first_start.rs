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
//!
//! (On this base: the shipped list is `shipped-pipelines.bin` (`crate::shipped`), and its records go into the
//! player's lists of the title's creations before the plan ([`import_shipped`]); the book `leonida warm` makes is
//! those lists, which the game also adds the pipelines it learns to. The note follows the shipped list, as here: a run
//! that learned pipelines does not make the first start due again.)

use std::path::{Path, PathBuf};

use crate::out::say;

/// The shipped list's file name.
const LIST: &str = leonida_gpu::pipeline::shipped::FILE_NAME;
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
/// (On this base: beside the exe, or in the source tree's `pipelines` folder, `crate::shipped::locate`.)
fn shipped() -> Option<PathBuf> {
    let found = crate::shipped::locate();
    if found.is_none() {
        tracing::info!("no shipped pipeline list ({LIST}) beside the exe or in its source tree: the first start's precompile does not apply");
    }
    found
}

/// The pipelines folder the game keeps for `game` (its executable), as `run` takes it (on this base:
/// `crate::run::pipelines_folder_for`).
fn pipelines_of(game: &Path) -> Option<PathBuf> {
    let cfg = leonida_core::Config::load().ok()?;
    crate::run::pipelines_folder_for(&cfg, &crate::run::title_folder(game)).ok()
}

/// In the cache's pipelines folder, beside the book it records: a second install with a cache of its own makes the
/// list too.
fn note_path(game: &Path) -> Option<PathBuf> {
    Some(pipelines_of(game)?.join(MARK))
}

/// Leonida (this base): before the plan, the shipped list's records the player's lists (in `pipelines`) lack go
/// into them, with the containers they name taken from the files of `game` (`crate::shipped::import_from`, as
/// `leonida shipped-pipelines import`): a fresh install then makes every shipped pipeline. One line said.
fn import_shipped(list: &Path, pipelines: &Path, game: &Path) {
    match crate::shipped::import_from(list, pipelines, game) {
        Ok(done) => say!("{done}"),
        Err(e) => say!("shipped pipelines: not imported ({e:#}); the first start makes what the lists hold"),
    }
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
    let (Some(id), Some(path)) = (list_id(&list), note_path(game)) else { return };
    // Leonida (this base): one first start at a time on this folder; the note is read once it is ours.
    let _held = path.parent().and_then(|dir| folder_lock(dir, true));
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
    // Read by the warm-up; set before it starts its workers. (On this base `LEONIDA_PIPELINE_RECIPES` is not set:
    // the shipped list is imported below.)
    warm_env();
    // Before anything: a crash or a closed window leaves this line alone, which does not count as a failed attempt
    // ([`due`]): that start is made again at the next one.
    note(&path, &format!("started {id}"));
    if let Some(pipelines) = path.parent() {
        import_shipped(&list, pipelines, game);
    }
    let made = crate::translate::precompile(vec![from.clone()], None)
        .and_then(|()| crate::warm::run(None, None, false, false, None, false, &[from]));
    note_end(&path, &id, made);
}

/// The note after the precompile of the list `id` ended with `made` (Leonida, this base: in a function of its own
/// for its test): `done`, `failed`, or nothing when it was interrupted ([`note_after`]).
fn note_end(path: &Path, id: &str, made: anyhow::Result<()>) {
    match (note_after(&made, crate::warm::was_interrupted()), made) {
        (Some(_), Ok(())) => {
            note(path, &format!("done {id}"));
            say!("The pipeline list is made: later starts make only what is missing.");
        }
        (Some(_), Err(e)) => {
            note(path, &format!("failed {id}"));
            say!("The pipeline list's precompile failed ({e:#}); the next start tries again.");
        }
        (None, _) => say!("The pipeline list's precompile was stopped: the next start goes on."),
    }
}

/// What `ensure` puts in the environment for the warm-up, before it starts its workers.
fn warm_env() {
    // SAFETY: no other thread reads the environment during this step (the title has not started).
    unsafe {
        std::env::set_var("LEONIDA_WARM_AUTO_USED", "0");
    }
}

/// Leonida (this base): what `leonida first-start <game>` puts in its environment before the step (`main.rs`), for
/// itself and its processes: the game's folder its pipelines folder follows (`LEONIDA_PRECOMPILE_TITLE`,
/// runtime-only).
pub(crate) fn step_env(game: &Path) {
    crate::run::precompile_for(&crate::run::title_folder(game));
}

/// Leonida (this base): the lock file that keeps one first start at a time on a pipelines folder.
const LOCK: &str = "first-start.lock";

/// Leonida (this base): the folder `dir`'s lock ([`LOCK`]), held while the returned file is open (opened shared with
/// no one; Windows closes it with the process, however it ends): a second first start on it (one a stopped launcher
/// left, or two players' starts) waits for the first (`wait`), or gets `None` (`!wait`) while it is held. `None` too
/// when the lock file cannot be made.
fn folder_lock(dir: &Path, wait: bool) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    /// Windows' ERROR_SHARING_VIOLATION: the file is open in another first start.
    const HELD: i32 = 32;
    let _ = std::fs::create_dir_all(dir);
    let open = || {
        std::fs::OpenOptions::new().create(true).write(true).truncate(false).share_mode(0).open(dir.join(LOCK))
    };
    match open() {
        Ok(file) => Some(file),
        Err(e) if e.raw_os_error() == Some(HELD) && wait => {
            say!("Another first start is making this folder's pipelines: this one waits for it.");
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                match open() {
                    Ok(file) => return Some(file),
                    Err(e) if e.raw_os_error() == Some(HELD) => {}
                    Err(_) => return None,
                }
            }
        }
        Err(_) => None,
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
/// one waits. The title's process keeps its address space as the title wants it (the libraries the precompile
/// loads would otherwise take addresses the title's image wants).
pub(crate) fn before_title(game: &Path) {
    // A play script that ran `leonida first-start` just before says so: one attempt a start.
    if std::env::var_os("LEONIDA_FIRST_START_TRIED").is_some() {
        return;
    }
    let Some(list) = shipped() else { return };
    let (Some(id), Some(path)) = (list_id(&list), note_path(game)) else { return };
    if due(&std::fs::read_to_string(&path).unwrap_or_default(), &id) != Due::Make {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    // Its lines go where this run's go: from the launcher (through the play script, which runs this same step
    // first and shows its progress in the launcher's output) they are in the launcher, never in a window of their own.
    let mut child = std::process::Command::new(exe);
    child.arg("first-start").arg(game);
    // Leonida (this base): in the job that ends it, and its processes, with this one: a launcher that ends only
    // this process (beta's Stop) ends the whole first start.
    match crate::warm::spawn_in_job(&mut child).and_then(|mut child| child.wait()) {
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

    /// Leonida (this base): on a fresh install the shipped list goes into the player's lists before the plan, so
    /// the plan holds its records: the first start makes them before the title. A record whose container the game
    /// lacks is left out by the import (`shipped-missing.txt`, looked for again when the game's files change).
    #[test]
    fn a_fresh_install_plans_the_shipped_records() {
        use crate::shipped::tests::{container, game_with, list_naming, temp_dir};
        let (in_archive, in_exe, nowhere) = (
            container(b"hand-made stand-in kept in the archive"),
            container(b"hand-made stand-in kept in the executable"),
            container(b"hand-made stand-in found nowhere"),
        );
        let game = game_with(&[&in_archive], &in_exe);
        let work = temp_dir("first-start");
        let list = work.join(leonida_gpu::pipeline::shipped::FILE_NAME);
        std::fs::write(&list, list_naming(&[&in_archive, &in_exe, &nowhere])).unwrap();
        let pipelines = work.join("pipelines");
        assert!(leonida_hle::known_pipelines::keys(&pipelines).is_empty(), "a fresh folder plans nothing");
        import_shipped(&list, &pipelines, &game.join("title.exe"));
        assert_eq!(leonida_hle::known_pipelines::keys(&pipelines).len(), 2, "the shipped records the game can make");
        assert!(pipelines.join("shipped-missing.txt").is_file(), "the one it cannot, noted");
        let _ = std::fs::remove_dir_all(&game);
        let _ = std::fs::remove_dir_all(&work);
    }

    /// Leonida (this base): one first start at a time on a pipelines folder: while one holds the folder's lock, a
    /// second gets none (it waits for it, `ensure`); once let go, the next one gets it.
    #[test]
    fn two_first_starts_do_not_run_at_once_on_one_folder() {
        let dir = std::env::temp_dir().join(format!("leonida-first-start-lock-{}", std::process::id()));
        let held = folder_lock(&dir, false).expect("the first one locks");
        assert!(folder_lock(&dir, false).is_none(), "a second one while it is held");
        drop(held);
        assert!(folder_lock(&dir, false).is_some(), "once let go");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base): after an interrupted precompile the note gets neither `done` nor `failed`, as
    /// `ensure` writes it ([`note_end`]); after one that ended well, `done`.
    #[test]
    fn the_note_after_an_interrupt_holds_no_end() {
        let _serial = crate::warm::tests::INTERRUPT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("leonida-first-start-note-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(MARK);
        crate::warm::note_interrupted(true);
        note_end(&path, "a", Ok(()));
        assert_eq!(std::fs::read_to_string(&path).unwrap_or_default(), "");
        crate::warm::note_interrupted(false);
        note_end(&path, "a", Ok(()));
        note_end(&path, "b", Err(anyhow::anyhow!("no folder")));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "done a\nfailed b\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The game's and the precompile's store process in processes of their own, as the identity tests run them:
    /// `mode` is `game` or `step`, `what` `env` (the settings the identity takes in, no device) or `identity` (the
    /// manifest's identity each loads, with a device). Its line's value.
    fn side(root: &Path, mode: &str, what: &str, extra: &[(&str, &str)]) -> String {
        let (cache, data, game) = (root.join("cache"), root.join("data"), root.join("game d\u{e9}"));
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "first_start::tests::identity_fixture", "--nocapture"])
            .env("FIRST_START_TEST_SIDE", mode)
            .env("FIRST_START_TEST_WHAT", what)
            .env("LEONIDA_CACHE_DIR", &cache)
            .env("LEONIDA_DATA_DIR", &data)
            .env("LEONIDA_GAME_DIR", &game)
            .env("LEONIDA_SHADER_REPLACE", root.join("shader-replace"))
            .env_remove("LEONIDA_PIPELINE_CACHE_DIR")
            .env_remove("LEONIDA_PANEL_COLOR")
            .env_remove("LEONIDA_FIRST_START_TRIED")
            .env_remove("LEONIDA_WARM_AUTO_USED")
            .env_remove("LEONIDA_STOP_MARKER")
            .env_remove("LEONIDA_PRECOMPILE_TITLE");
        for (key, value) in extra {
            command.env(key, value);
        }
        let out = command.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{mode}: {text}\n{}", String::from_utf8_lossy(&out.stderr));
        let found = text.lines().find_map(|l| l.strip_prefix(&format!("{what} ")));
        found.unwrap_or_else(|| panic!("{mode}: no {what} line in {text}")).trim().to_owned()
    }

    /// A folder for the sides ([`side`]): the cache, the data with a choice of the settings menu (no title manifest:
    /// the title's id is 0), the game's folder, and an empty replacement shaders' folder (`leonida.exe` has one).
    fn sides_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("leonida-identity-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["cache", "data\\00000000", "game d\u{e9}", "shader-replace"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("data").join("00000000").join("menu_style.ini"), "panel_color=petrol\n").unwrap();
        root
    }

    /// What only the precompile's processes have: the launcher's stop marker and `MANDY_LAUNCHER` (with
    /// `ensure`'s and the dispatch's own settings, which the step side sets as they do).
    fn step_extra(root: &Path) -> Vec<(&'static str, String)> {
        vec![("LEONIDA_STOP_MARKER", root.join("stop.flag").display().to_string()), ("MANDY_LAUNCHER", "1".to_owned())]
    }

    /// Leonida (this base): the settings the warm manifest's identity takes in are the same in the game (the menu's
    /// choices in its environment, the launcher's `LEONIDA_FIRST_START_TRIED`) and in the precompile's store
    /// process (the dispatch's and `ensure`'s settings, the store's own set-up), each set up by the functions the
    /// product runs; another `LEONIDA_` setting on one side splits them. No device: in every test run.
    #[test]
    fn the_game_and_the_precompile_take_the_same_settings() {
        let root = sides_root("env");
        let extra = step_extra(&root);
        let step: Vec<(&str, &str)> = extra.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let in_game = side(&root, "game", "env", &[("LEONIDA_FIRST_START_TRIED", "1")]);
        let in_step = side(&root, "step", "env", &step);
        let other = [&step[..], &[("LEONIDA_IDENTITY_TEST_SETTING", "1")]].concat();
        let other_setting = side(&root, "step", "env", &other);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(in_step, in_game, "the precompile's manifest would be another build's for the game");
        assert_ne!(other_setting, in_game, "another LEONIDA_ setting changes them: the check can fail");
    }

    /// Leonida (this base): the game and the precompile's store process load a warm manifest of one identity, or
    /// the game takes the store's manifest for another build's and describes every listed pipeline again (hard
    /// requirement). Each side runs the set-up the product runs (the game's `run::use_caches`; the store's
    /// `warm::store_set_up` after the dispatch's `step_env`) and loads the manifest as the game and the store do
    /// (`known_pipelines::load_manifest`, the host device first). A precompile process with another `LEONIDA_`
    /// setting loads another: the check can fail.
    #[test]
    #[ignore = "needs a D3D12 device: cargo test -p leonida the_game_and_the_precompile_name_the_same_manifest -- --ignored"]
    fn the_game_and_the_precompile_name_the_same_manifest() {
        let root = sides_root("device");
        let extra = step_extra(&root);
        let step: Vec<(&str, &str)> = extra.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let in_game = side(&root, "game", "identity", &[("LEONIDA_FIRST_START_TRIED", "1")]);
        let in_step = side(&root, "step", "identity", &step);
        let other = [&step[..], &[("LEONIDA_IDENTITY_TEST_SETTING", "1")]].concat();
        let other_setting = side(&root, "step", "identity", &other);
        let _ = std::fs::remove_dir_all(&root);
        assert_ne!(in_game, "none", "no manifest loaded: the host device or the blobs' folder");
        assert_eq!(in_step, in_game, "the precompile's manifest would be another build's for the game");
        assert_ne!(other_setting, in_game, "another LEONIDA_ setting changes the identity: the check can fail");
    }

    /// A side of the identity tests ([`side`]), in a process of its own: prints `<what> <value>`.
    #[test]
    fn identity_fixture() {
        // (Not `LEONIDA_` variables: those are in the identity.)
        let (Ok(mode), Ok(what)) = (std::env::var("FIRST_START_TEST_SIDE"), std::env::var("FIRST_START_TEST_WHAT")) else {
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
            "step" => {
                // `leonida first-start <game>`: the dispatch's settings, `ensure`'s, then the store process's set-up.
                step_env(&game);
                warm_env();
                crate::warm::store_set_up(&crate::warm::folder().unwrap()).unwrap();
            }
            _ => panic!("{mode}"),
        }
        match what.as_str() {
            "env" => println!("env {}", leonida_hle::known_pipelines::env_identity()),
            "identity" => {
                leonida_hle::known_pipelines::load_manifest();
                let loaded = leonida_hle::known_pipelines::manifest_identity();
                println!("identity {}", loaded.as_deref().unwrap_or("none"));
            }
            _ => panic!("{what}"),
        }
    }
}
