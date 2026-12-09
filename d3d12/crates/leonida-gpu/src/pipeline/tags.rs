//! `LEONIDA_PIPELINE_TAGS=1` (off by default): the list of pipeline keys carries, for each key, the settings it
//! was seen under (console preset, hardware ray tracing, HDR, upscaler, frame generation), how many runs drew with
//! it, the longest compile measured for it and whether it was compiled in the game (a draw waited for it) or while
//! a long frame (over 100 ms) was on screen. The warm-up before the game (`leonida warm`) still makes every
//! pipeline it made before and the game starts once it is done, as before; with the switch it leaves none out and
//! only makes them in a better order ([`Ranker::rank`]): the slow ones and those that stuttered first, then the
//! most drawn, then the rest of the book in the order it had, then the list's keys seen under other settings than
//! the player's only.
//!
//! Only keys travel: `pipeline-tags.txt` (this PC's observations, beside `early-pipelines.txt`) and
//! `pipeline-list.txt` (the list shipped beside the executable, or `LEONIDA_PIPELINE_LIST=<file>`) hold a key's
//! 32 hex digits and four numbers per line, never a shader or a compiled pipeline. [`export`] writes the
//! shippable file from data folders and reads nothing but those text files.
//!
//! Format, one line per key, sorted by key:
//!
//! ```text
//! # leonida pipeline tags v1
//! <key: 32 hex> <tags: 4 hex> <runs> <ms> <flags>
//! ```
//!
//! A line of a key alone (the format of `early-pipelines.txt`) reads as no tags and no counts; fields past the
//! fifth are left for later versions. A dimension without a tag matches any setting.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// This PC's observations, in the pipelines' cache folder.
pub const FILE: &str = "pipeline-tags.txt";
/// The shipped list, beside the executable.
pub const SHIPPED: &str = "pipeline-list.txt";
/// The first line of both files.
pub const HEADER: &str = "# leonida pipeline tags v1";

pub const SERIES_X: u16 = 0x0001;
pub const SERIES_S: u16 = 0x0002;
pub const RT_OFF: u16 = 0x0004;
pub const RT_ON: u16 = 0x0008;
pub const HDR_OFF: u16 = 0x0010;
pub const HDR_ON: u16 = 0x0020;
pub const UPSCALE_GAME: u16 = 0x0040;
pub const UPSCALE_DLSS: u16 = 0x0080;
pub const UPSCALE_STRETCH: u16 = 0x0100;
pub const UPSCALE_FSR: u16 = 0x0200;
pub const FG_OFF: u16 = 0x0400;
pub const FG_DLSS: u16 = 0x0800;
pub const FG_FSR: u16 = 0x1000;
/// The bits of each dimension.
const DIMENSIONS: [u16; 5] = [
    SERIES_X | SERIES_S,
    RT_OFF | RT_ON,
    HDR_OFF | HDR_ON,
    UPSCALE_GAME | UPSCALE_DLSS | UPSCALE_STRETCH | UPSCALE_FSR,
    FG_OFF | FG_DLSS | FG_FSR,
];

/// Flag: compiled in the game, a draw waiting for it (not by a precompilation).
pub const IN_GAME: u8 = 1;
/// Flag: compiled in the game while a frame over [`LONG_FRAME`] was on screen.
pub const STALLED: u8 = 2;
/// A frame this long is a stutter (the frame-time line's `over_100`).
pub const LONG_FRAME: Duration = Duration::from_millis(100);
/// A compile this long makes a key slow (`slow-pipelines.txt`'s bound, `library::SLOW_MS`).
pub const SLOW_MS: u32 = 1000;
/// A making at least this long was a compile (`library::COMPILE_MS`).
const COMPILE_MS: u64 = 20;

/// What is known of one key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub tags: u16,
    pub runs: u32,
    pub ms: u32,
    pub flags: u8,
}

impl Entry {
    /// Both observations as one: tags and flags together, runs added, the longer compile.
    pub fn merge(&mut self, other: &Entry) {
        self.tags |= other.tags;
        self.runs = self.runs.saturating_add(other.runs);
        self.ms = self.ms.max(other.ms);
        self.flags |= other.flags;
    }

