//! A whole precompile ([`super::run`]) over a card that is not there: its processes are this test program, which says what a real one says and ends as a real
//! one ends when something goes wrong. The rules have tests of their own; this one holds what joins them. No device is made, and every pause is a hundredth.
//!
//! A process of it knows by [`GOES_WRONG`] over which pipelines it is to crash, to find no memory or to lose the card. The card is one for all: the file
//! `lost` grows by a byte with each loss, and every process that sees it grow ends as one whose card is gone.
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::*;

/// The folder of such a precompile: with it set this program is one of its processes.
const CARD: &str = "LEONIDA_TEST_FALSE_CARD";
/// `<what>:<number>`, with commas between them: `lose`, `crash`, `short` (no memory for it), `stop` (the player stops it all there), `cut` (the same once
/// it is said to be made, and before its blob is on the drive), `short-kept` (no memory in the last step, as it comes to that one), `crash-kept` and `lose-kept` (only while its blob is kept, the
/// latter twice), `lose-kept-always`; `gone:<n>`: the card is gone for good once so many are made; `dry`: no memory again and again, behind one that was made;
/// `low:<n>`: once so many are made there is memory for one process alone; `spent:<n>`: and for none at all; `hangs`; `takes-long`: nothing, but the time in which one has to be finished is short.
const GOES_WRONG: &str = "LEONIDA_TEST_FALSE_CARD_WRONG";
const THESE: &str = "LEONIDA_TEST_FALSE_CARD_THESE";
const STORE: &str = "LEONIDA_TEST_FALSE_CARD_STORE";
/// When somebody else brings the card down (ms behind the beginning, with commas, or `every <ms>`), and how many pipelines the book has.
const OUTSIDE: &str = "LEONIDA_TEST_FALSE_CARD_OUTSIDE";
const COUNT: &str = "LEONIDA_TEST_FALSE_CARD_COUNT";

fn card() -> Option<PathBuf> {
    std::env::var_os(CARD).map(PathBuf::from)
}

fn wrong(what: &str) -> Option<String> {
    let all = std::env::var(GOES_WRONG).unwrap_or_default();
    all.split(',').find_map(|one| one.strip_prefix(what)?.strip_prefix(':').map(str::to_owned).or_else(|| (one == what).then(String::new)))
}

/// A hundredth of it over the false card: nobody waits there.
pub(super) fn shorter(time: Duration) -> Duration {
    if card().is_some() { time / 100 } else { time }
}

/// The same of how long nothing may be heard of a process: only where they are to hang, for one that starts may take a while beside others.
pub(super) fn less_patient(time: Duration) -> Duration {
    if card().is_some() && wrong("hangs").is_some() { time / 100 } else { time }
}

/// And of how long none at all may be finished: six seconds where it takes longer than that to make them all.
pub(super) fn sooner(time: Duration) -> Duration {
    if card().is_some() && wrong("takes-long").is_some() { time / 200 } else { less_patient(time) }
}

/// The memory of the PC the false card is in: little of it once a process has said so (the file `low`).
pub(super) fn has(memory: Memory) -> Memory {
    if card().is_none() {
        return memory;
    }
    memory.by(|| {
        let free = if card().is_some_and(|at| at.join("low").exists()) { 512 << 20 } else { 64 << 30 };
        Some((free, free, 0))
    })
}

/// What the precompile starts in place of the program's own process ([`super::child_command`]).
pub(super) fn process(exe: &Path, list: &str, store: bool) -> Option<Command> {
    /// (With the lowest rank it gets no turn beside a build.)
    const BELOW_NORMAL: u32 = 0x4000;
    card()?;
    let mut command = Command::new(exe);
    command.args(["--exact", "warm::false_card::a_process", "--nocapture"]).env(THESE, list).env(STORE, if store { "1" } else { "0" });
    command.creation_flags(BELOW_NORMAL).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    Some(command)
}

fn grows(file: PathBuf, by: &str) {
    let to = std::fs::OpenOptions::new().create(true).append(true).open(file);
    to.and_then(|mut file| file.write_all(by.as_bytes())).expect("the false card's folder");
}

fn size(file: PathBuf) -> u64 {
    std::fs::metadata(file).map_or(0, |of| of.len())
}

