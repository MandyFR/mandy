//! The game's log as a bug report carries it (`report.rs`): the last run alone, its beginning (the settings, the card,
//! the memory) and its end, without the middle when it is long; what is said over and over is said once, and counted.
//!
//! A card that is lost has the game write hundreds of lines about it: they pushed all the rest out of the report.

use std::{
    collections::{HashMap, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, BufRead},
};

use crate::process::{Kind, RUNS};

/// What is kept of the beginning, in UTF-16 units: a game has said its settings after 10,000, its card after 15,000 and
/// starts to load the world at 45,000.
const HEAD: usize = 50_000;
/// Of a run of lines that differ by their numbers alone, the first ones and the last ones are kept.
const FIRST: usize = 4;
const LAST: usize = 8;

/// The last run of a kind.
#[derive(Default)]
pub struct Run {
    head: Lines,
    /// The lines between the two that were not kept.
    left_out: usize,
    end: Lines,
}

impl Run {
    /// The lines of the last run of `kind` in the launcher's log, up to where another run starts; all the lines before
    /// that when it has no start there. About `most` units of its end are kept, twice what is needed: what the player's
    /// names and folders are replaced by is shorter.
    pub fn last(log: impl BufRead, kind: Kind, most: usize) -> io::Result<Self> {
        let starts = |line: &str, kind: Kind| {
            line.strip_prefix("[launcher] ").and_then(|line| line.strip_prefix(kind.label())).is_some_and(|line| line.starts_with(" • "))
        };
        let (mut run, mut on, mut log) = (Self::default(), true, log);
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            if log.read_until(b'\n', &mut bytes)? == 0 {
                return Ok(run);
            }
            let line = String::from_utf8_lossy(&bytes);
            let line = line.trim_end_matches(['\n', '\r']);
            if starts(line, kind) {
                (run, on) = (Self::default(), true);
            } else if RUNS.iter().any(|&other| starts(line, other)) {
                on = false;
            }
            if on {
                run.push(line, most);
            }
        }
    }

    fn push(&mut self, line: &str, most: usize) {
        if self.end.items.is_empty() && self.head.units < 2 * HEAD {
            return self.head.push(line);
        }
        self.end.push(line);
        while self.end.units > 2 * most {
            self.left_out += self.end.drop_first();
        }
    }

    /// The run in `most` units, and in `room` once written as JSON, each line changed by `clean` first: a name that the
    /// cut goes through would no longer be known.
    pub fn text(&self, clean: impl Fn(&str) -> String, most: usize, room: usize) -> String {
        let (head, end) = (clean(&self.head.text()), clean(&self.end.text()));
        let gap = if self.left_out > 0 { left_out(self.left_out) } else { String::new() };
        let whole = format!("{head}{gap}{end}");
        let whole = whole.trim_end();
        if fits(whole, most, room) {
            return whole.to_owned();
        }
        let first = start(whole, HEAD.min(most / 3), room / 3);
        let rest = &whole[first.len()..];
        // (Room for the line between the two, whatever its number.)
        let used = first.encode_utf16().count() + 40;
        let written: usize = first.chars().map(escaped_char).sum::<usize>() + 40;
        let last = tail(rest, most.saturating_sub(used), room.saturating_sub(written));
        let middle = &rest[..rest.len() - last.len()];
        let mut lines = middle.lines().count();
        if !gap.is_empty() && middle.contains(&gap) {
            lines += self.left_out - 1;
        }
        format!("{first}{}{last}", left_out(lines))
    }
}

fn left_out(lines: usize) -> String {
    format!("[{lines} lines left out]\n")
}

/// Lines in their order, the repeated ones counted.
#[derive(Default)]
struct Lines {
    items: VecDeque<Item>,
    /// What the kept lines take, their counts aside.
    units: usize,
    /// The lines with a time, by what they say: the number of the one that said it first.
    said: HashMap<u64, u64>,
    next: u64,
    /// The run of like lines the last one is in, and how many of it are kept.
    like: Option<u64>,
    run: usize,
}