    /// Whether it was slow to compile or stuttered the game.
    pub fn hot(&self) -> bool {
        self.flags & STALLED != 0 || self.ms >= SLOW_MS
    }
}

/// Whether a key seen under `tags` is wanted under the settings `current`: each dimension is untagged, holds the
/// current value, or the current value is not known (no bit of it in `current`).
pub fn matches(tags: u16, current: u16) -> bool {
    DIMENSIONS.iter().all(|&d| tags & d == 0 || current & d == 0 || tags & current & d != 0)
}

/// The upscaler asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Upscaler {
    Game,
    Dlss,
    Stretch,
    Fsr,
}

/// The frame generation asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameGen {
    Off,
    Dlss,
    Fsr,
}

/// The tags of a set of settings, one bit per dimension; `series_s` `None`: the preset is not known (no bit).
pub fn settings(series_s: Option<bool>, rt: bool, hdr: bool, upscaler: Upscaler, fg: FrameGen) -> u16 {
    (match series_s {
        Some(true) => SERIES_S,
        Some(false) => SERIES_X,
        None => 0,
    })
        | (if rt { RT_ON } else { RT_OFF })
        | (if hdr { HDR_ON } else { HDR_OFF })
        | match upscaler {
            Upscaler::Game => UPSCALE_GAME,
            Upscaler::Dlss => UPSCALE_DLSS,
            Upscaler::Stretch => UPSCALE_STRETCH,
            Upscaler::Fsr => UPSCALE_FSR,
        }
        | match fg {
            FrameGen::Off => FG_OFF,
            FrameGen::Dlss => FG_DLSS,
            FrameGen::Fsr => FG_FSR,
        }
}

/// The upscaler and frame generation the variables' values ask for (`LEONIDA_UPSCALE`, `LEONIDA_FSR_UPSCALER`,
/// `LEONIDA_FRAME_GEN`, `LEONIDA_FSR_FRAMEGEN`), as the host reads them.
pub fn from_variables(
    upscale: Option<&str>,
    fsr_upscaler: Option<&str>,
    frame_gen: Option<&str>,
    fsr_frame_gen: Option<&str>,
) -> (Upscaler, FrameGen) {
    let upscaler = match upscale.map(str::trim) {
        Some("dlss") => Upscaler::Dlss,
        Some("stretch") => Upscaler::Stretch,
        _ if fsr_upscaler.is_some_and(|v| v.trim() == "1") => Upscaler::Fsr,
        _ => Upscaler::Game,
    };
    let fg = if frame_gen.and_then(|v| v.trim().parse::<u32>().ok()).is_some_and(|n| n > 1) {
        FrameGen::Dlss
    } else if fsr_frame_gen.map(str::trim).is_some_and(|v| !v.is_empty() && v != "0") {
        FrameGen::Fsr
    } else {
        FrameGen::Off
    };
    (upscaler, fg)
}

/// This run's settings, read once (they change only at a restart). The preset is `LEONIDA_PIPELINE_TAGS_CONSOLE`
/// (`s` or `x`), else the console chosen; in a process that chose none (`leonida warm`) it is not known, and no
/// key is put last for it.
pub fn current() -> u16 {
    static CURRENT: OnceLock<u16> = OnceLock::new();
    *CURRENT.get_or_init(|| {
        let var = |name| std::env::var(name).ok();
        let (upscaler, fg) = from_variables(
            var("LEONIDA_UPSCALE").as_deref(),
            var("LEONIDA_FSR_UPSCALER").as_deref(),
            var("LEONIDA_FRAME_GEN").as_deref(),
            var("LEONIDA_FSR_FRAMEGEN").as_deref(),
        );
        // (`leonida warm` runs without a console chosen: the launch names it.)
        let series_s = match std::env::var("LEONIDA_PIPELINE_TAGS_CONSOLE").ok().as_deref().map(str::trim) {
            Some("s" | "S" | "series-s") => Some(true),
            Some("x" | "X" | "series-x") => Some(false),
            _ => crate::console::chosen().then(|| crate::console::current() == crate::console::Console::SeriesS),
        };
        settings(
            series_s,
            crate::hwrt::requested(),
            crate::switch::on("LEONIDA_HDR"),
            upscaler,
            fg,
        )
    })
}