/// One of its processes: it makes the pipelines it is given, or keeps the blobs of all.
#[test]
fn a_process() {
    let (Some(at), Ok(these)) = (card(), std::env::var(THESE)) else { return };
    let these = these.strip_prefix('@').map_or_else(|| these.clone(), |file| std::fs::read_to_string(file).unwrap());
    let these: Vec<usize> = these.split(',').map(|n| n.parse().unwrap()).collect();
    let all = std::env::var(GOES_WRONG).unwrap_or_default();
    let is = |what: &str, n: usize| all.split(',').any(|one| one.split_once(':') == Some((what, &n.to_string())));
    // (Those that run just now have a file each.)
    let runs = at.join("runs");
    let own = runs.join(std::process::id().to_string());
    std::fs::create_dir_all(&runs).and_then(|()| std::fs::write(&own, "")).unwrap();
    let ends = || drop(std::fs::remove_file(&own));
    let unanswered = |why: NoAnswer| -> ! {
        if why == NoAnswer::NoMemory {
            grows(at.join("shortages"), "x");
        }
        ends();
        unanswered(why)
    };
    let crash = || -> ! {
        ends();
        std::process::exit(0xC000_0005_u32 as i32)
    };
    let say = |line: String| {
        println!("{line}");
        std::io::stdout().flush().unwrap();
    };
    println!();
    if std::env::var(STORE).as_deref() == Ok("1") {
        grows(at.join("stores"), "x");
        // (Four threads: they begin with four together.)
        for four in these.chunks(4) {
            four.iter().for_each(|n| say(format!("at {n}")));
            if four.iter().any(|&n| is("lose-kept-always", n) || is("lose-kept", n) && size(at.join("stores")) < 3) {
                unanswered(NoAnswer::CardLost)
            }
            if four.iter().any(|&n| is("short-kept", n)) {
                unanswered(NoAnswer::NoMemory)
            }
            if four.iter().any(|&n| is("crash-kept", n)) {
                crash()
            }
            // (Those that are kept already are passed over.)
            let kept = std::fs::read_to_string(at.join("kept")).unwrap_or_default();
            for n in four {
                if !kept.lines().any(|line| line.parse() == Ok(*n)) {
                    grows(at.join("kept"), &format!("{n:04}\n"));
                }
                say(format!("made {n} 0.10 1"));
            }
        }
        ends();
        std::process::exit(0)
    }
    let lost = size(at.join("lost"));
    let gone_from = wrong("gone").map(|n| n.parse::<u64>().unwrap());
    // (`made` has five bytes for each.)
    let gone = || size(at.join("lost")) != lost || gone_from.is_some_and(|from| size(at.join("made")) >= from * 5);
    let low_from = wrong("low").map(|n| n.parse::<u64>().unwrap());
    let spent_from = wrong("spent").map(|n| n.parse::<u64>().unwrap());
    let hangs = wrong("hangs").is_some();
    for (nth, n) in these.into_iter().enumerate() {
        say(format!("at {n}"));
        while hangs {
            std::thread::park();
        }
        if wrong("bone-dry").is_some() {
            unanswered(NoAnswer::NoMemory)
        }
        if nth > 0 && wrong("dry").is_some() {
            std::thread::sleep(Duration::from_millis(250));
            unanswered(NoAnswer::NoMemory)
        }
        std::thread::sleep(Duration::from_millis(if is("lose", n) { 8 } else { 15 }));
        if is("lose", n) {
            grows(at.join("lost"), "x");
        }
        if gone() {
            unanswered(NoAnswer::CardLost)
        }
        let is_low = at.join("low").exists() && std::fs::read_dir(&runs).unwrap().count() > 1;
        if is("short", n) || is_low || spent_from.is_some_and(|from| size(at.join("made")) >= from * 5) {
            unanswered(NoAnswer::NoMemory)
        }
        if is("stop", n) {
            ends();
            std::process::exit(0xC000_013A_u32 as i32)
        }
        if is("crash", n) || is("crash-kept", n) && size(at.join("stores")) > 0 {
            crash()
        }
        grows(at.join("made"), &format!("{n:04}\n"));
        say(format!("made {n} 1.00 1"));
        if is("cut", n) {
            ends();
            std::process::exit(0xC000_013A_u32 as i32)
        }
        grows(at.join("kept"), &format!("{n:04}\n"));
        if low_from.is_some_and(|from| size(at.join("made")) >= from * 5) {
            std::fs::write(at.join("low"), "").unwrap();
        }
    }
    ends();
    std::process::exit(0)
}

