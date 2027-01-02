//! Leonida: the first start with the shipped pipeline list (`pipeline-recipes.bin`) makes every pipeline of it
//! before the game, whatever started `leonida.exe` (the launcher, a play script or the exe alone): the shaders of the
//! player's own archive are translated, the recipes go into the player's book and every pipeline is made, then the
//! title runs. Nothing skips it. Once it has ended well for this list, `recipes-done.txt` in
//! the cache's pipelines folder notes the list, and later starts go on as before (the play scripts' precompile makes only
//! what is missing). One the player closed or that was cut short (a crash, the PC off) is taken up again at the next
//! start, whatever the number of times. One that failed twice for the same list with an error (a driver that cannot
//! make the pipelines) is not tried a third time: the game starts, and says so. A drive without the room is no such
//! failure (`crate::room`): it is looked at before anything is made, the player is told how much is missing, in the
//! step's lines and on the game's screen ([`tell_the_game`]), and the list is made at the first start with the room.
//!
//! RTX 4070, empty cache (2026-12-09): about 33 min, then 23.6 frames a second against 12.8 and no pipeline made in
//! the game.
//!
//! (On this base: the note follows the shipped list, this PC's translation and driver (the book's `fingerprint`),
//! and, not Mandy's, the source that names the blobs besides the translation (`precompile::naming`: a build that
//! names them otherwise, its translation unchanged, would leave them to be compiled in the game) and the replacement
//! shaders in use (`precompile::replacements`: a package update that changes only them, likewise); with no blobs
//! folder, the list alone, and counts as done only while this device's blobs are on
//! disk ([`due_now`]): a new translation or driver makes the first start due again (a new driver has a blobs folder
//! of its own, empty, and the whole list is compiled again: Mandy's precompile also made it again then, its marks
//! followed the driver), and so do pipelines the game met while playing that no precompile has made yet
//! ([`met_due`]). A precompile that left pipelines unmade or not kept is noted `not-made`. `run` starts the step at
//! every start with a shipped list; its own process finds whether it is due.)

use std::path::{Path, PathBuf};

use leonida_gpu::disk::Unprepared;
use leonida_hle::modules::d3d12x::shader_replace;
use leonida_time_left::{Preparation, ToDo};

use crate::out::say;
use crate::room::{self, NoRoom};
use crate::warm::Short;

/// The shipped list's file name.
const LIST: &str = "pipeline-recipes.bin";
/// The note of lists made (`done <id>`) and of attempts that failed (`not-made <id>`, [`FAILED`]), one a line.
const MARK: &str = "recipes-done.txt";
/// The word of an attempt that failed. Builds up to 2.2.0 wrote `failed`, which is not counted any more: they noted it
/// too for a list made whole but for pipelines the host refuses (issue 4010), and a PC that gave up for those is to look
/// at the list again.
const FAILED: &str = "not-made";
/// The word of an attempt that left some undone and is no failure ([`Short::went_on`]): the count begins anew.
const WENT_ON: &str = "went-on";
/// The word of an attempt that ended because the PC was short of memory ([`Short::why`]). That is no failure of the list, and may be another day: it does
/// not count, and the next start makes one more attempt.
const NO_MEMORY: &str = "no-memory";
/// The word of one that ended so and made next to nothing ([`Short::gained`]), with how much memory was free as it began (MiB) and the day. After so many in a
/// row the game starts without the list ([`Due::Dry`]), or without what is left behind a made one: a PC that never has the memory would wait at every start, for nothing.
const NO_GAIN: &str = "no-gain";
const DRY: usize = 3;
/// But so many days behind the last one it is tried again whatever is free, so that no PC is shut out for good. Nor is what was left behind a made list, where two
/// attempts at it failed ([`RESTS`]).
const ANOTHER_DAY: u64 = 7;
/// Failed attempts for one list after which the game starts without it.
const TRIES: usize = 2;
/// The word of what is left behind a made list, once [`TRIES`] attempts at it failed: what it is ([`what_is_left`]), and the day. It is not tried again until it is
/// something else, or [`ANOTHER_DAY`]. Nothing of it counts as gone over (`seen`): they may have failed before it was known what there is to make.
const RESTS: &str = "rests";
/// The word of a list that is there, behind its `done`: with the card, for a PC may have two of one driver, and `done` names none, and about how many compiled
/// pipelines there are. Each start holds what it finds against that: most of them may have been deleted. Where a list has no such word (an older version made it, or
/// another card is there), it is held against what is to be expected ([`Steps::files_of_all`]), and gone over again if that is not sure.
const LOOKED: &str = "looked";

/// What a start does with the list `id` given the note's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Due {
    /// Made for this list already.
    Done,
    /// To make now.
    Make,
    /// Failed `TRIES` times for this list: the game starts without it.
    GaveUp,
    /// The last [`DRY`] attempts found no memory and made next to nothing. The game starts without it until clearly more is free than the most they had (MiB), or some
    /// days have passed since the last of them (on that day): [`is_worth_another`].
    Dry(u64, u64),
}

/// Each attempt writes `started <id>` before it begins, `done <id>` once it ended well and `not-made <id>` when the
/// precompile returned an error. Only that one ([`FAILED`]) counts towards giving up: an attempt the player closed
/// (the window, the launcher's Stop) leaves its `started` alone and is simply made again, so closing it twice never lets the game
/// start without the list (it did: two closes on a 4070, 2026-12-09). Nor does one that did a good part of it
/// ([`WENT_ON`]), nor one the PC had no memory for ([`NO_MEMORY`]); but [`DRY`] of those in a row that made next to nothing are enough for a while.
fn due(note: &str, id: &str) -> Due {
    match tally(note, id) {
        Tally { made: true, .. } => Due::Done,
        Tally { failed: TRIES.., .. } => Due::GaveUp,
        Tally { dry: DRY.., had, day, .. } => Due::Dry(had, day),
        _ => Due::Make,
    }
}

/// How the attempts at one list ended, by the note's text ([`tally`]).
#[derive(Debug, Default, PartialEq)]
struct Tally {
    /// It is made. What is counted below is then of what was left since.
    made: bool,
    /// So many failed since one went on, or since what is left rests.
    failed: usize,
    /// The last so many found no memory and made next to nothing, with the most that was free (MiB) and the day of the last.
    dry: usize,
    had: u64,
    day: u64,
    /// One was begun since it was made, and did not make the rest.
    begun: bool,
    /// What is left rests, since that day ([`RESTS`]).
    rests: Option<(String, u64)>,
}

fn tally(note: &str, id: &str) -> Tally {
    let mut all = Tally::default();
    for line in note.lines() {
        let Some((word, of)) = line.split_once(' ') else { continue };
        let mut of = of.split_whitespace();
        if of.next() != Some(id) {
            continue;
        }
        match word {
            "done" => all = Tally { made: true, ..Tally::default() },
            WENT_ON => all = Tally { made: all.made, begun: all.begun, ..Tally::default() },
            "started" => all.begun = true,
            RESTS => {
                let words: Vec<&str> = of.collect();
                let (left, day) = words.split_at(words.len().saturating_sub(1));
                all.rests = Some((left.join(" "), day.first().and_then(|day| day.parse().ok()).unwrap_or(0)));
                all.failed = 0;
            }
            FAILED => (all.failed, all.dry, all.had) = (all.failed + 1, 0, 0),
            NO_MEMORY => (all.dry, all.had) = (0, 0),
            NO_GAIN => {
                let mut numbers = of.map(|n| n.parse().unwrap_or(0));
                (all.dry, all.had, all.day) = (all.dry + 1, all.had.max(numbers.next().unwrap_or(0)), numbers.next().unwrap_or(0));
            }
            _ => {}
        }
    }
    all
}

/// Whether the list is tried again on a PC with `now` bytes free, where it had `had` MiB at the most when nothing came of it, the last time on that `day`: with
/// half as much again, or [`ANOTHER_DAY`] whatever is free. (It may have had more once than it ever has again.)
fn is_worth_another((had, day): (u64, u64), now: Option<u64>, today: u64) -> bool {
    is_another_day(day, today) || now.is_some_and(|now| now >> 20 > had && (now >> 20) * 2 >= had * 3)
}

/// Whether `day` is long enough ago ([`ANOTHER_DAY`]), or the clock was put back.
fn is_another_day(day: u64, today: u64) -> bool {
    today < day || today - day >= ANOTHER_DAY
}

/// What there is behind a made list, in three words: the bytes of the book and of the learned list ([`met_sizes`]), and the suspects of `warm-bad.txt`
/// ([`suspects_due`]), or `-`. With another of any of them it is something else.
fn what_is_left(pipelines: &Path, fingerprint: &str) -> String {
    let mut suspects = suspects_of(pipelines, fingerprint, leonida_hle::known_pipelines::learn_on());
    suspects.sort_unstable();
    let suspects = if suspects.is_empty() { "-".to_owned() } else { blake3::hash(suspects.join(" ").as_bytes()).to_hex()[..16].to_owned() };
    let (book, learned) = met_sizes(pipelines);
    format!("{book} {learned} {suspects}")
}

/// The shipped list: beside the exe, or in the source tree's `d3d12` folder a built exe sits two folders below
/// (`d3d12\target\release\leonida.exe`).
fn shipped() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    // Leonida (this base): and the source tree this build was made from (the list is at its root): this base is
    // built with `--target x86_64-pc-windows-msvc`, whose exe sits three folders below the tree, or in a target
    // folder elsewhere (`CARGO_TARGET_DIR`). A release's exe (`LEONIDA_BUILD`) knows no such tree: its list is beside it, and
    // the folder of whoever built it is not in it.
    let tree = match option_env!("LEONIDA_BUILD") {
        Some(_) => None,
        None => Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join(LIST)),
    };
    let found = shipped_in(dir, tree.as_deref());
    if found.is_none() {
        tracing::info!(beside = %dir.display(), "no shipped pipeline list ({LIST}) beside the exe or in its source tree: the first start's precompile does not apply");
    }
    found
}

/// Leonida (this base): [`shipped`]'s look, for the exe's folder `dir` and the source tree's list `tree`: beside the
/// exe first (a package's `bin`), then two folders up, then the tree.
fn shipped_in(dir: &Path, tree: Option<&Path>) -> Option<PathBuf> {
    let near = [dir.join(LIST), dir.join("..").join("..").join(LIST)];
    near.into_iter().chain(tree.map(Path::to_path_buf)).find(|p| p.is_file())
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

/// By what the list says, pressed or not: the same list shipped the other way is not made again.
fn list_id(file: &Path) -> Option<String> {
    let bytes = std::fs::read(file).ok()?;
    Some(blake3::hash(&leonida_hle::known_pipelines::recipes::plain(&bytes).ok()?).to_hex().to_string())
}

/// Held while a note file is written, or read and written again ([`forget_made`] is on a thread of its own).
static NOTES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn notes_held() -> std::sync::MutexGuard<'static, ()> {
    NOTES.lock().unwrap_or_else(|e| e.into_inner())
}

/// This start's pipelines folder, and its list id once it is known ([`forget_made`]).
static FOLDER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
static OWN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Right before the translations of older versions are removed: their lists are no longer noted as made ([`MARK`]), so
/// that such a version, started again, makes its list and does not translate in play. This version's stays, and that of
/// the version just before it when its translations stay (`spares`). `false`, and nothing is removed, when the note
/// could not be written.
fn forget_made(spares: bool) -> bool {
    let Some(pipelines) = FOLDER.get() else { return false };
    let _held = notes_held();
    let swept = std::fs::read_to_string(pipelines.join(SWEPT)).unwrap_or_default();
    let file = pipelines.join(MARK);
    match std::fs::read_to_string(&file) {
        Ok(text) => {
            let left = still_made(&text, &swept, OWN.get().map(String::as_str), spares);
            left == text || crate::warm::replace_whole(&file, &left).is_ok()
        }
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// The text of [`MARK`] with no `done` but this version's (`own`) and, with `spares`, that of the version just before it,
/// by the text `swept` of [`SWEPT`].
fn still_made(text: &str, swept: &str, own: Option<&str>, spares: bool) -> String {
    let before = version_before(swept, own.unwrap_or_default(), u64::MAX).filter(|_| spares).map(|(id, _)| id);
    let stays = |line: &&str| line.strip_prefix("done ").is_none_or(|id| [own, before].contains(&Some(id.trim())));
    text.lines().filter(stays).map(|line| format!("{line}\n")).collect()
}

fn note(path: &Path, line: &str) {
    use std::io::Write;
    let _held = notes_held();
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
    // Said where the player follows the preparation, not in the log alone: it is made without them.
    if let Some(dir) = shader_replace::missing() {
        say!("Warning: {}.", shader_replace::missing_said(&dir));
    }
    ensure_with(game, &list, &mut Real::default());
}

/// Leonida (this base): what the first start does, step by step, apart from its notes, its lock and its settings
/// ([`ensure_with`]): the product's ([`Real`]), or a test's, which sees the lock, the order and the folder each step
/// runs with.
pub(crate) trait Steps {
    /// After the precompile's set-up for `pipelines`: the translation's and driver's fingerprint (the book's), which
    /// the note's id follows.
    fn identity(&mut self, pipelines: &Path) -> anyhow::Result<String>;
    /// Leonida (this base, not Mandy's): the hash of the source that names the blobs besides the translation
    /// (`leonida_gpu::pipeline::precompile::naming`) and of the replacement shaders in use (`replacements`, asked after
    /// the identity), which the note's id also follows.
    fn naming(&mut self) -> String;
    /// After the identity: whether this device keeps pipeline blobs in a folder (none with no adapter or driver
    /// identity: then nothing made is kept for a later start).
    fn blobs_folder(&mut self) -> bool;
    /// Whether what was made for this fingerprint (`identity`) in `pipelines` is kept: this device's blobs folder
    /// holds blobs, or none is to be kept ([`crate::warm::no_blobs_to_keep`]).
    fn kept(&mut self, pipelines: &Path, identity: &str) -> bool;
    /// After the identity, with the list `list` to make, or only the `met` pipelines the game met since: whether the
    /// drives have the room for it. Taken as there by default (the tests' steps).
    fn room(&mut self, _pipelines: &Path, _list: &Path, _identity: &str, _met: Option<usize>) -> Result<(), NoRoom> {
        Ok(())
    }
    /// The shaders of `from` translated, then the pipelines made (`leonida warm`, which puts the shipped list into
    /// the book first: `LEONIDA_PIPELINE_RECIPES`, [`warm_env`]).
    fn make(&mut self, from: PathBuf) -> anyhow::Result<()>;
    /// How much memory the PC has left, in bytes. Not known by default (the tests' steps).
    fn memory_left(&mut self) -> Option<u64> {
        None
    }
    /// The day, counted from 1970. Always the same by default (the tests' steps).
    fn today(&mut self) -> u64 {
        0
    }
    /// After the identity: the card what is made is kept for. Not known by default (the tests' steps).
    fn card(&mut self) -> Option<String> {
        None
    }
    /// About how many compiled pipelines this card has. `None` where nobody can tell, or none are to be kept.
    fn files(&mut self, _pipelines: &Path, _identity: &str) -> Option<usize> {
        None
    }
    /// And how many it would have with all that are known: asked where it is not noted how many there were. Versions up to 2.2.7 left it so: a list that was made, and
    /// was begun again because all of it was gone (another card, a deleted folder), counted as made with the first few that were there again, wherever that attempt was cut
    /// off; and one the card was lost over counted as made with what was there by then.
    fn files_of_all(&mut self, _pipelines: &Path) -> Option<usize> {
        None
    }
    /// The list noted as made for this fingerprint (`identity`) is made again, for nothing of it is there, or not the most: what says of its pipelines that they
    /// are made goes. Nothing by default (the tests' steps).
    fn gone(&mut self, _pipelines: &Path, _identity: &str) {}
    /// Leonida: with nothing to make, the precompile's driver-blobs step alone (`warm::driver_blobs`: the blobs given
    /// to the driver once per executable and driver), before the title. Nothing by default (the tests' steps).
    fn present(&mut self, _pipelines: &Path) {}
    /// Leonida: before the list is made as `id`: a newer version than the one that last emptied the folder of what it
    /// does not use ([`Real`], [`SWEPT`]) is to do so after it. Nothing by default.
    fn before(&mut self, _pipelines: &Path, _id: &str) {}
    /// Leonida: once the list is made whole: an earlier version's compiled pipelines that this one does not use are
    /// removed, if [`Steps::before`] said so. Nothing by default.
    fn after(&mut self, _pipelines: &Path) {}
}

/// Leonida: in the pipelines folder, `swept <source time>` of the version that last removed the compiled pipelines it
/// does not use, and `since <id> <seconds>`, when the precompile for `id` first began (one cut short goes on later: what
/// it looked at before counts).
const SWEPT: &str = "versions-swept.txt";

/// The lines of the note `text` ([`MARK`]) that are of the list `id`.
fn only_of(text: &str, id: &str) -> String {
    text.lines().filter(|l| l.split(' ').nth(1) == Some(id)).map(|l| format!("{l}\n")).collect()
}

/// Those that are not.
fn without(text: &str, id: &str) -> String {
    text.lines().filter(|l| l.split(' ').nth(1) != Some(id)).map(|l| format!("{l}\n")).collect()
}

/// Takes the read-only flag off `file`: whether it had it, and has it no more.
fn may_be_written(file: &Path) -> bool {
    let Ok(mut may) = std::fs::metadata(file).map(|about| about.permissions()) else { return false };
    let had = may.readonly();
    #[allow(clippy::permissions_set_readonly_false, reason = "Windows' flag, no rights")]
    may.set_readonly(false);
    had && std::fs::set_permissions(file, may).is_ok()
}

/// Whether fewer than half of `all` compiled pipelines are there. Nothing is said of a few: the count is an estimate
/// ([`leonida_gpu::pipeline::precompile::blobs_about`]).
fn are_most_missing(all: usize, there: usize) -> bool {
    all >= 8_000 && there * 2 < all
}

/// When the precompile for `id` first began, by the text of [`SWEPT`], if a version of source time `made_at` is to
/// remove what it does not use after it: `Some(None)` when it begins now, `None` when a version as new did so already
/// (the same version with another setting, or an older one started again, removes nothing).
fn sweep_since(text: &str, id: &str, made_at: u64) -> Option<Option<u64>> {
    let swept = text.lines().filter_map(|l| l.strip_prefix("swept ")?.trim().parse().ok()).max().unwrap_or(0);
    if made_at <= swept {
        return None;
    }
    Some(text.lines().find_map(|l| l.strip_prefix("since ")?.strip_prefix(id)?.strip_prefix(' ')?.trim().parse().ok()))
}

/// The list id of the version before the one that began at `since` with the list `id`, and when it first began, by the
/// text of [`SWEPT`]. `None` for one that noted nothing.
fn version_before<'a>(text: &'a str, id: &str, since: u64) -> Option<(&'a str, u64)> {
    let began = |line: &'a str| {
        let (of, at) = line.strip_prefix("since ")?.split_once(' ')?;
        Some((of, at.trim().parse::<u64>().ok()?))
    };
    text.lines().filter_map(began).filter(|&(of, at)| of != id && at < since).max_by_key(|&(_, at)| at)
}

/// The first start's own steps; for the precompile that is to remove an earlier version's pipelines, when it first
/// began, its id and the bytes of `warm-done.txt` before it; and with the whole list due, how many pipelines are to be
/// made at most and the fingerprint they are made for.
#[derive(Default)]
struct Real {
    since: Option<(u64, String, u64)>,
    most: Option<(String, usize)>,
}