fn is_key(word: &str) -> bool {
    word.len() == 32 && word.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The entries of a file of this format (or of a list of keys alone), duplicates merged; keys in lower case.
pub fn parse(text: &str) -> HashMap<String, Entry> {
    let mut all: HashMap<String, Entry> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        let Some(key) = words.next().filter(|k| is_key(k)) else { continue };
        let mut entry = Entry::default();
        let fields: Vec<&str> = words.take(4).collect();
        if !fields.is_empty() {
            let parsed = (|| {
                Some(Entry {
                    tags: u16::from_str_radix(fields.first()?, 16).ok()?,
                    runs: fields.get(1).map_or(Some(0), |v| v.parse().ok())?,
                    ms: fields.get(2).map_or(Some(0), |v| v.parse().ok())?,
                    flags: fields.get(3).map_or(Some(0), |v| v.parse().ok())?,
                })
            })();
            let Some(parsed) = parsed else { continue };
            entry = parsed;
        }
        all.entry(key.to_ascii_lowercase()).or_default().merge(&entry);
    }
    all
}

/// The text of `entries`, sorted by key: the same entries give the same bytes on every PC.
pub fn format(entries: &HashMap<String, Entry>) -> String {
    let mut keys: Vec<&String> = entries.keys().filter(|k| is_key(k)).collect();
    keys.sort();
    let mut text = String::with_capacity(HEADER.len() + 1 + keys.len() * 48);
    text.push_str(HEADER);
    text.push('\n');
    for key in keys {
        let e = &entries[key];
        text.push_str(&format!("{key} {:04x} {} {} {}\n", e.tags, e.runs, e.ms, e.flags));
    }
    text
}

/// The longest time per key of `slow-pipelines.txt` (`<key> <ms>`, a key may be there more than once).
pub fn slow_ms(text: &str) -> HashMap<String, u32> {
    let mut all: HashMap<String, u32> = HashMap::new();
    for (key, ms) in text.lines().filter_map(|l| l.split_once(' ')) {
        if let (true, Ok(ms)) = (is_key(key), ms.trim().parse::<u32>()) {
            let at = all.entry(key.to_ascii_lowercase()).or_insert(0);
            *at = (*at).max(ms);
        }
    }
    all
}

/// Where a key of the book goes in the precompilation: the slow ones that match first (the list's, and those
/// `slow-pipelines.txt` knows without the list), then the list's others that match, then the rest of the book,
/// then the list's keys seen under other settings only. Nothing is left out: a tag says where a key was seen,
/// not that the other settings never draw it, so those keys are made too, only last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Hot = 0,
    Listed = 1,
    Rest = 2,
    Elsewhere = 3,
}

/// The class of a key of the list (`entry`) or not, with its time in `slow-pipelines.txt`, under `current`.
pub fn class(entry: Option<&Entry>, slow: Option<u32>, current: u16) -> Class {
    match entry {
        None if slow.is_some_and(|ms| ms >= SLOW_MS) => Class::Hot,
        None => Class::Rest,
        Some(e) if !matches(e.tags, current) => Class::Elsewhere,
        Some(e) if e.hot() || slow.is_some_and(|ms| ms >= SLOW_MS) => Class::Hot,
        Some(_) => Class::Listed,
    }
}

/// A key's place in the precompilation, smallest first: its [`Class`], then within the slow ones those that
/// stuttered and the longest, within the others the most drawn. Keys of equal rank keep the order they had.
pub type Rank = (Class, Reverse<u8>, Reverse<u32>, Reverse<u32>);

/// The list and the slow times of a data folder under this run's settings, to rank its book's keys.
pub struct Ranker {
    list: HashMap<String, Entry>,
    slow: HashMap<String, u32>,
    current: u16,
}

impl Ranker {
    pub fn new(list: HashMap<String, Entry>, slow: HashMap<String, u32>, current: u16) -> Ranker {
        Ranker { list, slow, current }
    }

