//! The launcher's record of the last runs (`launcher-stats.json` beside the launcher config): what the Play page's
//! Pipelines card shows. Every value comes from a line leonida.exe printed before the game, or from the game's own
//! start and end; a value never seen stays empty (the interface shows "—").
//!
//! The lines read (the precompile's, process.rs feeds them here as they come):
//! - `"{N} pipelines known, {M} made before (...), {B} bad; {K} to make, {J} processes"` when the list is known,
//! - `"{N} made in {S} s (...)"` when the precompile ends,
//! - `"{N} of {N} kept as pipeline blobs, in {S} s"` when a start checks the pipelines it already has,
//! - the short done-start line `"pipelines: {N} ... {S} s ..."` (its wording is not fixed: a leading `pipelines:`,
//!   a count first, seconds when a number is followed by `s`),
//! - the first start's `"First start with this pipeline list..."`: the precompile after it makes every pipeline.
//!
//! A Compile only run (process.rs, Prepare shaders: the same first-start step, with no game after it) takes these
//! lines as PLAY does, so the counts and the full precompile's time are those of the last precompile, whichever ran
//! it; only PLAY records the game's start and end (`last_start_at`, `last_stop_at`).
//!
//! In a first start the precompile ends when its list is reported made (process.rs `End::Made`), after its summary and
//! its pipeline-blob step. One cut short may have printed some of its lines first: a failed or stopped one prints its
//! summary before its note, and a cancelled one (its process ended, with no note) may have printed its known line, its
//! summary, both or neither. So there everything its lines say (the counts, the check, the full precompile) waits in
//! the run ([`Run::until_made`]) and reaches the record only at that end ([`Stats::ended`]), with the full
//! precompile's end (`last_full_precompile_at`) at that line's time, not the summary's: a first start that did not make
//! its list leaves the older values, and a fresh install's empty record stays empty (`prepare_state` then still says
//! `NotPrepared`, not `Unknown`).

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::video_memory::VideoMemory;

pub const FILE: &str = "launcher-stats.json";

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stats {
    /// Pipelines in the list at the last start.
    pub known: Option<u64>,
    /// Of them, made in an earlier run (the start line's "made before").
    pub made_before: Option<u64>,
    /// Pipelines that could not be made, at the last start.
    pub bad: Option<u64>,
    /// Pipelines ready to use after the last start's precompile (made before plus made now, or kept as blobs).
    pub ready: Option<u64>,
    /// Seconds the last start spent checking the pipelines it already had.
    pub last_check_secs: Option<f64>,
    /// Seconds the last full precompile took (every pipeline made, the first start with a list).
    pub last_full_precompile_secs: Option<f64>,
    /// Unix time of that precompile's end.
    pub last_full_precompile_at: Option<u64>,
    /// Pipelines it made.
    pub last_full_precompile_made: Option<u64>,
    /// Unix time PLAY last started the game, and when that game ended.
    pub last_start_at: Option<u64>,
    pub last_stop_at: Option<u64>,
    /// Pictures a second of the last game of the native engine's, computed and shown (on a Mac: `native_engine::last_pictures`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_pictures: Option<[u32; 2]>,
    /// How much of the card's memory the last game took (video_memory.rs); absent until one ran long enough.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_memory: Option<VideoMemory>,
    /// What the pipelines were last made for: this exe, this card, this driver, in this cache folder (the game has
    /// no read-only query for it, so the launcher keeps its own record). Absent in older files; older launchers
    /// ignore it.
    pub prepared_for: Option<PreparedFor>,
}

/// The exe, card and driver a precompile ended for, and the cache folder it made them in.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedFor {
    pub exe_sha256: String,
    pub gpu: String,
    pub driver: String,
    /// The cache folder as configured; "" in records from before it was kept (and when none was configured).
    #[serde(default)]
    pub cache_dir: String,
    /// The Direct3D 12 the game ran on ([`direct3d`]); "" in records from before it was kept.
    #[serde(default)]
    pub direct3d: String,
}

/// What a record that names no Direct3D 12 was made on: the one Mandy brought until it was kept. It stays that one when
/// Mandy brings another, as in the game (leonida-gpu `d3d12_runtime.rs`, `UNNAMED`).
const DIRECT3D_BEFORE: &str = "1.620.2.0";

/// The exe, card and driver of now, and the configured cache folder; a part that could not be read (or a cache
/// folder not configured) is `None`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    pub exe_sha256: Option<String>,
    pub gpu: Option<String>,
    pub driver: Option<String>,
    pub cache_dir: Option<PathBuf>,
    /// The card's ids and its driver's version, which name the folder of its pipeline blobs; `None` when not read.
    pub card: Option<Card>,
    /// The Direct3D 12 the game would run on now ([`direct3d`]).
    pub direct3d: Option<String>,
}

/// The version of the Direct3D 12 this leonida.exe runs on: Mandy's own beside it (`D3D12\D3D12Core.dll`), or Windows'
/// where that file is not there, taken by an antivirus say. Each one refuses the pipelines the other made, and the game
/// keeps those of each apart (leonida-gpu `d3d12_runtime.rs`). Not under Wine, whose Direct3D 12 is vkd3d-proton whatever
/// lies beside the exe: the game keeps nothing apart there, and nothing is said of it here.
fn direct3d(exe: &Path) -> Option<String> {
    if cfg!(not(windows)) {
        return None;
    }
    let version = |file: PathBuf| crate::selfinstall::file_numbers(&file);
    let ours = exe.parent().and_then(|dir| version(dir.join("D3D12").join("D3D12Core.dll")));
    let windows = std::env::var_os("SystemRoot").map(|dir| PathBuf::from(dir).join("System32").join("D3D12Core.dll"));
    direct3d_of(ours, windows.and_then(version))
}

/// The one of the two the game asks for (apps/leonida `agility.rs`): a file beside it that is no Agility SDK runtime
/// (`1.<600 or more>`) is passed over.
fn direct3d_of(ours: Option<[u32; 4]>, windows: Option<[u32; 4]>) -> Option<String> {
    // To a program that does not say it knows Windows 10, Windows gives its own files as 6.2 (and their true build): the
    // record must not depend on which of the two this launcher is.
    let windows = windows.map(|[major, minor, build, patch]| match (major, minor) {
        (6, 2) => [10, 0, build, patch],
        _ => [major, minor, build, patch],
    });
    let [a, b, c, d] = ours.filter(|[major, minor, ..]| *major == 1 && *minor >= 600).or(windows)?;
    Some(format!("{a}.{b}.{c}.{d}"))
}