struct Item {
    number: u64,
    text: String,
    /// How many times more it was said, and when last.
    again: usize,
    until: String,
    /// It stands for that many lines, taken out of the middle of a run; 0 for a line that is there itself.
    stands_for: usize,
}

impl Item {
    fn lines(&self) -> usize {
        self.stands_for.max(1) + self.again
    }
}

impl Lines {
    fn push(&mut self, line: &str) {
        let (time, said) = told(line);
        if !time.is_empty() {
            let known = self.said.get(&hash(said)).copied();
            if let Some(first) = known.and_then(|number| self.items.binary_search_by_key(&number, |item| item.number).ok()) {
                let first = &mut self.items[first];
                first.again += 1;
                first.until = time.to_owned();
                return;
            }
            self.said.insert(hash(said), self.next);
        }
        let like = shape(said).map(|shape| hash(&shape));
        self.run = if like.is_some() && like == self.like { self.run + 1 } else { 1 };
        self.like = like;
        self.units += line.encode_utf16().count() + 1;
        self.items.push_back(Item { number: self.next, text: line.to_owned(), again: 0, until: String::new(), stands_for: 0 });
        self.next += 1;
        if self.run > FIRST + LAST {
            self.shorten();
        }
    }

    /// Takes the line before the last [`LAST`] ones out. The first taken out of a run stays as the one that stands for
    /// those that follow, just before them.
    fn shorten(&mut self) {
        let Some(at) = self.items.len().checked_sub(1 + LAST) else { return };
        let taken = &mut self.items[at];
        self.units -= taken.text.encode_utf16().count();
        (taken.text, taken.stands_for) = (String::new(), 1);
        let taken = taken.again + 1;
        if at > 0 && self.items[at - 1].stands_for > 0 {
            self.items[at - 1].stands_for += taken;
            self.items.remove(at);
            self.units -= 1;
        }
    }

    /// Lets the first line go; how many lines it was.
    fn drop_first(&mut self) -> usize {
        self.items.pop_front().map_or(0, |item| {
            self.units -= item.text.encode_utf16().count() + 1;
            item.lines()
        })
    }

    fn text(&self) -> String {
        let mut text = String::new();
        for item in &self.items {
            if item.stands_for > 0 {
                text.push_str(&format!("[{} more like these]\n", item.lines()));
                continue;
            }
            text.push_str(&item.text);
            if item.again > 0 {
                text.push_str(&format!(" [{} times, until {}]", item.lines(), item.until));
            }
            text.push('\n');
        }
        text
    }
}

fn hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// `[stderr] 2026-12-25T05:56:01.816558Z  WARN leonida_gpu::host: no buffer`: its time (`05:56:01`) and what it says; no
/// time for a line without one.
fn told(line: &str) -> (&str, &str) {
    let said = line.strip_prefix('[').and_then(|line| line.split_once("] ")).map_or(line, |(_, said)| said);
    let time = |said: &str| {
        let (date, rest) = said.split_once('T')?;
        let (time, _) = rest.split_once("Z ")?;
        let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'-' | b':' | b'.'));
        (date.len() == 10 && time.len() >= 8 && digits(date) && digits(time)).then_some(time.len())
    };
    match time(said) {
        Some(length) => (&said[11..19], &said[11 + length + 1..]),
        None => ("", said),
    }
}

/// What is the same in lines that differ by their numbers: the words without a digit, up to a list or a quotation. `None`
/// for the frames of a crash, which are all wanted.
fn shape(said: &str) -> Option<String> {
    let said = said.trim_start();
    if said.is_empty() || said.starts_with('#') {
        return None;
    }
    let said = &said[..said.find(['{', '[', '"']).unwrap_or(said.len())];
    let words = said.split_inclusive(|c: char| !c.is_alphanumeric());
    Some(words.map(|word| if word.bytes().any(|b| b.is_ascii_digit()) { "#" } else { word }).collect())
}