    /// The list of `dir` ([`load`]) and its `slow-pipelines.txt`, under this run's settings ([`current`]).
    pub fn of(dir: &Path) -> Ranker {
        let slow = slow_ms(&std::fs::read_to_string(dir.join("slow-pipelines.txt")).unwrap_or_default());
        Ranker::new(load(dir), slow, current())
    }

    /// Keys in the list (this PC's and the shipped one's).
    pub fn listed(&self) -> usize {
        self.list.len()
    }

    pub fn class(&self, key: &str) -> Class {
        class(self.list.get(key), self.slow.get(key).copied(), self.current)
    }

    /// `picked` (numbers into `keys`, in the order they would be made) ranked ([`Ranker::rank`]; equal ranks keep
    /// their order). No key is removed; how many keys of other settings only were put last.
    pub fn arrange(&self, keys: &[String], picked: &mut [usize]) -> usize {
        picked.sort_by_cached_key(|&n| keys.get(n).map_or((Class::Elsewhere, Reverse(0), Reverse(0), Reverse(0)), |k| self.rank(k)));
        picked.iter().filter(|&&n| keys.get(n).is_some_and(|k| self.class(k) == Class::Elsewhere)).count()
    }

    pub fn rank(&self, key: &str) -> Rank {
        let ms = self.slow.get(key).copied();
        let e = self.list.get(key).copied().unwrap_or_default();
        match self.class(key) {
            Class::Hot => (Class::Hot, Reverse(e.flags & STALLED), Reverse(e.ms.max(ms.unwrap_or(0))), Reverse(e.runs)),
            Class::Listed => (Class::Listed, Reverse(0), Reverse(0), Reverse(e.runs)),
            other => (other, Reverse(0), Reverse(0), Reverse(0)),
        }
    }
}

/// The list as this PC knows it: the shipped one and this PC's observations together.
pub fn load(dir: &Path) -> HashMap<String, Entry> {
    let mut list = parse(&std::fs::read_to_string(dir.join(FILE)).unwrap_or_default());
    if let Some(shipped) = shipped_path() {
        for (key, e) in parse(&std::fs::read_to_string(shipped).unwrap_or_default()) {
            list.entry(key).or_default().merge(&e);
        }
    }
    list
}

/// The shipped list: `LEONIDA_PIPELINE_LIST`, else [`SHIPPED`] beside the executable.
fn shipped_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("LEONIDA_PIPELINE_LIST") {
        return Some(PathBuf::from(path));
    }
    Some(std::env::current_exe().ok()?.with_file_name(SHIPPED))
}

/// `LEONIDA_PIPELINE_TAGS=1` (off by default).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_PIPELINE_TAGS").is_some_and(|v| v == "1"))
}

/// Compiles in the game kept to be matched with long frames, and long frames kept to match later compiles.
const KEPT: usize = 1024;
const LONG_KEPT: usize = 64;

/// What the run knows and notes.
#[derive(Default)]
pub(crate) struct Run {
    /// This PC's observations ([`FILE`]), written back.
    local: HashMap<String, Entry>,
    drawn: HashSet<String>,
    /// Compiles in the game: key, start, end.
    compiles: VecDeque<(String, Instant, Instant)>,
    /// Long frames: start, end.
    long: VecDeque<(Instant, Instant)>,
    changed: bool,
    current: u16,
}

impl Run {
    pub(crate) fn new(local: HashMap<String, Entry>, current: u16) -> Run {
        Run { local, current, ..Run::default() }
    }

    /// A draw asked for `key`: counted once a run, under the current settings.
    pub(crate) fn drawn(&mut self, key: &str) {
        if !self.drawn.insert(key.to_owned()) {
            return;
        }
        let e = self.local.entry(key.to_owned()).or_default();
        e.runs = e.runs.saturating_add(1);
        e.tags |= self.current;
        self.changed = true;
    }