/// A card and its driver as the game names the folder it keeps their pipeline blobs in (leonida-gpu
/// `pipeline/blobs.rs`, `BlobScope::folder`: `blobs-<vendor>-<device>-<driver>-<hash>`, in hex, the driver's version
/// as Windows counts it (`CheckInterfaceSupport`); the hash covers what the launcher does not read).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub vendor: u32,
    pub device: u32,
    pub driver: u64,
}

impl Card {
    /// The card `vendor`, `device` with its driver's version `driver` (Windows' user-mode driver version); `None` for a
    /// version of 0, for which the game keeps no blobs folder (leonida-gpu host.rs `pipeline_identity`).
    pub fn of(vendor: u32, device: u32, driver: u64) -> Option<Self> {
        (driver != 0).then_some(Self { vendor, device, driver })
    }

    /// The start of the name of a blobs folder of this card, whatever its driver.
    fn any_driver(self) -> String {
        format!("blobs-{:04x}-{:04x}-", self.vendor, self.device)
    }

    /// The start of the name of the blobs folder of this card and driver.
    fn this_driver(self) -> String {
        format!("{}{:016x}-", self.any_driver(), self.driver)
    }
}

/// Whether the pipelines on record fit the exe, card, driver and cache folder of now.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PrepareState {
    Prepared,
    NotPrepared,
    NewDriver,
    Unknown,
}

impl Identity {
    /// The hash of `exe`, the primary card and its driver (with their ids), and `cache_dir` (the configured cache
    /// folder, "" for none), as `Identity` (slow: it reads the whole exe).
    pub fn of(exe: &Path, cache_dir: &Path) -> Self {
        let exe_sha256 = crate::diagnostics::sha256_file(exe, &AtomicBool::new(false), |_| {}).ok().flatten();
        let hardware = crate::hardware::detect();
        Self {
            exe_sha256,
            gpu: hardware.gpu.clone(),
            driver: hardware.driver().map(str::to_owned),
            cache_dir: (!cache_dir.as_os_str().is_empty()).then(|| cache_dir.to_owned()),
            card: Self::blob_card(&hardware),
            direct3d: direct3d(exe),
        }
    }

    /// The card as the game names its blobs folder. Under Wine/Proton the game reads the driver version from
    /// vkd3d-proton/Wine's DXGI (a fixed value of theirs, not Mesa's or NVIDIA's), which the launcher cannot know: no card
    /// is given, so the first start's note decides, and a new driver is still seen through the record's driver text.
    #[cfg(windows)]
    fn blob_card(hardware: &crate::hardware::Hardware) -> Option<Card> {
        hardware.ids().and_then(|(vendor, device, driver)| Card::of(vendor, device, driver))
    }

    #[cfg(not(windows))]
    fn blob_card(_hardware: &crate::hardware::Hardware) -> Option<Card> {
        None
    }
}

/// In the cache folder, when nothing else is set: the pipelines folder the game keeps (run.rs `pipelines_dir`; the
/// title's `pipeline_cache_dir` or `LEONIDA_PIPELINE_CACHE_DIR` names another), its first start's note there
/// (first_start.rs `MARK`), and the translated shaders' folder (always in the cache folder).
const PIPELINES: &str = "pipelines";
const NOTE: &str = "recipes-done.txt";
const SHADERS: &str = "shaders";

/// What a cache folder holds of a finished first start ([`left_in`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Left {
    /// Nothing a finished first start leaves: the folder missing or empty, a stray file, no list noted made (a first
    /// start cut short or failed), or no blob of this card.
    Nothing,
    /// No pipelines folder, but translated shaders: the pipelines are kept elsewhere (the title's
    /// `pipeline_cache_dir`, `LEONIDA_PIPELINE_CACHE_DIR`), or that folder was deleted. Not known.
    Elsewhere,
    /// A list noted made, with blobs of this card under another driver only.
    OtherDriver,
    /// A list noted made, with blobs of this card and driver (or, the card not read, the note alone).
    Made,
}

/// Whether `dir` is a folder with an entry in it.
fn holds_something(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_some())
}

/// Whether `dir` is a folder with a folder in it: a blobs folder holding a blob (leonida-gpu files the blobs in
/// folders of their name's first two hex digits; `names.txt` beside them is no blob, as the game's own `holds_blobs`).
fn holds_a_folder(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|mut entries| entries.any(|e| e.is_ok_and(|e| e.path().is_dir())))
}

/// What the cache folder `cache` holds of a finished first start for `card` (a few folder reads, and the note, a small
/// text file): its note in the pipelines folder with a list made (a `done <id>` line, first_start.rs `note_end`), then,
/// for a card the launcher read, a blobs folder of that card holding a blob (leonida-gpu keeps one per card and
/// driver, [`Card`]), first of its driver. A first start writes its note before anything else (`started <id>`), so a
/// cache with translated shaders and no pipelines folder keeps its pipelines elsewhere.
fn left_in(cache: &Path, card: Option<Card>) -> Left {
    let pipelines = cache.join(PIPELINES);
    if !pipelines.is_dir() {
        return if holds_something(&cache.join(SHADERS)) { Left::Elsewhere } else { Left::Nothing };
    }
    let listed = fs::read_to_string(pipelines.join(NOTE))
        .is_ok_and(|note| note.lines().any(|line| line.starts_with("done ")));
    if !listed {
        return Left::Nothing;
    }
    let Some(card) = card else { return Left::Made };
    let (any_driver, this_driver) = (card.any_driver(), card.this_driver());
    let mut left = Left::Nothing;
    for entry in fs::read_dir(&pipelines).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&any_driver) || !holds_a_folder(&entry.path()) {
            continue;
        }
        if name.starts_with(&this_driver) {
            return Left::Made;
        }
        left = Left::OtherDriver;
    }
    left
}