/// With the whole list due (no `met`), the fingerprint it is made for and how many pipelines that is at most: the launcher
/// can be told while the shaders are made how long all of it takes. Not for a few pipelines the game met: their shaders
/// are in the cache and go by in seconds, and "4 min" was said for 21 s.
fn foreseeable(identity: &str, met: Option<usize>, most: usize) -> Option<(String, usize)> {
    met.is_none().then(|| (identity.to_owned(), most))
}

/// Does `translate`, the first step of `preparation`, and beside it looks how much comes after it (`foresee`, for what is
/// [`foreseeable`]), when an earlier preparation tells how long that takes. The time left is said from there on, and
/// without it not before the pipelines begin.
fn translated_beside<T>(
    preparation: &Preparation,
    most: Option<(String, usize)>,
    foresee: impl FnOnce(&str, usize) -> Option<ToDo> + Send,
    translate: impl FnOnce() -> T,
) -> T {
    std::thread::scope(|s| {
        let looks = most.filter(|_| preparation.foresees()).map(|(identity, most)| {
            s.spawn(move || {
                if let Some(to_do) = foresee(&identity, most) {
                    preparation.then(&to_do);
                }
            })
        });
        let translated = translate();
        // (Whatever comes of it: the precompile sees for itself what it has to make.)
        let _ = looks.map(std::thread::ScopedJoinHandle::join);
        translated
    })
}

impl Steps for Real {
    fn identity(&mut self, pipelines: &Path) -> anyhow::Result<String> {
        // The book's fingerprint (the translation, the driver), set up as the store sets it up.
        crate::warm::store_set_up(pipelines)?;
        Ok(leonida_hle::known_pipelines::fingerprint())
    }

    fn naming(&mut self) -> String {
        // (After the identity, whose set-up opened the replacement shaders as the game opens them.)
        use leonida_gpu::pipeline::precompile::{naming, replacements};
        format!("{}{}", naming(), replacements())
    }

    fn blobs_folder(&mut self) -> bool {
        leonida_gpu::pipeline::precompile::blobs_folder()
    }

    fn kept(&mut self, pipelines: &Path, identity: &str) -> bool {
        // (Asked first: no device needed for it.)
        crate::warm::no_blobs_to_keep(pipelines, identity)
            || leonida_gpu::pipeline::precompile::blobs_kept() == Some(true)
    }

    fn room(&mut self, pipelines: &Path, list: &Path, identity: &str, met: Option<usize>) -> Result<(), NoRoom> {
        use leonida_gpu::pipeline::precompile;
        let shaders = leonida_core::Config::load().and_then(|cfg| cfg.cache_subdir("shaders"));
        let shaders = shaders.unwrap_or_else(|_| pipelines.to_path_buf());
        let translations = room::SHADERS.saturating_sub(precompile::translations_kept() as u64) * room::SHADER;
        let book = if pipelines.join("known-shaders.bin").is_file() { 0 } else { room::BOOK };
        let each = room::pipeline_bytes();
        // Short of room, the older versions' translations go first: nothing else removes them before the precompile,
        // which does not begin without the room.
        let settled = |needs: &[(&Path, u64)]| {
            room::check(needs).or_else(|_| {
                precompile::older_translations_go();
                room::check_settled(needs)
            })
        };
        let most = met.unwrap_or_else(|| crate::warm::to_make(pipelines, list, identity));
        self.most = foreseeable(identity, met, most);
        if let Some(met) = met {
            return settled(&[(pipelines, met as u64 * each)]);
        }
        let made = room::compiled_of(most) * each;
        let whole = settled(&[(&shaders, translations), (pipelines, book + made)]);
        // An earlier version's pipelines may serve again: how many is known once the shaders are translated, and the
        // precompile looks at the room then.
        if let Err(may) = &whole
            && crate::warm::some_by_content(pipelines)
        {
            room::check(&[(&shaders, translations), (pipelines, book)]).map_err(|_| may.clone())?;
            say!(
                "The pipeline list's precompile may need up to {} GB more on drive {}: it looks once the shaders are translated.",
                may.gigabytes(),
                may.drive
            );
            return Ok(());
        }
        whole
    }

    fn card(&mut self) -> Option<String> {
        leonida_gpu::pipeline::precompile::driver_scope()
    }

    fn files(&mut self, pipelines: &Path, identity: &str) -> Option<usize> {
        if crate::warm::no_blobs_to_keep(pipelines, identity) { None } else { leonida_gpu::pipeline::precompile::blobs_about() }
    }

    fn files_of_all(&mut self, pipelines: &Path) -> Option<usize> {
        usize::try_from(room::compiled_of(leonida_hle::known_pipelines::keys(pipelines).len())).ok()
    }

    fn gone(&mut self, pipelines: &Path, identity: &str) {
        crate::warm::forget_marks(pipelines, identity);
    }

    fn memory_left(&mut self) -> Option<u64> {
        leonida_gpu::pipeline::unanswered::memory_left()
    }
    fn today(&mut self) -> u64 {
        std::time::UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs() / (24 * 60 * 60))
    }
    fn make(&mut self, from: PathBuf) -> anyhow::Result<()> {
        let preparation = crate::warm::preparation();
        let most = self.most.take().filter(|_| crate::warm::for_launcher());
        let foresee = |identity: &str, most| Some(crate::warm::foreseen(&crate::warm::folder().ok()?, identity, most));
        translated_beside(&preparation, most, foresee, || {
            crate::translate::precompile(vec![from.clone()], None, &preparation)
        })
        .and_then(|()| crate::warm::run(None, None, false, false, None, false, &[from], &preparation))
    }

    fn present(&mut self, pipelines: &Path) {
        crate::warm::driver_blobs(pipelines, None, &crate::warm::preparation());
    }

    fn before(&mut self, pipelines: &Path, id: &str) {
        use leonida_gpu::pipeline::precompile::{date_blobs_looked_at, source_time};
        let file = pipelines.join(SWEPT);
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let Some(since) = sweep_since(&text, id, source_time()) else { return };
        let since = since.unwrap_or_else(|| {
            // (Two seconds less: a file's date may be rounded down.)
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let now = now.saturating_sub(2);
            note(&file, &format!("since {id} {now}"));
            now
        });
        if since > 0 && date_blobs_looked_at(since) {
            self.since = Some((since, id.to_owned(), crate::warm::marks_bytes(pipelines)));
        }
    }

    fn after(&mut self, pipelines: &Path) {
        use leonida_gpu::pipeline::precompile::{keeps_the_version_before, remove_unnamed_blobs, source_time};
        let Some((since, id, marks)) = self.since.take() else { return };
        // (No store, or one given up for this translation: it looked at no blob.)
        let Some(identity) = id.split('-').nth(1) else { return };
        if crate::warm::no_blobs_to_keep(pipelines, identity) {
            return;
        }
        // The version before keeps its own, for the player who goes back to it: what goes is of those before it.
        let notes = std::fs::read_to_string(pipelines.join(SWEPT)).unwrap_or_default();
        let before = version_before(&notes, &id, since).filter(|_| keeps_the_version_before(pipelines));
        // First what says that an earlier version's pipelines are there: started again, it makes them again.
        let held = notes_held();
        let file = pipelines.join(MARK);
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        // (The last list started before this one may be the same version's, with another driver or setting.)
        let started = text.lines().filter_map(|l| l.strip_prefix("started ")).map(str::trim).rfind(|&of| of != id);
        let of = |id: &'_ str| id.split('-').nth(1).map(str::to_owned);
        let of_before = before.map(|(id, _)| [of(id), started.and_then(of)]).into_iter().flatten().flatten();
        let of_before: Vec<String> = of_before.collect();
        let fingerprints: Vec<&str> = std::iter::once(identity).chain(of_before.iter().map(String::as_str)).collect();
        let left = before.map_or(String::new(), |(of, _)| only_of(&text, of)) + &only_of(&text, &id);
        if let Err(e) = crate::warm::replace_whole(&file, &left)
            .and_then(|()| crate::warm::forget_earlier(pipelines, &fingerprints, marks))
        {
            say!("The previous version's shaders are kept ({e}).");
            return;
        }
        drop(held);
        let (files, bytes) = remove_unnamed_blobs(before.map_or(since, |(_, began)| began));
        note(&pipelines.join(SWEPT), &format!("swept {}", source_time()));
        if files > 0 {
            say!("Older versions' shaders are removed: {files} files, {} MB freed.", bytes >> 20);
        }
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
    // Nothing made would be kept: half an hour for nothing, at every start. (The game says it on its screen,
    // `crate::folders`.)
    if let Err(e) = leonida_core::config::try_write(&pipelines) {
        say!(
            "The pipeline list's precompile could not be set up (no file can be written in {}: {e}); the game starts without it.",
            pipelines.display()
        );
        return;
    }
    // Leonida (this base): one first start at a time on this folder; the note is read once it is ours.
    let _held = folder_lock(&pipelines, true);
    // Before the precompile, its driver-blobs step and the game read which pipelines are drawn with.
    crate::drawn_first::stand_in(&pipelines);
    // Leonida (this base): the list is made for this translation and driver: the note's id also follows the book's
    // fingerprint, and (not Mandy's, review A M2) the source that names the blobs besides the translation and the
    // replacement shaders.
    // (The shader cache removes the older versions' translations once it is open, in the room's check or the precompile.)
    let _ = FOLDER.set(pipelines.clone());
    leonida_gpu::pipeline::precompile::before_translations_go(forget_made);
    let identity = match steps.identity(&pipelines) {
        Ok(identity) => identity,
        Err(e) => {
            say!(
                "The pipeline list's precompile could not be set up ({e:#}); the game starts without it."
            );
            return;
        }
    };
    // Leonida (this base): with no blobs folder nothing made is kept for a later start: the note's id is the list's
    // alone, as Mandy's, and the list is made once.
    let blobs = steps.blobs_folder();
    let id = if blobs {
        format!("{list_hash}-{identity}-{}", steps.naming())
    } else {
        list_hash.clone()
    };
    let _ = OWN.set(id.clone());
    let text = {
        let _held = notes_held();
        std::fs::read_to_string(&path).unwrap_or_default()
    };
    let (free, today) = (steps.memory_left(), steps.today());
    let so_far = tally(&text, &id);
    let due = match due_now(&text, &id, || !blobs || steps.kept(&pipelines, &identity)) {
        Due::Dry(had, day) if is_worth_another((had, day), free, today) => Due::Make,
        due => due,
    };
    let own = steps.card().filter(|_| blobs).map(|card| format!("{LOOKED} {id} {card} "));
    let is_own = |line: &str| own.as_deref().is_some_and(|own| line.starts_with(own));
    let looked: Vec<&str> = text.lines().filter(|line| line.starts_with(&format!("{LOOKED} {id} "))).collect();
    let noted = looked.iter().copied().find(|line| is_own(line)).and_then(|line| line.rsplit(' ').next()?.parse().ok());
    // Whether the files of the made list are there.
    let there = if due == Due::Done && own.is_some() { steps.files(&pipelines, &identity) } else { None };
    let all = there.and_then(|_| noted.or_else(|| steps.files_of_all(&pipelines)));
    let are_missing = matches!((there, all), (Some(there), Some(all)) if are_most_missing(all, there));
    // With more there it is still not sure where nobody noted it, and one was begun behind the `done` and did not end well (by an older version: for what was gone,
    // maybe), or it is another card's that was noted. Then the last step goes over them: that takes little where they are there, and makes those that are not.
    let is_unsure = there.is_some() && !are_missing && noted.is_none() && (so_far.begun || !looked.is_empty());
    if let (Some(own), Some(there), None, false, false) = (&own, there, noted, are_missing, is_unsure) {
        note(&path, &format!("{own}{there}"));
    }
    let due = if are_missing || is_unsure { Due::Make } else { due };
    let is_gone = due == Due::Make && so_far.made;
    if is_gone || due == Due::Make && noted.is_some() {
        // From here on it counts as never made, and as not there for this card. Else a start behind this one would take it for made with the first few that are there
        // again, by whomever, and never make the rest. So nothing is begun before that is written. (Another card's are there as they were.)
        let held = notes_held();
        let now = std::fs::read_to_string(&path).unwrap_or_default();
        let others = looked.iter().filter(|line| !is_own(line)).map(|line| format!("{line}\n"));
        let left = if is_gone { without(&now, &id) + &others.collect::<String>() } else { now.lines().filter(|line| !is_own(line)).map(|line| format!("{line}\n")).collect() };
        let written = crate::warm::replace_whole(&path, &left).or_else(|e| {
            // (Read-only it would be so at every start, and the list never made.)
            if may_be_written(&path) { crate::warm::replace_whole(&path, &left) } else { Err(e) }
        });
        if let Err(e) = written {
            drop(held);
            note_unprepared(&pipelines, None);
            say!("The pipeline list's precompile could not be set up ({} could not be written: {e}); the game starts without it.", path.display());
            return;
        }
    }
    if is_gone && !is_unsure {
        // (By these it is known how many there are to make, and what room they need.)
        steps.gone(&pipelines, &identity);
    }
    // Leonida (this base): the list made, pipelines the game met since that no precompile made make it due.
    // Leonida (this base): and pipelines that ended a precompile's process once ([`suspects_due`]), which the game keeps
    // out until a precompile makes them again; counted with those met, as pipelines the game met not made yet.
    // (Not what it was said of that it is not tried again, until it is something else or that is long enough ago.)
    let rests = so_far.rests.as_ref().is_some_and(|(left, day)| !is_another_day(*day, today) && *left == what_is_left(&pipelines, &identity));
    let met = if due == Due::Done && !rests {
        match (met_due(&pipelines, &text, &id, &identity), suspects_due(&pipelines, &identity)) {
            (None, None) => None,
            (met, suspects) => Some(met.unwrap_or(0) + suspects.unwrap_or(0)),
        }
    } else {
        None
    };
    // What is left behind a made list waits for the memory as a list does.
    let due = match due {
        Due::Done if met.is_some() && so_far.dry >= DRY && !is_worth_another((so_far.had, so_far.day), free, today) => Due::Dry(so_far.had, so_far.day),
        due => due,
    };
    match (due, met) {
        (Due::Done, None) => {
            // Leonida: a new executable (or driver) with the list made: its blobs given to the driver once, before the
            // title (a precompile that runs does it at its end, `warm::run`).
            // (The check's time is taken before it: the launcher reads it as the time checked.)
            let checked = began.elapsed().as_millis();
            steps.present(&pipelines);
            note_unprepared(&pipelines, None);
            say!("{NOTHING_DUE} ({} ms)", checked);
            return;
        }
        (Due::GaveUp, _) => {
            note_unprepared(&pipelines, Some(&Unprepared::GaveUp));
            say!("The pipeline list's precompile failed twice on this PC: the game starts without it (some pipelines are made while playing). To try again: update the graphics driver, or clear the shader cache in the launcher.");
            return;
        }
        (Due::Dry(..), _) => {
            if so_far.made {
                // (As with nothing to make: the pipelines of the list are there.)
                steps.present(&pipelines);
            }
            note_unprepared(&pipelines, None);
            say!("The pipeline list's precompile could not be set up (the PC had no memory for it at the last {DRY} starts, so close other programs before the next one); the game starts without it.");
            return;
        }
        _ => {}
    }
    if let Err(no_room) = steps.room(&pipelines, list, &identity, met) {
        say!(
            "The pipeline list's precompile could not be set up ({no_room}): the game starts without it and makes some pipelines while playing. Free {} GB on drive {}, then start the game again: they are then made before it.",
            no_room.gigabytes(),
            no_room.drive
        );
        note_unprepared(&pipelines, Some(&no_room.into()));
        return;
    }
    note_unprepared(&pipelines, None);
    match (due, met) {
        (Due::Done, Some(n)) => say!("{MET_DUE}: {n}"),
        (Due::Make, _) if made_for_another_build(&text, &list_hash) => say!("{MADE_AGAIN}"),
        (Due::Done, None) | (Due::GaveUp | Due::Dry(..), _) => {}
        (Due::Make, _) => say!("First start with this pipeline list: every pipeline is made now, before the game (about 30 min on an RTX 4070). It is done once."),
    }
    let folder = game.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let archive = folder.join("shaders.rpf");
    let from = if archive.is_file() { archive } else { folder };
    // Read by the warm-up's recipes step; set before it starts its workers.
    warm_env(list);
    // Before anything: a crash or a closed window leaves this line alone, which does not count as a failed attempt
    // ([`due`]): that start is made again at the next one.
    note(&path, &format!("started {id}"));
    crate::warm::note_planned(false);
    if due == Due::Make && blobs {
        steps.before(&pipelines, &id);
    }
    let made = steps.make(from);
    // Where there was no memory for a doubted one alone, a list that was to be made is made, as with one that crashed in it. Behind a made one that counts like any
    // other start without memory: each would try it again, and each would be noted as gone well.
    let only_suspects = |e: &anyhow::Error| e.downcast_ref().is_some_and(|short: &Short| short.suspects);
    let made = made.or_else(|e| if due == Due::Make && only_suspects(&e) { Ok(()) } else { Err(e) });
    let whole = made.is_ok() && !crate::warm::was_interrupted();
    let no_room = made.as_ref().err().and_then(|e| room::of(e, &pipelines));
    let had_room = no_room.is_none();
    match no_room {
        Some(no_room) if !crate::warm::was_interrupted() => end_without_room(&pipelines, no_room),
        _ => note_end(&path, &id, (free, today), made),
    }
    if whole {
        steps.after(&pipelines);
        // (Behind that, which removes an older version's. And not before the end: cut off, it is not there.)
        let noted = std::fs::read_to_string(&path).unwrap_or_default();
        if let Some(own) = own.as_deref().filter(|own| !noted.lines().any(|line| line.starts_with(*own)))
            && let Some(there) = steps.files(&pipelines, &identity)
        {
            note(&path, &format!("{own}{there}"));
        }
    }
    // Leonida (this base): once it reached its plan, unless it was stopped, this precompile went over the book and the
    // learned list as they are now (the recipes put into the book included): a pipeline met in play it could not make
    // makes no later start due until the game meets another ([`met_due`]). One that failed before its plan (review B
    // F4) went over nothing: what the game met stays due.
    // But what it left undone is asked for again: the player is told that the next start tries it. Behind a list that is
    // made nobody else counts how often that failed.
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    if !had_room || crate::warm::was_interrupted() {
        return;
    }
    if whole && crate::warm::was_planned() {
        let (book, learned) = met_sizes(&pipelines);
        note(&path, &format!("seen {id} {book} {learned}"));
    } else if due == Due::Done && tally(&text, &id).failed >= TRIES {
        // ([`failed_said`] said it, wherever they failed.)
        note(&path, &format!("{RESTS} {id} {} {today}", what_is_left(&pipelines, &identity)));
    }
}

/// Leonida (this base): the book (Mandy's `known-pipelines.bin`: the pipelines the title created, `known::note`) and
/// the pipelines the game learned while playing (`learned-pipelines.bin`, `known::learn`), in the pipelines folder.
const BOOK: &str = "known-pipelines.bin";
const LEARNED: &str = "learned-pipelines.bin";

/// Leonida (this base): what a start with the list made says when pipelines the game met while playing are to be
/// made ([`met_due`]), then `: <their count>`. It begins with `pipelines:`, the lines of the step beta's launcher is
/// to show as they are under PLAY.
const MET_DUE: &str = "pipelines: the game met pipelines while playing that are not made yet";