/// The precompile itself, in a process of its own, and what the first start notes of it. What came of it, on one line behind [`SAID`].
#[test]
fn the_precompile() {
    let Some(at) = card().filter(|_| std::env::var_os(THESE).is_none()) else { return };
    assert!(leonida_gpu::refusal::without_device(), "a device was made before");
    let list = |name: &str| std::env::var(name).unwrap_or_default().split(',').filter_map(|v| v.parse().ok()).collect::<Vec<u64>>();
    let pipelines = folder().unwrap();
    std::fs::create_dir_all(&pipelines).unwrap();
    // (A record of the book: its length, the key, and no program at all.)
    let record = |n: u64| [&18u32.to_le_bytes()[..], &(n as u16).to_be_bytes(), &[0; 16]].concat();
    std::fs::write(pipelines.join("known-pipelines.bin"), (0..list(COUNT)[0]).flat_map(record).collect::<Vec<u8>>()).unwrap();
    if wrong("low").as_deref() == Some("0") {
        std::fs::write(at.join("low"), "").unwrap();
    }
    let lost = at.join("lost");
    std::thread::spawn(move || {
        let began = Instant::now();
        let every = std::env::var(OUTSIDE).ok().and_then(|when| when.strip_prefix("every ")?.parse::<u64>().ok());
        let when = every.map_or_else(|| list(OUTSIDE), |every| (1..=60).map(|n| n * every).collect());
        for ms in when {
            std::thread::sleep(Duration::from_millis(ms).saturating_sub(began.elapsed()));
            grows(lost.clone(), "o");
        }
    });
    let ended = run(Some(4), None, false, false, None, false, &[], &preparation());
    let why = ended.as_ref().map_or_else(|why| format!("{why:#}"), |()| "well".to_owned());
    let next = crate::first_start::noted(&at.join("recipes-done.txt"), ended);
    let text = |name: &str| std::fs::read_to_string(pipelines.join(name)).unwrap_or_default();
    let number = |key: &str| u16::from_str_radix(&key[..4], 16).unwrap();
    let done: HashSet<u16> = text("warm-done.txt").lines().filter_map(|line| line.split_once(' ')).map(|(_, key)| number(key)).collect();
    let bad: Vec<String> = text(known::BAD_FILE).lines().map(|line| format!("{}={}", number(line), line.split_once(' ').unwrap().1.rsplit("code: ").next().unwrap())).collect();
    let [lost, shortages, stores] = ["lost", "shortages", "stores"].map(|file| size(at.join(file)));
    println!("\n{SAID}{}|{}|{lost}|{shortages}|{stores}|{next}|{why}", done.len(), bad.join(";"));
}

const SAID: &str = "over the false card: ";

/// What came of one precompile.
#[derive(Debug, Default)]
struct Came {
    /// So many are noted as made; the lines of `warm-bad.txt`, by number and how it ended; how often the card was lost, a process found no memory, and one
    /// went over all for the last step.
    done: usize,
    bad: Vec<(usize, String)>,
    lost: usize,
    shortages: usize,
    stores: usize,
    /// What the next start does (`Make`, `Done`, `GaveUp`), and how this one ended.
    next: String,
    why: String,
    /// So many were really made, in all starts so far, and of so many the blob is on the drive.
    made: usize,
    kept: usize,
}