/// Whether `a` and `b` are the same folder: compared canonicalized when both exist, else as given.
fn same_folder(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Everything a first start makes (translated shaders, pipeline blobs, the game's marks) lives in the cache folder,
/// so that folder comes first: now's folder without what a finished first start leaves there ([`left_in`]: the note of
/// a list made, and blobs of this card) is `NotPrepared` whatever the rest ("Clear shader cache", a folder emptied by
/// hand, a stray file, a first start cut short, another card), and so is a record made in another folder than now's
/// (the setting changed, the folder moved). Now's folder not known skips both; a record that names none skips the
/// second. Then:
/// `NotPrepared` for a record that never saw a precompile; `Unknown` when pipelines are on record but not what they
/// were made for (an older launcher's record), or when a part of now cannot be read. Otherwise what the game does at
/// the next PLAY decides, in this order when two parts changed: a new card (`NotPrepared`: the game keeps its blobs
/// per card and driver, and a card with none runs the first start again), then a new driver with a new exe
/// (`NotPrepared`: the first start runs again, and the new exe may translate the shaders again, so both steps may
/// run), then a new driver alone (`NewDriver`: the first start's mark follows the driver; the translated shaders stay,
/// their cache key following the translator, not the driver version, so the game's shaders step only reads them back
/// before the pipelines are made again; the key also holds two values the device reports, the largest shader-visible
/// view heap the driver accepts and the wave mode, and a driver that changes one of them has the shaders translated
/// again, which the interface shows under its one pipelines step; another Direct3D 12 is the same, [`direct3d`]), then a
/// new exe alone (`Unknown`: the mark follows
/// the translation, driver and naming, not the exe, so a new exe alone may have nothing to make). Nothing changed, the
/// folder decides last: blobs of this card under another driver only are the list to make again (`NotPrepared`), and
/// pipelines kept outside it cannot be looked at (`Unknown`). One case the record cannot see: going back to a
/// card whose blobs are still kept (one card, another, then the first again) shows `NotPrepared` once, though the
/// game has nothing to make; one PLAY corrects it (its first start marks the record for that card).
pub fn prepare_state(record: &Stats, now: &Identity) -> PrepareState {
    let left = now.cache_dir.as_deref().map(|dir| left_in(dir, now.card));
    if left == Some(Left::Nothing) {
        return PrepareState::NotPrepared;
    }
    let Some(made) = &record.prepared_for else {
        let seen = record.known.is_some()
            || record.made_before.is_some()
            || record.ready.is_some()
            || record.last_check_secs.is_some()
            || record.last_full_precompile_at.is_some();
        return if seen { PrepareState::Unknown } else { PrepareState::NotPrepared };
    };
    if let Some(dir) = &now.cache_dir
        && !made.cache_dir.is_empty()
        && !same_folder(Path::new(&made.cache_dir), dir)
    {
        return PrepareState::NotPrepared;
    }
    let (Some(exe), Some(gpu), Some(driver)) = (&now.exe_sha256, &now.gpu, &now.driver) else {
        return PrepareState::Unknown;
    };
    let made_on = if made.direct3d.is_empty() { DIRECT3D_BEFORE } else { &made.direct3d };
    let new_direct3d = now.direct3d.as_deref().is_some_and(|direct3d| direct3d != made_on);
    let (new_card, new_exe) = (*gpu != made.gpu, *exe != made.exe_sha256);
    // (Another Direct3D 12 is for the pipelines what another driver is: they are made again, the shaders stay.)
    let new_driver = *driver != made.driver || new_direct3d;
    if new_card || (new_driver && new_exe) {
        PrepareState::NotPrepared
    } else if new_driver {
        PrepareState::NewDriver
    } else if new_exe {
        PrepareState::Unknown
    } else {
        match left {
            Some(Left::OtherDriver) => PrepareState::NotPrepared,
            Some(Left::Elsewhere) => PrepareState::Unknown,
            Some(Left::Nothing | Left::Made) | None => PrepareState::Prepared,
        }
    }
}

/// What one line of leonida.exe says, for the record.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// The list is known: `known` pipelines, `made_before` already made, `bad` failed, `to_make` to make now.
    Start { known: u64, made_before: u64, bad: u64, to_make: u64 },
    /// The precompile made `made` pipelines in `secs` seconds.
    Made { made: u64, secs: f64 },
    /// The start kept `kept` of `total` pipelines as blobs (checked) in `secs` seconds.
    Kept { kept: u64, total: u64, secs: f64 },
    /// The short done-start line: `count` pipelines, in `secs` seconds when it says.
    Summary { count: u64, secs: Option<f64> },
    /// The first start with this list: everything is made now.
    FirstStart,
    /// The start with nothing due: `pipelines: the list was made before, nothing to make (<ms> ms)`.
    Checked { secs: f64 },
}

/// One run's state between its lines (a first start's precompile is the full one).
#[derive(Debug, Default)]
pub struct Run {
    full: bool,
    made_before: Option<u64>,
    known: Option<u64>,
    /// In a first start ([`Run::until_made`]): what its precompile's lines write (its counts, its check, its full
    /// precompile; the other fields stay `None`), held until its list is reported made ([`Stats::ended`]).
    held: Option<Stats>,
    /// The run's precompile ended ([`Stats::ended`]): nothing is held after it.
    over: bool,
}

impl Run {
    /// A first start's note that starts a precompile (process.rs `precompile_note`: that precompile ends when the
    /// list is reported made, or with a note that it was not): from here to that end, what its lines write is held.
    /// Nothing is held once the run's precompile ended ([`Stats::ended`]).
    pub fn until_made(&mut self) {
        if !self.over && self.held.is_none() {
            self.held = Some(Stats::default());
        }
    }

    /// A first start's note that no precompile runs (nothing to make, given up, not set up or not started) or none yet
    /// (it waits for another first start, whose own note may then start one): nothing is held, so a precompile's line
    /// after it is taken at once.
    pub fn release(&mut self) {
        self.held = None;
    }
}

fn number(text: &str) -> Option<u64> {
    let text = text.trim();
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

fn seconds(text: &str) -> Option<f64> {
    let text = text.trim();
    let ok = !text.is_empty()
        && text.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && text.bytes().filter(|&b| b == b'.').count() <= 1
        && text.bytes().next().is_some_and(|b| b.is_ascii_digit());
    ok.then(|| text.parse().ok()).flatten()
}

fn parse_start(text: &str) -> Option<Event> {
    let (head, rest) = text.split_once(" pipelines known, ")?;
    let known = number(head)?;
    let (made, rest) = rest.split_once(" made before")?;
    let made_before = number(made)?;
    let (_, rest) = rest.split_once("), ").or_else(|| rest.split_once(", "))?;
    let (bad, rest) = rest.split_once(" bad; ")?;
    let bad = number(bad)?;
    let (to_make, after) = rest.split_once(" to make")?;
    after.trim_start().starts_with(',').then_some(())?;
    Some(Event::Start { known, made_before, bad, to_make: number(to_make)? })
}

fn parse_made(text: &str) -> Option<Event> {
    let (made, rest) = text.split_once(" made in ")?;
    let (secs, _) = rest.split_once(" s")?;
    Some(Event::Made { made: number(made)?, secs: seconds(secs)? })
}

fn parse_kept(text: &str) -> Option<Event> {
    let (head, rest) = text.split_once(" kept as pipeline blobs")?;
    let (kept, total) = head.split_once(" of ")?;
    let rest = rest.trim_start_matches(',').trim_start();
    let rest = rest.strip_prefix("in ")?;
    let (secs, _) = rest.split_once(" s").or_else(|| rest.strip_suffix('s').map(|s| (s, "")))?;
    Some(Event::Kept { kept: number(kept)?, total: number(total)?, secs: seconds(secs)? })
}

/// `pipelines: <count> ...`: the count must come first; seconds are the first number followed by `s` (`36 s`,
/// `36s`, `36.4 s,`).
fn parse_summary(text: &str) -> Option<Event> {
    let rest = text.strip_prefix("pipelines:")?.trim();
    let mut words = rest.split_whitespace().map(|w| w.trim_matches(|c: char| matches!(c, ',' | ';' | '(' | ')')));
    let count = number(words.next()?)?;
    let words: Vec<&str> = words.collect();
    let mut secs = None;
    for (i, word) in words.iter().enumerate() {
        if let Some(value) = word.strip_suffix('s').and_then(seconds) {
            secs = Some(value);
            break;
        }
        if let Some(value) = seconds(word)
            && words.get(i + 1).is_some_and(|next| *next == "s")
        {
            secs = Some(value);
            break;
        }
    }
    Some(Event::Summary { count, secs })
}

/// The event a line of leonida.exe's output carries, if any.
pub fn parse(text: &str) -> Option<Event> {
    let text = text.trim();
    if text.starts_with("First start with this pipeline list") {
        return Some(Event::FirstStart);
    }
    if let Some(rest) = text.strip_prefix("pipelines: the list was made before, nothing to make (") {
        let ms = rest.strip_suffix(" ms)").and_then(|v| v.trim().parse::<f64>().ok())?;
        return Some(Event::Checked { secs: ms / 1000.0 });
    }
    parse_start(text).or_else(|| parse_kept(text)).or_else(|| parse_made(text)).or_else(|| parse_summary(text))
}

impl Stats {
    /// Takes `event` (seen at Unix time `now`) into the record; true when something changed.
    pub fn apply(&mut self, run: &mut Run, event: Event, now: u64) -> bool {
        let before = self.clone();
        match event {
            Event::FirstStart => run.full = true,
            Event::Start { known, made_before, bad, to_make } => {
                run.known = Some(known);
                run.made_before = Some(made_before);
                run.full |= made_before == 0 && to_make > 0;
                let counts = Stats {
                    known: Some(known),
                    made_before: Some(made_before),
                    bad: Some(bad),
                    ready: Some(made_before.min(known)),
                    ..Stats::default()
                };
                self.write(run, counts);
            }
            Event::Made { made, secs } => {
                let known = run.known.or(self.known);
                let ready = run.made_before.unwrap_or(0) + made;
                let full = run.full || known.is_some_and(|k| k > 0 && made >= k);
                let precompile = Stats {
                    ready: Some(known.map_or(ready, |k| ready.min(k))),
                    last_full_precompile_secs: full.then_some(secs),
                    last_full_precompile_at: full.then_some(now),
                    last_full_precompile_made: full.then_some(made),
                    ..Stats::default()
                };
                self.write(run, precompile);
            }
            Event::Kept { kept, total, secs } => {
                let check = Stats {
                    ready: Some(kept),
                    known: Some(total.max(kept)),
                    last_check_secs: Some(secs),
                    ..Stats::default()
                };
                self.write(run, check);
            }
            Event::Checked { secs } => {
                self.last_check_secs = Some(secs);
            }
            // Not the precompile's own line (its wording is not fixed, and it can come where no end follows): never held.
            Event::Summary { count, secs } => {
                self.ready = Some(count);
                if let Some(secs) = secs {
                    self.last_check_secs = Some(secs);
                }
            }
        }
        *self != before
    }

    /// The run's precompile ended at Unix time `now` (process.rs `End`), with its list made (`made`) or not: what a
    /// first start held reaches the record when it was made (its full precompile ending now) and is dropped when not.
    /// True when something changed.
    pub fn ended(&mut self, run: &mut Run, made: bool, now: u64) -> bool {
        run.over = true;
        let Some(mut held) = run.held.take().filter(|_| made) else { return false };
        if held.last_full_precompile_secs.is_some() {
            held.last_full_precompile_at = Some(now);
        }
        let before = self.clone();
        self.take(held);
        *self != before
    }

    /// What a precompile's line writes (`values`: the fields it sets): held while `run` holds (a first start before
    /// its list is made), else taken into the record.
    fn write(&mut self, run: &mut Run, values: Stats) {
        match run.held.as_mut() {
            Some(held) => held.take(values),
            None => self.take(values),
        }
    }

    /// Takes the counts and times `values` sets (a precompile's), leaving the others as they are.
    fn take(&mut self, values: Stats) {
        let Stats {
            known,
            made_before,
            bad,
            ready,
            last_check_secs,
            last_full_precompile_secs,
            last_full_precompile_at,
            last_full_precompile_made,
            ..
        } = values;
        self.known = known.or(self.known);
        self.made_before = made_before.or(self.made_before);
        self.bad = bad.or(self.bad);
        self.ready = ready.or(self.ready);
        self.last_check_secs = last_check_secs.or(self.last_check_secs);
        self.last_full_precompile_secs = last_full_precompile_secs.or(self.last_full_precompile_secs);
        self.last_full_precompile_at = last_full_precompile_at.or(self.last_full_precompile_at);
        self.last_full_precompile_made = last_full_precompile_made.or(self.last_full_precompile_made);
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn path(base: &Path) -> PathBuf {
    base.join(FILE)
}

/// The record, or an empty one when there is none yet (or it cannot be read). A leading UTF-8 BOM is passed over.
pub fn load(base: &Path) -> Stats {
    fs::read(path(base))
        .ok()
        .and_then(|bytes| serde_json::from_slice(crate::settings::without_bom(&bytes)).ok())
        .unwrap_or_default()
}

pub fn save(base: &Path, stats: &Stats) -> Result<()> {
    crate::settings::atomic_write(&path(base), &serde_json::to_vec_pretty(stats)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precompile_lines_are_read() {
        assert_eq!(
            parse("94112 pipelines known, 36709 made before (a list), 0 bad; 57403 to make, 14 processes"),
            Some(Event::Start { known: 94112, made_before: 36709, bad: 0, to_make: 57403 })
        );
        assert_eq!(
            parse("  94112 made in 377 s (3 have no host pipeline, 0 ended their process); ms each: 4 "),
            Some(Event::Made { made: 94112, secs: 377.0 })
        );
        assert_eq!(
            parse("93505 of 93505 kept as pipeline blobs, in 36 s"),
            Some(Event::Kept { kept: 93505, total: 93505, secs: 36.0 })
        );
        assert_eq!(parse("93505 of 93505 kept as pipeline blobs, in 4.5 s"), Some(Event::Kept { kept: 93505, total: 93505, secs: 4.5 }));
        assert_eq!(parse("First start with this pipeline list: every pipeline is made now, before the game (x)"), Some(Event::FirstStart));
        assert_eq!(parse("made in heaven"), None);
        assert_eq!(parse("12 made in a hurry"), None);
        assert_eq!(parse("x pipelines known, 1 made before, 0 bad; 1 to make, 2 processes"), None);
    }

    #[test]
    fn the_short_pipelines_line_is_read_defensively() {
        assert_eq!(
            parse("pipelines: the list was made before, nothing to make (2350 ms)"),
            Some(Event::Checked { secs: 2.35 })
        );
        assert_eq!(parse("pipelines: 93505 ready in 36 s"), Some(Event::Summary { count: 93505, secs: Some(36.0) }));
        assert_eq!(parse("pipelines: 93505, checked 36s"), Some(Event::Summary { count: 93505, secs: Some(36.0) }));
        assert_eq!(parse("pipelines: 93505 (2.5 s)"), Some(Event::Summary { count: 93505, secs: Some(2.5) }));
        assert_eq!(parse("pipelines: 93505"), Some(Event::Summary { count: 93505, secs: None }));
        // The runtime's other "pipelines:" lines start with words, not a count.
        assert_eq!(parse("pipelines: Windows commit headroom fell below 4 GiB; pausing"), None);
        assert_eq!(parse("pipelines: no creation running"), None);
        assert_eq!(parse("INFO pipelines: 12 ready"), None);
    }

    #[test]
    fn a_first_start_records_the_full_precompile() {
        let mut stats = Stats::default();
        let mut run = Run::default();
        // The first start's line only marks the run.
        assert!(!stats.apply(&mut run, Event::FirstStart, 10));
        assert!(stats.apply(&mut run, parse("93505 pipelines known, 0 made before (a list), 0 bad; 93505 to make, 14 processes").unwrap(), 20));
        assert_eq!(stats.ready, Some(0));
        assert!(stats.apply(&mut run, parse("93505 made in 372 s (0 have no host pipeline)").unwrap(), 400));
        assert_eq!(stats.known, Some(93505));
        assert_eq!(stats.ready, Some(93505));
        assert_eq!(stats.last_full_precompile_secs, Some(372.0));
        assert_eq!(stats.last_full_precompile_at, Some(400));
        assert_eq!(stats.last_full_precompile_made, Some(93505));
        assert_eq!(stats.last_check_secs, None);
    }

    #[test]
    fn a_later_start_keeps_the_full_precompile_and_records_its_check() {
        let mut stats = Stats {
            last_full_precompile_secs: Some(372.0),
            last_full_precompile_at: Some(400),
            last_full_precompile_made: Some(93505),
            ..Stats::default()
        };
        let mut run = Run::default();
        stats.apply(&mut run, parse("93505 pipelines known, 93000 made before (a list), 0 bad; 505 to make, 14 processes").unwrap(), 1000);
        stats.apply(&mut run, parse("505 made in 9 s (0 have no host pipeline)").unwrap(), 1010);
        assert_eq!(stats.ready, Some(93505));
        // A partial precompile is not the full one.
        assert_eq!(stats.last_full_precompile_secs, Some(372.0));
        assert_eq!(stats.last_full_precompile_at, Some(400));
        stats.apply(&mut run, parse("93505 of 93505 kept as pipeline blobs, in 36 s").unwrap(), 1050);
        assert_eq!(stats.last_check_secs, Some(36.0));
        // The same line again changes nothing.
        assert!(!stats.apply(&mut run, parse("93505 of 93505 kept as pipeline blobs, in 36 s").unwrap(), 1060));
    }

    #[test]
    fn the_record_survives_a_round_trip_and_a_bad_file() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(load(temp.path()), Stats::default());
        let stats = Stats { known: Some(5), last_start_at: Some(7), ..Stats::default() };
        save(temp.path(), &stats).unwrap();
        assert_eq!(load(temp.path()), stats);
        // Older or newer files with other fields still read.
        fs::write(path(temp.path()), br#"{"known": 9, "somethingNew": true}"#).unwrap();
        assert_eq!(load(temp.path()).known, Some(9));
        fs::write(path(temp.path()), b"not json").unwrap();
        assert_eq!(load(temp.path()), Stats::default());
    }

    fn identity(exe: Option<&str>, gpu: Option<&str>, driver: Option<&str>) -> Identity {
        Identity {
            exe_sha256: exe.map(Into::into),
            gpu: gpu.map(Into::into),
            driver: driver.map(Into::into),
            cache_dir: None,
            card: None,
            direct3d: None,
        }
    }

    /// `identity` with `cache_dir` as now's cache folder.
    fn in_cache(identity: Identity, cache_dir: &Path) -> Identity {
        Identity { cache_dir: Some(cache_dir.to_owned()), ..identity }
    }

    /// A record made for `exe`, `gpu` and `driver` by an older launcher (no cache folder named).
    fn prepared(exe: &str, gpu: &str, driver: &str) -> Stats {
        prepared_in(exe, gpu, driver, "")
    }

    fn prepared_in(exe: &str, gpu: &str, driver: &str, cache_dir: &str) -> Stats {
        Stats {
            known: Some(5),
            prepared_for: Some(PreparedFor {
                exe_sha256: exe.into(),
                gpu: gpu.into(),
                driver: driver.into(),
                cache_dir: cache_dir.into(),
                direct3d: String::new(),
            }),
            ..Stats::default()
        }
    }

    /// The pipelines of one Direct3D 12 are refused by another: "ready" is for the one they were made on. A record of
    /// before it was kept was made on Mandy's.
    #[test]
    fn another_direct3d_has_the_pipelines_made_again() {
        use PrepareState::*;
        const WINDOWS: &str = "10.0.26100.10068";
        let record = |made_on: &str| {
            let mut record = prepared("A", "g1", "d1");
            record.prepared_for.as_mut().unwrap().direct3d = made_on.into();
            record
        };
        let on = |direct3d: Option<&str>, exe| {
            Identity { direct3d: direct3d.map(str::to_owned), ..identity(Some(exe), Some("g1"), Some("d1")) }
        };
        for (made_on, now, expected) in [
            (DIRECT3D_BEFORE, Some(DIRECT3D_BEFORE), Prepared),
            ("", Some(DIRECT3D_BEFORE), Prepared),
            // Mandy's file went, came back, or is another one.
            (DIRECT3D_BEFORE, Some(WINDOWS), NewDriver),
            ("", Some(WINDOWS), NewDriver),
            (WINDOWS, Some(DIRECT3D_BEFORE), NewDriver),
            (WINDOWS, Some("10.0.26100.10070"), NewDriver),
            (WINDOWS, Some(WINDOWS), Prepared),
            // Not read: nothing is said of it.
            (WINDOWS, None, Prepared),
        ] {
            assert_eq!(prepare_state(&record(made_on), &on(now, "A")), expected, "{made_on} {now:?}");
        }
        assert_eq!(prepare_state(&record(DIRECT3D_BEFORE), &on(Some(WINDOWS), "B")), NotPrepared, "and a new exe");
    }

    #[test]
    fn the_direct3d_beside_the_exe_comes_before_windows() {
        let (ours, windows) = (Some([1, 620, 2, 0]), Some([10, 0, 26_100, 10_068]));
        assert_eq!(direct3d_of(ours, windows).as_deref(), Some(DIRECT3D_BEFORE));
        assert_eq!(direct3d_of(Some([1, 618, 1, 0]), windows).as_deref(), Some("1.618.1.0"));
        for none in [None, Some([10, 0, 1, 1]), Some([1, 4, 0, 0])] {
            assert_eq!(direct3d_of(none, windows).as_deref(), Some("10.0.26100.10068"), "{none:?}");
        }
        assert_eq!(direct3d_of(None, None), None);
        assert_eq!(direct3d_of(None, Some([6, 2, 26_100, 10_068])).as_deref(), Some("10.0.26100.10068"));
        // With no file beside it, on this PC: Windows' own.
        #[cfg(windows)]
        assert!(direct3d(&tempfile::tempdir().unwrap().path().join("leonida.exe")).is_some_and(|version| version.starts_with("10.")));
    }

    #[test]
    fn prepare_state_follows_the_record() {
        use PrepareState::*;
        let (a, b) = ("A", "B");
        // c1 and c2 hold what a finished first start leaves (its note of a list made; the card is not read here, so
        // no blobs are looked for), `empty` holds nothing, `missing` is not there.
        let temp = tempfile::tempdir().unwrap();
        let folder = |name: &str, filled: bool| {
            let dir = temp.path().join(name);
            fs::create_dir_all(&dir).unwrap();
            if filled {
                note_in(&dir, "started a-1\ndone a-1\n");
            }
            dir
        };
        let (c1, c2, empty) = (folder("c1", true), folder("c2", true), folder("empty", false));
        folder("other", false);
        let c1_again = temp.path().join("other").join("..").join("c1");
        let missing = temp.path().join("missing");
        let in_c1 = |exe, gpu, driver| prepared_in(exe, gpu, driver, &c1.to_string_lossy());
        let now = |exe, gpu, driver, cache: &Path| in_cache(identity(exe, gpu, driver), cache);
        let cases = [
            // Now's cache folder unknown: only the exe, card and driver decide (the plan's table).
            (Stats::default(), identity(Some(a), Some("g1"), Some("d1")), NotPrepared),
            (
                Stats { known: Some(5), ..Stats::default() },
                identity(Some(a), Some("g1"), Some("d1")),
                Unknown,
            ),
            (prepared(a, "g1", "d1"), identity(Some(a), Some("g1"), Some("d1")), Prepared),
            (prepared(a, "g1", "d1"), identity(Some(a), Some("g1"), Some("d2")), NewDriver),
            (prepared(a, "g1", "d1"), identity(Some(a), Some("g2"), Some("d1")), NotPrepared),
            (prepared(a, "g1", "d1"), identity(Some(b), Some("g1"), Some("d1")), Unknown),
            (prepared(a, "g1", "d1"), identity(Some(a), Some("g1"), None), Unknown),
            (prepared(a, "g1", "d1"), identity(None, Some("g1"), Some("d1")), Unknown),
            (in_c1(a, "g1", "d1"), identity(Some(a), Some("g1"), Some("d1")), Prepared),
            // The record's cache folder, now holding what was made (also when written another way).
            (in_c1(a, "g1", "d1"), now(Some(a), Some("g1"), Some("d1"), &c1), Prepared),
            (in_c1(a, "g1", "d1"), now(Some(a), Some("g1"), Some("d1"), &c1_again), Prepared),
            (in_c1(a, "g1", "d1"), now(Some(a), Some("g1"), Some("d2"), &c1), NewDriver),
            (in_c1(a, "g1", "d1"), now(Some(a), Some("g2"), Some("d1"), &c1), NotPrepared),
            (in_c1(a, "g1", "d1"), now(Some(b), Some("g1"), Some("d1"), &c1), Unknown),
            // An older record names no cache folder: any folder with something in it will do.
            (prepared(a, "g1", "d1"), now(Some(a), Some("g1"), Some("d1"), &c2), Prepared),
            // An empty or missing cache folder is the whole first start, before every other rule.
            (in_c1(a, "g1", "d1"), now(Some(a), Some("g1"), Some("d1"), &empty), NotPrepared),
            (in_c1(a, "g1", "d1"), now(Some(a), Some("g1"), Some("d1"), &missing), NotPrepared),
            (prepared(a, "g1", "d1"), now(Some(a), Some("g1"), Some("d1"), &empty), NotPrepared),
            (in_c1(a, "g1", "d1"), now(Some(b), Some("g1"), Some("d1"), &empty), NotPrepared),
            (in_c1(a, "g1", "d1"), now(Some(a), Some("g1"), None, &missing), NotPrepared),
            (Stats { known: Some(5), ..Stats::default() }, now(Some(a), Some("g1"), Some("d1"), &empty), NotPrepared),
            // The pipelines on record were made in another cache folder.
            (in_c1(a, "g1", "d1"), now(Some(a), Some("g1"), Some("d1"), &c2), NotPrepared),
            (in_c1(a, "g1", "d1"), now(Some(b), Some("g1"), None, &c2), NotPrepared),
            (
                prepared_in(a, "g1", "d1", &missing.to_string_lossy()),
                now(Some(a), Some("g1"), Some("d1"), &c1),
                NotPrepared,
            ),
        ];
        for (index, (record, now, expected)) in cases.iter().enumerate() {
            assert_eq!(prepare_state(record, now), *expected, "row {index}");
        }
    }

    /// A record that names nothing the pipelines were made for (an older launcher's) but holds any count or time of a
    /// start, a check or a full precompile has seen pipelines: `Unknown`, not `NotPrepared`. One field each.
    #[test]
    fn any_count_or_time_on_record_counts_as_pipelines_seen() {
        let now = identity(Some("A"), Some("g1"), Some("d1"));
        let rows = [
            ("last_check_secs", Stats { last_check_secs: Some(2.5), ..Stats::default() }),
            ("made_before", Stats { made_before: Some(3), ..Stats::default() }),
            ("ready", Stats { ready: Some(3), ..Stats::default() }),
            ("last_full_precompile_at", Stats { last_full_precompile_at: Some(400), ..Stats::default() }),
        ];
        for (field, record) in rows {
            assert_eq!(prepare_state(&record, &now), PrepareState::Unknown, "{field}");
        }
    }

    /// Two parts changed at once: the screen says what the game does at the next PLAY. A new card makes the game's
    /// first start run again when it has no blobs of its own (the game keeps them per card and driver, and a card with
    /// none runs it), so `NotPrepared` wins over a new driver and a new exe; a new driver always does too (the first
    /// start's mark follows the driver), and with a new exe both steps may run (the new exe may translate the shaders
    /// again), so that pair is `NotPrepared` as well, not `NewDriver` (the pipelines step alone); a new exe alone may
    /// leave nothing to make.
    #[test]
    fn two_parts_changed_at_once_show_what_the_next_play_does() {
        use PrepareState::*;
        let record = prepared("A", "g1", "d1");
        let rows = [
            ("card and driver", identity(Some("A"), Some("g2"), Some("d2")), NotPrepared),
            ("exe and card", identity(Some("B"), Some("g2"), Some("d1")), NotPrepared),
            ("exe and driver", identity(Some("B"), Some("g1"), Some("d2")), NotPrepared),
            ("exe, card and driver", identity(Some("B"), Some("g2"), Some("d2")), NotPrepared),
        ];
        for (changed, now, expected) in rows {
            assert_eq!(prepare_state(&record, &now), expected, "{changed}");
        }
    }

    #[test]
    fn emptying_or_removing_the_cache_folder_undoes_prepared() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        finished_in(&cache, CARD);
        let record = prepared_in("A", "g1", "d1", &cache.to_string_lossy());
        let now = Identity { card: Some(CARD), ..in_cache(identity(Some("A"), Some("g1"), Some("d1")), &cache) };
        assert_eq!(prepare_state(&record, &now), PrepareState::Prepared, "a finished first start");
        // "Clear shader cache" deletes the folder's entries and keeps the folder.
        fs::remove_dir_all(cache.join("pipelines")).unwrap();
        assert_eq!(prepare_state(&record, &now), PrepareState::NotPrepared, "empty");
        fs::remove_dir(&cache).unwrap();
        assert_eq!(prepare_state(&record, &now), PrepareState::NotPrepared, "missing");
        // One entry is not enough: a stray file is no finished first start; one made again is.
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("recipes-done.txt"), b"done a-1\n").unwrap();
        assert_eq!(prepare_state(&record, &now), PrepareState::NotPrepared, "a stray file");
        finished_in(&cache, CARD);
        assert_eq!(prepare_state(&record, &now), PrepareState::Prepared, "made again");
    }

    /// A card and its driver, made up.
    const CARD: Card = Card { vendor: 0x1a2b, device: 0x3c4d, driver: 0x0020_0000_0010_0001 };

    /// Writes in the cache folder `cache` the note of a first start (first_start.rs `MARK`, in the pipelines folder)
    /// with the lines `note`.
    fn note_in(cache: &Path, note: &str) {
        fs::create_dir_all(cache.join("pipelines")).unwrap();
        fs::write(cache.join("pipelines").join("recipes-done.txt"), note).unwrap();
    }

    /// Writes in `cache` a blobs folder named for `card` (with a made-up hash, as leonida-gpu names it) holding one
    /// blob in its folder of two hex digits, and the list of names beside it.
    fn blobs_in(cache: &Path, card: Card) {
        let folder = cache.join("pipelines").join(format!(
            "blobs-{:04x}-{:04x}-{:016x}-0123456789ab",
            card.vendor, card.device, card.driver
        ));
        fs::create_dir_all(folder.join("0f")).unwrap();
        fs::write(folder.join("0f").join("0f1e2d3c4b5a69788796a5b4c3d2e1f0.pso"), b"x").unwrap();
        fs::write(folder.join("names.txt"), b"x").unwrap();
    }

    /// What a finished first start leaves in `cache` for `card`: the note of the list made, and the card's blobs.
    fn finished_in(cache: &Path, card: Card) {
        note_in(cache, "started a-1\ndone a-1\n");
        blobs_in(cache, card);
    }

    /// A case of the cache folder's test: its name, what is written in the folder, the card read, the record, and
    /// what `prepare_state` answers.
    type FolderCase<'a> = (&'a str, fn(&Path), Option<Card>, &'a Stats, PrepareState);

    /// The cache folder counts as prepared only when it holds what a finished first start leaves there for this card
    /// and driver: the first start's note of a list made (first_start.rs) and a blobs folder of this card and driver
    /// with a blob in it (leonida-gpu). An empty folder, a stray file, a first start cut short, blobs of another card
    /// or driver only, or a blobs folder with no blob, is the whole first start to run again. With no pipelines folder
    /// but translated shaders, the pipelines are kept elsewhere (the title's `pipeline_cache_dir`, or
    /// `LEONIDA_PIPELINE_CACHE_DIR`): not known. A card the launcher could not read leaves the note alone to decide.
    #[test]
    fn only_what_a_finished_first_start_leaves_makes_the_cache_folder_prepared() {
        use PrepareState::*;
        let temp = tempfile::tempdir().unwrap();
        let record = prepared("A", "g1", "d1");
        let cases: [FolderCase; 12] = [
            ("empty", |_| {}, Some(CARD), &record, NotPrepared),
            ("one stray file", |c| fs::write(c.join("notes.txt"), b"x").unwrap(), Some(CARD), &record, NotPrepared),
            ("a list started only", |c| note_in(c, "started a-1\n"), Some(CARD), &record, NotPrepared),
            ("a list failed", |c| note_in(c, "started a-1\nfailed a-1\n"), Some(CARD), &record, NotPrepared),
            ("the whole layout", |c| finished_in(c, CARD), Some(CARD), &record, Prepared),
            ("the card not read: the note alone", |c| note_in(c, "done a-1\n"), None, &record, Prepared),
            ("the blobs alone", |c| blobs_in(c, CARD), Some(CARD), &record, NotPrepared),
            (
                "another card's blobs only",
                |c| finished_in(c, Card { device: 0x3c4e, ..CARD }),
                Some(CARD),
                &record,
                NotPrepared,
            ),
            (
                "another driver's blobs only",
                |c| finished_in(c, Card { driver: 0x0020_0000_0010_0002, ..CARD }),
                Some(CARD),
                &record,
                NotPrepared,
            ),
            (
                "a blobs folder with no blob",
                |c| {
                    note_in(c, "done a-1\n");
                    let folder = c.join("pipelines").join("blobs-1a2b-3c4d-0020000000100001-0123456789ab");
                    fs::create_dir_all(&folder).unwrap();
                    fs::write(folder.join("names.txt"), b"x").unwrap();
                },
                Some(CARD),
                &record,
                NotPrepared,
            ),
            (
                "translated shaders, no pipelines folder",
                |c| {
                    fs::create_dir_all(c.join("shaders")).unwrap();
                    fs::write(c.join("shaders").join("a.bin"), b"x").unwrap();
                },
                Some(CARD),
                &record,
                Unknown,
            ),
            (
                "a new driver whose blobs are not made yet",
                |c| finished_in(c, Card { driver: 0x0020_0000_0010_0002, ..CARD }),
                Some(CARD),
                &prepared("A", "g1", "d0"),
                NewDriver,
            ),
        ];
        for (index, (case, fill, card, record, expected)) in cases.into_iter().enumerate() {
            let cache = temp.path().join(format!("cache{index}"));
            fs::create_dir_all(&cache).unwrap();
            fill(&cache);
            let now = Identity { card, ..in_cache(identity(Some("A"), Some("g1"), Some("d1")), &cache) };
            assert_eq!(prepare_state(record, &now), expected, "{case}");
        }
    }

    /// The game keeps no blobs folder for a driver whose version it could not read (leonida-gpu host.rs
    /// `pipeline_identity`: a version of 0): no card then, and the note alone decides. The folder's name is in hex.
    #[test]
    fn a_driver_version_of_zero_names_no_blobs_folder() {
        assert_eq!(Card::of(0x1a2b, 0x3c4d, 0), None);
        assert_eq!(Card::of(0x1a2b, 0x3c4d, 0x0020_0000_0010_0001), Some(CARD));
        assert_eq!(CARD.this_driver(), "blobs-1a2b-3c4d-0020000000100001-");
    }

    /// A record an editor saved as UTF-8 with a BOM still reads (it is not taken for no record).
    #[test]
    fn a_record_saved_with_a_utf8_bom_still_reads() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(path(temp.path()), [b"\xEF\xBB\xBF".as_slice(), br#"{"known": 9, "ready": 7}"#].concat()).unwrap();
        assert_eq!(load(temp.path()), Stats { known: Some(9), ready: Some(7), ..Stats::default() });
    }

    #[test]
    fn prepared_for_reads_older_files_and_survives_a_round_trip() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(path(temp.path()), br#"{"known": 9}"#).unwrap();
        assert_eq!(load(temp.path()).prepared_for, None);
        // A record from before the cache folder was kept names none.
        fs::write(
            path(temp.path()),
            br#"{"known": 9, "preparedFor": {"exeSha256": "abc", "gpu": "RTX", "driver": "572.16"}}"#,
        )
        .unwrap();
        assert_eq!(load(temp.path()), Stats { known: Some(9), ..prepared("abc", "RTX", "572.16") });
        let stats = prepared_in("abc", "RTX", "572.16", r"C:\Games\cache");
        save(temp.path(), &stats).unwrap();
        assert_eq!(load(temp.path()), stats);
        let text = fs::read_to_string(path(temp.path())).unwrap();
        assert!(
            text.contains("\"preparedFor\"") && text.contains("\"exeSha256\"") && text.contains("\"cacheDir\""),
            "{text}"
        );
    }

    #[test]
    fn the_identity_hashes_the_exe_keeps_the_cache_folder_and_leaves_what_is_missing_empty() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("leonida.exe");
        let cache = temp.path().join("cache");
        fs::write(&exe, b"abc").unwrap();
        let now = Identity::of(&exe, &cache);
        assert_eq!(now.exe_sha256.as_deref(), Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        assert_eq!(now.cache_dir, Some(cache.clone()));
        assert_eq!(Identity::of(&temp.path().join("missing.exe"), &cache).exe_sha256, None);
        // No cache folder configured: not known.
        assert_eq!(Identity::of(&exe, Path::new("")).cache_dir, None);
    }
}
