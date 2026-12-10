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
//! those lists, which the game also adds the pipelines it learns to. The note follows the shipped list and this
//! build's warm manifest identity (with no blobs folder, the list alone, as here): a run that learned pipelines does
//! not make the first start due again, a new build, driver or translation setting does ([`due_now`]): after a new
//! build every listed pipeline is described again and only one whose blob changed is compiled; a new driver has a
//! blobs folder of its own, empty, and the whole list is compiled again (Mandy's precompile also made it again then:
//! its marks followed the driver). A precompile that left pipelines unmade or not kept is noted `failed`.
//! `run` starts the step at every start with a shipped list; its own process finds whether it is due.)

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
    ensure_with(game, &list, &mut Real);
}

/// Leonida (this base): what the first start does, step by step, apart from its notes, its lock and its settings
/// ([`ensure_with`]): the product's ([`Real`]), or a test's, which sees the lock, the order and the folder each step
/// runs with.
pub(crate) trait Steps {
    /// After the precompile's set-up for `pipelines`: this build's identity, which the note's id follows.
    fn identity(&mut self, pipelines: &Path) -> anyhow::Result<String>;
    /// After the identity: whether this device keeps pipeline blobs in a folder (none with
    /// `LEONIDA_PIPELINE_BLOBS=0`, or with no adapter or driver identity: then nothing made is kept for a build).
    fn blobs_folder(&mut self) -> bool;
    /// Whether what was made for this build (`identity`) in `pipelines` is kept: its warm manifest is on disk, or
    /// none is to be kept ([`crate::warm::no_manifest_to_keep`]).
    fn kept(&mut self, pipelines: &Path, identity: &str) -> bool;
    /// The shipped list (`list`) into the player's lists in `pipelines` ([`import_shipped`]).
    fn import(&mut self, list: &Path, pipelines: &Path, game: &Path);
    /// The shaders of `from` translated, then the pipelines made (`leonida warm`).
    fn make(&mut self, from: PathBuf) -> anyhow::Result<()>;
}

/// The first start's own steps.
struct Real;

impl Steps for Real {
    fn identity(&mut self, pipelines: &Path) -> anyhow::Result<String> {
        // The identity of this build's warm manifest (the driver, the translation, the blobs' folder), set up as
        // the store sets it up.
        crate::warm::store_set_up(pipelines)?;
        Ok(leonida_hle::known_pipelines::fingerprint())
    }

    fn blobs_folder(&mut self) -> bool {
        leonida_hle::known_pipelines::blobs_folder()
    }

    fn kept(&mut self, pipelines: &Path, identity: &str) -> bool {
        // (Asked first: no device needed for it.)
        crate::warm::no_manifest_to_keep(pipelines, identity)
            || leonida_hle::known_pipelines::kept_for_this_build()
    }

    fn import(&mut self, list: &Path, pipelines: &Path, game: &Path) {
        import_shipped(list, pipelines, game);
    }

    fn make(&mut self, from: PathBuf) -> anyhow::Result<()> {
        crate::translate::precompile(vec![from.clone()], None)
            .and_then(|()| crate::warm::run(None, None, false, false, None, false, &[from]))
    }
}