fn fits(text: &str, most: usize, room: usize) -> bool {
    text.encode_utf16().count() <= most && text.chars().map(escaped_char).sum::<usize>() <= room
}

/// The beginning of `text`, up to the end of a line: `most` UTF-16 units at most, and `room` once written as JSON.
fn start(text: &str, most: usize, room: usize) -> &str {
    let (mut units, mut written) = (0, 0);
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        written += escaped_char(c);
        if units > most || written > room {
            return text[..at].rfind('\n').map_or("", |end| &text[..=end]);
        }
    }
    text
}

/// The end of `text`, from the start of a line, within the same two.
fn tail(text: &str, most: usize, room: usize) -> &str {
    let (mut units, mut written) = (0, 0);
    for (at, c) in text.char_indices().rev() {
        units += c.len_utf16();
        written += escaped_char(c);
        if units > most || written > room {
            let kept = &text[at + c.len_utf8()..];
            return kept.split_once('\n').map_or(kept, |(_, whole)| whole);
        }
    }
    text
}

/// The UTF-16 units `c` takes in JSON.
pub fn escaped_char(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        c if c < ' ' => 6,
        c => c.len_utf16(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOST: usize = 150_000;

    fn run(log: &str, kind: Kind) -> String {
        Run::last(log.as_bytes(), kind, MOST).unwrap().text(str::to_owned, MOST, usize::MAX)
    }

    const LOG: &str = "[launcher] Play • C:\\a.exe\n[stdout] first\n[launcher] Play • C:\\a.exe\n[stdout] second\n\
        [launcher] Play finished\n[launcher] Prepare Shaders • C:\\a.exe\n[stdout] third\n";

    #[test]
    fn the_log_is_that_of_the_last_run_of_its_kind() {
        assert_eq!(run(LOG, Kind::Play), "[launcher] Play • C:\\a.exe\n[stdout] second\n[launcher] Play finished");
        assert_eq!(run(LOG, Kind::Shaders), "[launcher] Prepare Shaders • C:\\a.exe\n[stdout] third");
        // Without a start, up to where another run starts.
        assert_eq!(run("[stdout] x\n", Kind::Play), "[stdout] x");
        assert_eq!(run("[stdout] x\n[launcher] Prepare Shaders • a\n", Kind::Play), "[stdout] x");
        assert_eq!(run("", Kind::Play), "");
    }

    fn at(second: usize, said: &str) -> String {
        format!("[stderr] 2026-12-25T05:{:02}:{:02}.123456Z {said}\n", second / 60 % 60, second % 60)
    }

    /// A game of an hour, and the card lost at its end: as a player's report should have been.
    #[test]
    fn a_lost_card_leaves_the_settings_and_what_came_before_it() {
        let mut log = "[launcher] Play • C:\\a.exe\n[stdout] memory         32509 MB of RAM\n[stdout] settings       11 of 114 options set\n".to_owned();
        for second in 0..3600 {
            for what in ["frames", "copies", "memory", "stalls"] {
                log.push_str(&at(second, &format!(" INFO leonida_gpu::{what}: over the last second, {second}.5 of them {}", "and more ".repeat(12))));
            }
        }
        log.push_str(&at(3600, "ERROR leonida_gpu::host: landing at the removal"));
        for list in 0..300 {
            let how = match list { 0..200 => "finished by the card", 200 => "BEGUN AND NOT FINISHED", _ => "not begun" };
            log.push_str(&at(3600, &format!("ERROR leonida_gpu::host: submission 7, list {list}: {how}, pipelines {{\"[compute {list}]\"}}{}", " x".repeat(200))));
        }
        for thread in 0..71 {
            log.push_str(&at(3600 + thread % 3, " WARN leonida_gpu::host: no upload buffer size=262144"));
            log.push_str(&at(3600, &format!(" INFO leonida_gpu::other: thing {}", "abcdefghij".chars().nth(thread % 10).unwrap())));
        }
        log.push_str("[stderr]   #0  game+0x1\n[stderr]   #1  game+0x2\n[launcher] Play crashed\n");
        assert!(log.len() > 10 * MOST);
        let text = run(&log, Kind::Play);
        assert!(text.encode_utf16().count() <= MOST);
        for kept in [
            "32509 MB of RAM\n", "11 of 114 options set\n", " 0.5 of them", " 3599.5 of them", "BEGUN AND NOT FINISHED",
            "list 0: finished", "list 199: finished", "list 201: not begun", "list 299: not begun", "#0  game+0x1\n", "Play crashed",
        ] {
            assert!(text.contains(kept), "{kept}");
        }
        assert!(text.contains("\n[188 more like these]\n") && text.contains("\n[87 more like these]\n"), "of the lists");
        assert_eq!(text.matches("no upload buffer").count(), 1);
        assert!(text.contains("no upload buffer size=262144 [71 times, until 05:00:01]\n"));
        assert_eq!(text.matches(" lines left out]\n").count(), 1);
        // Nothing is lost without being said: the lines there are, and those that are counted.
        let number = |line: &str, before: &str, after: &str| line.split_once(before)?.1.split_once(after)?.0.parse::<usize>().ok();
        let lines: usize = text
            .lines()
            .map(|line| match line.strip_prefix('[').and_then(|line| line.split_once(' ')) {
                Some((n, "lines left out]" | "more like these]")) => n.parse().unwrap(),
                _ => number(line, " [", " times, until ").unwrap_or(1),
            })
            .sum();
        assert_eq!(lines, log.lines().count());
    }

    #[test]
    fn lines_that_say_different_things_are_all_kept() {
        let mut log = String::new();
        // Periodic lines come back with others between them, the frames of a crash are alike and all wanted, and what the
        // game prints without a time is as it was.
        for n in 0..30 {
            log.push_str(&at(n, &format!(" INFO a: {n} frames")));
            log.push_str(&at(n, &format!(" INFO b: {n} copies")));
        }
        for n in 0..30 {
            log.push_str(&format!("[stderr]   #{n}  game+0x{n}\n"));
        }
        log.push_str("[stdout] same\n[stdout] same\n[launcher] Play finished\n");
        assert_eq!(run(&log, Kind::Play), log.trim_end());
        assert_eq!(told("[stderr] 2026-12-25T05:56:01.8Z  WARN x"), ("05:56:01", "  WARN x"));
        for plain in ["[stdout] Time to go: 12Z x", "[launcher] Play finished", "", "[", "[stdout] ", "2026-12-25T05:56"] {
            assert_eq!(told(plain).0, "", "{plain}");
        }
    }

    /// A run of like lines longer than what is kept of the end: nothing is before the lines taken out.
    #[test]
    fn a_run_of_long_lines_fits_a_small_end() {
        let first: String = (0..HEAD / 10).map(|n| format!("{n} words of the head {}\n", ["a", "b", "c"][n % 3])).collect();
        let log: String = (0..500).map(|n| format!("line {n} {}\n", "x".repeat(400))).collect();
        let text = Run::last(format!("{first}{log}").as_bytes(), Kind::Play, 1_500).unwrap().text(str::to_owned, 1_500, usize::MAX);
        assert!(text.starts_with("0 words") && text.contains("line 499 ") && fits(&text, 1_500, usize::MAX), "{text}");
    }

    #[test]
    fn the_limits_hold_for_every_kind_of_character() {
        for (most, room) in [(1_000, usize::MAX), (3_000, 2_000), (100, 100)] {
            for line in ["plain line 1\n", "\"\\\"\\\"\\ \\\"\n", "é😀 ю\n"] {
                let log: String = (0..2_000).map(|n| format!("{n} {line}")).collect();
                let text = Run::last(log.as_bytes(), Kind::Play, most).unwrap().text(str::to_owned, most, room);
                assert!(fits(&text, most, room), "{most} {room}: {}", text.len());
                assert!(text.starts_with("0 ") || most.min(room) == 100, "{text}");
                assert!(text.ends_with(&format!("1999 {}", line.trim_end())), "{text}");
            }
        }
    }
}
