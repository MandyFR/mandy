//! The game's log as a bug report carries it (`report.rs`): the last run alone, its beginning (the settings, the card,
//! the memory) and its end, without the middle when it is long; what is said over and over is said once, and counted.
//!
//! A card that is lost has the game write hundreds of lines about it: they pushed all the rest out of the report. And a
//! long game's stalls are in its middle: of what is left out, the last stalls and errors are kept where they were, and
//! both lines on the draw some cards were lost at ([`Telling`]).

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

/// Of the stalls and of the errors that are left out, the most lines that are kept all the same, and the most they take
/// written as JSON (so no more in UTF-16 units either): 60 lines and 12,000 in all. Each has its own share, for the errors
/// of a lost card would leave none of the stalls. The last ones, not the worst: those are the loading of the world.
const STALLS: (usize, usize) = (45, 9_000);
const ERRORS: (usize, usize) = (15, 3_000);
/// The two lines on the first draw of one pair of programs, and that the game went on after it (`leonida-gpu`, `pairdrawn.rs`),
/// each said once a run. A report without the second reads as a card that was lost at that draw: so neither may be missing
/// only because the middle is. They come out of what both of the above may take together.
const PAIR: (usize, usize) = (2, 700);

/// The longest a line may be, in UTF-16 units: the one of a lost card with `LEONIDA_D3D12_DRED=1` has every command of every
/// list, and what follows it alone was in the report, with nothing of what that run was made for. Its beginning says what
/// happened and its end what the card was at, so the middle goes.
const LONGEST: usize = 24_000;
/// As it is read, before the names and folders are replaced: only there to be bounded.
const LONGEST_READ: usize = 120_000;

/// The last run of a kind.
#[derive(Default)]
pub struct Run {
    head: Lines,
    /// The lines between the two that were not kept, and those of them that are kept after all.
    left_out: usize,
    telling: Telling,
    end: Lines,
    /// The native engine plays, and nothing of its own log is here: that comes when its game has ended.
    unheard: bool,
    /// The first time any line has, and the last.
    began: String,
    until: String,
}

/// What leonida.exe says of the native engine, at the start of a game.
const ASKED: &str = "[stdout] native engine  asked for";
const NOT_USED: &str = "[stdout] native engine  not used";
/// The lines of its own log ([`crate::native_engine::log_ends`]).
const NATIVE: &str = "[native] ";

impl Run {
    /// Has `log` say what the native engine's own log ends with, where the launcher did not live to read it, for the PC had
    /// to be restarted. `log` gets the time from which on that counts, for the file may be an older game's: this run began
    /// then, or it was over then and nothing is left of the one after it (Windows had not written it down yet).
    pub fn hears(&mut self, most: usize, log: impl FnOnce(&str) -> Vec<String>) {
        let since = if self.unheard { &self.began } else { &self.until };
        if since.is_empty() && !self.unheard {
            return;
        }
        for line in log(since) {
            self.push(&shortened(&format!("{NATIVE}{line}"), LONGEST_READ, true), most);
        }
    }

    /// Has the mods' own logs say at its end what was slow in it (`slow_mods.rs`). `log` gets the time this run began, or nothing
    /// where no line has one: then nobody knows whether they are of it.
    pub fn hears_of_mods(&mut self, most: usize, log: impl FnOnce(&str) -> Vec<String>) {
        log(&self.began).iter().for_each(|line| self.push(line, most));
    }