/// [`ensure`] for the shipped list `list`, its steps done by `steps`.
fn ensure_with(game: &Path, list: &Path, steps: &mut impl Steps) {
    let began = std::time::Instant::now();
    // Leonida (this base): the game's folder its pipelines folder follows, for this process and its processes, before
    // anything reads it.
    step_env(game);
    let (Some(list_hash), Some(path)) = (list_id(list), note_path(game)) else {
        return;
    };
    let Some(pipelines) = path.parent().map(Path::to_path_buf) else {
        return;
    };
    // Leonida (this base): one first start at a time on this folder; the note is read once it is ours.
    let _held = folder_lock(&pipelines, true);
    // Leonida (this base): the list is made for this build and driver: the note's id also follows the identity of
    // this build's warm manifest.
    let identity = match steps.identity(&pipelines) {
        Ok(identity) => identity,
        Err(e) => {
            say!(
                "The pipeline list's precompile could not be set up ({e:#}); the game starts without it."
            );
            return;
        }
    };
    // Leonida (this base): with no blobs folder nothing made is kept for a build (no blob, no manifest): the note's
    // id is the list's alone, as Mandy's, and the list is made once.
    let blobs = steps.blobs_folder();
    let id = if blobs {
        format!("{list_hash}-{identity}")
    } else {
        list_hash.clone()
    };
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    match due_now(&text, &id, || !blobs || steps.kept(&pipelines, &identity)) {
        Due::Done => {
            say!("{NOTHING_DUE} ({} ms)", began.elapsed().as_millis());
            return;
        }
        Due::GaveUp => {
            say!("The pipeline list's precompile failed twice on this PC: the game starts without it (some pipelines are made while playing).");
            return;
        }
        Due::Make => {}
    }
    if made_for_another_build(&text, &list_hash) {
        say!("{MADE_AGAIN}");
    } else {
        say!("First start with this pipeline list: every pipeline is made now, before the game (about 30 min on an RTX 4070). It is done once.");
    }
    let folder = game.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let archive = folder.join("shaders.rpf");
    let from = if archive.is_file() { archive } else { folder };
    // Read by the warm-up; set before it starts its workers. (On this base `LEONIDA_PIPELINE_RECIPES` is not set:
    // the shipped list is imported below.)
    warm_env();
    // Before anything: a crash or a closed window leaves this line alone, which does not count as a failed attempt
    // ([`due`]): that start is made again at the next one.
    note(&path, &format!("started {id}"));
    steps.import(list, &pipelines, game);
    let made = steps.make(from);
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

/// Leonida (this base): [`due`] for the list's precompile for this build (`id`: the list's and this build's warm
/// manifest identity): done only while what was made is kept (`kept`, looked at only then: this build's manifest on
/// disk, or none to keep). With the blobs folder deleted the list is made again whole; with only the manifest deleted
/// the marks plan nothing and the store describes every listed pipeline again to write it. A new build's id is
/// another: every listed pipeline is described again in the processes, and only one whose blob changed is compiled.
/// A new driver's id is another too, and its blobs folder (one per card and driver) is empty: the whole list is
/// compiled again.
fn due_now(note: &str, id: &str, kept: impl FnOnce() -> bool) -> Due {
    match due(note, id) {
        Due::Done if !kept() => Due::Make,
        due => due,
    }
}

/// Leonida (this base): what a start says when nothing is due, with the milliseconds its check took (`pipelines: ... (N
/// ms)`). It begins with `pipelines:`, the lines of the step beta's launcher is to show as they are under PLAY.
const NOTHING_DUE: &str = "pipelines: the list was made before, nothing to make";

/// Leonida (this base): what the step says when the list was made here before ([`made_for_another_build`]). It begins
/// as the first start's lines beta's launcher shows under PLAY (`launcher/src-tauri/src/process.rs`,
/// `first_start_note`).
const MADE_AGAIN: &str = "The pipeline list's precompile runs again (made here for another build or driver, or this build's blobs or manifest are gone): the list is gone over before the game, and only a pipeline without its blob is compiled.";

/// Leonida (this base): whether the note says the list `list_hash` was made here before (for another build or driver,
/// or for this one, its blobs or manifest gone since).
fn made_for_another_build(note: &str, list_hash: &str) -> bool {
    let made = format!("{list_hash}-");
    note.lines().any(|l| {
        l.strip_prefix("done ")
            .is_some_and(|id| id.starts_with(&made))
    })
}

/// What `ensure` puts in the environment for the warm-up, before it starts its workers.
fn warm_env() {
    // SAFETY: no other thread reads the environment during this step (the title has not started).
    unsafe {
        std::env::set_var("LEONIDA_WARM_AUTO_USED", "0");
    }
}

/// Leonida (this base): what `leonida first-start <game>` puts in its environment before the step ([`ensure_with`]),
/// for itself and its processes: the game's folder its pipelines folder follows (`LEONIDA_PRECOMPILE_TITLE`,
/// runtime-only).
fn step_env(game: &Path) {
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
/// one waits. (On this base the child is started at each start with a shipped list, and finds whether it is due.)
/// The title's process keeps its address space as the title wants it (the libraries the precompile
/// loads would otherwise take addresses the title's image wants).
pub(crate) fn before_title(game: &Path, tried: bool) {
    before_title_with(game, tried, shipped);
}

/// [`before_title`] with the shipped list found by `list`.
fn before_title_with(game: &Path, tried: bool, list: impl FnOnce() -> Option<PathBuf>) {
    // A play script that ran `leonida first-start` just before says so: one attempt a start.
    // (On this base on `run`'s command line, `--first-start-tried`: Mandy's `LEONIDA_FIRST_START_TRIED` is not read,
    // as one left in the player's environment, which a `.bat` launcher inherits, skipped the step at every start.)
    if tried {
        return;
    }
    // (On this base: whether the list is due depends on this build's identity, which needs the device: the step's
    // own process decides, at once when everything is there, `ensure`.)
    if list().is_none() {
        return;
    }
    start_and_wait(game);
}

/// `leonida first-start <game>` in a process of its own, waited for.
fn start_and_wait(game: &Path) {
    let Ok(exe) = std::env::current_exe() else { return };
    // Its lines go where this run's go: from the launcher (through the play script, which runs this same step
    // first and shows its progress in the launcher's output) they are in the launcher, never in a window of their own.
    let mut child = std::process::Command::new(exe);
    child.arg("first-start").arg(game);
    // Leonida (this base): in the job that ends it, and its processes, with this one: a launcher that ends only
    // this process (beta's Stop) ends the whole first start.
    let started = crate::warm::spawn_in_job(&mut child);
    #[cfg(test)]
    crate::warm::tests::note_started(&started);
    match started.and_then(|mut child| child.wait()) {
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

    /// Leonida (this base): the list is made again for a build or a driver whose blobs are not there yet (the note's
    /// id follows this build's warm manifest identity), and when this build's manifest is gone; a list made for this
    /// build with its manifest on disk is passed over at once, the manifest's look not even taken while not done.
    #[test]
    fn a_new_build_or_driver_makes_the_list_again() {
        let note = "started L-a\ndone L-a\n";
        assert_eq!(
            due_now(note, "L-a", || true),
            Due::Done,
            "this build, its manifest there"
        );
        assert_eq!(
            due_now(note, "L-b", || true),
            Due::Make,
            "another build or driver"
        );
        assert_eq!(
            due_now(note, "L-a", || false),
            Due::Make,
            "this build's manifest gone"
        );
        assert_eq!(due_now("", "L-a", || panic!("not looked at")), Due::Make);
        assert_eq!(
            due_now("failed L-a\nfailed L-a\n", "L-a", || panic!(
                "not looked at"
            )),
            Due::GaveUp
        );
        assert!(made_for_another_build(note, "L"));
        assert!(!made_for_another_build("", "L"));
    }

    /// Leonida (this base): the first start's process is started in this process's job, by the call `before_title`
    /// makes: a launcher that ends `run` ends it and its processes. (Here it is this test program, which runs no test
    /// on `first-start <name>`.)
    #[test]
    fn the_first_start_is_started_in_the_job() {
        let _ = crate::warm::tests::started_in_job();
        start_and_wait(Path::new("no_test_is_named_so"));
        assert_eq!(crate::warm::tests::started_in_job(), vec![true]);
    }

    /// Leonida (this base): the first start's steps, as `ensure` runs them (in a process of its own: it sets the
    /// first start's settings): each under the folder's lock, in the pipelines folder of the game given (not
    /// `LEONIDA_GAME_DIR`'s); the shipped list imported before the pipelines are made; nothing but the identity and
    /// the manifest's look when the list is made for this build; all of it again for another build or driver.
    #[test]
    fn the_first_start_locks_imports_then_makes_for_each_build() {
        let root = sides_root("steps");
        let said = side(&root, "steps", "steps", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let (steps, note) = said.split_once('#').unwrap();
        let made = "identity+locked+folder,import+locked,make+locked";
        assert_eq!(steps, format!("{made}|identity+locked+folder,kept|{made}"));
        assert_eq!(note, "started L-B1;done L-B1;started L-B2;done L-B2");
    }

    /// Leonida (this base): a start that finds nothing due says so in one line, `pipelines: ... (N ms)` (the lines of
    /// the step beta's launcher is to show as they are under PLAY begin with `pipelines:`): the next start of the same
    /// build (the second of three) says it, the starts that make the list do not.
    #[test]
    fn a_start_with_nothing_to_make_says_so() {
        let root = sides_root("nothing-due");
        let text = side_output(&root, "steps", "steps", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let said: Vec<&str> = text
            .lines()
            .filter(|l| l.starts_with("pipelines: the list was made before, nothing to make ("))
            .collect();
        assert_eq!(said.len(), 1, "{text}");
        let ms = said[0]
            .strip_prefix("pipelines: the list was made before, nothing to make (")
            .and_then(|rest| rest.strip_suffix(" ms)"));
        assert!(
            ms.is_some_and(|ms| ms.parse::<u64>().is_ok()),
            "{}",
            said[0]
        );
    }

    /// Leonida (this base): a start that makes the list says the first start's line when the list was never made
    /// here, and the line for a list made again when it was made for another build (the third of three starts):
    /// beta's launcher shows both under PLAY.
    #[test]
    fn a_start_says_whether_the_list_was_made_here_before() {
        let root = sides_root("lines");
        let text = side_output(&root, "steps", "steps", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let said: Vec<&str> = text
            .lines()
            .filter(|l| {
                l.starts_with("First start with this pipeline list") || l.starts_with(MADE_AGAIN)
            })
            .collect();
        assert_eq!(said.len(), 2, "{text}");
        assert!(
            said[0].starts_with("First start with this pipeline list"),
            "{text}"
        );
        assert_eq!(said[1], MADE_AGAIN);
    }

    /// Leonida (this base): the store process makes the pipelines it is given on as many threads as the precompile
    /// has processes, within the PC's memory ([`crate::warm::default_jobs`]), as its set-up returns them.
    #[test]
    fn the_store_takes_as_many_threads_as_the_precompile_has_processes() {
        let root = sides_root("store-threads");
        let said = side(&root, "store-threads", "threads", &[]);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(said, crate::warm::default_jobs(None).to_string());
    }

    /// Leonida (this base): only `run`'s own `--first-start-tried` keeps it from starting the first start before the
    /// title: a `LEONIDA_FIRST_START_TRIED` left in the environment (a `.bat` launcher inherits the player's) skipped
    /// it at every start.
    #[test]
    fn only_runs_own_flag_skips_the_first_start() {
        let root = sides_root("tried");
        let said = side(
            &root,
            "before-title",
            "started",
            &[("LEONIDA_FIRST_START_TRIED", "1")],
        );
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(said, "1 0", "processes started without, then with the flag");
    }

    /// Leonida (this base): a list made for this build counts as kept, though no manifest of it is on disk, when none
    /// is to be kept: the manifest switched off (`LEONIDA_WARM_MANIFEST=0`), the store switched off
    /// (`LEONIDA_WARM_LIBRARY=0`), or the store given up for this build (failed twice, `library-failed.txt`). It ran
    /// again at every start. One failure of the store, or none of these, keeps the manifest's look.
    #[test]
    fn with_no_manifest_to_keep_a_made_list_is_kept() {
        let root = sides_root("kept");
        let dir = root.join("kept");
        std::fs::create_dir_all(&dir).unwrap();
        let fingerprint = "00000000000000aa";
        let kept = |extra: &[(&str, &str)]| side(&root, "kept", "kept", extra);
        let nothing_set = kept(&[]);
        let manifest_off = kept(&[("LEONIDA_WARM_MANIFEST", "0")]);
        let store_off = kept(&[("LEONIDA_WARM_LIBRARY", "0")]);
        let failed = dir.join("library-failed.txt");
        std::fs::write(&failed, format!("{fingerprint} exit code: 0xc0000005\n")).unwrap();
        let failed_once = kept(&[]);
        std::fs::write(
            &failed,
            format!("{fingerprint} exit code: 0xc0000005\n{fingerprint} exit code: 0xc0000005\n"),
        )
        .unwrap();
        let gave_up = kept(&[]);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(nothing_set, "0 -");
        assert_eq!(failed_once, "0 -");
        assert_eq!(manifest_off, "1 1");
        assert_eq!(store_off, "1 1");
        assert_eq!(gave_up, "1 1");
    }

    /// Leonida (this base): with the manifest switched off (`LEONIDA_WARM_MANIFEST=0`) the store names nothing it
    /// keeps, by design: as `warm::store_as_blobs` counts after its process, a store that ended well leaves none
    /// unkept, so the precompile fails no first start (each would be noted `failed`, and the list given up after two);
    /// one that did not end well still leaves all of them. Set up as `warm::run` sets up its folder. No device: with
    /// the manifest off the blobs folder is not asked.
    #[test]
    fn with_the_manifest_off_what_the_store_did_not_name_fails_no_precompile() {
        let root = sides_root("manifest-off");
        let said = side(
            &root,
            "store-count",
            "unkept",
            &[
                ("LEONIDA_WARM_MANIFEST", "0"),
                ("LEONIDA_WARM_DONE_ALL", "0"),
            ],
        );
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            said, "0 10",
            "of 10 given, none kept: after a store that ended well, then one that did not"
        );
    }

    /// Leonida (this base): with no blobs folder (`LEONIDA_PIPELINE_BLOBS=0`, or no adapter or driver identity)
    /// nothing the first start makes is kept for a build, so this build's manifest is never on disk: the list is
    /// made once, as Mandy's (`done <list>`, the list's hash alone), and the next start asks nothing but the
    /// identity (not the manifest's look, which never holds there). It ran again at every start.
    #[test]
    fn with_no_blobs_folder_the_list_is_made_once() {
        let root = sides_root("no-blobs");
        let said = side(&root, "no-blobs", "steps", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let (steps, note) = said.split_once('#').unwrap();
        assert_eq!(
            steps,
            "identity+locked+folder,import+locked,make+locked|identity+locked+folder"
        );
        assert_eq!(note, "started L;done L");
    }

    /// Leonida (this base): a start whose note holds two failures for this list and build (`failed <id>` twice) gives
    /// up, as `ensure` runs it: nothing asked but the identity (no import, no pipelines made, the manifest's look not
    /// taken), nothing noted, and the "failed twice" line said, not the line of a start with nothing to make.
    #[test]
    fn a_start_after_two_failures_makes_nothing_and_says_so() {
        let root = sides_root("gave-up");
        let text = side_output(&root, "gave-up", "steps", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let said = text
            .lines()
            .find_map(|l| l.strip_prefix("steps "))
            .unwrap_or_else(|| panic!("{text}"));
        assert_eq!(
            said.trim(),
            "identity+locked+folder#failed L-B1;failed L-B1",
            "{text}"
        );
        let gave_up = text
            .lines()
            .filter(|l| l.starts_with("The pipeline list's precompile failed twice on this PC"))
            .count();
        assert_eq!(gave_up, 1, "{text}");
        assert!(!text.lines().any(|l| l.starts_with(NOTHING_DUE)), "{text}");
    }

    /// A first start's steps that note what they are asked, and how ([`ensure_with`]).
    struct Noted {
        /// What the identity is.
        identity: &'static str,
        /// Whether the device keeps blobs in a folder; this build's manifest is on disk once asked only with one.
        blobs: bool,
        /// The steps asked, each with `+locked` when the folder's lock was held, `+folder` when the precompile's
        /// folder was the one given.
        asked: Vec<String>,
    }

    impl Noted {
        fn note(&mut self, step: &str, pipelines: &Path, folder: bool) {
            let mut line = step.to_owned();
            if folder_lock(pipelines, false).is_none() {
                line.push_str("+locked");
            }
            if folder && crate::warm::folder().ok().as_deref() == Some(pipelines) {
                line.push_str("+folder");
            }
            self.asked.push(line);
        }
    }

    impl Steps for Noted {
        fn identity(&mut self, pipelines: &Path) -> anyhow::Result<String> {
            self.note("identity", pipelines, true);
            Ok(self.identity.to_owned())
        }
        fn blobs_folder(&mut self) -> bool {
            self.blobs
        }
        fn kept(&mut self, _pipelines: &Path, _identity: &str) -> bool {
            self.asked.push("kept".to_owned());
            self.blobs
        }
        fn import(&mut self, _list: &Path, pipelines: &Path, _game: &Path) {
            self.note("import", pipelines, false);
        }
        fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
            let pipelines = crate::warm::folder()?;
            self.note("make", &pipelines, false);
            Ok(())
        }
    }

    /// Leonida (this base): the line said when the list is made again begins as the first start's lines beta's
    /// launcher shows under PLAY.
    #[test]
    fn the_line_for_a_list_made_again_is_one_the_launcher_shows() {
        assert!(MADE_AGAIN.starts_with("The pipeline list's precompile"), "{MADE_AGAIN}");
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

    /// Leonida (this base): a precompile that left pipelines unmade or not kept by the store is noted `failed`, not
    /// `done`: the next start tries again, and after two such ends for this list and build the game starts without
    /// it (Mandy's `due`, `TRIES = 2`). It was noted `done`, and that held for this build.
    #[test]
    fn a_precompile_that_left_pipelines_unmade_is_tried_again_twice() {
        let _serial = crate::warm::tests::INTERRUPT_TESTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::warm::note_interrupted(false);
        let dir =
            std::env::temp_dir().join(format!("leonida-first-start-unmade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(MARK);
        let read = || std::fs::read_to_string(&path).unwrap_or_default();
        note_end(&path, "a", crate::warm::ended(4, 0));
        assert_eq!(
            due(&read(), "a"),
            Due::Make,
            "workers stopped with 4 pipelines unmade"
        );
        note_end(&path, "a", crate::warm::ended(0, 3));
        assert_eq!(
            due(&read(), "a"),
            Due::GaveUp,
            "then 3 the store did not keep"
        );
        note_end(&path, "b", crate::warm::ended(0, 0));
        assert_eq!(due(&read(), "b"), Due::Done);
        assert_eq!(read(), "failed a\nfailed a\ndone b\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The game's and the precompile's store process in processes of their own, as the identity tests run them:
    /// `mode` is `game` or `step`, `what` `env` (the settings the identity takes in, no device) or `identity` (the
    /// manifest's identity each loads, with a device). Its line's value.
    fn side(root: &Path, mode: &str, what: &str, extra: &[(&str, &str)]) -> String {
        let text = side_output(root, mode, what, extra);
        let found = text
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{what} ")));
        found
            .unwrap_or_else(|| panic!("{mode}: no {what} line in {text}"))
            .trim()
            .to_owned()
    }

    /// What a side ([`side`]) wrote on its standard output, whole.
    fn side_output(root: &Path, mode: &str, what: &str, extra: &[(&str, &str)]) -> String {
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
            .env_remove("LEONIDA_PRECOMPILE_TITLE")
            .env_remove("LEONIDA_WARM_MANIFEST")
            .env_remove("LEONIDA_WARM_LIBRARY");
        for (key, value) in extra {
            command.env(key, value);
        }
        let out = command.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{mode}: {text}\n{}", String::from_utf8_lossy(&out.stderr));
        text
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
        // The game the first start is given: not `LEONIDA_GAME_DIR`'s, with an id and a pipelines folder of its own.
        std::fs::create_dir_all(root.join("title")).unwrap();
        std::fs::create_dir_all(root.join("data").join("1234ABCD")).unwrap();
        std::fs::write(
            root.join("title").join("MicrosoftGame.config"),
            "<Game><TitleId>1234ABCD</TitleId></Game>",
        )
        .unwrap();
        let chosen = root.join("chosen pipelines");
        std::fs::write(
            root.join("data").join("1234ABCD").join("settings.ini"),
            format!("[layer]\npipeline_cache_dir = {}\n", chosen.display()),
        )
        .unwrap();
        std::fs::write(root.join("list.bin"), b"a shipped list").unwrap();
        root
    }

    /// What only the precompile's processes have: the launcher's stop marker and `MANDY_LAUNCHER` (with
    /// `ensure`'s and the dispatch's own settings, which the step side sets as they do).
    fn step_extra(root: &Path) -> Vec<(&'static str, String)> {
        vec![("LEONIDA_STOP_MARKER", root.join("stop.flag").display().to_string()), ("MANDY_LAUNCHER", "1".to_owned())]
    }

    /// Leonida (this base): the settings the warm manifest's identity takes in are the same in the game (the menu's
    /// choices in its environment, a `LEONIDA_FIRST_START_TRIED` left in it) and in the precompile's store
    /// process (the dispatch's and `ensure`'s settings, the store's own set-up), each set up by the functions the
    /// product runs, and whatever other variable no pipeline follows from one side has; a setting pipelines
    /// follow from (`LEONIDA_LEAVE_OUT`) on one side splits them. No device: in every test run.
    #[test]
    fn the_game_and_the_precompile_take_the_same_settings() {
        let root = sides_root("env");
        let extra = step_extra(&root);
        let step: Vec<(&str, &str)> = extra.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let in_game = side(&root, "game", "env", &[("LEONIDA_FIRST_START_TRIED", "1")]);
        let in_step = side(&root, "step", "env", &step);
        let unrelated = [&step[..], &[("LEONIDA_BENCH_MAX_MINUTES", "5"), ("LEONIDA_IDENTITY_TEST_SETTING", "1")]].concat();
        let unrelated_setting = side(&root, "step", "env", &unrelated);
        let other = [&step[..], &[("LEONIDA_LEAVE_OUT", "0123456789abcdef")]].concat();
        let other_setting = side(&root, "step", "env", &other);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(in_step, in_game, "the precompile's manifest would be another build's for the game");
        assert_eq!(unrelated_setting, in_game, "a variable no pipeline follows from split them");
        assert_ne!(other_setting, in_game, "a setting pipelines follow from changes them: the check can fail");
    }

    /// Leonida (this base): launches one after the other, each in a process of its own, as `leonida first-start`
    /// runs them, the note's id following the settings the identity takes in (the device's parts, the same for
    /// each, left out: no device). A second start that differs from the first only by variables no pipeline follows
    /// from (`LEONIDA_BENCH_MAX_MINUTES`, `LEONIDA_MODS`, `LEONIDA_LANGUAGE`, one added later) has nothing to make;
    /// a third with a setting pipelines follow from (`LEONIDA_LEAVE_OUT`) makes the list again. On an RTX 4070 the
    /// second start made all 93,562 pipelines again (2026-12-10).
    #[test]
    fn a_start_with_only_an_unrelated_variable_changed_makes_nothing() {
        let root = sides_root("unrelated");
        let start = |extra: &[(&str, &str)]| {
            let text = side_output(&root, "env-steps", "env-steps", extra);
            let identity = text
                .lines()
                .find_map(|l| l.strip_prefix("env-steps "))
                .map(str::to_owned);
            (text, identity.unwrap_or_default())
        };
        let (first, first_id) = start(&[("LEONIDA_BENCH_MAX_MINUTES", "5")]);
        let (second, second_id) = start(&[
            ("LEONIDA_BENCH_MAX_MINUTES", "10"),
            ("LEONIDA_MODS", "benchmark"),
            ("LEONIDA_LANGUAGE", "fr"),
            ("LEONIDA_SOMETHING_NEW", "1"),
        ]);
        let (third, third_id) = start(&[("LEONIDA_LEAVE_OUT", "0123456789abcdef")]);
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            first.contains("First start with this pipeline list"),
            "{first}"
        );
        assert_eq!(second_id, first_id, "{second}");
        assert!(second.contains(NOTHING_DUE), "{second}");
        assert_ne!(third_id, first_id, "{third}");
        assert!(third.contains(MADE_AGAIN), "{third}");
    }

    /// The first start's steps with the note's id following the settings the identity takes in
    /// (`known_pipelines::env_identity`, what [`Real`]'s identity takes from the environment), the pipelines made
    /// at once. It keeps the id it gave.
    struct EnvIdentity(Option<String>);

    impl Steps for EnvIdentity {
        fn identity(&mut self, _pipelines: &Path) -> anyhow::Result<String> {
            let identity = leonida_hle::known_pipelines::env_identity()[..16].to_owned();
            self.0 = Some(identity.clone());
            Ok(identity)
        }
        fn blobs_folder(&mut self) -> bool {
            true
        }
        fn kept(&mut self, _pipelines: &Path, _identity: &str) -> bool {
            true
        }
        fn import(&mut self, _list: &Path, _pipelines: &Path, _game: &Path) {}
        fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
            Ok(())
        }
    }

    /// Leonida (this base): the game and the precompile's store process load a warm manifest of one identity, or
    /// the game takes the store's manifest for another build's and describes every listed pipeline again (hard
    /// requirement). Each side runs the set-up the product runs (the game's `run::use_caches`; the store's
    /// `warm::store_set_up` after the dispatch's `step_env`) and loads the manifest as the game and the store do
    /// (`known_pipelines::load_manifest`, the host device first). A precompile process with another variable no
    /// pipeline follows from loads the same; one with a setting pipelines follow from loads another: the check can
    /// fail.
    #[test]
    #[ignore = "needs a D3D12 device: cargo test -p leonida the_game_and_the_precompile_name_the_same_manifest -- --ignored"]
    fn the_game_and_the_precompile_name_the_same_manifest() {
        let root = sides_root("device");
        let extra = step_extra(&root);
        let step: Vec<(&str, &str)> = extra.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let in_game = side(&root, "game", "identity", &[("LEONIDA_FIRST_START_TRIED", "1")]);
        let in_step = side(&root, "step", "identity", &step);
        let unrelated = [&step[..], &[("LEONIDA_BENCH_MAX_MINUTES", "5"), ("LEONIDA_MODS", "benchmark")]].concat();
        let unrelated_setting = side(&root, "step", "identity", &unrelated);
        let other = [&step[..], &[("LEONIDA_LEAVE_OUT", "0123456789abcdef")]].concat();
        let other_setting = side(&root, "step", "identity", &other);
        let _ = std::fs::remove_dir_all(&root);
        assert_ne!(in_game, "none", "no manifest loaded: the host device or the blobs' folder");
        assert_eq!(in_step, in_game, "the precompile's manifest would be another build's for the game");
        assert_eq!(unrelated_setting, in_game, "a variable no pipeline follows from changed the identity");
        assert_ne!(other_setting, in_game, "a setting pipelines follow from changes the identity: the check can fail");
    }

    /// Leonida (this base): with the blobs switched off (`LEONIDA_PIPELINE_BLOBS=0`) the device has no blobs folder,
    /// as the first start's own step asks it ([`Real`]): the note's id is the list's hash alone, and the list is made
    /// once (the next start finds it done, and asks nothing more).
    #[test]
    #[ignore = "needs a D3D12 device: cargo test -p leonida with_the_blobs_off_the_list_alone_is_made_once -- --ignored"]
    fn with_the_blobs_off_the_list_alone_is_made_once() {
        let root = sides_root("blobs-off");
        let said = side(&root, "real", "note", &[("LEONIDA_PIPELINE_BLOBS", "0")]);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(said, "0#started L;done L", "no blobs folder, then the note");
    }

    /// Leonida (this base): a precompile (`leonida warm`, as the first start runs it) that left planned pipelines
    /// unmade, or that its store did not keep, ends with an error that counts them: the first start then notes
    /// `failed`. Two listed pipelines, the blobs off (the marks are trusted): none made before, and each process ends
    /// before it begins one (it is this test program, which runs no test on `warm --these`; the retry switch on, so
    /// none is blamed, and about 30 s of pauses): 2 unmade. Or both made before: only the store runs, and its process
    /// ends badly: 2 unkept.
    #[test]
    #[ignore = "needs a D3D12 device: cargo test -p leonida a_precompile_counts_what_it_left_unmade_or_unkept -- --ignored"]
    fn a_precompile_counts_what_it_left_unmade_or_unkept() {
        let off = [
            ("LEONIDA_PIPELINE_BLOBS", "0"),
            ("LEONIDA_WARM_BY_CONTENT", "0"),
            ("LEONIDA_WARM_ROUNDS", "1"),
            ("LEONIDA_WARM_DONE_ALL", "0"),
        ];
        let retry = [&off[..], &[("LEONIDA_WARM_START_RETRY", "1")]].concat();
        let (first, second) = (sides_root("warm-unmade"), sides_root("warm-unkept"));
        let unmade = side(&first, "warm-run", "unmade", &retry);
        let unkept = side(&second, "warm-run", "unkept", &off);
        let _ = std::fs::remove_dir_all(&first);
        let _ = std::fs::remove_dir_all(&second);
        assert_eq!(
            unmade,
            "2 planned pipelines were not made and 0 were not kept as blobs"
        );
        assert_eq!(
            unkept,
            "0 planned pipelines were not made and 2 were not kept as blobs"
        );
    }

    /// The first start's own steps ([`Real`]: the identity, the blobs folder, the look at what was made, with a
    /// device), with nothing imported and no pipeline made.
    struct RealButNothingMade;

    impl Steps for RealButNothingMade {
        fn identity(&mut self, pipelines: &Path) -> anyhow::Result<String> {
            Real.identity(pipelines)
        }
        fn blobs_folder(&mut self) -> bool {
            Real.blobs_folder()
        }
        fn kept(&mut self, pipelines: &Path, identity: &str) -> bool {
            Real.kept(pipelines, identity)
        }
        fn import(&mut self, _list: &Path, _pipelines: &Path, _game: &Path) {}
        fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
            Ok(())
        }
    }

    /// The first start's steps up to its store process's set-up: the identity as [`Real`] has it (with a device), and
    /// in place of the pipelines made, the store process's set-up (`warm::store_these`'s).
    struct UpToTheStore {
        identity: Option<String>,
        with_device: bool,
        /// With the device: whether the first start's own step ([`Real`]) counted the list kept before the store
        /// (this build's manifest not on disk yet).
        kept_before: Option<bool>,
    }

    impl Steps for UpToTheStore {
        fn identity(&mut self, pipelines: &Path) -> anyhow::Result<String> {
            if !self.with_device {
                crate::warm::store_set_up(pipelines)?;
                return Ok("none".to_owned());
            }
            let identity = Real.identity(pipelines)?;
            self.identity = Some(identity.clone());
            self.kept_before = Some(Real.kept(pipelines, &identity));
            Ok(identity)
        }
        fn blobs_folder(&mut self) -> bool {
            !self.with_device || Real.blobs_folder()
        }
        fn kept(&mut self, _pipelines: &Path, _identity: &str) -> bool {
            false
        }
        fn import(&mut self, _list: &Path, _pipelines: &Path, _game: &Path) {}
        fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
            crate::warm::store_process_set_up(&crate::warm::folder()?)?;
            if self.with_device {
                leonida_hle::known_pipelines::load_manifest();
            }
            Ok(())
        }
    }

    /// A side of the identity tests ([`side`]), in a process of its own: prints `<what> <value>`.
    #[test]
    fn identity_fixture() {
        // (Not `LEONIDA_` variables: those are the game's settings.)
        let (Ok(mode), Ok(what)) = (std::env::var("FIRST_START_TEST_SIDE"), std::env::var("FIRST_START_TEST_WHAT")) else {
            return;
        };
        // As `main` does first in every `leonida.exe` process: the D3D12 runtime asked for, and the log (on stderr:
        // the test shows it when a side fails).
        crate::agility::choose();
        leonida_core::logging::init();
        let game_dir = PathBuf::from(std::env::var_os("LEONIDA_GAME_DIR").unwrap());
        let root = game_dir.parent().unwrap().to_path_buf();
        if mode == "before-title" {
            // `run`'s call before the title with a shipped list, without and with its `--first-start-tried`: the
            // processes it started.
            let (game, list) = (Path::new("no_test_is_named_so"), root.join("list.bin"));
            let _ = crate::warm::tests::started_in_job();
            before_title_with(game, false, || Some(list.clone()));
            let without = crate::warm::tests::started_in_job().len();
            before_title_with(game, true, || Some(list.clone()));
            let with = crate::warm::tests::started_in_job().len();
            println!("{what} {without} {with}");
            return;
        }
        if mode == "store-threads" {
            // The store process's set-up as `warm --these --store` runs it: its threads.
            let threads = crate::warm::store_process_set_up(&root.join("kept")).unwrap();
            println!("{what} {threads}");
            return;
        }
        if mode == "kept" {
            // Whether this build's made list counts as kept with no manifest to keep, and then whether the first
            // start's own step says so (only then: otherwise it asks the device).
            let (dir, fingerprint) = (root.join("kept"), "00000000000000aa");
            let none = crate::warm::no_manifest_to_keep(&dir, fingerprint);
            let real = if none {
                u8::from(Real.kept(&dir, fingerprint)).to_string()
            } else {
                "-".to_owned()
            };
            println!("{what} {} {real}", u8::from(none));
            return;
        }
        if mode == "store-count" {
            // What the store did not keep as `warm::store_as_blobs` counts it, after the set-up `warm::run` makes for
            // its folder (the blobs' folder follows it): of 10 given, none kept, after a store that ended well, then
            // after one that did not.
            crate::warm::store_set_up(&root.join("kept")).unwrap();
            println!(
                "{what} {} {}",
                crate::warm::store_unkept(10, 0, true),
                crate::warm::store_unkept(10, 0, false)
            );
            return;
        }
        if mode == "gave-up" {
            // `ensure` with noted steps, the note holding two failures for this list and build.
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            let hash = list_id(&list).unwrap();
            let path = note_path(&game).unwrap();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("failed {hash}-B1\nfailed {hash}-B1\n")).unwrap();
            let mut steps = Noted {
                identity: "B1",
                blobs: true,
                asked: Vec::new(),
            };
            ensure_with(&game, &list, &mut steps);
            let note = std::fs::read_to_string(&path).unwrap().replace(&hash, "L");
            println!(
                "{what} {}#{}",
                steps.asked.join(","),
                note.lines().collect::<Vec<_>>().join(";")
            );
            return;
        }
        if mode == "warm-run" {
            // `leonida warm` as the first start runs it (`warm::run`, with a device) on two pipelines in the lists of
            // the title given: none made before (`unmade`), or both marked made under this build's mark (`unkept`).
            // How it ends.
            use crate::shipped::tests::{container, game_with, list_naming};
            let game = root.join("title").join("title.exe");
            step_env(&game);
            let dir = crate::warm::folder().unwrap();
            let (one, two) = (
                container(b"hand-made stand-in one"),
                container(b"hand-made stand-in two"),
            );
            let files = game_with(&[&one], &two);
            let list = root.join("listed.bin");
            std::fs::write(&list, list_naming(&[&one, &two])).unwrap();
            import_shipped(&list, &dir, &files.join("title.exe"));
            let _ = std::fs::remove_dir_all(&files);
            let keys = leonida_hle::known_pipelines::keys(&dir);
            assert_eq!(keys.len(), 2, "the two pipelines listed");
            if what == "unkept" {
                crate::warm::store_set_up(&dir).unwrap();
                let fingerprint = leonida_hle::known_pipelines::fingerprint();
                let mark = crate::warm::driver_mark(&fingerprint);
                let marks: String = keys.iter().map(|key| format!("{mark} {key}\n")).collect();
                std::fs::write(dir.join("warm-done.txt"), marks).unwrap();
            }
            let ended = crate::warm::run(None, None, false, false, None, false, &[]);
            println!(
                "{what} {}",
                ended.map_or_else(|e| format!("{e:#}"), |()| "ok".to_owned())
            );
            return;
        }
        if mode == "real" {
            // `ensure` with the first start's own identity, blobs folder and look at what was made (with a device),
            // nothing imported or made, twice: a first start, the next start. Whether the device has a blobs folder,
            // then the note.
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            for _ in 0..2 {
                ensure_with(&game, &list, &mut RealButNothingMade);
            }
            let note = std::fs::read_to_string(note_path(&game).unwrap()).unwrap();
            let note = note.replace(&list_id(&list).unwrap(), "L");
            println!(
                "{what} {}#{}",
                u8::from(Real.blobs_folder()),
                note.lines().collect::<Vec<_>>().join(";")
            );
            return;
        }
        if mode == "env-steps" {
            // One start of `ensure` with the note's id following the environment's settings, then that id.
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            let mut steps = EnvIdentity(None);
            ensure_with(&game, &list, &mut steps);
            println!("{what} {}", steps.0.as_deref().unwrap_or("none"));
            return;
        }
        if mode == "steps" || mode == "no-blobs" {
            // `ensure` with noted steps, three times: a first start, the next start, another build's. With no blobs
            // folder (`no-blobs`), twice: a first start, the next start.
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            let blobs = mode == "steps";
            let identities: &[&'static str] = if blobs {
                &["B1", "B1", "B2"]
            } else {
                &["B0", "B0"]
            };
            let mut runs = Vec::new();
            for &identity in identities {
                let mut steps = Noted {
                    identity,
                    blobs,
                    asked: Vec::new(),
                };
                ensure_with(&game, &list, &mut steps);
                runs.push(steps.asked.join(","));
            }
            let note = std::fs::read_to_string(note_path(&game).unwrap()).unwrap();
            let note = note
                .replace(&list_id(&list).unwrap(), "L")
                .lines()
                .collect::<Vec<_>>()
                .join(";");
            println!("{what} {}#{note}", runs.join("|"));
            return;
        }
        let game = game_dir.join("title.exe");
        let cfg = leonida_core::Config::load().unwrap();
        match mode.as_str() {
            "game" => {
                // `leonida run`'s order: the menu's choices, then the caches.
                let _ = crate::run::menu_choices(&game, None, None);
                let settings = crate::run::settings_path(&cfg, game.parent().unwrap());
                crate::run::use_caches(&cfg, &settings).unwrap();
            }
            "step" => {
                // `leonida first-start <game>`: `ensure` as it runs, up to its store process's set-up (where the
                // pipelines are made, the store process starts with this process's settings).
                let mut steps = UpToTheStore {
                    identity: None,
                    with_device: what == "identity",
                    kept_before: None,
                };
                ensure_with(&game, &root.join("list.bin"), &mut steps);
                if steps.with_device {
                    // Done counts only while this build's manifest is on disk: none is yet.
                    assert_eq!(
                        steps.kept_before,
                        Some(false),
                        "a list made with no manifest on disk counted kept"
                    );
                }
                if let Some(identity) = steps.identity {
                    // The note's id follows the identity the store loads.
                    let loaded =
                        leonida_hle::known_pipelines::manifest_identity().unwrap_or_default();
                    assert!(
                        loaded.starts_with(&identity),
                        "the note's {identity}, the store's {loaded}"
                    );
                }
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