/// A few starts one behind the other, of a book with `count` pipelines: in each, what goes wrong and when somebody else brings the card down.
fn starts(name: &str, count: usize, each: &[(&str, &str)]) -> Vec<Came> {
    let at = std::env::temp_dir().join(format!("leonida-false-card-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(at.join("tmp")).unwrap();
    let came = each.iter().map(|(wrong, outside)| {
        for file in ["lost", "stores", "shortages", "low"] {
            let _ = std::fs::remove_file(at.join(file));
        }
        let _ = std::fs::remove_dir_all(at.join("runs"));
        let mut start = Command::new(std::env::current_exe().unwrap());
        start.args(["--exact", "warm::false_card::the_precompile", "--nocapture"]);
        for (name, _) in std::env::vars_os().filter(|(name, _)| ["LEONIDA_", "MANDY_"].iter().any(|of| name.to_string_lossy().starts_with(of))) {
            start.env_remove(name);
        }
        start.envs([("LEONIDA_WARM_BY_CONTENT", "0"), ("LEONIDA_SHADER_REPLACE", "0"), (GOES_WRONG, wrong), (OUTSIDE, outside)]).env(COUNT, count.to_string());
        for (name, folder) in [("TEMP", "tmp"), ("TMP", "tmp"), ("LOCALAPPDATA", "local"), ("APPDATA", "roaming"), ("LEONIDA_CACHE_DIR", "cache"), ("LEONIDA_DATA_DIR", "data"), ("LEONIDA_GAME_DIR", "game"), ("LEONIDA_PIPELINE_CACHE_DIR", "pipelines")] {
            start.env(name, at.join(folder));
        }
        let said = start.env(CARD, &at).creation_flags(0x4000).stdin(Stdio::null()).output().unwrap();
        let text = String::from_utf8_lossy(&said.stdout);
        let Some(line) = text.lines().find_map(|line| line.strip_prefix(SAID)) else {
            return Came { why: format!("it said nothing: {text} {}", String::from_utf8_lossy(&said.stderr)), ..Came::default() };
        };
        let part: Vec<&str> = line.splitn(7, '|').collect();
        let bad = part[1].split(';').filter_map(|one| one.split_once('=')).map(|(n, why)| (n.parse().unwrap(), why.to_owned())).collect();
        let [made, kept] = ["made", "kept"].map(|file| std::fs::read_to_string(at.join(file)).unwrap_or_default().lines().collect::<HashSet<_>>().len());
        Came { done: part[0].parse().unwrap(), bad, lost: part[2].parse().unwrap(), shortages: part[3].parse().unwrap(), stores: part[4].parse().unwrap(), next: part[5].to_owned(), why: part[6].to_owned(), made, kept }
    });
    let came = came.collect();
    let _ = std::fs::remove_dir_all(&at);
    came
}

const LOST: &str = "0x887a0005";
const CRASHED: &str = "0xc0000005";
const ALL: usize = 160;

/// Made are all but `bad`, which are written down so, and the next start has nothing to do.
fn well(came: &Came, bad: &[(usize, &str)]) -> bool {
    let mut is: Vec<(usize, &str)> = came.bad.iter().map(|(n, why)| (*n, why.as_str())).collect();
    is.sort_unstable();
    came.why == "well" && came.next == "Done" && is == bad && came.done == ALL - bad.len() && came.made == came.done && came.kept == came.done
}

/// It ended early: nobody is blamed for it, and nothing that was not made is noted as made.
fn early(came: &Came) -> bool {
    came.why != "well" && came.bad.is_empty() && came.done == came.made && came.next != "Done"
}

/// The player stopped it in the middle: nothing is said of what is left, neither made nor failed, nobody is blamed, and no other process is begun for it.
fn stopped(came: &Came) -> bool {
    came.bad.is_empty() && came.done == came.made && (1..ALL).contains(&came.done) && came.stores == 0 && came.next == "Make"
}

type Scene = (&'static str, usize, &'static [(&'static str, &'static str)], fn(&[Came]) -> bool);

/// What goes wrong at each start, when somebody else brings the card down, and what has to come of it.
const SCENES: &[Scene] = &[
    ("nothing", ALL, &[("", "")], |c| well(&c[0], &[])),
    ("one-loses-first", ALL, &[("lose:0", "")], |c| well(&c[0], &[(0, LOST)])),
    ("one-loses-last", ALL, &[("lose:159", "")], |c| well(&c[0], &[(159, LOST)])),
    ("four-lose", ALL, &[("lose:0,lose:41,lose:85,lose:130", "")], |c| well(&c[0], &[(0, LOST), (41, LOST), (85, LOST), (130, LOST)])),
    ("neighbours-lose", ALL, &[("lose:10,lose:11,lose:12", "")], |c| well(&c[0], &[(10, LOST), (11, LOST), (12, LOST)])),
    ("from-outside", ALL, &[("", "300,700")], |c| well(&c[0], &[])),
    ("often-from-outside", ALL, &[("", "250,500,750,1000,1250,1500,1750,2000")], |c| c[0].bad.is_empty() && c[0].done == c[0].made && (c[0].why != "well" || c[0].done == ALL)),
    ("loses-and-outside", ALL, &[("lose:5", "300,600,900")], |c| c[0].bad.iter().all(|(n, _)| *n == 5) && c[0].done == c[0].made),
    // The first fault of all: what was not made for a lost card was noted as made.
    ("gone-for-good", ALL, &[("gone:60", ""), ("", "")], |c| early(&c[0]) && c[0].done >= 60 && c[0].next == "Make" && well(&c[1], &[])),
    ("gone-from-the-start", ALL, &[("gone:0", ""), ("gone:0", "")], |c| c.iter().all(|c| early(c) && c.done == 0) && c[0].next == "Make" && c[1].next == "GaveUp"),
    ("stopped", ALL, &[("stop:57", ""), ("", "")], |c| stopped(&c[0]) && well(&c[1], &[])),
    ("stopped-behind-a-loss", ALL, &[("lose:5,stop:57", ""), ("lose:5", "")], |c| stopped(&c[0]) && well(&c[1], &[(5, LOST)])),
    // Every third of a second somebody brings it down, sixty times: after twenty it ends. (Else all would be made once that is over.)
    ("lost-again-and-again", 2_000, &[("", "every 330")], |c| early(&c[0]) && c[0].why.contains("the graphics card was lost") && c[0].lost >= 20),
    // Left to the game: neither made nor written down.
    ("no-memory-for-one", ALL, &[("short:7", "")], |c| c[0].why == "well" && c[0].bad.is_empty() && c[0].done == ALL - 1 && c[0].next == "Done"),
    // A PC that is short of memory at two starts, and has it at the third: the list is not given up, and all is made.
    ("no-memory-at-two-starts", 900, &[("dry", ""), ("dry", ""), ("", "")], |c| {
        c[..2].iter().all(|c| early(c) && c.next == "Make" && c.why.contains("close other programs")) && c[1].done * 5 < 900 && c[2].why == "well" && c[2].done == 900
    }),
    // The same for good, and not one is made: after three starts the game begins without them, or each start would take its time for nothing. That is not for
    // good: with more memory it is tried again, and here it is.
    ("no-memory-at-all", ALL, &[("bone-dry", ""), ("bone-dry", ""), ("bone-dry", ""), ("", "")], |c| {
        c[..3].iter().all(|c| early(c) && c.done == 0) && c[..2].iter().all(|c| c.next == "Make") && c[2].next.starts_with("Dry") && well(&c[3], &[])
    }),
    // And where each start makes a few, here three to nine of 1,200: the PC would wait at each, hundreds of times. (Four at work: up to three more than `spent`.)
    ("memory-for-a-few-at-each-start", 1_200, &[("spent:3", ""), ("spent:9", ""), ("spent:15", ""), ("", "")], |c| {
        let made = [c[0].done, c[1].done.saturating_sub(c[0].done), c[2].done.saturating_sub(c[1].done)];
        c[..3].iter().all(|c| early(c) && c.why.contains("close other programs")) && made.iter().all(|made| (3..=9).contains(made))
            && c[..2].iter().all(|c| c.next == "Make") && c[2].next.starts_with("Dry") && c[3].why == "well" && c[3].done == 1_200
    }),
    // All are made, and only the last step never finds the memory: that step is given up after the second time, and nothing is due any more.
    ("no-memory-while-kept", ALL, &[("short-kept:33", ""), ("short-kept:33", ""), ("short-kept:33", ""), ("short-kept:33", "")], |c| {
        c[0].done == ALL && c[0].why.contains("close other programs") && c[2..].iter().all(|c| well(c, &[]))
    }),
    // It is all cut off between the word that one is made and its blob: the next start finds that one without, and keeps it.
    ("cut-off-before-its-blob", ALL, &[("cut:57", ""), ("", "")], |c| stopped(&c[0]) && c[0].kept < c[0].done && well(&c[1], &[])),
    // It runs short in the middle: one goes on, and the others wait for it. (Else each finds none, again and again: some forty times.)
    ("memory-for-one", ALL, &[("low:24", "")], |c| well(&c[0], &[]) && (1..=16).contains(&c[0].shortages)),
    // From the start: the others do not even begin.
    ("memory-for-one-from-the-start", ALL, &[("low:0", "")], |c| well(&c[0], &[]) && c[0].shortages == 0),
    // One that crashed, and finds no memory at the next start: it was not made, so its line stays until it is.
    ("crashed-then-no-memory", ALL, &[("crash:9", ""), ("short:9", ""), ("", "")], |c| {
        well(&c[0], &[(9, CRASHED)]) && c[1].bad == [(9, CRASHED.to_owned())] && c[1].done == ALL - 1 && well(&c[2], &[])
    }),
    ("one-crashes", ALL, &[("crash:9", "")], |c| well(&c[0], &[(9, CRASHED)])),
    ("one-crashes-one-loses", ALL, &[("crash:9,lose:50", "")], |c| well(&c[0], &[(9, CRASHED), (50, LOST)])),
    ("crashes-at-two-starts", ALL, &[("crash:9", ""), ("crash:9", "")], |c| c[1].bad.last() == Some(&(9, format!("{CRASHED} (twice)"))) && c[1].done == ALL - 1),
    ("loses-at-two-starts", ALL, &[("lose:57", ""), ("lose:57", "")], |c| c[1].bad.last() == Some(&(57, format!("{LOST} (twice)"))) && c[1].done == ALL - 1),
    // In the last step: the one is found among those in hand, and a loss passes.
    ("crashes-while-kept", ALL, &[("crash-kept:33", "")], |c| c[0].why == "well" && c[0].bad == [(33, CRASHED.to_owned())]),
    ("crashes-while-kept-twice", ALL, &[("crash-kept:33", ""), ("crash-kept:33", "")], |c| c[1].bad.last() == Some(&(33, format!("{CRASHED} (twice)")))),
    // It was made all the same, and is noted so: the next start makes it again nevertheless, and takes its line away.
    ("crashed-while-kept-then-well", ALL, &[("crash-kept:33", ""), ("", "")], |c| c[0].bad == [(33, CRASHED.to_owned())] && well(&c[1], &[])),
    ("loses-while-kept", ALL, &[("lose-kept:33", "")], |c| well(&c[0], &[])),
    // For good: what was made is there all the same, and the list is not given up for it.
    ("loses-while-kept-always", ALL, &[("lose-kept-always:33", ""), ("lose-kept-always:33", ""), ("", "")], |c| {
        c[..2].iter().all(|c| c.why.contains("the graphics card was lost") && c.bad.is_empty() && c.next == "Make") && well(&c[2], &[])
    }),
    // The driver comes back from none: that has an end. (A hundredth of three and of twenty minutes.)
    // And it has none while one after the other is finished, however long it takes: here half as long again as nothing may be finished.
    ("takes-long", 2_400, &[("takes-long", "")], |c| c[0].why == "well" && c[0].done == 2_400 && c[0].next == "Done"),
    ("hangs-over-all", ALL, &[("hangs", "")], |c| c[0].why.contains("finished none for 20 minutes") && c[0].done == 0 && c[0].bad.len() < 60 && c[0].next == "Make"),
];

/// So many more, made up from this seed: up to four that lose the card, two that crash, two losses from outside.
const MADE_UP: u64 = 24;
const SEED: u64 = 2_026_1230;

/// xorshift64*, for numbers that are the same everywhere.
struct Dice(u64);

impl Dice {
    fn below(&mut self, most: u64) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) % most
    }
}