/// Leonida (this base): the bytes of the book and of the learned list in `pipelines` (0 for one not there; the
/// learned list's 0 without `LEONIDA_PIPELINE_LEARN`, as the warm-up then leaves it out).
fn met_sizes(pipelines: &Path) -> (u64, u64) {
    let size = |name: &str| std::fs::metadata(pipelines.join(name)).map_or(0, |m| m.len());
    let learned = if leonida_hle::known_pipelines::learn_on() { size(LEARNED) } else { 0 };
    (size(BOOK), learned)
}

/// Leonida (this base): how many pipelines the game met while playing since the last precompile of the list `id`
/// (the records the book and the learned list gained past the bytes that precompile saw, `seen <id> <book>
/// <learned>` in the note; all of them without that line) that no precompile has made for this fingerprint: no
/// `<mark> <key>` line in `warm-done.txt` under the precompile's mark (`warm::driver_mark`) and none in
/// `warm-bad.txt`. `None` when there is none: one a precompile went over and could not make makes no later start
/// due until the game meets another. Cheap when nothing was met: the two files' sizes alone, the files read only
/// once one changed size (a list shorter than seen is counted from its start).
fn met_due(pipelines: &Path, note: &str, id: &str, fingerprint: &str) -> Option<usize> {
    let (book, learned) = met_sizes(pipelines);
    let (seen_book, seen_learned) = seen_noted(note, id).unwrap_or((0, 0));
    if book == seen_book && learned == seen_learned {
        return None;
    }
    let mut keys = Vec::new();
    for (name, bytes, seen) in [(BOOK, book, seen_book), (LEARNED, learned, seen_learned)] {
        // A list shorter than the precompile saw it (its torn end cut by the game, or written again) is counted from
        // its start (review A m4).
        let from = if bytes < seen { 0 } else { seen };
        if bytes != seen {
            keys.extend(keys_from(&std::fs::read(pipelines.join(name)).unwrap_or_default(), from));
        }
    }
    let done = std::fs::read_to_string(pipelines.join("warm-done.txt")).unwrap_or_default();
    let done = crate::warm::marked(&done, &crate::warm::driver_mark(fingerprint));
    let bad = std::fs::read_to_string(pipelines.join("warm-bad.txt")).unwrap_or_default();
    let bad_fp = leonida_hle::known_pipelines::bad_fp_on().then_some(fingerprint);
    let bad = crate::warm::bad_listed(&bad, bad_fp);
    let unmade = keys
        .iter()
        .filter(|key| !done.contains(key.as_str()) && !bad.contains(key.as_str()))
        .count();
    (unmade > 0).then_some(unmade)
}

/// Leonida (this base): how many pipelines `warm-bad.txt` in `pipelines` lists as suspects (they ended a precompile's
/// process once, `warm::strikes`: every line an earlier build wrote among them; under `fingerprint` with
/// `LEONIDA_WARM_BAD_FP`): the game keeps them out, and the next precompile makes them again (their line taken out once
/// made, marked out for good if one ends a process again). Those out for a replacement program
/// count too, until a precompile made them as translated (`leonida_gpu::pipeline::fallback`). `None` when there is none; cheap
/// without the file, the usual case.
fn suspects_due(pipelines: &Path, fingerprint: &str) -> Option<usize> {
    suspects_due_with(pipelines, fingerprint, leonida_hle::known_pipelines::learn_on())
}

/// [`suspects_due`] with the learned list in the precompile's or not (`learn`, `LEONIDA_PIPELINE_LEARN`): left out, a
/// learned pipeline's line is not counted (no precompile makes it, nor takes the line out, `warm::settle_strikes`:
/// counted, every start would be due).
fn suspects_due_with(pipelines: &Path, fingerprint: &str, learn: bool) -> Option<usize> {
    // (Review I3: not left out once marked made. A precompile stopped after it made a doubted one, before its tidy, left
    // the line, which the game still reads: the next start's precompile makes it once more and takes the line out.)
    Some(suspects_of(pipelines, fingerprint, learn).len()).filter(|n| *n > 0)
}

/// Their keys.
fn suspects_of(pipelines: &Path, fingerprint: &str, learn: bool) -> Vec<String> {
    use leonida_hle::known_pipelines as known;
    let Ok(text) = std::fs::read_to_string(pipelines.join(known::BAD_FILE)) else { return Vec::new() };
    let bad_fp = known::bad_fp_on().then_some(fingerprint);
    let mut suspects = crate::warm::strikes(pipelines, &text, bad_fp).doubted;
    if !learn && !suspects.is_empty() {
        let learned = keys_from(&std::fs::read(pipelines.join(LEARNED)).unwrap_or_default(), 0);
        for key in &learned {
            suspects.remove(key.as_str());
        }
    }
    suspects.into_iter().map(str::to_owned).collect()
}

/// Leonida (this base): the bytes of the book and of the learned list the last precompile of the list `id` went
/// over, as the note says (`seen <id> <book> <learned>`, the last such line).
fn seen_noted(note: &str, id: &str) -> Option<(u64, u64)> {
    note.lines()
        .filter_map(|line| {
            let mut words = line.strip_prefix("seen ")?.split_whitespace();
            (words.next()? == id).then_some(())?;
            Some((words.next()?.parse().ok()?, words.next()?.parse().ok()?))
        })
        .next_back()
}

/// Leonida (this base): the key of each record of a book's or learned list's bytes that begins at or after byte
/// `from` (Mandy's format, as `known::keys` reads it: a `u32` length, then the record, which begins with its 16-byte
/// key), in hex; a cut last record is left out.
fn keys_from(bytes: &[u8], from: u64) -> Vec<String> {
    let (mut keys, mut at) = (Vec::new(), 0);
    while let Some(len) = bytes.get(at..at + 4) {
        let len = u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize;
        let Some(record) = bytes.get(at + 4..at + 4 + len) else { break };
        if at as u64 >= from
            && let Some(key) = record.get(..16)
        {
            keys.push(key.iter().map(|b| format!("{b:02x}")).collect());
        }
        at += 4 + len;
    }
    keys
}

/// What is said of an attempt at the list `id` that ended so (`why`), once `note` has its `word`. The launcher takes the reason from between the
/// parentheses, and by "for now" and "for that was the second time" it knows that the next start does not try it again (`launcher/src-tauri/src/process.rs`,
/// `unmade_why`, `unmade`).
fn failed_said(why: &str, word: &str, note: &str, id: &str) -> String {
    let next = match (word, tally(note, id)) {
        (NO_MEMORY | WENT_ON, _) => "goes on from there",
        (_, Tally { failed: TRIES.., made: false, .. }) => "begins the game without it, for that was the second time",
        (_, Tally { failed: TRIES.., .. }) => "does not try it again for now, for that was the second time: it waits until the game meets another pipeline or a week has passed",
        (_, Tally { dry: DRY.., .. }) => "begins the game without it for now, until clearly more memory is free or a week has passed",
        _ => "tries again",
    };
    format!("The pipeline list's precompile failed ({why}); the next start {next}.")
}

/// The note after the precompile of the list `id` ended with `made` (Leonida, this base: in a function of its own
/// for its test): `done`, `not-made`, or nothing when it was interrupted ([`note_after`]).
/// `free`, `today`: how much memory the PC had left as it began, and on which day.
fn note_end(path: &Path, id: &str, (free, today): (Option<u64>, u64), made: anyhow::Result<()>) {
    match (note_after(&made, crate::warm::was_interrupted()), made) {
        (Some(_), Ok(())) => {
            note(path, &format!("done {id}"));
            say!("The pipeline list is made: later starts make only what is missing.");
        }
        (Some(word), Err(e)) => {
            let free = if word == NO_GAIN { format!(" {} {today}", free.unwrap_or(0) >> 20) } else { String::new() };
            note(path, &format!("{word} {id}{free}"));
            let text = std::fs::read_to_string(path).unwrap_or_default();
            say!("{}", failed_said(&format!("{e:#}"), word, &text, id));
        }
        (None, _) => say!("The pipeline list's precompile was stopped: the next start goes on."),
    }
}

/// A whole first start, its steps done by `steps`: for a test over a card that is not there (`warm/false_card.rs`).
#[cfg(test)]
pub(crate) fn whole(game: &Path, list: &Path, steps: &mut impl Steps) {
    ensure_with(game, list, steps);
}

/// What the next start does with the list once an attempt that ended with `made` is noted in the file `path`: for a test of whole precompiles
/// (`warm/false_card.rs`).
#[cfg(test)]
pub(crate) fn noted(path: &Path, made: anyhow::Result<()>) -> String {
    note_end(path, "a", (Some(1 << 30), 0), made);
    format!("{:?}", due(&std::fs::read_to_string(path).unwrap_or_default(), "a"))
}

/// The precompile ended for want of room on the drive: said, and not a failure of it, so nothing is noted that counts
/// ([`due`]). What was made is marked made (`warm::run`), and the next start with the room goes on from there.
fn end_without_room(pipelines: &Path, no_room: NoRoom) {
    say!(
        "The pipeline list's precompile failed ({no_room}): what is made is kept. Free {} GB on drive {}, then start the game again: it goes on from there.",
        no_room.gigabytes(),
        no_room.drive
    );
    note_unprepared(pipelines, Some(&no_room.into()));
}

impl From<NoRoom> for Unprepared {
    fn from(no_room: NoRoom) -> Unprepared {
        Unprepared::NoRoom { gigabytes: no_room.gigabytes(), drive: no_room.drive }
    }
}

/// In the pipelines folder, why the list is not made, for the game's own process ([`tell_the_game`]): `gave up`, or
/// `no room <gigabytes> <drive>`. Not there when it is made, or being made.
const UNPREPARED: &str = "not-prepared.txt";

fn note_unprepared(pipelines: &Path, why: Option<&Unprepared>) {
    let file = pipelines.join(UNPREPARED);
    let _ = match why {
        Some(Unprepared::GaveUp) => std::fs::write(file, "gave up\n"),
        Some(Unprepared::NoRoom { drive, gigabytes }) => std::fs::write(file, format!("no room {gigabytes} {drive}\n")),
        None => std::fs::remove_file(file),
    };
}

fn unprepared_noted(pipelines: &Path) -> Option<Unprepared> {
    let text = std::fs::read_to_string(pipelines.join(UNPREPARED)).ok()?;
    let line = text.trim();
    if line == "gave up" {
        return Some(Unprepared::GaveUp);
    }
    let (gigabytes, drive) = line.strip_prefix("no room ")?.split_once(' ')?;
    Some(Unprepared::NoRoom { drive: drive.to_owned(), gigabytes: gigabytes.to_owned() })
}

/// In the game's process, before the title: what the step noted is said on the screen, in the world, and in the log
/// (`leonida_gpu::disk`).
fn tell_the_game(game: &Path) {
    if !game.is_file() {
        return;
    }
    if let Some(why) = pipelines_of(game).and_then(|pipelines| unprepared_noted(&pipelines)) {
        tracing::warn!(?why, "the shaders were not made before the game: it makes them while playing, and stutters");
        leonida_gpu::disk::unprepared(why);
    }
}

/// Leonida (this base): [`due`] for the list's precompile for this translation, driver and blob naming (`id`: the
/// list's hash, the book's fingerprint, the naming's hash and the replacement shaders' digest): done only while what
/// was made is kept (`kept`, looked at only then: this device's blobs on disk, or none to keep). With the blobs folder
/// deleted the list is made again whole. Another translation's id (or naming, or set of replacement shaders) is
/// another: every listed pipeline is looked at again, and only one whose blob is not there is compiled. A new
/// driver's id is another too, and its blobs folder (one per card and driver) is empty: the whole list is compiled
/// again.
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
const MADE_AGAIN: &str = "The pipeline list's precompile runs again (made here for another translation, driver, naming of the pipeline blobs or set of replacement shaders, or its blobs are gone): the list is gone over before the game, and only a pipeline without its blob is compiled.";

/// Leonida (this base): whether the note says the list `list_hash` was made here before (for another translation or
/// driver, or for this one, its blobs gone since).
fn made_for_another_build(note: &str, list_hash: &str) -> bool {
    let made = format!("{list_hash}-");
    note.lines().any(|l| {
        l.strip_prefix("done ")
            .is_some_and(|id| id.starts_with(&made))
    })
}