    /// `key` was made from `began` to `ended`; `in_game`: a draw waited for it, not a precompilation.
    pub(crate) fn compiled(&mut self, key: &str, began: Instant, ended: Instant, in_game: bool) {
        let ms = ended.saturating_duration_since(began).as_millis() as u64;
        if ms < COMPILE_MS {
            return;
        }
        let stalled = in_game && self.long.iter().any(|&(a, b)| began < b && ended > a);
        let flags = if in_game { IN_GAME } else { 0 } | if stalled { STALLED } else { 0 };
        if in_game || ms >= u64::from(SLOW_MS) {
            let e = self.local.entry(key.to_owned()).or_default();
            e.ms = e.ms.max(ms.min(u64::from(u32::MAX)) as u32);
            e.flags |= flags;
            e.tags |= self.current;
            self.changed = true;
        }
        if in_game {
            if self.compiles.len() >= KEPT {
                self.compiles.pop_front();
            }
            self.compiles.push_back((key.to_owned(), began, ended));
        }
    }

    /// A frame was presented at `now`, the one before at `before`.
    pub(crate) fn presented(&mut self, before: Instant, now: Instant) {
        if now.saturating_duration_since(before) > LONG_FRAME {
            let stalled: Vec<String> =
                self.compiles.iter().filter(|(_, a, b)| *a < now && *b > before).map(|(k, _, _)| k.clone()).collect();
            for key in stalled {
                let e = self.local.entry(key).or_default();
                e.flags |= STALLED | IN_GAME;
                e.tags |= self.current;
                self.changed = true;
            }
            if self.long.len() >= LONG_KEPT {
                self.long.pop_front();
            }
            self.long.push_back((before, now));
        }
        // Compiles that ended before this frame began are matched no more.
        while self.compiles.front().is_some_and(|(_, _, b)| *b <= before) {
            self.compiles.pop_front();
        }
    }

    /// The text to write back, if anything changed since the last call.
    pub(crate) fn take_text(&mut self) -> Option<String> {
        std::mem::take(&mut self.changed).then(|| format(&self.local))
    }
}

static RUN: Mutex<Option<Run>> = Mutex::new(None);

fn with_run<T>(f: impl FnOnce(&mut Run) -> T) -> Option<T> {
    if !on() {
        return None;
    }
    let dir = super::library::folder()?;
    let mut run = RUN.lock().unwrap_or_else(|e| e.into_inner());
    if run.is_none() {
        let local = parse(&std::fs::read_to_string(dir.join(FILE)).unwrap_or_default());
        tracing::info!(local = local.len(), settings = format!("{:04x}", current()), "pipeline tags noted (LEONIDA_PIPELINE_TAGS=1)");
        *run = Some(Run::new(local, current()));
    }
    let run = run.as_mut()?;
    let out = f(run);
    if run.changed {
        // Written with the next save of the early list.
        super::library::lists_changed();
    }
    Some(out)
}

/// A draw asked for `key` for the first time in this run.
pub(crate) fn note_drawn(key: &str) {
    with_run(|r| r.drawn(key));
}

/// `key` was made from `began` until now.
pub(crate) fn note_compiled(key: &str, began: Instant, in_game: bool) {
    let ended = Instant::now();
    if ended.saturating_duration_since(began).as_millis() as u64 >= COMPILE_MS {
        with_run(|r| r.compiled(key, began, ended, in_game));
    }
}

/// A frame was presented at `now`, the one before at `before` (the host's frame times).
pub(crate) fn note_presented(before: Instant, now: Instant) {
    if on() && RUN.lock().is_ok_and(|r| r.is_some()) {
        with_run(|r| r.presented(before, now));
    }
}

/// What to write in [`FILE`] if it changed.
pub(crate) fn take_text() -> Option<String> {
    if !on() {
        return None;
    }
    RUN.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(Run::take_text)
}

/// The shippable list from the data folders `dirs` (each a `cache-2/pipelines`): their [`FILE`]s merged, with the
/// times of their `slow-pipelines.txt` for the keys those hold. Reads nothing else: no book, no shader, no blob.
pub fn export_text(dirs: &[&Path]) -> String {
    let mut all: HashMap<String, Entry> = HashMap::new();
    for dir in dirs {
        let tags = parse(&std::fs::read_to_string(dir.join(FILE)).unwrap_or_default());
        let slow = slow_ms(&std::fs::read_to_string(dir.join("slow-pipelines.txt")).unwrap_or_default());
        for (key, mut e) in tags {
            if let Some(&ms) = slow.get(&key) {
                e.ms = e.ms.max(ms);
            }
            all.entry(key).or_default().merge(&e);
        }
    }
    format(&all)
}