    /// The lines of the last run of one of `kinds` in the launcher's log, up to where one of another kind starts; all the lines
    /// before that when it has no start there. About `most` units of its end are kept, twice what is needed: what the player's
    /// names and folders are replaced by is shorter.
    pub fn last(log: impl BufRead, kinds: &[Kind], most: usize) -> io::Result<Self> {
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
            if kinds.iter().any(|&kind| starts(line, kind)) {
                (run, on) = (Self::default(), true);
            } else if RUNS.iter().any(|&other| starts(line, other)) {
                on = false;
            }
            if on {
                if line.starts_with(ASKED) {
                    run.unheard = true;
                } else if line.starts_with(NOT_USED) || line.starts_with(NATIVE) {
                    run.unheard = false;
                }
                let time = time_of(line);
                if !time.is_empty() {
                    if run.began.is_empty() {
                        run.began = time.to_owned();
                    }
                    time.clone_into(&mut run.until);
                }
                run.push(&shortened(line, LONGEST_READ, true), most);
            }
        }
    }

    fn push(&mut self, line: &str, most: usize) {
        if self.end.items.is_empty() && self.head.units < 2 * HEAD {
            return self.head.push(line);
        }
        self.end.push(line);
        while self.end.units > 2 * most {
            let Some(item) = self.end.drop_first() else { return };
            self.left_out += item.lines();
            self.telling.keep(self.left_out, &item.text(), usize::MAX);
        }
    }

    /// The run in `most` units, and in `room` once written as JSON, each line changed by `clean` first: a name that the
    /// cut goes through would no longer be known.
    pub fn text(&self, clean: impl Fn(&str) -> String, most: usize, room: usize) -> String {
        let (head, telling, end) = (clean(&self.head.text()), clean(&self.telling.text()), clean(&self.end.text()));
        let whole = format!("{head}{}{telling}{end}", left_out(self.left_out.saturating_sub(self.telling.lines())));
        let whole: String = whole.trim_end().split_inclusive('\n').map(|line| shortened(line, LONGEST, false)).collect();
        let whole = whole.as_str();
        if fits(whole, most, room) {
            return whole.to_owned();
        }
        let first = start(whole, HEAD.min(most / 3), room / 3);
        let rest = &whole[first.len()..];
        // (Room for the line between the two, whatever its number.)
        let used = first.encode_utf16().count() + 40;
        let most = most.saturating_sub(used);
        let room = room.saturating_sub(written(first) + 40);
        // As if the telling lines took all they may; what they leave is the end's, and those that are in it then are not
        // said twice.
        let share = (STALLS.1 + ERRORS.1 + PAIR.1).min(most / 8).min(room / 8);
        let last = tail(rest, most - share, room - share);
        let mut telling = Telling::default();
        let mut at = 0;
        for line in rest[..rest.len() - last.len()].split_inclusive('\n') {
            at += line.len();
            telling.keep(at, line, share);
        }
        let left = share - telling.written();
        let last = tail(rest, most - share + left, room - share + left);
        let middle = &rest[..rest.len() - last.len()];
        telling.lines.retain(|line| line.at <= middle.len());
        let lines: usize = middle.lines().map(stands_for).sum();
        format!("{first}{}{}{last}", left_out(lines.saturating_sub(telling.lines())), telling.text())
    }
}

/// The time a line of a log says, `2026-12-28T17:35:47.850154Z`, or nothing. (Two of them compare as their texts do.)
pub fn time_of(line: &str) -> &str {
    let is = |word: &&str| word.len() >= 20 && word.ends_with('Z') && word.as_bytes()[10] == b'T' && word.starts_with("20");
    line.split_whitespace().take(3).find(is).unwrap_or_default()
}

/// `line` without its middle where it is longer than `most`: the first two thirds of that and the last one stay. `in_list`:
/// cut between two entries of a list alone, for half a name would not be known for one; a line without such places stays.
fn shortened(line: &str, most: usize, in_list: bool) -> std::borrow::Cow<'_, str> {
    let units = line.encode_utf16().count();
    if units <= most {
        return line.into();
    }
    let at = |units: usize| {
        let mut left = units;
        line.char_indices().find(|(_, c)| { let over = left < c.len_utf16(); left = left.saturating_sub(c.len_utf16()); over }).map_or(line.len(), |(at, _)| at)
    };
    let (mut first, mut last) = (at(most / 3 * 2), at(units - most / 3));
    if in_list {
        const BETWEEN: &str = "\", \"";
        let (Some(before), Some(after)) = (line[..first].rfind(BETWEEN), line[last..].find(BETWEEN)) else { return line.into() };
        (first, last) = (before + 1, last + after + 3);
    }
    format!("{} [{} characters left out] {}", &line[..first], line[first..last].chars().count(), &line[last..]).into()
}

