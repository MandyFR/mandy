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

use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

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
                self.known = Some(known);
                self.made_before = Some(made_before);
                self.bad = Some(bad);
                self.ready = Some(made_before.min(known));
            }
            Event::Made { made, secs } => {
                let known = run.known.or(self.known);
                let ready = run.made_before.unwrap_or(0) + made;
                self.ready = Some(known.map_or(ready, |k| ready.min(k)));
                if run.full || known.is_some_and(|k| k > 0 && made >= k) {
                    self.last_full_precompile_secs = Some(secs);
                    self.last_full_precompile_at = Some(now);
                    self.last_full_precompile_made = Some(made);
                }
            }
            Event::Kept { kept, total, secs } => {
                self.ready = Some(kept);
                self.known = Some(total.max(kept));
                self.last_check_secs = Some(secs);
            }
            Event::Checked { secs } => {
                self.last_check_secs = Some(secs);
            }
            Event::Summary { count, secs } => {
                self.ready = Some(count);
                if let Some(secs) = secs {
                    self.last_check_secs = Some(secs);
                }
            }
        }
        *self != before
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn path(base: &Path) -> PathBuf {
    base.join(FILE)
}

/// The record, or an empty one when there is none yet (or it cannot be read).
pub fn load(base: &Path) -> Stats {
    fs::read(path(base)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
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
}