/// Writes [`export_text`] of `dirs` to `out`; the number of keys.
pub fn export(dirs: &[&Path], out: &Path) -> std::io::Result<usize> {
    let text = export_text(dirs);
    // Every line is checked again: a key and four numbers, nothing else.
    for line in text.lines().skip(1) {
        let words: Vec<&str> = line.split(' ').collect();
        let ok = words.len() == 5 && is_key(words[0]) && words[1..].iter().all(|w| w.bytes().all(|b| b.is_ascii_hexdigit()));
        if !ok {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "a line that is not a key with its numbers"));
        }
    }
    // Written beside, then renamed: a list cut short by a crash is never read.
    let part = out.with_extension("part");
    std::fs::write(&part, &text)?;
    std::fs::rename(&part, out)?;
    Ok(text.lines().count().saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> String {
        format!("{n:02x}").repeat(16)
    }

    const X: u16 = SERIES_X | RT_OFF | HDR_OFF | UPSCALE_DLSS | FG_OFF;

    #[test]
    fn written_tags_read_back() {
        let mut all = HashMap::new();
        all.insert(key(1), Entry { tags: X | SERIES_S, runs: 7, ms: 1500, flags: IN_GAME | STALLED });
        all.insert(key(2), Entry { tags: 0, runs: 0, ms: 0, flags: 0 });
        let text = format(&all);
        assert!(text.starts_with(HEADER));
        assert_eq!(parse(&text), all);
        // Sorted by key, whatever the map's order.
        let lines: Vec<&str> = text.lines().skip(1).collect();
        assert!(lines[0].starts_with(&key(1)) && lines[1].starts_with(&key(2)));
    }

    #[test]
    fn an_early_list_of_keys_alone_still_reads() {
        let text = format!("{}\n{}\n\n", key(3), key(4).to_uppercase());
        let all = parse(&text);
        assert_eq!(all.len(), 2);
        assert_eq!(all[&key(4)], Entry::default());
        // Untagged: wanted under any settings.
        assert!(matches(0, X));
    }

    #[test]
    fn later_fields_and_bad_lines_are_left() {
        let text = format!("# leonida pipeline tags v2\n{} 0001 2 3 1 future 9\nnot-a-key 1 2 3 4\n{} zz 1 1 1\n", key(5), key(6));
        let all = parse(&text);
        assert_eq!(all.len(), 1);
        assert_eq!(all[&key(5)], Entry { tags: 1, runs: 2, ms: 3, flags: 1 });
    }

    #[test]
    fn duplicates_merge() {
        let text = format!("{k} 0001 2 50 0\n{k} 0002 3 900 1\n", k = key(7));
        assert_eq!(parse(&text)[&key(7)], Entry { tags: 3, runs: 5, ms: 900, flags: 1 });
    }

    #[test]
    fn settings_filter() {
        let s = settings(Some(true), false, false, Upscaler::Dlss, FrameGen::Off);
        let x = settings(Some(false), false, false, Upscaler::Dlss, FrameGen::Off);
        assert!(matches(SERIES_X | SERIES_S, s));
        assert!(!matches(SERIES_X, s));
        assert!(matches(SERIES_X, x));
        // One dimension tagged, the others any.
        assert!(matches(RT_ON, settings(Some(false), true, true, Upscaler::Fsr, FrameGen::Fsr)));
        assert!(!matches(RT_ON, x));
        assert!(!matches(X, settings(Some(false), false, true, Upscaler::Dlss, FrameGen::Off)));
        // A preset not known (`leonida warm` without a console): a Series S key is not put last.
        let unknown = settings(None, false, false, Upscaler::Dlss, FrameGen::Off);
        assert!(matches(SERIES_S | RT_OFF, unknown));
        assert!(!matches(SERIES_S | RT_ON, unknown));
    }

    #[test]
    fn variables_give_the_upscaler_and_frame_gen() {
        assert_eq!(from_variables(None, None, None, None), (Upscaler::Game, FrameGen::Off));
        assert_eq!(from_variables(Some("dlss"), None, Some("3"), None), (Upscaler::Dlss, FrameGen::Dlss));
        assert_eq!(from_variables(Some("stretch"), None, Some("1"), Some("auto")), (Upscaler::Stretch, FrameGen::Fsr));
        assert_eq!(from_variables(None, Some("1"), None, Some("0")), (Upscaler::Fsr, FrameGen::Off));
    }

    #[test]
    fn arrange_puts_slow_then_frequent_then_the_rest() {
        let keys: Vec<String> = (1..=7).map(key).collect();
        let mut list = HashMap::new();
        list.insert(key(2), Entry { tags: X, runs: 1, ms: 0, flags: 0 });
        list.insert(key(3), Entry { tags: X, runs: 9, ms: 0, flags: 0 });
        list.insert(key(4), Entry { tags: X, runs: 1, ms: 2000, flags: IN_GAME });
        list.insert(key(5), Entry { tags: X, runs: 1, ms: 300, flags: IN_GAME | STALLED });
        list.insert(key(6), Entry { tags: SERIES_S, runs: 50, ms: 5000, flags: STALLED });
        let mut slow = HashMap::new();
        slow.insert(key(7), 4000);
        let ranker = Ranker::new(list, slow, X);
        // As the warm-up had them: 7 before 1 (the early list's first, say).
        let mut picked = vec![6, 0, 1, 2, 3, 4, 5];
        let last = ranker.arrange(&keys, &mut picked);
        let names: Vec<usize> = picked.iter().map(|&n| n + 1).collect();
        // The stutter first, then the slow ones (7 known only to slow-pipelines.txt), then by runs, then the rest
        // of the book in the order it had, then another preset's key: still made, last.
        assert_eq!(names, [5, 7, 4, 3, 2, 1, 6]);
        assert_eq!(last, 1);
        assert_eq!(ranker.class(&key(6)), Class::Elsewhere);
        // Under its own settings it goes first, and the keys tagged for X come last, none removed.
        let s = Ranker::new(ranker.list.clone(), HashMap::new(), SERIES_S | RT_OFF | HDR_OFF | UPSCALE_DLSS | FG_OFF);
        let mut picked: Vec<usize> = (0..7).collect();
        assert_eq!(s.arrange(&keys, &mut picked), 4);
        assert_eq!(picked, [5, 0, 6, 1, 2, 3, 4]);
    }

    #[test]
    fn a_list_of_other_settings_removes_nothing() {
        // A list made from runs without RT, a player who turns RT on: every listed key is of other settings, and
        // the keys both modes share must still be made before the game starts.
        let keys: Vec<String> = (1..=4).map(key).collect();
        let mut list = HashMap::new();
        for n in 1..=3 {
            list.insert(key(n), Entry { tags: RT_OFF, runs: 5, ms: 2000, flags: STALLED });
        }
        let rt_on = settings(Some(false), true, false, Upscaler::Dlss, FrameGen::Off);
        let ranker = Ranker::new(list, HashMap::new(), rt_on);
        let mut picked = vec![0, 1, 2, 3];
        assert_eq!(ranker.arrange(&keys, &mut picked), 3);
        assert_eq!(picked, [3, 0, 1, 2]);
    }

    #[test]
    fn slow_pipelines_file_makes_a_listed_key_hot() {
        let keys = vec![key(1), key(2)];
        let mut list = HashMap::new();
        list.insert(key(1), Entry { tags: X, runs: 9, ms: 0, flags: 0 });
        list.insert(key(2), Entry { tags: 0, runs: 1, ms: 0, flags: 0 });
        let slow = slow_ms(&format!("{} 500
{} 1200
{} 900
", key(2), key(2), key(1)));
        assert_eq!(slow[&key(2)], 1200);
        let mut picked = vec![0, 1];
        assert_eq!(Ranker::new(list, slow, X).arrange(&keys, &mut picked), 0);
        assert_eq!(picked, [1, 0]);
    }

    #[test]
    fn without_a_list_nothing_changes() {
        let keys: Vec<String> = (1..=3).map(key).collect();
        let ranker = Ranker::new(HashMap::new(), HashMap::new(), X);
        let mut picked = vec![2, 0, 1];
        assert_eq!(ranker.arrange(&keys, &mut picked), 0);
        assert_eq!(picked, [2, 0, 1]);
        // An old early list read as the shipped one: untagged keys, wanted under any settings, first.
        let ranker = Ranker::new(parse(&format!("{}
", key(3))), HashMap::new(), X);
        let mut picked = vec![0, 1, 2];
        assert_eq!(ranker.arrange(&keys, &mut picked), 0);
        assert_eq!(picked, [2, 0, 1]);
    }

    #[test]
    fn a_run_counts_once_and_marks_stutters() {
        let mut run = Run::new(HashMap::new(), X);
        run.drawn(&key(1));
        run.drawn(&key(1));
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        // A compile in the game over a long frame (presented after it ended).
        run.compiled(&key(2), ms(0), ms(150), true);
        run.presented(ms(10), ms(200));
        // A long frame first, then a compile that ends after it.
        run.presented(ms(200), ms(400));
        run.compiled(&key(3), ms(300), ms(500), true);
        // In the game, short frames only.
        run.compiled(&key(4), ms(600), ms(650), true);
        run.presented(ms(640), ms(660));
        // A precompilation's compile: not in the game, too short to be slow.
        run.compiled(&key(5), ms(700), ms(900), false);
        // A cache load: not a compile.
        run.compiled(&key(6), ms(700), ms(701), true);
        let all = parse(&run.take_text().unwrap());
        assert_eq!(all[&key(1)], Entry { tags: X, runs: 1, ms: 0, flags: 0 });
        assert_eq!(all[&key(2)].flags, IN_GAME | STALLED);
        assert_eq!(all[&key(3)].flags, IN_GAME | STALLED);
        assert_eq!(all[&key(4)], Entry { tags: X, runs: 0, ms: 50, flags: IN_GAME });
        assert!(!all.contains_key(&key(5)) && !all.contains_key(&key(6)));
        assert!(run.take_text().is_none(), "nothing changed since");
        let ranker = Ranker::new(all, HashMap::new(), X);
        assert_eq!(ranker.class(&key(2)), Class::Hot);
        assert_eq!(ranker.class(&key(4)), Class::Listed);
    }

    #[test]
    fn the_export_holds_keys_and_numbers_only() {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        // Records that are not keys beside them, as a data folder has: never read.
        let secret = b"NOT-A-KEY shader bytes 0123456789abcdef0123456789abcdef";
        for d in &dirs {
            for f in ["known-pipelines.bin", "known-shaders.bin", "learned-pipelines.bin", "host-pipelines.bin"] {
                std::fs::write(d.path().join(f), secret).unwrap();
            }
        }
        std::fs::write(dirs[0].path().join(FILE), format!("{HEADER}\n{} 0005 2 30 1\n", key(1))).unwrap();
        std::fs::write(dirs[0].path().join("slow-pipelines.txt"), format!("{} 1800\n{} 9000\n", key(1), key(9))).unwrap();
        std::fs::write(dirs[1].path().join(FILE), format!("{} 0002 3 0 2\n{}\n", key(1), key(2))).unwrap();
        let out = dirs[0].path().join("out.txt");
        let n = export(&[dirs[0].path(), dirs[1].path()], &out).unwrap();
        assert_eq!(n, 2);
        let text = std::fs::read_to_string(&out).unwrap();
        assert_eq!(text, format!("{HEADER}\n{} 0007 5 1800 3\n{} 0000 0 0 0\n", key(1), key(2)));
        assert!(!text.contains("shader"));
        for line in text.lines().skip(1) {
            let words: Vec<&str> = line.split(' ').collect();
            assert_eq!(words.len(), 5);
            assert!(is_key(words[0]));
        }
        // A key of the slow list alone has no tags: not shipped.
        assert!(!text.contains(&key(9)));
    }
}