/// The line that says so; nothing for none.
fn left_out(lines: usize) -> String {
    if lines == 0 { String::new() } else { format!("[{lines} lines left out]\n") }
}

/// How many lines of the log a line of the report stands for: one, or as many as [`left_out`] or [`Item::text`] says.
fn stands_for(line: &str) -> usize {
    let number = |text: &str| text.parse().ok();
    let whole = line.strip_prefix('[').and_then(|line| {
        line.strip_suffix(" lines left out]").or_else(|| line.strip_suffix(" more like these]")).and_then(number)
    });
    let again = || line.strip_suffix(']')?.rsplit_once(" times, until ")?.0.rsplit_once(" [").and_then(|(_, n)| number(n));
    whole.or_else(again).unwrap_or(1)
}

/// What a line that is left out would have told.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tells {
    /// Frames of more than 100 ms (those over a second are among them): the game's line of frame times, every five
    /// seconds (`leonida-gpu`, `overlay/frametime.rs`).
    Stalls,
    Error,
    /// The first draw of that pair of programs, or that the game went on ([`PAIR`]).
    Pair,
}

impl Tells {
    fn of(line: &str) -> Option<Self> {
        let (time, said) = told(line);
        if time.is_empty() {
            return None;
        }
        if said.trim_start().starts_with("ERROR ") {
            return Some(Self::Error);
        }
        if said.contains(" leonida_gpu::pairdrawn: programs ") {
            return Some(Self::Pair);
        }
        let (_, times) = said.split_once("leonida_gpu::overlay::frametime: frame times over ")?;
        let (before, _) = times.split_once(" over 100 ms")?;
        let frames = before.rsplit(' ').next()?;
        frames.parse().is_ok_and(|frames: u32| frames > 0).then_some(Self::Stalls)
    }
}

/// The last telling lines of those left out ([`STALLS`], [`ERRORS`], [`PAIR`]), in their order.
#[derive(Default)]
struct Telling {
    lines: VecDeque<Told>,
}

struct Told {
    /// Where the line ended in what is left out.
    at: usize,
    tells: Tells,
    text: String,
    written: usize,
}

impl Telling {
    /// Keeps `line` if it is one of them, in place of the first of its kind where there are too many; `share` is what
    /// all kinds may take together.
    fn keep(&mut self, at: usize, line: &str, share: usize) {
        let Some(tells) = Tells::of(line.trim_end()) else { return };
        // (The pair's first, for there are only two of them; in a small report they may take a third of it.)
        let pair = PAIR.1.min(share / 3);
        let others = share - pair;
        let (most, room) = match tells {
            Tells::Pair => (PAIR.0, pair),
            Tells::Stalls => (STALLS.0, STALLS.1.min(others / 4 * 3)),
            Tells::Error => (ERRORS.0, ERRORS.1.min(others / 4)),
        };
        let written = written(line);
        // (One too long for the share would push all the others out, and not be there itself.)
        if written > room {
            return;
        }
        self.lines.push_back(Told { at, tells, text: line.to_owned(), written });
        loop {
            let alike = || self.lines.iter().filter(|line| line.tells == tells);
            if alike().count() <= most && alike().map(|line| line.written).sum::<usize>() <= room {
                return;
            }
            let first = self.lines.iter().position(|line| line.tells == tells);
            first.and_then(|first| self.lines.remove(first));
        }
    }

    /// How many lines of the log they stand for.
    fn lines(&self) -> usize {
        self.lines.iter().map(|line| stands_for(line.text.trim_end())).sum()
    }

    fn written(&self) -> usize {
        self.lines.iter().map(|line| line.written).sum()
    }