/// Whatever goes wrong: whoever is written down did it, and all others are made.
fn made_up(nth: u64) -> Option<String> {
    let mut dice = Dice((SEED + nth).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut wanted = std::collections::BTreeMap::new();
    for (most, why) in [(5, LOST), (3, CRASHED)] {
        for _ in 0..dice.below(most) {
            wanted.entry(dice.below(ALL as u64) as usize).or_insert(why);
        }
    }
    let wrong: Vec<String> = wanted.iter().map(|(n, why)| format!("{}:{n}", if *why == LOST { "lose" } else { "crash" })).collect();
    let outside: Vec<String> = (0..dice.below(3)).map(|_| (50 + dice.below(2_000)).to_string()).collect();
    let came = starts(&format!("made-up-{nth}"), ALL, &[(&wrong.join(","), &outside.join(","))]).remove(0);
    let is_well = well(&came, &wanted.into_iter().collect::<Vec<_>>());
    (!is_well).then(|| format!("seed {SEED}, number {nth}: {} and from outside at [{}] ms: {came:?}", wrong.join(","), outside.join(",")))
}

/// See the module: every scene, four at a time.
#[test]
fn a_whole_precompile_over_a_card_that_fails() {
    if card().is_some() {
        return;
    }
    let began = Instant::now();
    let (next, failed) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    let wrong = match SCENES.get(n) {
                        Some((name, count, each, is_well)) => {
                            let came = starts(name, *count, each);
                            (!is_well(&came)).then(|| format!("{name}: {came:#?}"))
                        }
                        None if ((n - SCENES.len()) as u64) < MADE_UP => made_up((n - SCENES.len()) as u64),
                        None => return,
                    };
                    lock(&failed).extend(wrong);
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    println!("{} scenes and {MADE_UP} made up, {:.0} s", SCENES.len(), began.elapsed().as_secs_f64());
    assert!(failed.is_empty(), "{} went wrong:\n{}", failed.len(), failed.join("\n"));
}