/// What `ensure` puts in the environment for the warm-up, before it starts its workers: the shipped list `list`,
/// which its recipes step puts into the book (`recipes::before_warm`).
fn warm_env(list: &Path) {
    // SAFETY: no other thread reads the environment during this step (the title has not started).
    unsafe {
        std::env::set_var("LEONIDA_PIPELINE_RECIPES", list);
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

/// What the note gets after a precompile that ended with `made`: `done`, `not-made`, or nothing when it was
/// interrupted (the player's stop, Ctrl+C): that attempt leaves its `started` line alone ([`due`]). `went-on` for one
/// that did a good part of it ([`Short::went_on`]), else `no-memory` where the PC was short of it, or `no-gain` if that made next to nothing
/// ([`Short::gained`]).
fn note_after(made: &anyhow::Result<()>, interrupted: bool) -> Option<&'static str> {
    match (interrupted, made) {
        (true, _) => None,
        (false, Ok(())) => Some("done"),
        (false, Err(e)) if e.downcast_ref().is_some_and(Short::went_on) => Some(WENT_ON),
        (false, Err(e)) if e.downcast_ref().is_some_and(Short::had_no_memory) => {
            Some(if e.downcast_ref().is_some_and(Short::gained) { NO_MEMORY } else { NO_GAIN })
        }
        (false, Err(_)) => Some(FAILED),
    }
}

/// `leonida first-start <game exe>`: the step itself, in a process of its own.
pub(crate) fn run(game: &Path) -> anyhow::Result<()> {
    // Nothing is prepared for a card that cannot run the game.
    leonida_gpu::refusal::require_device();
    ensure(game);
    Ok(())
}

/// Before the title in `run`: when the list is due, `leonida first-start` makes it in a child process and this
/// one waits. (On this base the child is started at each start with a shipped list, and finds whether it is due.)
/// The title's process keeps its address space as the title wants it (the libraries the precompile
/// loads would otherwise take addresses the title's image wants).
pub(crate) fn before_title(game: &Path, tried: bool) {
    before_title_with(game, tried, shipped);
    tell_the_game(game);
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
    crate::native::not_asked_of(&mut child);
    // Leonida (this base): in the job that ends it, and its processes, with this one: a launcher that ends only
    // this process (beta's Stop) ends the whole first start.
    let started = crate::warm::spawn_in_job(&mut child);
    #[cfg(test)]
    crate::warm::tests::note_started(&started);
    match started.and_then(|mut child| child.wait()) {
        // The card cannot run the game: the step has said so, and the title would only find it out again.
        Ok(ended) if ended.code() == Some(leonida_gpu::refusal::EXIT) => std::process::exit(leonida_gpu::refusal::EXIT),
        Ok(_) => {}
        Err(e) => say!("The pipeline list's precompile could not be started ({e}); the game starts without it."),
    }
}

#[cfg(test)]
mod tests {
    use leonida_gpu::pipeline::unanswered::NoAnswer;

    use super::*;

    /// While the shaders are made a time is said only with the whole list due, and only when an earlier preparation tells
    /// how long it takes: not for a few pipelines the game met, nor at a PC's first preparation.
    #[test]
    fn a_time_is_said_beside_the_shaders_only_for_the_whole_list() {
        use leonida_time_left::{Pipelines, step};
        let said = |of: &Preparation, met: Option<usize>| {
            let foresee = |identity: &str, most| {
                assert_eq!(identity, "B1");
                let pipelines = Pipelines { drawn: 0, others: most, at_once: 16, each: 40 };
                Some(ToDo { pipelines, ..ToDo::default() })
            };
            // (It is looked at on a thread of its own: up to 5 s are waited for it where it is.)
            let looks = if met.is_none() && of.foresees() { 500 } else { 5 };
            translated_beside(of, foreseeable("B1", met, 100_000), foresee, || {
                (0..looks).find_map(|_| {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    Some(of.say(of.secs(), Some(170.0))).filter(|left| *left > 0.0)
                })
            })
        };
        let took = [(step::OTHERS, 1_600.0, 100_000.0), (step::STARTS, 7_500.0, 2_500.0)];
        let known = |name| crate::warm::tests::remembering(name, &took);
        // 170 s of shaders, and (1,600 + 7,500) / 16 of pipelines.
        assert_eq!(said(&known("beside"), None).map(f64::round), Some(739.0));
        assert_eq!(said(&known("beside-met"), Some(27)), None);
        assert_eq!(said(&Preparation::new(None), None), None);
    }

    #[test]
    fn a_list_is_made_once_and_given_up_after_two_failures() {
        assert_eq!(due("", "a"), Due::Make);
        assert_eq!(due("done b\n", "a"), Due::Make, "another list");
        assert_eq!(due("not-made a\n", "a"), Due::Make);
        assert_eq!(due("not-made a\nnot-made a\n", "a"), Due::GaveUp);
        // What builds up to 2.2.0 noted, for pipelines the host refuses too (issue 4010): looked at again.
        assert_eq!(due("failed a\nfailed a\n", "a"), Due::Make);
        assert_eq!(due("failed a\nfailed a\nnot-made a\n", "a"), Due::Make);
        assert_eq!(due("not-made a\nnot-made b\n", "a"), Due::Make);
        assert_eq!(due("not-made a\ndone a\n", "a"), Due::Done);
        assert_eq!(due("done a\r\n", "a"), Due::Done, "a line ending of Windows");
        assert_eq!(due("nonsense\n", "a"), Due::Make);
        // An attempt that crashed or was closed leaves only its `started` line.
        assert_eq!(due("started a\n", "a"), Due::Make);
        assert_eq!(due("started a\nstarted a\n", "a"), Due::Make, "closed twice: made again");
        assert_eq!(due("started a\nstarted a\nstarted a\nnot-made a\n", "a"), Due::Make, "one error");
        assert_eq!(due("started a\nnot-made a\nstarted a\nnot-made a\n", "a"), Due::GaveUp, "two errors");
        assert_eq!(due("started a\ndone a\n", "a"), Due::Done);
        assert_eq!(due("started b\nstarted b\n", "a"), Due::Make, "another list's attempts");
    }

    /// A list noted as made of which less than half is there is made again, once. A short one is left alone, for a few files say nothing; so is one that is whole.
    #[test]
    fn a_list_of_which_most_is_missing_is_told_by_its_files() {
        // (Of the shipped list's 94,378 some 78,600 leave a file.)
        let all = room::compiled_of(94_378) as usize;
        assert_eq!([0, 30_000, 39_000, 39_400, 78_600].map(|there| are_most_missing(all, there)), [true, true, true, false, false]);
        assert!(!are_most_missing(7_999, 0) && are_most_missing(8_000, 3_999) && !are_most_missing(8_000, 4_000));
        assert_eq!(without("done a\nstarted b\nseen a 1 2\ndone ab\n", "a"), "started b\ndone ab\n");
    }

    /// A precompile the player stopped (or one whose processes were interrupted) is noted neither `done` nor
    /// `not-made`: the next start makes it again, and a stop never counts towards giving up. It used to be noted
    /// `done` when the interrupt hit only the workers (the warm-up then returned well).
    #[test]
    fn an_interrupted_precompile_is_noted_neither_done_nor_failed() {
        let well: anyhow::Result<()> = Ok(());
        let badly: anyhow::Result<()> = Err(anyhow::anyhow!("no folder"));
        assert_eq!(note_after(&well, false), Some("done"));
        assert_eq!(note_after(&well, true), None);
        assert_eq!(note_after(&badly, false), Some(FAILED));
        assert_eq!(note_after(&badly, true), None);
    }

    /// The card is lost now and then on some PCs: a start that made its part is no failure, however many there are.
    #[test]
    fn an_attempt_that_went_on_is_no_failure_and_the_count_begins_anew() {
        let short = |made, why| anyhow::Error::from(Short { unmade: 1_000 - made, planned: 1_000, made, why, ..Default::default() });
        let lost = Some(NoAnswer::CardLost);
        assert_eq!(note_after(&Err(short(300, lost)), false), Some(WENT_ON));
        assert_eq!(note_after(&Err(short(300, lost).context("the precompile")), false), Some(WENT_ON));
        assert_eq!(note_after(&Err(short(3, lost)), false), Some(FAILED));
        assert_eq!(note_after(&Err(short(300, lost)), true), None, "the player stopped it");
        assert_eq!(due("not-made a\nwent-on a\nnot-made a\n", "a"), Due::Make);
        assert_eq!(due("went-on a\nnot-made a\nnot-made a\n", "a"), Due::GaveUp);
        assert_eq!(due("not-made a\nwent-on b\nnot-made a\n", "a"), Due::GaveUp, "another list");
    }

    /// A PC that was short of memory may have more of it tomorrow: the next start tries again, and however often where each brings the list on. What else
    /// failed counts as before.
    #[test]
    fn a_pc_short_of_memory_never_gives_the_list_up() {
        let short = |made, why| Err(anyhow::Error::from(Short { unmade: 1_000 - made, planned: 1_000, made, why, ..Default::default() }));
        let memory = Some(NoAnswer::NoMemory);
        // (Of a thousand that were left.)
        assert_eq!([0, 3, 9].map(|made| note_after(&short(made, memory), false)), [Some(NO_GAIN); 3], "next to nothing");
        assert_eq!([10, 99, 100].map(|made| note_after(&short(made, memory), false)), [Some(NO_MEMORY), Some(NO_MEMORY), Some(WENT_ON)]);
        assert_eq!(note_after(&short(3, memory), true), None, "the player stopped it");
        // One is much of a short list, and nothing is no gain where nothing was left either (the last step alone found no memory).
        let of = |made, planned| note_after(&Err(anyhow::Error::from(Short { unmade: planned - made, planned, made, why: memory, ..Default::default() })), false);
        assert_eq!([of(1, 100), of(1, 101), of(0, 0)], [Some(NO_MEMORY), Some(NO_GAIN), Some(NO_GAIN)]);
        // But three in a row that made next to nothing are enough, until clearly more is free than the most they had.
        let after = |note: &str| due(&note.replace(';', "\n"), "a");
        assert_eq!(after("no-gain a 3000;no-gain a 2000"), Due::Make);
        assert_eq!(after("no-gain a 3000 8;no-gain b 9000 9;no-gain a 2000 8;no-gain a 2500 9"), Due::Dry(3000, 9));
        assert_eq!(after("no-gain a 3000;no-gain a 2000;no-memory a;no-gain a 2500"), Due::Make, "one of them made some");
        assert_eq!(after("no-gain a 3000;no-gain a 2000;went-on a;no-gain a 2500"), Due::Make);
        assert_eq!(after("no-gain a 3000;no-gain a 2000;no-gain a 2500;not-made a;not-made a"), Due::GaveUp);
        assert_eq!(after("no-gain a 3000;no-gain a 2000;no-gain a 2500;done a"), Due::Done);
        assert_eq!(due(&format!("{NO_MEMORY} a\n").repeat(9), "a"), Due::Make);
        assert_eq!(due(&format!("not-made a\n{NO_MEMORY} a\nnot-made a\n"), "a"), Due::GaveUp, "that one says nothing of the driver");
        assert_eq!(after("no-gain a 3000;no-gain a 2000;not-made a;no-gain a 2500"), Due::Make, "one of them failed for something else");
        // Behind a made list they count in the same way, and never as failures. That what is left rests does not count them anew.
        let of = |note: &str| tally(&note.replace(';', "\n"), "a");
        assert_eq!(of(&format!("done a;started a;{NO_MEMORY} a;not-made a;{NO_MEMORY} a")), Tally { made: true, failed: 1, begun: true, ..Tally::default() });
        assert!(!of("started a;done a;looked a card").begun && of("done a;started a;went-on a").begun);
        assert_eq!(of("no-gain a 9000 1;done a;no-gain a 3000 2;seen a 1 2;no-gain a 2000 3;no-gain b 1 4"), Tally { made: true, dry: 2, had: 3000, day: 3, ..Tally::default() });
        let rests = Some(("1 2 -".to_owned(), 3));
        assert_eq!(of("done a;not-made a;not-made a;rests a 1 2 - 3"), Tally { made: true, rests: rests.clone(), ..Tally::default() });
        assert_eq!([of("done a;rests a 1 2 - 3;not-made a").rests, of("done a;rests a 1 2 - 3;done a").rests], [rests, None]);
    }

    /// The player reads what the next start does, and what helps: that is not the driver where there was no memory. The launcher finds the reason in each.
    #[test]
    fn what_is_said_of_a_failure_is_what_the_next_start_does() {
        let said = |word: &str, note: &str| failed_said("why (so)", word, note, "a");
        for (word, note, has) in [
            (FAILED, "not-made a\n", "tries again"),
            (FAILED, "not-made a\nnot-made a\n", "begins the game without it"),
            (FAILED, "done a\nseen a 1 2\nnot-made a\n", "tries again"),
            (FAILED, "done a\nseen a 1 2\nnot-made a\nnot-made a\n", "does not try it again for now, for that was the second time: it waits until the game meets another pipeline"),
            (WENT_ON, "not-made a\nwent-on a\n", "goes on from there"),
            (NO_MEMORY, "not-made a\nno-memory a\n", "goes on from there"),
            (NO_GAIN, "no-gain a 1\nno-gain a 1\n", "tries again"),
            (NO_GAIN, "no-gain a 1\nno-gain a 1\nno-gain a 1\n", "begins the game without it for now, until clearly more memory is free or a week has passed"),
            (NO_GAIN, "done a\nseen a 1 2\nno-gain a 1\nno-gain a 1\n", "tries again"),
            (NO_GAIN, "done a\nseen a 1 2\nno-gain a 1\nno-gain a 1\nno-gain a 1\n", "begins the game without it for now, until"),
        ] {
            let said = said(word, note);
            assert!(said.starts_with("The pipeline list's precompile failed (why (so)); the next start ") && said.contains(has), "{word} {note}: {said}");
        }
        let short = |why, stood| Short { unmade: 900, planned: 1_000, why, stood, ..Default::default() }.to_string();
        assert!(short(Some(NoAnswer::NoMemory), false).contains("close other programs"), "{}", short(Some(NoAnswer::NoMemory), false));
        assert!(!short(Some(NoAnswer::CardLost), false).contains("close other programs"));
        assert!(short(None, true).starts_with("the graphics driver finished none for 20 minutes: 900 "), "{}", short(None, true));
    }

    /// Leonida (this base): the list is made again for a translation or a driver whose blobs are not there yet (the
    /// note's id follows the book's fingerprint), and when this device's blobs are gone; a list made for this
    /// fingerprint with its blobs on disk is passed over at once, the blobs' look not even taken while not done.
    #[test]
    fn a_new_translation_or_driver_makes_the_list_again() {
        let note = "started L-a\ndone L-a\n";
        assert_eq!(
            due_now(note, "L-a", || true),
            Due::Done,
            "this fingerprint, its blobs there"
        );
        assert_eq!(
            due_now(note, "L-b", || true),
            Due::Make,
            "another translation or driver"
        );
        assert_eq!(
            due_now(note, "L-a", || false),
            Due::Make,
            "this fingerprint's blobs gone"
        );
        assert_eq!(due_now("", "L-a", || panic!("not looked at")), Due::Make);
        assert_eq!(
            due_now("not-made L-a\nnot-made L-a\n", "L-a", || panic!(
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
    /// `LEONIDA_GAME_DIR`'s); the pipelines made with the shipped list given to the warm-up
    /// (`LEONIDA_PIPELINE_RECIPES`, Mandy's); nothing but the identity and the blobs' look when the list is made for
    /// this fingerprint and naming; all of it again for another translation or driver, and (review A M2) for a build
    /// that names the blobs otherwise, its translation unchanged.
    #[test]
    fn the_first_start_locks_then_makes_with_the_shipped_list_for_each_fingerprint_and_naming() {
        let root = sides_root("steps");
        let said = side(&root, "steps", "steps", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let (steps, note) = said.split_once('#').unwrap();
        let made = "identity+locked+folder,make+locked+recipes";
        assert_eq!(steps, format!("{made}|identity+locked+folder,kept|{made}|{made}"));
        assert_eq!(
            note,
            "started L-B1-N1;done L-B1-N1;seen L-B1-N1 0 0;started L-B2-N1;done L-B2-N1;seen L-B2-N1 0 0;\
             started L-B2-N2;done L-B2-N2;seen L-B2-N2 0 0"
        );
    }

    /// Leonida (this base): a start that finds nothing due says so in one line, `pipelines: ... (N ms)` (the lines of
    /// the step beta's launcher is to show as they are under PLAY begin with `pipelines:`): the next start of the same
    /// build and naming (the second of four) says it, the starts that make the list do not.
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
    /// here, and the line for a list made again when it was made for another translation or naming of the blobs (the
    /// third and fourth of four starts): beta's launcher shows both under PLAY.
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
        assert_eq!(said.len(), 3, "{text}");
        assert!(
            said[0].starts_with("First start with this pipeline list"),
            "{text}"
        );
        assert_eq!(said[1..], [MADE_AGAIN, MADE_AGAIN]);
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

    /// Leonida (this base): a list made for this fingerprint counts as kept, though no blob of it is on disk, when none
    /// is to be kept: the store switched off (`LEONIDA_WARM_LIBRARY=0`), or given up for this fingerprint (failed
    /// twice, `library-failed.txt`). It ran again at every start. One failure of the store, or neither, keeps the
    /// blobs' look.
    #[test]
    fn with_no_blobs_to_keep_a_made_list_is_kept() {
        let root = sides_root("kept");
        let dir = root.join("kept");
        std::fs::create_dir_all(&dir).unwrap();
        let fingerprint = "00000000000000aa";
        let kept = |extra: &[(&str, &str)]| side(&root, "kept", "kept", extra);
        let nothing_set = kept(&[]);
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
        assert_eq!(store_off, "1 1");
        assert_eq!(gave_up, "1 1");
    }

    /// Leonida (this base): with no blobs folder the store keeps nothing, by design: as `warm::store_as_blobs` counts
    /// after its process, a store that ended well leaves none unkept, so the precompile fails no first start (each
    /// would be noted `not-made`, and the list given up after two); one that did not end well still leaves all of them.
    /// With this device's blobs folder (the store set up as `warm::run` sets up its folder), what it did not keep
    /// counts. (Beta's test of this count had the warm manifest switched off; this base has no manifest, and the store
    /// keeps nothing by design only with no blobs folder: the device is asked, so it needs one.)
    #[test]
    #[ignore = "needs a D3D12 device: cargo test -p leonida with_no_blobs_folder_what_the_store_did_not_keep_fails_no_precompile -- --ignored"]
    fn with_no_blobs_folder_what_the_store_did_not_keep_fails_no_precompile() {
        let root = sides_root("store-count");
        let said = side(&root, "store-count", "unkept", &[("LEONIDA_WARM_DONE_ALL", "0")]);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            said, "0 10 10 10",
            "of 10 given, none kept: with no blobs folder, after a store that ended well, then one that did not; then the \
             same with this device's blobs folder"
        );
    }

    /// Leonida (this base): with no blobs folder (no adapter or driver identity) nothing the first start makes is kept
    /// for a later start, so no blob is ever on disk: the list is made once, as Mandy's (`done <list>`, the list's
    /// hash alone), and the next start asks nothing but the identity (not the blobs' look, which never holds there).
    /// It ran again at every start.
    #[test]
    fn with_no_blobs_folder_the_list_is_made_once() {
        let root = sides_root("no-blobs");
        let said = side(&root, "no-blobs", "steps", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let (steps, note) = said.split_once('#').unwrap();
        assert_eq!(
            steps,
            "identity+locked+folder,make+locked+recipes|identity+locked+folder"
        );
        assert_eq!(note, "started L;done L;seen L 0 0");
    }

    /// Leonida (this base): a start whose note holds two failures for this list, fingerprint and naming (`not-made <id>`
    /// twice) gives up, as `ensure` runs it: nothing asked but the identity (no pipelines made, the blobs' look not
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
            "identity+locked+folder#not-made L-B1-N1;not-made L-B1-N1",
            "{text}"
        );
        let gave_up = text
            .lines()
            .filter(|l| l.starts_with("The pipeline list's precompile failed twice on this PC"))
            .count();
        assert_eq!(gave_up, 1, "{text}");
        assert!(!text.lines().any(|l| l.starts_with(NOTHING_DUE)), "{text}");
    }

    /// A version removes what it does not use once: not again with another setting, nor when an older one is started
    /// again; a precompile cut short goes on from the time it first began.
    #[test]
    fn a_new_version_removes_the_earlier_ones_pipelines_once() {
        assert_eq!(sweep_since("", "L-A-N", 200), Some(None));
        assert_eq!(sweep_since("since L-A-N 50\nsince L-B-N 60\n", "L-B-N", 200), Some(Some(60)));
        assert_eq!(sweep_since("since L-A-N 50\nswept 200\n", "L-A-N", 200), None);
        assert_eq!(sweep_since("swept 200\n", "L-A-N", 100), None, "an older version");
        assert_eq!(sweep_since("swept 100\nswept 200\n", "L-C-N", 300), Some(None));
        assert_eq!(sweep_since("", "L-A-N", 0), None, "a source time not known");
        // From B to C, B's stay and A's go. A version that noted nothing is not known.
        let notes = "since L-A-N 50\nswept 90\nsince L-B-N 100\nswept 190\nsince L-C-N 200\n";
        assert_eq!(version_before(notes, "L-C-N", 200), Some(("L-B-N", 100)));
        assert_eq!(version_before(notes, "L-B-N", 100), Some(("L-A-N", 50)));
        assert_eq!(version_before(notes, "L-A-N", 50), None);
        assert_eq!(version_before("swept 90\n", "L-C-N", 200), None);
        // Older translations go: only the lists whose own stay are still made.
        let made = "started L-A-N\ndone L-A-N\nstarted L-B-N\ndone L-B-N\nstarted L-C-N\ndone L-C-N\nseen L-C-N 1 2\n";
        let left = |own, spares| still_made(made, notes, own, spares).matches("done ").count();
        assert!(still_made(made, notes, Some("L-C-N"), true).contains("done L-B-N\n") && left(Some("L-C-N"), true) == 2);
        assert!(still_made(made, notes, Some("L-C-N"), false).contains("done L-C-N\n") && left(Some("L-C-N"), false) == 1);
        // A new version D, whose own id is known or not yet: C's stays, or none.
        assert!(still_made(made, notes, Some("L-D-N"), true).contains("done L-C-N\n") && left(Some("L-D-N"), true) == 1);
        assert!(still_made(made, notes, None, true).contains("done L-C-N\n") && left(None, true) == 1);
        assert_eq!((left(Some("L-D-N"), false), left(None, false)), (0, 0));
        assert!(still_made(made, notes, None, false).ends_with("seen L-C-N 1 2\n"));
        let note = "done L-A-N\nseen L-A-N 1 2\nstarted L-B-N\ndone L-B-N\nseen L-B-N 3 4\n";
        assert_eq!(only_of(note, "L-B-N"), "started L-B-N\ndone L-B-N\nseen L-B-N 3 4\n");
    }

    /// A first start's steps that note what they are asked, and how ([`ensure_with`]).
    struct Noted {
        /// What the identity is.
        identity: &'static str,
        /// What the naming hash is.
        naming: &'static str,
        /// Whether the device keeps blobs in a folder; blobs are on disk once asked only with one.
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
        fn naming(&mut self) -> String {
            self.naming.to_owned()
        }
        fn blobs_folder(&mut self) -> bool {
            self.blobs
        }
        fn kept(&mut self, _pipelines: &Path, _identity: &str) -> bool {
            self.asked.push("kept".to_owned());
            self.blobs
        }
        fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
            let pipelines = crate::warm::folder()?;
            self.note("make", &pipelines, false);
            // As the warm-up does once it chose what to make.
            crate::warm::note_planned(true);
            // The warm-up is given the shipped list (`LEONIDA_PIPELINE_RECIPES`, [`warm_env`]).
            if std::env::var_os("LEONIDA_PIPELINE_RECIPES").is_some_and(|list| Path::new(&list).ends_with("list.bin")) {
                self.asked.last_mut().expect("noted").push_str("+recipes");
            }
            Ok(())
        }
    }

    /// One record of a book or a learned list of key `key` (16 times the byte): its length, then the record (here
    /// its key and no shader: only the key is read, [`keys_from`]).
    fn record(key: u8) -> Vec<u8> {
        let mut record = vec![key; 16];
        record.extend([0, 0]);
        let mut entry = (record.len() as u32).to_le_bytes().to_vec();
        entry.extend(record);
        entry
    }

    /// Appends the records of `keys` to the list `name` in `dir`, as the game does while playing.
    fn meet(dir: &Path, name: &str, keys: &[u8]) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(name)).unwrap();
        for &key in keys {
            f.write_all(&record(key)).unwrap();
        }
    }

    /// A pipelines folder of its own for a test of [`met_due`].
    fn met_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("leonida-first-start-met-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Leonida (this base): a pipeline the game learned while playing that no precompile made for this fingerprint
    /// makes a start with the list made due; with its mark (`warm-done.txt`), or kept out by `warm-bad.txt`, it does
    /// not; one a precompile went over and could not make makes no later start due until the game learns another.
    #[test]
    fn a_learned_pipeline_not_made_yet_makes_the_start_due() {
        let dir = met_dir("learned");
        let (fp, key) = ("00000000000000aa", "ab".repeat(16));
        assert_eq!(met_due(&dir, "", "L-x", fp), None, "nothing learned");
        meet(&dir, LEARNED, &[0xab]);
        assert_eq!(met_due(&dir, "", "L-x", fp), Some(1), "learned, not made");
        let done = dir.join("warm-done.txt");
        std::fs::write(&done, format!("{} {key}\n", crate::warm::driver_mark(fp))).unwrap();
        assert_eq!(met_due(&dir, "", "L-x", fp), None, "made for this fingerprint");
        assert_eq!(met_due(&dir, "", "L-x", "00000000000000bb"), Some(1), "made for another one only");
        std::fs::remove_file(&done).unwrap();
        std::fs::write(dir.join("warm-bad.txt"), format!("{key} exit code: 0xc0000005\n")).unwrap();
        assert_eq!(met_due(&dir, "", "L-x", fp), None, "kept out by warm-bad.txt");
        std::fs::remove_file(dir.join("warm-bad.txt")).unwrap();
        let (book, learned) = met_sizes(&dir);
        let seen = format!("seen L-x {book} {learned}\n");
        assert_eq!(met_due(&dir, &seen, "L-x", fp), None, "gone over already");
        assert_eq!(met_due(&dir, &format!("seen L-y {book} {learned}\n"), "L-x", fp), Some(1), "another list's");
        meet(&dir, LEARNED, &[0xcd]);
        assert_eq!(met_due(&dir, &seen, "L-x", fp), Some(1), "learned another since");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base): a pipeline that ended a precompile's process once (a line of `warm-bad.txt` without the mark
    /// of a second end, every line an earlier build wrote among them) makes a start with the list made due until a
    /// precompile made it for this fingerprint or it ended a process again; nothing without the file, nor with an
    /// interrupt's line alone.
    #[test]
    fn a_pipeline_that_ended_a_process_once_makes_the_start_due() {
        let dir = met_dir("doubted");
        let (fp, a, b) = ("00000000000000aa", "ab".repeat(16), "cd".repeat(16));
        assert_eq!(suspects_due(&dir, fp), None, "no file");
        let bad = dir.join("warm-bad.txt");
        std::fs::write(&bad, format!("{a} exit code: 0xc000013a\n")).unwrap();
        assert_eq!(suspects_due(&dir, fp), None, "an interrupt's line");
        std::fs::write(&bad, format!("{a} exit code: 0xffffffff\n{b} hung for 180 s\n")).unwrap();
        assert_eq!(suspects_due(&dir, fp), Some(2), "an earlier build's lines");
        // Marked made by a precompile stopped before it took the line out (review I3): still due, as the game still
        // keeps it out.
        std::fs::write(dir.join("warm-done.txt"), format!("{} {a}\n", crate::warm::driver_mark(fp))).unwrap();
        assert_eq!(suspects_due(&dir, fp), Some(2), "one marked made, its line still there");
        std::fs::write(&bad, format!("{a} exit code: 0xffffffff\n{b} hung for 180 s\n{b} fp={fp} exit code: 0xc0000005 (twice)\n"))
            .unwrap();
        assert_eq!(suspects_due(&dir, fp), Some(1), "the other out for good");
        let twice = |fp: &str| format!("{a} {fp}exit code: 0xffffffff (twice)\n{b} {fp}exit code: 0xc0000005 (twice)\n");
        std::fs::write(&bad, twice(&format!("fp={fp} "))).unwrap();
        assert_eq!(suspects_due(&dir, fp), None, "both out for good");
        // Put out by a version that did not note its driver and translation (up to 2.1.4): one more try.
        std::fs::write(&bad, twice("")).unwrap();
        assert_eq!(suspects_due(&dir, fp), Some(2), "an earlier version's, tried again");
        // Review minors: a blank line is no doubted one; with the learned list left out, a learned pipeline's line is not
        // counted (nothing would take it out), with it in, it is.
        std::fs::write(&bad, "\n\n").unwrap();
        assert_eq!(suspects_due(&dir, fp), None, "blank lines");
        meet(&dir, LEARNED, &[0xab]);
        std::fs::write(&bad, format!("{a} exit code: 1\n{b} exit code: 1\n")).unwrap();
        assert_eq!(suspects_due_with(&dir, fp, false), Some(1), "the learned one left out");
        assert_eq!(suspects_due_with(&dir, fp, true), Some(2), "the learned list in");
        std::fs::write(&bad, format!("{a} exit code: 1\n")).unwrap();
        assert_eq!(suspects_due_with(&dir, fp, false), None, "only the learned one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base, review I2/I3/F2): a start with the list made and nothing met is due while `warm-bad.txt`
    /// holds a doubted one, even one marked made (a precompile stopped before its tidy), and says it as pipelines met not
    /// made yet; once the doubted one is marked out for good, nothing is due.
    #[test]
    fn a_start_with_a_suspect_left_makes_the_list_again() {
        let root = sides_root("doubted");
        let text = side_output(&root, "doubted", "doubted", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let said = text.lines().find_map(|l| l.strip_prefix("doubted ")).unwrap_or_else(|| panic!("{text}"));
        let made = "identity+locked+folder,make+locked+recipes";
        assert_eq!(said.trim(), format!("{made}|identity+locked+folder,kept,make+locked+recipes|identity+locked+folder,kept"));
        assert_eq!(text.lines().filter(|l| *l == format!("{MET_DUE}: 1")).count(), 1, "{text}");
    }

    /// Leonida (this base): a pipeline the title created while playing that the book did not hold (a record the book
    /// gained since the last precompile) and that no precompile made for this fingerprint makes a start with the list
    /// made due; with its mark it does not; the book's records that precompile went over do not count again.
    #[test]
    fn a_pipeline_the_book_gained_in_play_makes_the_start_due() {
        let dir = met_dir("book");
        let fp = "00000000000000aa";
        let mark = crate::warm::driver_mark(fp);
        meet(&dir, BOOK, &[0x01, 0x02]);
        std::fs::write(dir.join("warm-done.txt"), format!("{mark} {}\n{mark} {}\n", "01".repeat(16), "02".repeat(16))).unwrap();
        let (book, learned) = met_sizes(&dir);
        let seen = format!("started L-x\ndone L-x\nseen L-x {book} {learned}\n");
        assert_eq!(met_due(&dir, &seen, "L-x", fp), None, "the book as the precompile saw it");
        meet(&dir, BOOK, &[0x03]);
        assert_eq!(met_due(&dir, &seen, "L-x", fp), Some(1), "the title created one in play");
        std::fs::write(dir.join("warm-done.txt"), format!("{mark} {}\n", "03".repeat(16))).unwrap();
        assert_eq!(met_due(&dir, &seen, "L-x", fp), None, "made since");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base, review A m4): a list shorter than the precompile saw it (its torn end cut by the game, or
    /// the file deleted and written again) is counted from its start: a pipeline in it no precompile made makes the
    /// start due, though the file did not grow past the bytes the note holds.
    #[test]
    fn a_list_shorter_than_seen_is_counted_from_its_start() {
        let dir = met_dir("shorter");
        let fp = "00000000000000aa";
        let mark = crate::warm::driver_mark(fp);
        meet(&dir, BOOK, &[0x01, 0x02]);
        std::fs::write(dir.join("warm-done.txt"), format!("{mark} {}\n{mark} {}\n", "01".repeat(16), "02".repeat(16))).unwrap();
        let (book, learned) = met_sizes(&dir);
        let seen = format!("seen L-x {book} {learned}\n");
        assert_eq!(met_due(&dir, &seen, "L-x", fp), None, "as the precompile saw it");
        std::fs::remove_file(dir.join(BOOK)).unwrap();
        meet(&dir, BOOK, &[0x04]);
        assert_eq!(met_due(&dir, &seen, "L-x", fp), Some(1), "written again, shorter");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base): a start after a session that met pipelines (one the title created, one the game learned)
    /// makes them before the game, as `ensure` runs (the list made before, its blobs there): the start says so, and
    /// makes; the start after it, with nothing met since, makes nothing.
    #[test]
    fn a_start_after_a_session_that_met_pipelines_makes_them() {
        let root = sides_root("met");
        let text = side_output(&root, "met", "met", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let said = text.lines().find_map(|l| l.strip_prefix("met ")).unwrap_or_else(|| panic!("{text}"));
        let (steps, note) = said.trim().split_once('#').unwrap();
        let made = "identity+locked+folder,make+locked+recipes";
        assert_eq!(steps, format!("{made}|identity+locked+folder,kept,make+locked+recipes|identity+locked+folder,kept"));
        assert_eq!(note, "started L-B1-N1;done L-B1-N1;seen L-B1-N1 0 0;started L-B1-N1;done L-B1-N1;seen L-B1-N1 22 22");
        assert_eq!(text.lines().filter(|l| *l == format!("{MET_DUE}: 2")).count(), 1, "{text}");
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

    /// Leonida (this base): after an interrupted precompile the note gets neither `done` nor `not-made`, as
    /// `ensure` writes it ([`note_end`]); after one that ended well, `done`.
    #[test]
    fn the_note_after_an_interrupt_holds_no_end() {
        let _serial = crate::warm::tests::INTERRUPT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("leonida-first-start-note-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(MARK);
        crate::warm::note_interrupted(true);
        note_end(&path, "a", (None, 0), Ok(()));
        assert_eq!(std::fs::read_to_string(&path).unwrap_or_default(), "");
        crate::warm::note_interrupted(false);
        note_end(&path, "a", (None, 0), Ok(()));
        note_end(&path, "b", (None, 0), Err(anyhow::anyhow!("no folder")));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "done a\nnot-made b\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base): a precompile that left pipelines unmade or not kept by the store is noted `not-made`, not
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
        note_end(&path, "a", (None, 0), crate::warm::ended(4, 0).map_err(Into::into));
        assert_eq!(
            due(&read(), "a"),
            Due::Make,
            "workers stopped with 4 pipelines unmade"
        );
        note_end(&path, "a", (None, 0), crate::warm::ended(0, 3).map_err(Into::into));
        assert_eq!(
            due(&read(), "a"),
            Due::GaveUp,
            "then 3 the store did not keep"
        );
        note_end(&path, "b", (None, 0), crate::warm::ended(0, 0).map_err(Into::into));
        assert_eq!(due(&read(), "b"), Due::Done);
        // One that did a tenth of its work is no failure.
        let went_on = crate::warm::Short { unmade: 90, planned: 100, made: 10, ..Default::default() };
        note_end(&path, "c", (None, 0), Err(went_on.into()));
        assert_eq!(read(), "not-made a\nnot-made a\ndone b\nwent-on c\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The game's and the precompile's store process in processes of their own, as the identity tests run them:
    /// `mode` is `game` or `step`, `what` `env` (the settings the identity takes in, no device) or `identity` (the
    /// book's fingerprint each has, with a device). Its line's value.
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
            .env_remove("LEONIDA_PIPELINE_RECIPES")
            .env_remove("LEONIDA_WARM_LIBRARY")
            .env_remove("LEONIDA_HALF_PAIRS")
            .env_remove("LEONIDA_ANISO_16")
            .env_remove("LEONIDA_STATIC_ANISO");
        for (key, value) in extra {
            // (An empty value: the variable is not set.)
            if value.is_empty() { command.env_remove(key) } else { command.env(key, value) };
        }
        let out = output_retried(&mut command).unwrap_or_else(|e| panic!("{mode}: the test program did not start: {e}"));
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{mode}: {text}\n{}", String::from_utf8_lossy(&out.stderr));
        text
    }

    /// `command`'s output, started again (up to 5 times, 200 ms apart) when Windows refuses to start the test program
    /// for a moment: access denied (5) or a sharing violation (32), as when something else has the freshly built exe
    /// open (an antivirus scan). Seen once in the full suite on an RTX 5090 box (`output().unwrap()` panicked, the test
    /// itself not run); never alone.
    fn output_retried(command: &mut std::process::Command) -> std::io::Result<std::process::Output> {
        retried(|| command.output(), || std::thread::sleep(std::time::Duration::from_millis(200)))
    }

    /// `start` tried up to 5 times, `wait` between two, while it fails with [`transient_start_error`].
    fn retried<T>(mut start: impl FnMut() -> std::io::Result<T>, mut wait: impl FnMut()) -> std::io::Result<T> {
        let mut tries = 0;
        loop {
            match start() {
                Err(e) if tries < 4 && transient_start_error(&e) => {
                    tries += 1;
                    eprintln!("the test program did not start ({e}); again, try {}", tries + 1);
                    wait();
                }
                result => return result,
            }
        }
    }

    /// Whether Windows refused to start a program for a moment ([`output_retried`]).
    fn transient_start_error(e: &std::io::Error) -> bool {
        matches!(e.raw_os_error(), Some(5 | 32))
    }

    #[test]
    fn a_program_refused_for_a_moment_is_started_again() {
        assert!(transient_start_error(&std::io::Error::from_raw_os_error(32)));
        assert!(transient_start_error(&std::io::Error::from_raw_os_error(5)));
        assert!(!transient_start_error(&std::io::Error::from_raw_os_error(2)), "not found: no retry");
        // Counted starts and waits, no real wait: not found once; a sharing violation 5 times, 4 waits; one that
        // starts the third time.
        let counted = |fails: usize, code: i32| {
            let (mut starts, mut waits) = (0, 0);
            let result = retried(
                || {
                    starts += 1;
                    if starts <= fails { Err(std::io::Error::from_raw_os_error(code)) } else { Ok(()) }
                },
                || waits += 1,
            );
            (result.is_ok(), starts, waits)
        };
        assert_eq!(counted(usize::MAX, 2), (false, 1, 0), "not found: no retry");
        assert_eq!(counted(usize::MAX, 32), (false, 5, 4), "5 tries at most");
        assert_eq!(counted(2, 5), (true, 3, 2));
    }

    /// A folder for the sides ([`side`]): the cache, the data with a choice of the settings menu (no title manifest:
    /// the title's own id stands in), the game's folder, and an empty replacement shaders' folder (`leonida.exe` has one).
    fn sides_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("leonida-identity-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["cache", "data\\7952987A", "game d\u{e9}", "shader-replace"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("data").join("7952987A").join("menu_style.ini"), "panel_color=petrol\n").unwrap();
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

    /// Leonida (this base, review B F4 and F2): the `seen` line is written only after a precompile that reached its
    /// plan and was not stopped: one that failed before it chose anything (the translation failed) went over nothing
    /// the game met, and one that was stopped did not finish; the pipelines met are then still due at the next start.
    #[test]
    fn seen_is_noted_only_after_a_plan_that_ran_to_its_end() {
        let root = sides_root("ends");
        let said = side(&root, "ends", "ends", &[]);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(said, "started L-B1-N1;not-made L-B1-N1;started L-B1-N1;started L-B1-N1;done L-B1-N1;seen L-B1-N1 0 0");
    }

    /// Behind a list that is made, what the game met and a lost card left undone is asked for again at the next start, as the player was told; twice at the
    /// most, and then again once the game meets another.
    #[test]
    fn what_was_left_undone_behind_a_made_list_is_tried_again() {
        let root = sides_root("left");
        let said = side(&root, "left", "left", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let (made, note) = said.split_once('#').unwrap();
        assert_eq!(made, "mmm-m");
        assert_eq!(note, "started L;done L;seen L 0 0;started L;not-made L;started L;not-made L;rests L 22 0 - 0;started L;done L;seen L 22 22");
        // What an attempt leaves behind counts from the last one that went well, or went on.
        let count = |note: &str| tally(&note.replace(';', "\n"), "a").failed;
        assert_eq!(["", "not-made a;not-made a", "not-made a;done a;not-made a;not-made b", "not-made a;rests a 1 2 - 3", "not-made a;went-on a;not-made a"].map(count), [0, 2, 1, 0, 1]);
        // Where the PC was short of memory and nothing came of it, that says nothing of what was left: it is not given up, and the next start, with memory, makes it.
        let root = sides_root("left-short");
        let said = side(&root, "left-short", "left-short", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let (made, note) = said.split_once('#').unwrap();
        assert_eq!(made, "mmmmm");
        assert_eq!(note, "started L;done L;seen L 0 0;started L;no-gain L 0 0;started L;no-gain L 0 0;started L;done L;seen L 22 0;started L;done L;seen L 22 22");
    }

    /// Whatever an attempt comes to, in whatever state the list is: three ends one behind the other, the last of them again and again. No PC waits at every start for
    /// what never comes; what a start says of the next one is what that one does; no list counts as made that is not, and what is made is the driver's before the game; and a week later, with nothing wrong any more, no
    /// pipeline that crashed once is still kept out, but where the list itself was given up. One row of eleven, and all with `FIRST_START_TEST_WHOLE_TABLE=1`.
    #[test]
    fn every_end_in_every_state_comes_to_rest_and_keeps_nothing_out_for_good() {
        let part = |part: usize| {
            let root = sides_root(&format!("table-{part}"));
            // (The list of the pipelines the game draws with is not written for each of its starts.)
            let said = side(&root, "table", "table", &[("LEONIDA_DRAWN_FIRST", "0"), ("FIRST_START_TEST_TABLE_PART", &part.to_string())]);
            let _ = std::fs::remove_dir_all(&root);
            said
        };
        let said: Vec<String> = std::thread::scope(|s| {
            let parts: Vec<_> = (0..TABLE_PARTS).map(|n| s.spawn(move || part(n))).collect();
            parts.into_iter().map(|of| of.join().unwrap()).collect()
        });
        println!("{said:?}");
        assert!(said.iter().all(|said| said.ends_with(" rows, 0 wrong")), "{said:#?}");
    }

    /// And whatever happens between them: the folder is deleted, or most of it, the other of two cards with one driver is there, the drive is full, the game meets another, one
    /// crashes, the note cannot be written. A start that has nothing to make has all there, unless it waits for what came of those before it; and a week later, with nothing
    /// wrong any more, each of the two cards has all. Two hundred walks of six starts from a fixed seed; twenty times as many with `FIRST_START_TEST_WHOLE_TABLE=1`.
    #[test]
    fn whatever_happens_between_the_starts_nothing_is_missing_in_the_end() {
        let part = |part: usize| {
            let root = sides_root(&format!("walks-{part}"));
            let said = side(&root, "walks", "walks", &[("LEONIDA_DRAWN_FIRST", "0"), ("FIRST_START_TEST_TABLE_PART", &part.to_string())]);
            let _ = std::fs::remove_dir_all(&root);
            said
        };
        let said: Vec<String> = std::thread::scope(|s| {
            let parts: Vec<_> = (0..TABLE_PARTS).map(|n| s.spawn(move || part(n))).collect();
            parts.into_iter().map(|of| of.join().unwrap()).collect()
        });
        println!("{said:?}");
        assert!(said.iter().all(|said| said.ends_with(" walks, 0 wrong")), "{said:#?}");
    }

    /// So it is where both failed before they had chosen what to make (the translation failed, say). It was said that it is not tried again, and each start tried it.
    #[test]
    fn what_failed_before_its_plan_behind_a_made_list_is_tried_twice_as_well() {
        let root = sides_root("left-unplanned");
        let said = side(&root, "left-unplanned", "left-unplanned", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let (made, note) = said.split_once('#').unwrap();
        assert_eq!(made, "mmm-m", "{note}");
    }

    /// One that crashed once is asked for in the same way, and no longer than it is said: twice, and again with the next one the game meets. (It was said that it
    /// is not tried again, and each start tried it.)
    #[test]
    fn a_suspect_that_was_given_up_makes_no_start_due() {
        let root = sides_root("left-doubted");
        let said = side(&root, "left-doubted", "left-doubted", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let (made, note) = said.split_once('#').unwrap();
        assert_eq!(made, "mmm-m", "{note}");
        assert!(note.ends_with(";started L;done L;seen L 0 22"), "{note}");
    }

    /// No list is left out for good: with half as much memory again, or a week later whatever is free (they may once have had more than the PC ever has again, or
    /// nobody knows how much), or with a clock that was put back.
    #[test]
    fn a_list_left_out_for_want_of_memory_is_tried_again_some_day() {
        const GB: u64 = 1 << 30;
        let again = |now: Option<u64>, today: u64| is_worth_another((6 << 10, 100), now, today);
        assert_eq!([6, 8, 9].map(|now| again(Some(now * GB), 100)), [false, false, true]);
        assert_eq!([None, Some(0), Some(6 * GB)].map(|now| again(now, 106)), [false; 3]);
        assert_eq!([None, Some(0), Some(6 * GB)].map(|now| again(now, 107)), [true; 3]);
        assert!(again(None, 99), "the clock was put back");
        assert!(!is_worth_another((0, 100), None, 100) && is_worth_another((0, 100), Some(GB), 100), "it was not known then");
    }

    /// Three starts found no memory and made nothing, or thirteen of a hundred thousand: the game begins without the list at each one after that, and takes no
    /// time for it. With half as much again as they had at the most it is tried once more; if that brings nothing either, that much is no longer enough.
    #[test]
    fn a_pc_that_is_always_short_of_memory_does_not_wait_at_every_start() {
        for what in ["dry", "a-few"] {
            let root = sides_root(what);
            let said = side(&root, "dry", what, &[]);
            let _ = std::fs::remove_dir_all(&root);
            let (made, note) = said.split_once('#').unwrap();
            // (The tenth is a week behind the seventh, and the last one a week behind that.)
            assert_eq!(made, "mmm---m--m-m", "{what}: {note}");
            let times = |word: &str| note.split(';').filter(|line| line.starts_with(word)).count();
            assert_eq!((times("started"), times("no-gain"), times("done")), (6, 5, 1), "{what}: {note}");
        }
    }

    /// The real steps count in days and in bytes: in seconds the week were over in seven of them, and in MiB there were never any memory.
    #[test]
    fn the_real_day_is_a_day_and_the_real_memory_is_in_bytes() {
        let today = Real::default().today();
        // (From October 2025 to the end of 2099.)
        assert!((20_362..47_482).contains(&today), "{today}");
        let left = Real::default().memory_left();
        assert!(left.is_none_or(|left| left > 64 << 20), "{left:?}");
    }

    /// The shipped list on this PC with an empty cache: the count and the bytes a first start asks for are those of the
    /// list (some 94,000 pipelines, about 4 GB with the translations and the book).
    #[test]
    #[ignore = "needs a D3D12 device and 5 GB free: cargo test -p leonida a_first_start_asks_for_the_room_of_the_shipped_list -- --ignored"]
    fn a_first_start_asks_for_the_room_of_the_shipped_list() {
        let root = sides_root("needs");
        let said = side(&root, "needs", "needs", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let (listed, bytes) = said.split_once(' ').unwrap();
        println!("{listed} pipelines, {bytes} bytes");
        assert!(listed.parse::<usize>().unwrap() > 90_000, "{said}");
        assert!((3 << 30..5 << 30).contains(&bytes.parse::<u64>().unwrap()), "{said}");
    }

    /// A drive without the room is no failure of the PC's: two of them gave the list up for good, room made or not.
    /// Nothing is begun without the room, the game is told how much is missing, and the first start with it goes on.
    #[test]
    fn a_full_disk_gives_nothing_up_and_the_list_is_made_once_there_is_room() {
        let root = sides_root("room");
        let said = side(&root, "room", "starts", &[]);
        let _ = std::fs::remove_dir_all(&root);
        let (starts, note) = said.split_once('#').unwrap();
        assert_eq!(starts, "Q:5.0,made Q:3.0,made here,made here,made -");
        let begun = "started L-B1-N1;".repeat(4);
        assert_eq!(note, format!("{begun}done L-B1-N1;seen L-B1-N1 0 0"));
    }

    /// Leonida (this base, review B F2): the shipped list is looked for beside the exe first (a package's `bin`),
    /// then two folders up, then in the source tree the build was made from.
    #[test]
    fn the_shipped_list_is_looked_for_beside_the_exe_first() {
        let root = std::env::temp_dir().join(format!("leonida-first-start-shipped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (bin, tree) = (root.join("pkg").join("a").join("bin"), root.join("tree").join(LIST));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(tree.parent().unwrap()).unwrap();
        assert_eq!(shipped_in(&bin, Some(&tree)), None);
        std::fs::write(&tree, b"tree").unwrap();
        assert_eq!(shipped_in(&bin, Some(&tree)), Some(tree.clone()));
        let up = bin.join("..").join("..").join(LIST);
        std::fs::write(&up, b"up").unwrap();
        assert_eq!(shipped_in(&bin, Some(&tree)), Some(up));
        std::fs::write(bin.join(LIST), b"beside").unwrap();
        assert_eq!(shipped_in(&bin, Some(&tree)), Some(bin.join(LIST)));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Leonida (this base, review B F2): the warm-up the first start runs puts the shipped recipes into the book first
    /// (`recipes::before_warm`, `LEONIDA_PIPELINE_RECIPES`). Here the player's files hold no shader archive (a game
    /// folder that is not the game's, as a lone exe in Downloads made it in 2.0.0): the recipe is left out but not
    /// noted as missing (`recipes-missing.txt` stays empty), so the next start with the right folder takes it.
    #[test]
    fn the_warm_up_puts_the_shipped_recipes_into_the_book_first() {
        let root = sides_root("seeding");
        let mut record = vec![0x5a; 16];
        record.extend([1, 5]);
        record.extend([0x33; 32]);
        record.push(0);
        let entry = [vec![0u8], 0u16.to_le_bytes().to_vec(), record].concat();
        let mut file = leonida_hle::known_pipelines::recipes::MAGIC.to_vec();
        file.extend((entry.len() as u32).to_le_bytes());
        file.extend(&entry);
        let recipes = root.join("recipes.bin");
        std::fs::write(&recipes, file).unwrap();
        std::fs::create_dir_all(root.join("no shaders")).unwrap();
        let said = side(&root, "seeding", "missing", &[("LEONIDA_PIPELINE_RECIPES", recipes.to_str().unwrap())]);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(said, "");
    }

    /// Leonida (this base): a setting that neither the translation nor the blobs' names read (a launcher's or a
    /// benchmark's: `LEONIDA_BENCH_MAX_MINUTES`, `LEONIDA_MODS`, `LEONIDA_LANGUAGE`, or one added later) changed alone
    /// between two starts makes nothing again: the note's id is the list's hash, the book's fingerprint (the
    /// translation, which takes in only the translator's own switches, `leonida_shader::SWITCHES`, and the host; the
    /// driver), the naming hash (source files) and the replacement shaders' digest (the files of the folder
    /// `LEONIDA_SHADER_REPLACE` names or the one beside the executable, or that there is none), none of which reads the
    /// environment otherwise.
    /// Each start is a process of its own with the id's parts as the product computes them ([`Real`]'s identity and
    /// naming; the blobs taken as kept). A translation switch changed alone does make it again: the check can fail.
    /// (Beta's warm manifest held every `LEONIDA_` variable but a deny-list, and such a variable re-ran the first start:
    /// on an RTX 4070 the second start made all 93,562 pipelines again, Oreo, 2026-12-10; #3693 then gave the manifest
    /// an allowlist.)
    #[test]
    fn a_setting_the_translation_does_not_read_makes_nothing_again() {
        let starts = |tag: &str, name: &str, values: [&str; 2]| {
            let root = sides_root(tag);
            let said: Vec<String> = values.iter().map(|v| side(&root, "real-id", "made", &[(name, v)])).collect();
            let _ = std::fs::remove_dir_all(&root);
            said
        };
        for (n, (name, a, b)) in [
            ("LEONIDA_BENCH_MAX_MINUTES", "5", "9"),
            ("LEONIDA_MODS", "1", "0"),
            ("LEONIDA_LANGUAGE", "en", "fr"),
            ("LEONIDA_SOMETHING_NEW", "0", "1"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(starts(&format!("unread-{n}"), name, [a, b]), ["make", "nothing"], "{name} changed alone");
        }
        assert_eq!(
            starts("switch", leonida_shader::SWITCHES[0], ["0", "1"]),
            ["make", "make"],
            "a translation switch changed alone"
        );
    }

    /// Leonida (this base, the owner's choice after review): the replacement shaders (the `shader-replace` files, which
    /// a package update changes) are part of the note's id by what they hold, not by where they are: the same files
    /// make nothing again; other bytes in a file, a second file, a file in a variant folder (`heap-2097152`) and other
    /// bytes in each make the list again (the replaced pipelines' blobs are named from their code: they are made before
    /// the title, not in the game), and so does switching them off; the same files in a folder moved elsewhere, or
    /// named in another spelling, make nothing. The book's fingerprint, which the precompile's marks follow, stays the
    /// same whatever the folder holds: a replacement update makes only the renamed blobs, not the whole list. It is
    /// another one with a folder than without, on purpose: the compute programs' tables leave their root while
    /// replacements are used (`leonida_shader::emit::root_tables`). Without a folder it is the usual one, whether the
    /// variable is `0` or unset with no `shader-replace` beside the executable, and one after the other makes nothing. Each start is a process
    /// of its own with the id's parts as the product computes them ([`Real`]'s identity and naming; the blobs taken as
    /// kept); the reader refuses these bytes with a warning, and the folder's files count all the same.
    #[test]
    fn a_change_of_the_replacement_shaders_makes_the_list_again() {
        let root = sides_root("replacements");
        let (folder, moved) = (root.join("shader-replace"), root.join("moved shader-replace"));
        let put = |name: &str, bytes: &[u8]| {
            let file = folder.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
        };
        // A start: whether it made the list, and the book's fingerprint it took.
        let start = |extra: &[(&str, &str)]| {
            let text = side_output(&root, "real-id", "made", extra);
            let line = |what: &str| {
                let found = text.lines().find_map(|l| l.strip_prefix(what));
                found.unwrap_or_else(|| panic!("no {what}line in {text}")).trim().to_owned()
            };
            (line("made "), line("fingerprint "))
        };
        let (first, second, variant) = (
            "0000000000000001.compute.dxil",
            "0000000000000002.compute.dxil",
            "heap-2097152/0000000000000001.compute.dxil",
        );
        let mut starts: Vec<(&str, String, String)> = Vec::new();
        let mut run = |what: &'static str, extra: &[(&str, &str)]| {
            let (made, fingerprint) = start(extra);
            starts.push((what, made, fingerprint));
        };
        put(first, b"one");
        run("first", &[]);
        run("the same files", &[]);
        put(first, b"two");
        run("other bytes", &[]);
        put(second, b"a");
        run("a second file", &[]);
        put(second, b"b");
        run("other bytes in the second file", &[]);
        put(variant, b"a");
        run("a file in a variant folder", &[]);
        put(variant, b"b");
        run("other bytes in the variant folder's file", &[]);
        std::fs::rename(&folder, &moved).unwrap();
        let elsewhere = moved.display().to_string();
        run("the same files moved elsewhere", &[("LEONIDA_SHADER_REPLACE", elsewhere.as_str())]);
        let spelled = format!("{}/", elsewhere.replace('\\', "/"));
        run("the same folder spelled otherwise", &[("LEONIDA_SHADER_REPLACE", spelled.as_str())]);
        run("switched off", &[("LEONIDA_SHADER_REPLACE", "0")]);
        run("no folder named", &[("LEONIDA_SHADER_REPLACE", "")]);
        run("the folder named again", &[("LEONIDA_SHADER_REPLACE", elsewhere.as_str())]);
        let _ = std::fs::remove_dir_all(&root);
        let said: Vec<(&str, &str)> = starts.iter().map(|(what, made, _)| (*what, made.as_str())).collect();
        assert_eq!(
            said,
            [
                ("first", "make"),
                ("the same files", "nothing"),
                ("other bytes", "make"),
                ("a second file", "make"),
                ("other bytes in the second file", "make"),
                ("a file in a variant folder", "make"),
                ("other bytes in the variant folder's file", "make"),
                ("the same files moved elsewhere", "nothing"),
                ("the same folder spelled otherwise", "nothing"),
                ("switched off", "make"),
                ("no folder named", "nothing"),
                // (Its list was made above, and is still noted.)
                ("the folder named again", "nothing"),
            ]
        );
        let (without, with): (Vec<_>, Vec<_>) =
            starts.iter().partition(|(what, ..)| matches!(*what, "switched off" | "no folder named"));
        assert!(
            with.iter().all(|(_, _, fingerprint)| *fingerprint == with[0].2),
            "what the folder holds changed the book's fingerprint, which the precompile's marks follow: {starts:?}"
        );
        // The usual fingerprint: the one of a PC that never had a folder. One named there for the first time makes the
        // list again.
        let never = sides_root("no-replacements");
        let added = never.join("shader-replace");
        std::fs::create_dir_all(&added).unwrap();
        std::fs::write(added.join(first), b"one").unwrap();
        let text = side_output(&never, "real-id", "made", &[("LEONIDA_SHADER_REPLACE", "")]);
        let named = side_output(&never, "real-id", "made", &[]);
        let _ = std::fs::remove_dir_all(&never);
        assert!(named.lines().any(|l| l.trim() == "made make"), "a folder named for the first time: {named}");
        let usual = text.lines().find_map(|l| l.strip_prefix("fingerprint ")).expect("a fingerprint line").trim();
        assert!(
            without.iter().all(|(_, _, fingerprint)| fingerprint == usual),
            "a start without a folder has the usual fingerprint, {usual}: {starts:?}"
        );
    }

    /// Leonida (this base): the settings the translation takes in (`leonida_shader::SWITCHES`, which the book's
    /// fingerprint and every blob name follow) are the same in the game (the menu's choices in its environment, a
    /// `LEONIDA_FIRST_START_TRIED` left in it) and in the precompile's store process (the dispatch's and `ensure`'s
    /// settings, the store's own set-up), each set up by the functions the product runs, and whatever other variable
    /// the translation does not read one side has; a translation setting on one side splits them. No device: in every
    /// test run.
    #[test]
    fn the_game_and_the_precompile_take_the_same_settings() {
        let root = sides_root("env");
        let extra = step_extra(&root);
        let step: Vec<(&str, &str)> = extra.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let in_game = side(&root, "game", "env", &[("LEONIDA_FIRST_START_TRIED", "1")]);
        let in_step = side(&root, "step", "env", &step);
        let unrelated = [&step[..], &[("LEONIDA_BENCH_MAX_MINUTES", "5"), ("LEONIDA_IDENTITY_TEST_SETTING", "1")]].concat();
        let unrelated_setting = side(&root, "step", "env", &unrelated);
        let other = [&step[..], &[(leonida_shader::SWITCHES[0], "1")]].concat();
        let other_setting = side(&root, "step", "env", &other);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(in_step, in_game, "the precompile's translations would be another's than the game's");
        assert_eq!(unrelated_setting, in_game, "a variable the translation does not read split them");
        assert_ne!(other_setting, in_game, "a translation setting changes them: the check can fail");
    }

    /// The game and the precompile name alike what reads through the shaders' own anisotropic samplers: both go by the
    /// option in the title's settings file and by the variables, as they are when the first pipeline is named (F1 changes
    /// the option in play). Otherwise the game would compile in play what the precompile made under other names.
    #[test]
    fn the_game_and_the_precompile_have_one_choice_of_the_samplers_in_shaders() {
        let root = sides_root("samplers");
        let extra = step_extra(&root);
        let named = |text: &str, said: &[(&str, &str)]| {
            std::fs::write(root.join("data").join("7952987A").join("settings.ini"), text).unwrap();
            let step: Vec<(&str, &str)> = extra.iter().map(|(k, v)| (*k, v.as_str())).chain(said.iter().copied()).collect();
            let in_game = side(&root, "game", "samplers", said);
            assert_eq!(side(&root, "step", "samplers", &step), in_game, "the precompile's names and the game's: {text:?} {said:?}");
            let (first, later) = in_game.split_once(' ').unwrap();
            assert_eq!(first, later, "a change in play counts from the next start: {text:?} {said:?}");
            first.to_owned()
        };
        const OFF: &str = "[picture]\nanisotropic_16 = off\n";
        let at_16 = [named("", &[]), named(OFF, &[("LEONIDA_ANISO_16", "1")])];
        let titles = [named(OFF, &[]), named("", &[("LEONIDA_ANISO_16", "0")]), named("", &[("LEONIDA_STATIC_ANISO", "0")])];
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(at_16[0], at_16[1], "the variable goes ahead of the file");
        assert!(titles.iter().all(|name| *name == titles[0] && *name != at_16[0]), "{at_16:?} {titles:?}");
    }

    /// Leonida (this base): the game and the precompile's store process have one fingerprint (the book's: the
    /// translation and the driver), which the note's id and the marks follow, or the game's translations are
    /// another's and its pipelines' blob names too (hard requirement). Each side runs the set-up the product runs (the
    /// game's `run::use_caches`; the store's `warm::store_set_up` after the dispatch's `step_env`), the host device
    /// first. A precompile process with another variable the translation does not read has the same; one with another
    /// translation setting has another: the check can fail.
    #[test]
    #[ignore = "needs a D3D12 device: cargo test -p leonida the_game_and_the_precompile_have_one_fingerprint -- --ignored"]
    fn the_game_and_the_precompile_have_one_fingerprint() {
        let root = sides_root("device");
        let extra = step_extra(&root);
        let step: Vec<(&str, &str)> = extra.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let in_game = side(&root, "game", "identity", &[("LEONIDA_FIRST_START_TRIED", "1")]);
        let in_step = side(&root, "step", "identity", &step);
        let unrelated = [&step[..], &[("LEONIDA_BENCH_MAX_MINUTES", "5"), ("LEONIDA_MODS", "benchmark")]].concat();
        let unrelated_setting = side(&root, "step", "identity", &unrelated);
        let other = [&step[..], &[(leonida_shader::SWITCHES[0], "1")]].concat();
        let other_setting = side(&root, "step", "identity", &other);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(in_step, in_game, "the precompile's translations would be another's than the game's");
        assert_eq!(unrelated_setting, in_game, "a variable the translation does not read changed the fingerprint");
        assert_ne!(other_setting, in_game, "a translation setting changes the fingerprint: the check can fail");
    }

    /// Leonida (this base): the 16-bit pairs' level is in the book's fingerprint as the translator's key takes it on the
    /// host (`leonida_shader::switch_key`, `shader_cache::build`): on by default on an NVIDIA card outside Wine or
    /// Proton, off elsewhere (`leonida_shader::emit::hpairs::default_on`), so unset gives the fingerprint of the level
    /// that default gives (`1`'s on an NVIDIA card outside Wine or Proton, `0`'s elsewhere), and `1` and `0` give two.
    /// Each start is a process of its own, the host made first. (A key that took the host's default wrongly would give
    /// a bisect with `0` the default's translations.)
    #[test]
    #[ignore = "needs a D3D12 device: cargo test -p leonida the_half_pairs_level_keys_the_fingerprint_on_this_host -- --ignored"]
    fn the_half_pairs_level_keys_the_fingerprint_on_this_host() {
        let root = sides_root("half-pairs");
        let start = |value: Option<&str>| {
            let mut extra = vec![("LEONIDA_FIRST_START_TRIED", "1")];
            extra.extend(value.map(|v| ("LEONIDA_HALF_PAIRS", v)));
            let said = side(&root, "game", "identity-level", &extra);
            let fields: Vec<String> = said.split(' ').map(str::to_owned).collect();
            assert_eq!(fields.len(), 4, "a fingerprint, the default, NVIDIA's card, Wine: {said}");
            let flag = |n: usize| fields[n] == "true";
            (fields[0].clone(), flag(1), flag(2), flag(3))
        };
        let (unset, default_on, nvidia, wine) = start(None);
        let (on, off) = (start(Some("1")).0, start(Some("0")).0);
        let _ = std::fs::remove_dir_all(&root);
        eprintln!("this host: NVIDIA's card {nvidia}, Wine {wine}: on by default {default_on}");
        assert_eq!(default_on, nvidia && !wine, "on by default on an NVIDIA card outside Wine: NVIDIA's card {nvidia}, Wine {wine}");
        assert_ne!(on, off, "1 and 0 give one fingerprint");
        if default_on {
            assert!(on == unset && off != unset, "on by default: unset {unset}, 1 {on}, 0 {off}");
        } else {
            assert!(off == unset && on != unset, "off by default: unset {unset}, 1 {on}, 0 {off}");
        }
    }

    /// Leonida (this base): a precompile (`leonida warm`, as the first start runs it) that left planned pipelines
    /// unmade, or that its store did not keep, ends with an error that counts them: the first start then notes
    /// `not-made`. Two pipelines in the book; each process ends before it begins one (it is this test program, which runs
    /// no test on `warm --these`; the retry switch on, so none is blamed, and about 30 s of pauses a side). None made
    /// before: 2 unmade, and the store is given none. Both marked made before: this device's blobs folder holds no blob,
    /// so the marks are not trusted and both are made again (2 unmade); the store is given both (they are marked) and
    /// its process ends badly: 2 unkept. (Beta's test had the blobs off, which trusted the marks, so only the store ran
    /// there; this base keeps blobs always: `LEONIDA_PIPELINE_BLOBS` is not read.)
    #[test]
    #[ignore = "needs a D3D12 device: cargo test -p leonida a_precompile_counts_what_it_left_unmade_or_unkept -- --ignored"]
    fn a_precompile_counts_what_it_left_unmade_or_unkept() {
        let settings = [
            ("LEONIDA_WARM_BY_CONTENT", "0"),
            ("LEONIDA_WARM_ROUNDS", "1"),
            ("LEONIDA_WARM_DONE_ALL", "0"),
            ("LEONIDA_WARM_START_RETRY", "1"),
        ];
        let (first, second) = (sides_root("warm-unmade"), sides_root("warm-unkept"));
        let unmade = side(&first, "warm-run", "unmade", &settings);
        let unkept = side(&second, "warm-run", "unkept", &settings);
        let _ = std::fs::remove_dir_all(&first);
        let _ = std::fs::remove_dir_all(&second);
        assert_eq!(
            unmade,
            "2 planned pipelines were not made and 0 were not kept as blobs"
        );
        assert_eq!(
            unkept,
            "2 planned pipelines were not made and 2 were not kept as blobs"
        );
    }

    /// The first start's steps up to its store process's set-up: the identity as [`Real`] has it (with a device), and
    /// in place of the pipelines made, the store process's set-up (`warm::store_these`'s).
    struct UpToTheStore {
        identity: Option<String>,
        with_device: bool,
        /// With the device: whether the first start's own step ([`Real`]) counted the list kept before the store
        /// (no blob on disk yet).
        kept_before: Option<bool>,
    }

    impl Steps for UpToTheStore {
        fn identity(&mut self, pipelines: &Path) -> anyhow::Result<String> {
            if !self.with_device {
                crate::warm::store_set_up(pipelines)?;
                return Ok("none".to_owned());
            }
            let identity = Real::default().identity(pipelines)?;
            self.identity = Some(identity.clone());
            self.kept_before = Some(Real::default().kept(pipelines, &identity));
            Ok(identity)
        }
        fn naming(&mut self) -> String {
            Real::default().naming()
        }
        fn blobs_folder(&mut self) -> bool {
            !self.with_device || Real::default().blobs_folder()
        }
        fn kept(&mut self, _pipelines: &Path, _identity: &str) -> bool {
            false
        }
        fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
            crate::warm::store_process_set_up(&crate::warm::folder()?)?;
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
            // Whether a made list counts as kept with no blobs to keep, and then whether the first start's own step
            // says so (only then: otherwise it asks the device).
            let (dir, fingerprint) = (root.join("kept"), "00000000000000aa");
            let none = crate::warm::no_blobs_to_keep(&dir, fingerprint);
            let real = if none {
                u8::from(Real::default().kept(&dir, fingerprint)).to_string()
            } else {
                "-".to_owned()
            };
            println!("{what} {} {real}", u8::from(none));
            return;
        }
        if mode == "store-count" {
            // What the store did not keep as `warm::store_as_blobs` counts it: of 10 given, none kept, after a store
            // that ended well, then after one that did not; first with no blobs folder (the device made, no pipelines
            // folder set up yet), then after the set-up `warm::run` makes for its folder (this device's blobs folder
            // follows it).
            let count = || format!("{} {}", crate::warm::store_unkept(10, 0, true), crate::warm::store_unkept(10, 0, false));
            let no_folder = count();
            crate::warm::store_set_up(&root.join("kept")).unwrap();
            println!("{what} {no_folder} {}", count());
            return;
        }
        if mode == "gave-up" {
            // `ensure` with noted steps, the note holding two failures for this list, fingerprint and naming.
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            let hash = list_id(&list).unwrap();
            let path = note_path(&game).unwrap();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("not-made {hash}-B1-N1\nnot-made {hash}-B1-N1\n")).unwrap();
            let mut steps = Noted {
                identity: "B1",
                naming: "N1",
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
            // `leonida warm` as the first start runs it (`warm::run`, with a device) on two pipelines in the book of
            // the title given (records of their key alone: nothing is described, `LEONIDA_WARM_BY_CONTENT=0`): none
            // made before (`unmade`), or both marked made under this build's mark (`unkept`). How it ends.
            let game = root.join("title").join("title.exe");
            step_env(&game);
            let dir = crate::warm::folder().unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            meet(&dir, BOOK, &[0x11, 0x22]);
            let keys = leonida_hle::known_pipelines::keys(&dir);
            assert_eq!(keys.len(), 2, "the two pipelines in the book");
            if what == "unkept" {
                crate::warm::store_set_up(&dir).unwrap();
                let fingerprint = leonida_hle::known_pipelines::fingerprint();
                let mark = crate::warm::driver_mark(&fingerprint);
                let marks: String = keys.iter().map(|key| format!("{mark} {key}\n")).collect();
                std::fs::write(dir.join("warm-done.txt"), marks).unwrap();
            }
            let ended = crate::warm::run(None, None, false, false, None, false, &[], &crate::warm::preparation());
            println!(
                "{what} {}",
                ended.map_or_else(|e| format!("{e:#}"), |()| "ok".to_owned())
            );
            return;
        }
        if mode == "ends" {
            // `ensure` three times for one id: a precompile that failed before its plan, one stopped after it, one
            // that ended well: the note.
            struct Ends(u8);
            impl Steps for Ends {
                fn identity(&mut self, _pipelines: &Path) -> anyhow::Result<String> {
                    Ok("B1".to_owned())
                }
                fn naming(&mut self) -> String {
                    "N1".to_owned()
                }
                fn blobs_folder(&mut self) -> bool {
                    true
                }
                fn kept(&mut self, _pipelines: &Path, _identity: &str) -> bool {
                    true
                }
                fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
                    match self.0 {
                        0 => anyhow::bail!("the translation failed"),
                        1 => {
                            crate::warm::note_planned(true);
                            crate::warm::note_interrupted(true);
                            Ok(())
                        }
                        _ => {
                            crate::warm::note_interrupted(false);
                            crate::warm::note_planned(true);
                            Ok(())
                        }
                    }
                }
            }
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            for end in 0..3 {
                ensure_with(&game, &list, &mut Ends(end));
            }
            let note = std::fs::read_to_string(note_path(&game).unwrap()).unwrap();
            let note = note.replace(&list_id(&list).unwrap(), "L").lines().collect::<Vec<_>>().join(";");
            println!("{what} {note}");
            return;
        }
        if mode == "dry" {
            // `ensure` at starts of a PC with so many GiB free, on such a day, that makes none or so few: those that began to make the list, and the note. The
            // last one is well.
            struct Dry(u64, bool, bool, u64, usize);
            impl Steps for Dry {
                fn identity(&mut self, _pipelines: &Path) -> anyhow::Result<String> {
                    Ok("B1".to_owned())
                }
                fn naming(&mut self) -> String {
                    "N1".to_owned()
                }
                fn blobs_folder(&mut self) -> bool {
                    true
                }
                fn kept(&mut self, _pipelines: &Path, _identity: &str) -> bool {
                    true
                }
                fn memory_left(&mut self) -> Option<u64> {
                    Some(self.0 << 30)
                }
                fn today(&mut self) -> u64 {
                    self.3
                }
                fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
                    self.1 = true;
                    crate::warm::note_planned(true);
                    let why = Some(leonida_gpu::pipeline::unanswered::NoAnswer::NoMemory);
                    if self.2 { Ok(()) } else { Err(crate::warm::Short { unmade: 100_000 - self.4, planned: 100_000, made: self.4, why, ..Default::default() }.into()) }
                }
            }
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            let few = if what == "a-few" { 13 } else { 0 };
            let mut made = String::new();
            let starts = [(4, 1), (3, 1), (4, 2), (4, 2), (3, 2), (5, 3), (6, 3), (6, 4), (8, 9), (2, 10), (3, 16), (3, 17)];
            for (start, (free, day)) in starts.into_iter().enumerate() {
                let mut steps = Dry(free, false, start + 1 == starts.len(), day, few);
                ensure_with(&game, &list, &mut steps);
                made.push(if steps.1 { 'm' } else { '-' });
            }
            let note = std::fs::read_to_string(note_path(&game).unwrap()).unwrap();
            println!("{what} {made}#{}", note.lines().collect::<Vec<_>>().join(";"));
            return;
        }
        if mode == "walks" {
            println!("{what} {}", walks(&root.join("title").join("title.exe"), &root.join("list.bin")));
            return;
        }
        if mode == "table" {
            println!("{what} {}", table(&root.join("title").join("title.exe"), &root.join("list.bin")));
            return;
        }
        if ["left", "left-short", "left-doubted", "left-unplanned"].contains(&mode.as_str()) {
            // `ensure` for one id: the list is made; the game meets a pipeline, and the card is lost over it at two starts; a start with nothing new; the game
            // meets another, and both are made. What each start did, and the note.
            struct Left(bool, bool, Option<leonida_gpu::pipeline::unanswered::NoAnswer>);
            impl Steps for Left {
                fn identity(&mut self, _pipelines: &Path) -> anyhow::Result<String> {
                    Ok("B1".to_owned())
                }
                fn naming(&mut self) -> String {
                    "N1".to_owned()
                }
                fn blobs_folder(&mut self) -> bool {
                    true
                }
                fn kept(&mut self, _pipelines: &Path, _identity: &str) -> bool {
                    true
                }
                fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
                    self.1 = true;
                    let why = self.2;
                    anyhow::ensure!(!self.0 || why.is_some(), "the translation failed");
                    crate::warm::note_planned(true);
                    if self.0 { Err(crate::warm::Short { unmade: 1, planned: 1, why, ..Default::default() }.into()) } else { Ok(()) }
                }
            }
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            let pipelines = note_path(&game).unwrap().parent().unwrap().to_path_buf();
            let mut made = String::new();
            for start in 0..5 {
                let bad = pipelines.join(leonida_hle::known_pipelines::BAD_FILE);
                match start {
                    1 if mode == "left-doubted" => std::fs::write(&bad, format!("{} exit code: 0xc0000005\n", "ab".repeat(16))).unwrap(),
                    1 => meet(&pipelines, BOOK, &[0xab]),
                    4 if mode == "left-doubted" => {
                        meet(&pipelines, LEARNED, &[0xcd]);
                        std::fs::write(&bad, "").unwrap();
                    }
                    4 => meet(&pipelines, LEARNED, &[0xcd]),
                    _ => {}
                }
                use leonida_gpu::pipeline::unanswered::NoAnswer::{CardLost, NoMemory};
                let why = [("left-short", Some(NoMemory)), ("left-unplanned", None)].into_iter().find(|(of, _)| *of == mode).map_or(Some(CardLost), |(_, why)| why);
                let mut steps = Left(matches!(start, 1 | 2), false, why);
                ensure_with(&game, &list, &mut steps);
                made.push(if steps.1 { 'm' } else { '-' });
            }
            let note = std::fs::read_to_string(note_path(&game).unwrap()).unwrap();
            let note = note.replace(&list_id(&list).unwrap(), "L-").replace("L--B1-N1", "L").lines().collect::<Vec<_>>().join(";");
            println!("{what} {made}#{note}");
            return;
        }
        if mode == "needs" {
            // What a first start asks of the drive on this PC, with the list shipped: the pipelines, and the bytes in all.
            let (game, list) = (root.join("title").join("title.exe"), shipped().expect("the shipped list"));
            step_env(&game);
            let pipelines = pipelines_of(&game).unwrap();
            let identity = Real::default().identity(&pipelines).unwrap();
            assert_eq!(Real::default().room(&pipelines, &list, &identity, None), Ok(()), "this PC's drive has it");
            let listed = crate::warm::to_make(&pipelines, &list, &identity);
            let bytes = room::compiled_of(listed) * room::pipeline_bytes() + room::SHADERS * room::SHADER + room::BOOK;
            println!("{what} {listed} {bytes}");
            return;
        }
        if mode == "room" {
            // `ensure` at five starts: the drive without the room for the list, then full in the middle three times
            // (more than a failure may come), then with the room. After each, whether the list was begun, what the game
            // is told, and the note.
            struct Drive(u8, bool);
            impl Steps for Drive {
                fn identity(&mut self, _pipelines: &Path) -> anyhow::Result<String> {
                    Ok("B1".to_owned())
                }
                fn naming(&mut self) -> String {
                    "N1".to_owned()
                }
                fn blobs_folder(&mut self) -> bool {
                    true
                }
                fn kept(&mut self, _pipelines: &Path, _identity: &str) -> bool {
                    true
                }
                fn room(&mut self, _: &Path, _: &Path, _: &str, _: Option<usize>) -> Result<(), NoRoom> {
                    if self.0 == 0 { Err(NoRoom { drive: "Q:".to_owned(), missing: 5 << 30 }) } else { Ok(()) }
                }
                fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
                    self.1 = true;
                    crate::warm::note_interrupted(false);
                    crate::warm::note_planned(true);
                    match self.0 {
                        1 => Err(NoRoom { drive: "Q:".to_owned(), missing: 3 << 30 }.into()),
                        2 | 3 => Err(std::io::Error::from_raw_os_error(112).into()),
                        _ => Ok(()),
                    }
                }
            }
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            let path = note_path(&game).unwrap();
            let mut said = Vec::new();
            for start in 0..5 {
                let mut drive = Drive(start, false);
                ensure_with(&game, &list, &mut drive);
                let told = match unprepared_noted(path.parent().unwrap()) {
                    Some(Unprepared::NoRoom { drive, gigabytes }) if drive == "Q:" => format!("{drive}{gigabytes}"),
                    Some(Unprepared::NoRoom { .. }) => "here".to_owned(),
                    Some(Unprepared::GaveUp) => "gave up".to_owned(),
                    None => "-".to_owned(),
                };
                said.push(format!("{}{told}", if drive.1 { "made " } else { "" }));
            }
            let note = std::fs::read_to_string(&path).unwrap().replace(&list_id(&list).unwrap(), "L");
            println!("{what} {}#{}", said.join(","), note.lines().collect::<Vec<_>>().join(";"));
            return;
        }
        if mode == "seeding" {
            // The warm-up as the first start runs it, the shipped recipes given (`LEONIDA_PIPELINE_RECIPES`) and an
            // empty folder for the player's files: the keys noted missing in the pipelines folder.
            let _ = crate::warm::run(None, None, false, false, None, false, &[root.join("no shaders")], &crate::warm::preparation());
            let missing = std::fs::read_to_string(crate::warm::folder().unwrap().join("recipes-missing.txt")).unwrap_or_default();
            println!("{what} {}", missing.trim());
            return;
        }
        if mode == "real-id" {
            // `ensure` with the id's parts as the product computes them ([`Real`]: the book's fingerprint after the
            // store's set-up, the naming hash), the blobs taken as kept: whether this start made the list, and (a
            // second line) the book's fingerprint it took, which the precompile's marks follow.
            struct RealId(bool, String);
            impl Steps for RealId {
                fn identity(&mut self, pipelines: &Path) -> anyhow::Result<String> {
                    let identity = Real::default().identity(pipelines)?;
                    self.1.clone_from(&identity);
                    Ok(identity)
                }
                fn naming(&mut self) -> String {
                    Real::default().naming()
                }
                fn blobs_folder(&mut self) -> bool {
                    true
                }
                fn kept(&mut self, _pipelines: &Path, _identity: &str) -> bool {
                    true
                }
                fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
                    self.0 = true;
                    crate::warm::note_planned(true);
                    Ok(())
                }
            }
            let mut steps = RealId(false, String::new());
            ensure_with(&root.join("title").join("title.exe"), &root.join("list.bin"), &mut steps);
            println!("{what} {}", if steps.0 { "make" } else { "nothing" });
            println!("fingerprint {}", steps.1);
            return;
        }
        if mode == "met" {
            // `ensure` with noted steps, three times for one fingerprint: a first start; after a session that met a
            // pipeline the title created and one the game learned; the next start.
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            let pipelines = note_path(&game).unwrap().parent().unwrap().to_path_buf();
            let mut runs = Vec::new();
            for start in 0..3 {
                if start == 1 {
                    meet(&pipelines, BOOK, &[0xab]);
                    meet(&pipelines, LEARNED, &[0xcd]);
                }
                let mut steps = Noted { identity: "B1", naming: "N1", blobs: true, asked: Vec::new() };
                ensure_with(&game, &list, &mut steps);
                runs.push(steps.asked.join(","));
            }
            let note = std::fs::read_to_string(note_path(&game).unwrap()).unwrap();
            let note = note.replace(&list_id(&list).unwrap(), "L").lines().collect::<Vec<_>>().join(";");
            println!("{what} {}#{note}", runs.join("|"));
            return;
        }
        if mode == "doubted" {
            // `ensure` with noted steps, three times for one fingerprint: a first start; after a precompile that left a
            // doubted in `warm-bad.txt` (marked made: it was stopped before its tidy); after a second end marked it out.
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            let pipelines = note_path(&game).unwrap().parent().unwrap().to_path_buf();
            // (A translation and driver as the lines name them: a second end that names none is tried again.)
            let (key, fp) = ("ab".repeat(16), "00000000000000b1");
            let mut runs = Vec::new();
            for start in 0..3 {
                if start == 1 {
                    std::fs::write(pipelines.join("warm-bad.txt"), format!("{key} exit code: 0xffffffff\n")).unwrap();
                    let mark = crate::warm::driver_mark(fp);
                    std::fs::write(pipelines.join("warm-done.txt"), format!("{mark} {key}\n")).unwrap();
                }
                if start == 2 {
                    let twice = format!("{key} fp={fp} exit code: 0xffffffff (twice)\n");
                    std::fs::write(pipelines.join("warm-bad.txt"), twice).unwrap();
                }
                let mut steps = Noted { identity: fp, naming: "N1", blobs: true, asked: Vec::new() };
                ensure_with(&game, &list, &mut steps);
                runs.push(steps.asked.join(","));
            }
            println!("{what} {}", runs.join("|"));
            return;
        }
        if mode == "steps" || mode == "no-blobs" {
            // `ensure` with noted steps, four times: a first start, the next start, another translation's, a build that
            // names the blobs otherwise. With no blobs folder (`no-blobs`), twice: a first start, the next start of a
            // build that names them otherwise (nothing is kept to rename).
            let (game, list) = (root.join("title").join("title.exe"), root.join("list.bin"));
            let blobs = mode == "steps";
            let identities: &[(&'static str, &'static str)] = if blobs {
                &[("B1", "N1"), ("B1", "N1"), ("B2", "N1"), ("B2", "N2")]
            } else {
                &[("B0", "N1"), ("B0", "N2")]
            };
            let mut runs = Vec::new();
            for &(identity, naming) in identities {
                let mut steps = Noted {
                    identity,
                    naming,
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
                    // Done counts only while this device's blobs are on disk: none is yet.
                    assert_eq!(steps.kept_before, Some(false), "a list made with no blob on disk counted kept");
                }
                if let Some(identity) = steps.identity {
                    // The note's id follows the fingerprint the store has.
                    let store = leonida_hle::known_pipelines::fingerprint();
                    assert_eq!(store, identity, "the note's {identity}, the store's {store}");
                }
            }
            _ => panic!("{mode}"),
        }
        match what.as_str() {
            "env" => println!("env {}", translation_settings()),
            "samplers" => {
                let naming = leonida_gpu::pipeline::precompile::naming;
                let first = naming();
                let later = [false, true].map(|on| {
                    leonida_gpu::ask_aniso_16(on);
                    naming()
                });
                println!("samplers {first} {}", later.iter().find(|name| **name != first).unwrap_or(&first));
            }
            "identity" => println!("identity {}", leonida_hle::known_pipelines::fingerprint()),
            // (the default read once the fingerprint made the host)
            "identity-level" => println!(
                "identity-level {} {} {} {}",
                leonida_hle::known_pipelines::fingerprint(),
                leonida_shader::emit::hpairs::default_on(),
                leonida_shader::emit::host_nvidia(),
                leonida_shader::emit::hpairs::wine()
            ),
            _ => panic!("{what}"),
        }
    }

    /// What an attempt comes to, for [`table`].
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum End {
        Well,
        /// All is made but the pipeline that crashed once, for which there was no memory.
        NoneForTheSuspect,
        /// No memory, and none was made, or one in twenty.
        NoGain,
        NoMemory,
        /// The card was lost behind half of it, or at once.
        WentOn,
        CardLost,
        NotKept,
        /// It failed before it had chosen what to make.
        NoPlan,
        DriveFull,
        Stopped,
    }

    /// One attempt that comes to `end` on such a day.
    struct Attempt {
        end: End,
        day: u64,
        began: bool,
        /// What is made was given to the driver before the title ([`Steps::present`]).
        presented: bool,
    }

    /// The pipeline the game met, and the one that crashed once.
    const MET: [u8; 1] = [0xab];
    const DOUBTED: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";
    const IDENTITY: &str = "00000000000000b1";

    impl Steps for Attempt {
        fn identity(&mut self, _pipelines: &Path) -> anyhow::Result<String> {
            Ok(IDENTITY.to_owned())
        }
        fn naming(&mut self) -> String {
            "N1".to_owned()
        }
        fn blobs_folder(&mut self) -> bool {
            true
        }
        fn kept(&mut self, pipelines: &Path, _identity: &str) -> bool {
            pipelines.join("kept").exists()
        }
        fn memory_left(&mut self) -> Option<u64> {
            Some(8 << 30)
        }
        fn today(&mut self) -> u64 {
            self.day
        }
        fn card(&mut self) -> Option<String> {
            Some("card".to_owned())
        }
        fn files(&mut self, _pipelines: &Path, _identity: &str) -> Option<usize> {
            Some(80_000)
        }
        fn files_of_all(&mut self, _pipelines: &Path) -> Option<usize> {
            Some(80_000)
        }
        fn present(&mut self, _pipelines: &Path) {
            self.presented = true;
        }
        fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
            self.began = true;
            crate::warm::note_interrupted(false);
            anyhow::ensure!(self.end != End::NoPlan, "the translation failed");
            crate::warm::note_planned(true);
            let pipelines = crate::warm::folder()?;
            if !matches!(self.end, End::NoGain | End::CardLost | End::NotKept) {
                std::fs::write(pipelines.join("kept"), "")?;
            }
            let bad = pipelines.join(leonida_hle::known_pipelines::BAD_FILE);
            if matches!(self.end, End::Well | End::NoneForTheSuspect) {
                let met: String = MET.map(|key| format!("{key:02x}").repeat(16)).concat();
                std::fs::write(pipelines.join("warm-done.txt"), format!("{} {met}\n", crate::warm::driver_mark(IDENTITY)))?;
            }
            comes_to(self.end, &bad)
        }
    }

    /// How an attempt ends that comes to `end`, with the suspects in the file `bad`.
    fn comes_to(end: End, bad: &Path) -> anyhow::Result<()> {
        use leonida_gpu::pipeline::unanswered::NoAnswer::{CardLost, NoMemory};
        {
            let short = |made, why| Short { unmade: 100 - made, planned: 100, made, why: Some(why), ..Short::default() };
            Err(match end {
                End::NoneForTheSuspect if bad.exists() => Short { unmade: 1, planned: 1, suspects: true, ..short(0, NoMemory) },
                End::NoGain => short(0, NoMemory),
                End::NoMemory => short(5, NoMemory),
                End::WentOn => short(50, CardLost),
                End::CardLost => short(0, CardLost),
                End::NotKept => Short { unkept: 3, planned: 100, made: 100, ..Short::default() },
                End::DriveFull => return Err(NoRoom { drive: "Q:".to_owned(), missing: 3 << 30 }.into()),
                End::Stopped => {
                    crate::warm::note_interrupted(true);
                    return Ok(());
                }
                End::Well | End::NoneForTheSuspect | End::NoPlan => {
                    let _ = std::fs::remove_file(bad);
                    return Ok(());
                }
            }
            .into())
        }
    }

    /// So many processes share the rows of [`table`].
    const TABLE_PARTS: usize = 4;

    /// Every row of three ends in every state that is this process's, by `ensure`: how many there are, and what was wrong.
    fn table(game: &Path, list: &Path) -> String {
        use End::*;
        let ends = [Well, NoneForTheSuspect, NoGain, NoMemory, WentOn, CardLost, NotKept, NoPlan, DriveFull, Stopped];
        // (Made before or not, what was made still there, met another, one crashed once. Another card's: made for that one; some are there for this one, or none.)
        let states = [
            ("new", false, false, false, false),
            ("new, one crashed", false, false, false, true),
            ("met", true, true, true, false),
            ("crashed", true, true, false, true),
            ("met and crashed", true, true, true, true),
            ("gone", true, false, false, true),
            ("another card's, some there", true, true, false, true),
            ("another card's", true, false, true, false),
        ];
        let path = note_path(game).unwrap();
        let pipelines = path.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&pipelines).unwrap();
        let id = format!("{}-{IDENTITY}-N1", list_id(list).unwrap());
        let read = || std::fs::read_to_string(&path).unwrap_or_default();
        let row = |(name, made, there, met, crashed): (&str, bool, bool, bool, bool), row: [End; 3]| -> Result<(), String> {
            let another = name.starts_with("another card");
            for file in [MARK, BOOK, LEARNED, "warm-done.txt", "kept", leonida_hle::known_pipelines::BAD_FILE] {
                let _ = std::fs::remove_file(pipelines.join(file));
            }
            if made {
                let looked = if another { format!("looked {id} another 80000\n") } else { String::new() };
                std::fs::write(&path, format!("started {id}\ndone {id}\n{looked}seen {id} 0 0\n")).unwrap();
            }
            if there {
                std::fs::write(pipelines.join("kept"), "").unwrap();
            }
            if met {
                meet(&pipelines, BOOK, &MET);
            }
            if crashed {
                std::fs::write(pipelines.join(leonida_hle::known_pipelines::BAD_FILE), format!("{DOUBTED} fp={IDENTITY} exit code: 0xc0000005\n")).unwrap();
            }
            let start = |end, day| {
                let mut attempt = Attempt { end, day, began: false, presented: false };
                ensure_with(game, list, &mut attempt);
                (attempt.began, attempt.presented)
            };
            let (mut began, mut is_made, mut says) = (String::new(), made && there && !another, None::<bool>);
            // (Counted here, for the code is not to be asked whether it gave up rightly.)
            let mut failures = 0;
            for nth in 0..10 {
                let end = row[began.matches('m').count().min(2)];
                let (begins, presented) = start(end, 0);
                failures += usize::from(begins && matches!(end, CardLost | NotKept | NoPlan));
                if says.is_some_and(|says| says != begins) {
                    return Err(format!("start {nth} does not do what was said, {began}"));
                }
                began.push(if begins { 'm' } else { '-' });
                if began.ends_with("--") {
                    // (Nothing changes any more.)
                    break;
                }
                if !begins && is_made && !presented {
                    return Err(format!("start {nth}: the driver does not get what is made, {began}"));
                }
                is_made |= begins && matches!(end, Well | NoneForTheSuspect);
                if tally(&read(), &id).made != is_made {
                    return Err(format!("start {nth}: noted as made: {}, {began}", !is_made));
                }
                // (As it is said before `seen` or `rests` is noted.)
                let note = read();
                let mut lines: Vec<&str> = note.lines().collect();
                if lines.last().is_some_and(|line| ["seen ", "rests "].iter().any(|of| line.starts_with(of))) {
                    lines.pop();
                }
                let goes_on = |said: String| ["tries again.", "goes on from there."].iter().any(|then| said.ends_with(then));
                says = match lines.last().and_then(|line| line.split(' ').next()).unwrap_or_default() {
                    // (Nothing changes before the next one.)
                    _ if !begins => Some(false),
                    "started" => Some(true),
                    "done" | "looked" => None,
                    word => Some(goes_on(failed_said("", word, &lines.join("
"), &id))),
                };
            }
            if !matches!(row[2], NoMemory | WentOn | DriveFull | Stopped) && !began.ends_with("--") {
                return Err(format!("it does not come to rest, {began}"));
            }
            // A week later all goes well.
            let later: String = (0..3).map(|_| if start(Well, 7).0 { 'm' } else { '-' }).collect();
            let given_up = due(&read(), &id) == Due::GaveUp;
            if given_up && failures < 2 {
                return Err(format!("given up behind {failures} failures, {began}"));
            }
            if !given_up && (due(&read(), &id) != Due::Done || suspects_due(&pipelines, IDENTITY).is_some()) {
                return Err(format!("something is left for good, {began} and then {later}"));
            }
            let marks = std::fs::read_to_string(pipelines.join("warm-done.txt")).unwrap_or_default();
            if !given_up && met && marks.is_empty() {
                return Err(format!("what the game met is left for good, {began} and then {later}"));
            }
            if !given_up && later.ends_with('m') {
                return Err(format!("made, and begun again, {began} and then {later}"));
            }
            Ok(())
        };
        let every = if std::env::var("FIRST_START_TEST_WHOLE_TABLE").as_deref() == Ok("1") { 1 } else { 11 };
        let part: usize = std::env::var("FIRST_START_TEST_TABLE_PART").unwrap().parse().unwrap();
        let (mut nth, mut rows, mut wrong) = (0, 0, Vec::new());
        for state in states {
            for first in ends {
                for second in ends {
                    for third in ends {
                        nth += 1;
                        if nth % every != 0 || nth / every % TABLE_PARTS != part {
                            continue;
                        }
                        rows += 1;
                        if let Err(why) = row(state, [first, second, third]) {
                            wrong.push(format!("{}: {first:?}, {second:?}, {third:?}: {why}", state.0));
                        }
                    }
                }
            }
        }
        let some: String = wrong.iter().take(20).map(|wrong| format!(" | {wrong}")).collect();
        format!("{rows} rows, {} wrong{some}", wrong.len())
    }

    /// What may happen before a start, for [`walks`].
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Before {
        Nothing,
        /// All compiled pipelines of this card are deleted, or nine of ten.
        FolderGone,
        MostGone,
        OtherCard,
        /// The drive has no room, for this start; or the note cannot be written anew.
        NoRoom,
        NoteStuck,
        Meets,
        Crashes,
    }

    /// Two cards with one driver, and how many of a hundred compiled pipelines each has.
    #[derive(Default)]
    struct World {
        card: usize,
        files: [usize; 2],
    }

    /// One start in it.
    struct Walk<'a> {
        world: &'a mut World,
        end: End,
        day: u64,
        no_room: bool,
        began: bool,
    }

    impl Steps for Walk<'_> {
        fn identity(&mut self, _pipelines: &Path) -> anyhow::Result<String> {
            Ok(IDENTITY.to_owned())
        }
        fn naming(&mut self) -> String {
            "N1".to_owned()
        }
        fn blobs_folder(&mut self) -> bool {
            true
        }
        fn kept(&mut self, _pipelines: &Path, _identity: &str) -> bool {
            self.world.files[self.world.card] > 0
        }
        fn room(&mut self, _: &Path, _: &Path, _: &str, _: Option<usize>) -> Result<(), NoRoom> {
            if self.no_room { Err(NoRoom { drive: "Q:".to_owned(), missing: 5 << 30 }) } else { Ok(()) }
        }
        fn memory_left(&mut self) -> Option<u64> {
            Some(8 << 30)
        }
        fn today(&mut self) -> u64 {
            self.day
        }
        fn card(&mut self) -> Option<String> {
            Some(format!("card-{}", self.world.card))
        }
        fn files(&mut self, _pipelines: &Path, _identity: &str) -> Option<usize> {
            Some(self.world.files[self.world.card] * 1_000)
        }
        // (Three times what this PC ever has: it refuses two of three. Where that misleads, it does so once.)
        fn files_of_all(&mut self, _pipelines: &Path) -> Option<usize> {
            Some(300_000)
        }
        fn make(&mut self, _from: PathBuf) -> anyhow::Result<()> {
            self.began = true;
            crate::warm::note_interrupted(false);
            anyhow::ensure!(self.end != End::NoPlan, "the translation failed");
            crate::warm::note_planned(true);
            let pipelines = crate::warm::folder()?;
            let files = &mut self.world.files[self.world.card];
            let some = |more: usize| (*files + more).min(95).max(*files);
            *files = match self.end {
                End::Well | End::NoneForTheSuspect => {
                    let keys = keys_from(&std::fs::read(pipelines.join(BOOK)).unwrap_or_default(), 0);
                    let marks: String = keys.iter().map(|key| format!("{} {key}\n", crate::warm::driver_mark(IDENTITY))).collect();
                    std::fs::write(pipelines.join("warm-done.txt"), marks)?;
                    100
                }
                End::NoMemory => some(5),
                End::WentOn => some(50),
                End::Stopped | End::DriveFull => some(10),
                _ => *files,
            };
            comes_to(self.end, &pipelines.join(leonida_hle::known_pipelines::BAD_FILE))
        }
    }

    /// Walks of six starts, each with something before it and some end, from a fixed seed: how many, and what was wrong.
    fn walks(game: &Path, list: &Path) -> String {
        use Before::*;
        use End::*;
        let ends = [Well, Well, NoneForTheSuspect, NoGain, NoMemory, WentOn, CardLost, NotKept, NoPlan, DriveFull, Stopped, Stopped];
        let befores = [Nothing, Nothing, Nothing, FolderGone, MostGone, OtherCard, OtherCard, NoRoom, NoteStuck, Meets, Crashes];
        let path = note_path(game).unwrap();
        let pipelines = path.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&pipelines).unwrap();
        let (id, bad) = (format!("{}-{IDENTITY}-N1", list_id(list).unwrap()), pipelines.join(leonida_hle::known_pipelines::BAD_FILE));
        let stuck = pipelines.join(format!("{MARK}.tmp"));
        let walk = |seed: u64| -> Result<(), String> {
            for file in [MARK, BOOK, LEARNED, "warm-done.txt", leonida_hle::known_pipelines::BAD_FILE] {
                let _ = std::fs::remove_file(pipelines.join(file));
            }
            // (xorshift64*.)
            let mut dice = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut below = |most: usize| {
                dice ^= dice >> 12;
                dice ^= dice << 25;
                dice ^= dice >> 27;
                (dice.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % most
            };
            let (mut world, mut said, mut met) = (World::default(), String::new(), 0u8);
            // (What a start may wait for, counted here: the code is not to be asked whether it waits rightly.)
            let (mut failures, mut dry) = (0, 0);
            // All that is known is made, this card has it, and no pipeline is kept out.
            let is_all_there = |world: &World| {
                let keys = keys_from(&std::fs::read(pipelines.join(BOOK)).unwrap_or_default(), 0);
                let marks = std::fs::read_to_string(pipelines.join("warm-done.txt")).unwrap_or_default();
                world.files[world.card] == 100 && !bad.exists() && keys.iter().all(|key| marks.contains(key.as_str()))
            };
            for _ in 0..6 {
                let (before, end) = (befores[below(befores.len())], ends[below(ends.len())]);
                match before {
                    FolderGone => world.files[world.card] = 0,
                    MostGone => world.files[world.card] /= 10,
                    OtherCard => world.card ^= 1,
                    NoteStuck => std::fs::create_dir(&stuck).unwrap(),
                    Meets => {
                        met += 1;
                        meet(&pipelines, BOOK, &[met]);
                    }
                    Crashes => std::fs::write(&bad, format!("{DOUBTED} fp={IDENTITY} exit code: 0xc0000005\n")).unwrap(),
                    NoRoom | Nothing => {}
                }
                let mut start = Walk { world: &mut world, end, day: 0, no_room: before == NoRoom, began: false };
                ensure_with(game, list, &mut start);
                let began = start.began;
                let _ = std::fs::remove_dir(&stuck);
                said += &format!("{before:?}, {end:?}: {}; ", if began { 'm' } else { '-' });
                if began {
                    (failures, dry) = match end {
                        Well | NoneForTheSuspect | WentOn => (0, 0),
                        CardLost | NotKept | NoPlan => (failures + 1, 0),
                        NoGain => (failures, dry + 1),
                        NoMemory => (failures, 0),
                        DriveFull | Stopped => (failures, dry),
                    };
                    dry += usize::from(end == NoneForTheSuspect && bad.exists());
                } else if !matches!(before, NoRoom | NoteStuck) && failures < 2 && dry < 3 && !is_all_there(&world) {
                    return Err(format!("nothing is made, and it is not all there: {said}"));
                }
                // The game is played, and makes a few of its own.
                if world.files[world.card] < 90 {
                    world.files[world.card] += 1;
                }
            }
            for card in [world.card, world.card ^ 1, world.card] {
                world.card = card;
                let later: String = (0..3)
                    .map(|_| {
                        let mut start = Walk { world: &mut world, end: Well, day: 7, no_room: false, began: false };
                        ensure_with(game, list, &mut start);
                        if start.began { 'm' } else { '-' }
                    })
                    .collect();
                if due(&std::fs::read_to_string(&path).unwrap_or_default(), &id) == Due::GaveUp {
                    return if failures < 2 { Err(format!("given up behind {failures} failures: {said}")) } else { Ok(()) };
                }
                if !is_all_there(&world) || later.ends_with('m') {
                    return Err(format!("a week later, card {card}, {later}: {} of 100, {said}", world.files[card]));
                }
            }
            Ok(())
        };
        let times = if std::env::var("FIRST_START_TEST_WHOLE_TABLE").as_deref() == Ok("1") { 20 } else { 1 };
        let part: u64 = std::env::var("FIRST_START_TEST_TABLE_PART").unwrap().parse().unwrap();
        let seeds = (1..=200 * times).filter(|seed| seed % TABLE_PARTS as u64 == part);
        let (mut all, mut wrong) = (0, Vec::new());
        for seed in seeds {
            all += 1;
            wrong.extend(walk(seed).err().map(|why| format!("{seed}: {why}")));
        }
        let some: String = wrong.iter().take(20).map(|wrong| format!(" | {wrong}")).collect();
        format!("{all} walks, {} wrong{some}", wrong.len())
    }

    /// The settings the translation takes in, as the translation's build hashes them (`leonida_shader::SWITCHES`, each
    /// as `leonida_shader::switch_key` takes it on this host, `shader_cache::build`), in hex.
    fn translation_settings() -> String {
        let mut h = blake3::Hasher::new();
        for name in leonida_shader::SWITCHES {
            h.update(name.as_bytes());
            h.update(b"=");
            let value = std::env::var_os(name);
            if let Some(value) = leonida_shader::switch_key(name, value.as_deref(), leonida_shader::emit::hpairs::default_on()) {
                h.update(&value);
            }
            h.update(&[0]);
        }
        h.update(format!("{:?}", leonida_shader::emit::fast_math()).as_bytes());
        h.finalize().to_hex()[..16].to_owned()
    }
}