    fn text(&self) -> String {
        self.lines.iter().map(|line| line.text.as_str()).collect()
    }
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

    /// As the report has it, with the end of its line.
    fn text(&self) -> String {
        if self.stands_for > 0 {
            format!("[{} more like these]\n", self.lines())
        } else if self.again > 0 {
            format!("{} [{} times, until {}]\n", self.text, self.lines(), self.until)
        } else {
            format!("{}\n", self.text)
        }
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

    /// Lets the first line go.
    fn drop_first(&mut self) -> Option<Item> {
        let item = self.items.pop_front()?;
        self.units -= item.text.encode_utf16().count() + 1;
        Some(item)
    }

    fn text(&self) -> String {
        self.items.iter().map(Item::text).collect()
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
    text.encode_utf16().count() <= most && written(text) <= room
}

/// The UTF-16 units `text` takes in JSON.
fn written(text: &str) -> usize {
    text.chars().map(escaped_char).sum()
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
        Run::last(log.as_bytes(), &[kind], MOST).unwrap().text(str::to_owned, MOST, usize::MAX)
    }

    const LOG: &str = "[launcher] Play • C:\\a.exe\n[stdout] first\n[launcher] Play • C:\\a.exe\n[stdout] second\n\
        [launcher] Play finished\n[launcher] Prepare Shaders • C:\\a.exe\n[stdout] third\n";

    #[test]
    fn a_report_by_hand_has_what_came_last_a_game_or_its_shaders() {
        let runs = |last: Kind| format!("[launcher] {} • a\nold\n[launcher] {} • b\nlate\n[launcher] {} • c\nneither\n", Kind::Play.label(), last.label(), Kind::Profile.label());
        for last in [Kind::Play, Kind::Shaders] {
            let text = Run::last(runs(last).as_bytes(), &[Kind::Play, Kind::Shaders], MOST).unwrap().text(str::to_owned, MOST, usize::MAX);
            assert_eq!(text, format!("[launcher] {} • b\nlate", last.label()));
        }
    }

    #[test]
    fn a_native_game_that_never_ended_has_its_own_log_read() {
        let begins = "[launcher] Play • leonida.exe\n[stdout] native engine  asked for (LEONIDA_NATIVE=1)\n";
        let text = |log: &str| {
            let mut run = Run::last(log.replace("Play", Kind::Play.label()).as_bytes(), &[Kind::Play], MOST).unwrap();
            run.hears(MOST, |began| vec![format!("its own, since {began}")]);
            run.text(str::to_owned, MOST, usize::MAX)
        };
        let at = "[stderr] 2026-12-28T17:35:47.850154Z  INFO a: b\n";
        assert!(text(&format!("{begins}{at}{at}")).ends_with("[native] its own, since 2026-12-28T17:35:47.850154Z"));
        assert!(text(begins).ends_with("[native] its own, since"));
        // Nothing is left of its game: what comes after the end of the one before is that.
        let later = at.replace("17:35", "17:59");
        for said in ["[stdout] native engine  not used: why\n", "[native] the end\n"] {
            assert!(text(&format!("{begins}{at}{said}{later}")).ends_with("since 2026-12-28T17:59:47.850154Z"));
        }
        assert!(!text("a line\n").contains("its own"), "nobody knows when that was");
    }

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

    /// As a player's report was: made for this very line, and without it.
    #[test]
    fn the_line_of_a_lost_card_with_all_its_commands_is_there_without_its_middle() {
        let commands: Vec<String> = (0..40_000).map(|n| format!("{n}/40000 DrawIndexed")).collect();
        let lost = format!("ERROR leonida_gpu::host: host GPU device removed; breadcrumbs (done/count, list) {commands:?}; device removed: hung");
        let mut log = "[launcher] Play • C:\\a.exe\n".to_owned();
        for second in 0..3600 {
            log.push_str(&at(second, &format!(" INFO leonida_gpu::frames: {} of them {}", ["one", "two", "three"][second % 3], "and more ".repeat(second % 40))));
        }
        log.push_str(&at(3600, &lost));
        for list in 0..264 {
            log.push_str(&at(3601, &format!("ERROR leonida_gpu::host: landing at the removal, list {list}: pipelines {{}}")));
        }
        let text = run(&log, Kind::Play);
        let line = text.lines().find(|line| line.contains("host GPU device removed")).expect("the line is there");
        assert!(line.contains("(done/count, list) [\"0/40000 DrawIndexed\"") && line.ends_with("39999/40000 DrawIndexed\"]; device removed: hung"));
        assert!(line.contains(" characters left out] ") && line.encode_utf16().count() < LONGEST + 60);
        assert!(text.contains("frames: ") && text.contains("landing at the removal, list 263"));
        assert!(text.encode_utf16().count() <= MOST);
        // Read, it is cut between two commands alone; a line that is no list is not cut there.
        let read = shortened(&lost, 1_000, true);
        assert!(read.contains("DrawIndexed\" [") && read.contains("left out] \"") && read.len() < 1_200, "{read}");
        let name = "x ".repeat(2_000);
        assert_eq!(shortened(&name, 1_000, true), name);
        assert_eq!(shortened("é😀é", 3, false), "é [1 characters left out] é");
        assert_eq!(shortened("short", 5, false), "short");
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
        assert_eq!(lines_in(&text), log.lines().count());
    }

    /// The lines of the log a report accounts for, those that are there and those that are counted.
    fn lines_in(text: &str) -> usize {
        let number = |line: &str, before: &str, after: &str| line.split_once(before)?.1.split_once(after)?.0.parse::<usize>().ok();
        text.lines()
            .map(|line| match line.strip_prefix('[').and_then(|line| line.split_once(' ')) {
                Some((n, "lines left out]" | "more like these]")) => n.parse().unwrap(),
                _ => number(line, " [", " times, until ").unwrap_or(1),
            })
            .sum()
    }

    /// The game's line of frame times, `slow` of them over 100 ms.
    fn frame_times(second: usize, slow: usize) -> String {
        let longest = if slow > 0 { 412.5 } else { 21.0 };
        at(second, &format!(
            " INFO leonida_gpu::overlay::frametime: frame times over 5.0 s, 300 frames: median 16.4 ms, 95th percentile 19.0, \
             99th 20.5, longest {longest:.1}; {slow} over 100 ms, 0 over 1 s; host pipelines 3 queued, 0.4 made a second; \
             commit left 21.3 GB"
        ))
    }

    /// Hours of play, with a stall now and then in the part that is left out.
    fn with_stalls(seconds: usize, stalls: impl Fn(usize) -> usize) -> String {
        let mut log = "[launcher] Play • C:\\a.exe\n".to_owned();
        for second in 0..seconds {
            for what in ["frames", "copies", "memory", "budget"] {
                log.push_str(&at(second, &format!(" INFO leonida_gpu::{what}: over the last second, {second}.5 of them {}", "and more ".repeat(12))));
            }
            log.push_str(&frame_times(second, stalls(second)));
        }
        log
    }

    #[test]
    fn the_stalls_and_the_errors_of_the_middle_are_kept_where_they_were() {
        let mut log = with_stalls(3_000, |second| if second % 500 == 250 { second } else { 0 });
        let half = log[..log.len() / 2].rfind('\n').unwrap() + 1;
        let error = at(1_499, "ERROR leonida_gpu::host: a pipeline of Somebody's was refused");
        log.insert_str(half, &error);
        let text = Run::last(log.as_bytes(), &[Kind::Play], MOST).unwrap().text(|t| t.replace("Somebody", "_"), MOST, usize::MAX);
        assert!(fits(&text, MOST, usize::MAX));
        // Right after the line that says how many are not there, in their order, each once, without anybody's name.
        let after = text.split_once(" lines left out]\n").unwrap().1;
        let kept: Vec<&str> = after.lines().take_while(|line| Tells::of(line).is_some()).collect();
        let slow = |line: &str| line.split(" over 100 ms").next().unwrap().rsplit(' ').next().unwrap().parse::<usize>().ok();
        assert_eq!(kept.iter().map(|line| slow(line)).collect::<Vec<_>>(), [Some(250), Some(750), Some(1_250), None, Some(1_750), Some(2_250), Some(2_750)]);
        assert!(kept[3].contains("a pipeline of _'s was refused") && !text.contains("Somebody"));
        assert_eq!(text.matches(" lines left out]\n").count(), 1);
        assert_eq!(lines_in(&text), log.lines().count());
    }

    /// Too many of them: the last ones, no more than their share, whatever the errors are.
    #[test]
    fn the_last_stalls_are_kept_and_the_errors_do_not_push_them_out() {
        let mut log = with_stalls(6_000, |second| second);
        let end = log.len();
        for n in 0..4_000 {
            log.push_str(&at(6_000 + n, &format!("ERROR leonida_gpu::{}: {n} of them", ["a", "b", "c"][n % 3])));
            log.push_str(&at(6_000 + n, &format!(" INFO leonida_gpu::other: {n} of them, {}", "and more ".repeat(20))));
        }
        assert!(log.len() - end > 4 * MOST, "the stalls are all in what is left out");
        for (most, room) in [(MOST, usize::MAX), (MOST, 100_000), (20_000, 30_000)] {
            let text = Run::last(log.as_bytes(), &[Kind::Play], most).unwrap().text(str::to_owned, most, room);
            assert!(fits(&text, most, room), "{most} {room}");
            assert_eq!(lines_in(&text), log.lines().count(), "{most} {room}");
            let after = text.split_once(" lines left out]\n").unwrap().1;
            let kept: Vec<&str> = after.lines().take_while(|line| Tells::of(line).is_some()).collect();
            let of = |tells| kept.iter().filter(|line| Tells::of(line) == Some(tells)).count();
            let (stalls, errors) = (of(Tells::Stalls), of(Tells::Error));
            assert!(stalls >= 3 && stalls <= STALLS.0 && errors >= 1 && errors <= ERRORS.0 + 1, "{most} {room}: {stalls}, {errors}");
            assert!(kept.iter().map(|line| written(line) + 1).sum::<usize>() <= STALLS.1 + ERRORS.1 + PAIR.1 + 200);
            assert!(kept[stalls - 1].contains("; 5999 over 100 ms") && kept[..stalls].is_sorted());
        }
    }

    /// What the game says of that pair of programs: at its first draw, and ten frames later.
    fn pair(second: usize) -> [String; 2] {
        let words = include_str!("../../../crates/leonida-gpu/src/pairdrawn.rs");
        let (first, later) = ("drawn for the first time in this run (lost RTX 50 cards were at this draw)", "frames after their first draw the game goes on");
        // (They are the game's own words, and nothing else of that file is in the log.)
        assert!(words.contains(&format!("\"programs {{MESH}} and {{PIXEL}} {first}\"")) && words.contains(&format!("\"programs {{MESH}} and {{PIXEL}}: {{LATER}} {later}\"")));
        assert_eq!(words.matches("tracing::").count(), 2);
        let says = |second, what: String| at(second, &format!(" INFO leonida_gpu::pairdrawn: programs 6ce785f9a3e65af2 and a5650efaef2741c6{what}"));
        // (With the numbers of a game of hours. Shorter ones would fit where there is too little room.)
        let both = [says(second, format!(" {first} frame=482113 indirect=false")), says(second + 1, format!(": 10 {later} frame=482123 first=482113 draws=1874"))];
        assert!((401..=700).contains(&both.iter().map(|line| written(line)).sum::<usize>()), "{both:?}");
        both
    }

    /// A report that has lost its middle must not read as if the game had stopped at that draw: whatever else is in there, and in a small one too.
    #[test]
    fn both_lines_on_that_draw_are_in_a_report_without_its_middle() {
        let [first, later] = pair(2_000);
        // In the middle of one game's log.
        let within = |mut log: String, lines: &str| {
            let half = log[..log.len() / 2].rfind('\n').unwrap() + 1;
            log.insert_str(half, lines);
            log
        };
        for errors in [0, 4_000] {
            let mut log = within(with_stalls(4_000, |second| second), &format!("{first}{later}"));
            for n in 0..errors {
                log.push_str(&at(6_000 + n, &format!("ERROR leonida_gpu::{}: {n} of them", ["a", "b", "c"][n % 3])));
                log.push_str(&at(6_000 + n, &format!(" INFO leonida_gpu::other: {n} of them, {}", "and more ".repeat(20))));
            }
            for (most, room) in [(MOST, usize::MAX), (MOST, 100_000), (20_000, 30_000), (16_000, 16_000)] {
                let text = Run::last(log.as_bytes(), &[Kind::Play], most).unwrap().text(str::to_owned, most, room);
                assert!(fits(&text, most, room), "{errors} {most} {room}");
                let at = [&first, &later].map(|line| text.find(line.trim_end()));
                assert!(at[0].is_some() && at[0] < at[1], "{errors} {most} {room}: {at:?}");
                let after = text.split_once(" lines left out]\n").unwrap().1;
                let kept: Vec<_> = after.lines().map_while(Tells::of).collect();
                assert!(kept.contains(&Tells::Stalls) && kept.contains(&Tells::Pair) && (errors == 0 || kept.contains(&Tells::Error)), "{errors} {most} {room}");
                assert_eq!(lines_in(&text), log.lines().count(), "{errors} {most} {room}");
            }
        }
        // The first alone, where the game did stop there.
        let log = within(with_stalls(8_000, |_| 0), &first);
        let text = Run::last(log.as_bytes(), &[Kind::Play], MOST).unwrap().text(str::to_owned, MOST, usize::MAX);
        assert!(text.contains(first.trim_end()) && !text.contains("the game goes on"));
    }

    #[test]
    fn a_line_tells_of_stalls_only_where_there_were() {
        let of = |line: &str| Tells::of(line.trim_end()).map(|tells| tells == Tells::Stalls);
        assert_eq!([of(&frame_times(1, 0)), of(&frame_times(1, 1)), of(&frame_times(1, 20))], [None, Some(true), Some(true)]);
        assert_eq!(of(&at(1, "ERROR leonida_gpu::host: x")), Some(false));
        assert_eq!([of(&at(1, " WARN a: ERROR x")), of("[stdout] ERROR x"), of("")], [None; 3]);
        assert_eq!(["[7 lines left out]", "[3 more like these]", "x [12 times, until 05:00:01]", "x [y]", ""].map(stands_for), [7, 3, 12, 1, 1]);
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
        let text = Run::last(format!("{first}{log}").as_bytes(), &[Kind::Play], 1_500).unwrap().text(str::to_owned, 1_500, usize::MAX);
        assert!(text.starts_with("0 words") && text.contains("line 499 ") && fits(&text, 1_500, usize::MAX), "{text}");
    }

    #[test]
    fn the_limits_hold_for_every_kind_of_character() {
        for (most, room) in [(1_000, usize::MAX), (3_000, 2_000), (100, 100)] {
            for line in ["plain line 1\n", "\"\\\"\\\"\\ \\\"\n", "é😀 ю\n"] {
                let log: String = (0..2_000).map(|n| format!("{n} {line}")).collect();
                let text = Run::last(log.as_bytes(), &[Kind::Play], most).unwrap().text(str::to_owned, most, room);
                assert!(fits(&text, most, room), "{most} {room}: {}", text.len());
                assert!(text.starts_with("0 ") || most.min(room) == 100, "{text}");
                assert!(text.ends_with(&format!("1999 {}", line.trim_end())), "{text}");
            }
        }
    }
}
