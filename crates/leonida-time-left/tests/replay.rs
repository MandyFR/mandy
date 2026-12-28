//! Whole preparations recorded on a PC, gone through again second by second: the time left that was said before this
//! crate, the one it says, and the one there truly was. `cargo test -p leonida-time-left --test replay -- --nocapture`
//! prints the tables.
//!
//! `data/` holds the totals of each second of two starts on one PC. The usual engine's came after an update that changed
//! the translation: 25,694 shaders in 173 s, then 91,462 of 100,371 pipelines in 16 processes, 11 s for their compiled
//! files and 45 s for the driver's. The native engine's is of its pipelines alone (110,153 in 702 s), not of the pack
//! before them. When each shader and pipeline was made is from the times of the files it left; the steps' lengths and the
//! pipelines' milliseconds are from the log (their sum is the log's, 4,706 s). "Nothing remembered" is that same update
//! gone through with an empty memory: a PC's true first start was not recorded.

use leonida_time_left::{Pace, Pipelines, Preparation, Times, ToDo, WorkLeft, step};

/// The estimates as they were at 2.2.2 (`apps/leonida/src/warm.rs`, `prepare.rs`), for the tables only.
mod before {
    use std::collections::VecDeque;

    #[derive(Default)]
    pub struct Clock {
        first: Option<f64>,
        last: Option<f64>,
        seen: VecDeque<(f64, f64)>,
        left: Option<f64>,
    }

    impl Clock {
        pub fn tick(&mut self, work: f64, more: Option<f64>, secs: f64) -> f64 {
            let since = self.last.map_or(0.0, |l| secs - l);
            self.last = Some(secs);
            self.seen.push_back((secs, work));
            while self.seen.len() > 2 && self.seen.front().is_some_and(|&(t, _)| secs - t > 60.0) {
                self.seen.pop_front();
            }
            let (from, before) = self.seen.front().copied().unwrap_or((secs, work));
            let settled = secs - *self.first.get_or_insert(secs) >= 15.0;
            match more {
                Some(more) if more > 0.0 && settled && work > before => {
                    let now = more * (secs - from) / (work - before);
                    let said = self.left.map_or(now, |said| {
                        let said = (said - since).max(0.0);
                        said + (now - said) * (since / 20.0).min(1.0)
                    });
                    self.left = Some(said);
                    said.max(1.0)
                }
                _ => 0.0,
            }
        }
    }

    #[derive(Clone, Copy, Default)]
    struct Alike {
        all: usize,
        made: usize,
        timed: usize,
        ms: f64,
    }

    pub struct WorkLeft {
        drawn: Alike,
        others: Alike,
        pub done: f64,
    }

    impl WorkLeft {
        pub fn new(drawn: usize, others: usize) -> Self {
            let kind = |all| Alike { all, ..Alike::default() };
            Self { drawn: kind(drawn), others: kind(others), done: 0.0 }
        }

        pub fn made(&mut self, drawn: bool, ms: f64) {
            let ms = ms.max(0.1);
            let (all, before) = (self.drawn.all + self.others.all, self.drawn.made + self.others.made);
            self.done += ms;
            let kind = if drawn { &mut self.drawn } else { &mut self.others };
            kind.made += 1;
            if !drawn && before < 160.min(all / 10) {
                return;
            }
            let cold = 1.0 + 10.0 / (1.0 + (before as f64 / 70.0).powf(1.5));
            let ms = if drawn || all < 10_000 { ms } else { ms / cold };
            kind.timed += 1;
            kind.ms += (ms - kind.ms) / kind.timed.min(1000) as f64;
        }

        pub fn left(&self) -> Option<f64> {
            let of = |kind: &Alike, known: usize, quickens: f64| match kind.all.saturating_sub(kind.made) {
                0 => Some(0.0),
                _ if kind.timed < known => None,
                left => Some(left as f64 * kind.ms * (1.0 - quickens * left as f64 / kind.all as f64)),
            };
            let others_known = 240.min(self.others.all / 20).max(20);
            Some(of(&self.drawn, 40, 0.0)? + of(&self.others, others_known, 0.25)?)
        }
    }

    /// The native engine's, by the last half minute.
    #[derive(Default)]
    pub struct Speed(VecDeque<(f64, f64)>);

    impl Speed {
        pub fn left(&mut self, now: f64, done: f64, work: f64) -> f64 {
            self.0.push_back((now, done));
            while self.0.get(1).is_some_and(|(then, _)| now - then >= 30.0) {
                self.0.pop_front();
            }
            let (then, was) = self.0[0];
            if now - then >= 5.0 && done > was { (now - then) * (work - done) / (done - was) } else { 0.0 }
        }
    }
}

fn rows(text: &str) -> Vec<Vec<f64>> {
    let numbers = |line: &str| line.split('\t').map(|n| n.parse().unwrap()).collect();
    text.lines().filter(|l| !l.starts_with('#')).map(numbers).collect()
}

/// The steps of the recorded first start: when each ends, in seconds since the first began. (The pipelines' processes
/// begin once the list is looked over.)
const SHADERS: f64 = 173.0;
const LOOKED: f64 = SHADERS + 10.3;
const PIPELINES: f64 = LOOKED + 729.0;
const STORED: f64 = PIPELINES + 11.0;
const END: f64 = STORED + 44.6;

const FILE_KB: f64 = 402_046.0;
const LISTED: usize = 100_371;
const DRAWN: usize = 5_240;
const MADE: usize = 91_462;
const DRIVER_BLOBS: usize = 13_316;

/// What it foresees while the shaders are made: of 200 pipelines taken evenly from this start's list, 176 were among those
/// it then made (91 in 100 of all were); the driver's step has those of the lists as they are then.
fn foreseen() -> ToDo {
    let made = |all: usize| all * 176 / 200;
    let drawn = made(6_759);
    ToDo {
        looked_over: LISTED,
        pipelines: Pipelines { drawn, others: made(LISTED) - drawn, at_once: 16, each: 40 },
        stored: LISTED,
        driver_blobs: 11_681,
        driver_blobs_most: Some(120.0),
    }
}

/// The time said at each whole second, by what the lines of the launcher's bar hold (0: none is shown).
type Said = Vec<f64>;

fn filled(mut lines: Vec<(f64, f64)>) -> Said {
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut said = Vec::new();
    let (mut at, mut shown) = (0, 0.0);
    for second in 0..=END as usize {
        while lines.get(at).is_some_and(|line| line.0 <= second as f64) {
            shown = lines[at].1;
            at += 1;
        }
        said.push(shown);
    }
    said
}

fn said_before() -> Said {
    let mut lines = Vec::new();
    // (By how many of the shaders were gone through.)
    let mut clock = before::Clock::default();
    let shaders = rows(include_str!("data/shaders.tsv"));
    let all = shaders.last().unwrap()[1];
    for row in &shaders {
        lines.push((row[0], clock.tick(row[1], Some(all - row[1]), row[0])));
    }
    let (mut clock, mut work) = (before::Clock::default(), before::WorkLeft::new(DRAWN, MADE - DRAWN));
    lines.push((LOOKED, 0.0));
    for row in rows(include_str!("data/pipelines.tsv")) {
        for (drawn, n, ms) in [(true, row[4], row[5]), (false, row[6], row[7])] {
            (0..n as usize).for_each(|_| work.made(drawn, ms / n));
        }
        // (It was told the seconds since the list was begun to be looked over.)
        let secs = LOOKED + row[0];
        if work.done > 0.0 {
            lines.push((secs, clock.tick(work.done, work.left(), secs - SHADERS)));
        }
    }
    lines.push((PIPELINES, 0.0));
    let mut clock = before::Clock::default();
    for second in 1..=(END - STORED) as usize {
        let done = second as f64 / (END - STORED);
        lines.push((STORED + second as f64, clock.tick(done, Some(1.0 - done), second as f64)));
    }
    filled(lines)
}

/// The same with this crate, `times` remembered, as `translate.rs` and `warm.rs` use it. And what it took.
fn said_now(times: &[(&str, f64, f64)]) -> (Said, Vec<(&'static str, f64, f64)>) {
    let dir = std::env::temp_dir().join(format!("leonida-replay-{}-{:?}", std::process::id(), std::thread::current().id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(Times::FILE);
    Times::add(&file, times).unwrap();
    let preparation = Preparation::new(Some(file));
    std::fs::remove_dir_all(dir).unwrap();
    let mut took = Vec::new();
    let mut lines = Vec::new();

    let shaders = rows(include_str!("data/shaders.tsv"));
    let all = shaders.last().unwrap()[2];
    let mut pace = Pace::new(preparation.each(step::SHADERS), FILE_KB, 0.0);
    for row in &shaders {
        // (The 200 are named after some seconds: how many is assumed.)
        if row[0] == 12.0 && preparation.foresees() {
            preparation.then(&foreseen());
        }
        let kb = FILE_KB * row[2] / all;
        lines.push((row[0], preparation.say(row[0], pace.left(row[0], kb, FILE_KB - kb))));
    }
    lines.push((SHADERS, preparation.say(SHADERS, Some(0.0))));
    took.extend([(step::SHADERS, SHADERS, FILE_KB), (step::LOOK_OVER, LOOKED - SHADERS, LISTED as f64)]);

    let of = Pipelines { drawn: DRAWN, others: MADE - DRAWN, at_once: 16, each: 40 };
    let mut work = WorkLeft::new(of, LOOKED, preparation.times());
    preparation.then(&ToDo { pipelines: Pipelines::default(), looked_over: 0, driver_blobs: 11_681, ..foreseen() });
    lines.push((LOOKED, preparation.say(LOOKED, work.left(LOOKED))));
    for row in rows(include_str!("data/pipelines.tsv")) {
        let secs = LOOKED + row[0];
        (0..row[1] as usize).for_each(|_| work.begins(secs - 0.5));
        for (drawn, n, ms) in [(true, row[4], row[5]), (false, row[6], row[7])] {
            (0..n as usize).for_each(|_| work.made(drawn, ms / n));
        }
        (0..row[2] as usize).for_each(|_| work.ends(secs - 0.5, row[3] / row[2]));
        lines.push((secs, preparation.say(secs, work.left(secs))));
    }
    took.extend(work.took());

    preparation.then(&ToDo { driver_blobs: DRIVER_BLOBS, driver_blobs_most: Some(120.0), stored: LISTED, ..ToDo::default() });
    lines.push((PIPELINES, preparation.say(PIPELINES, Some(0.0))));
    took.push((step::STORE, STORED - PIPELINES, LISTED as f64));
    preparation.then(&ToDo::default());
    let mut pace = Pace::new(preparation.each(step::DRIVER_BLOBS), DRIVER_BLOBS as f64, STORED);
    for second in 1..=(END - STORED) as usize {
        let done = second as f64 / (END - STORED) * DRIVER_BLOBS as f64;
        let secs = STORED + second as f64;
        lines.push((secs, preparation.say(secs, pace.left(secs, done, DRIVER_BLOBS as f64 - done))));
    }
    took.push((step::DRIVER_BLOBS, END - STORED, DRIVER_BLOBS as f64));
    (filled(lines), took)
}

/// What the first start of the day before took on this PC (its log's totals): 8,914 pipelines, whose programs the
/// driver did not have. (How many of them an earlier run drew with is not known.)
const DAY_BEFORE: [(&str, f64, f64); 6] = [
    (step::SHADERS, 181.0, FILE_KB),
    (step::LOOK_OVER, 12.0, 100_366.0),
    (step::OTHERS, 4_272.0, 8_914.0),
    (step::STARTS, 720.0, 223.0),
    (step::STORE, 7.0, 100_366.0),
    (step::DRIVER_BLOBS, 27.4, 11_681.0),
];

/// How far off the true time `said` is while a time is said: on average, and at worst.
fn off(end: f64, said: &Said) -> (f64, f64) {
    let off = said.iter().enumerate().take(end as usize).filter(|(_, left)| **left > 0.0);
    let off: Vec<f64> = off.map(|(second, left)| (left - (end - second as f64)).abs()).collect();
    (off.iter().sum::<f64>() / off.len().max(1) as f64, off.iter().copied().fold(0.0, f64::max))
}

fn table(title: &str, end: f64, at: &[(&str, f64)], said: &[(&str, &Said)]) {
    println!("\n{title}\n{:<30}{}{:>10}{:>7}", "at", at.iter().map(|(name, _)| format!("{name:>8}")).collect::<String>(), "mean off", "worst");
    println!("{:<30}{}", "truly left", at.iter().map(|(_, s)| format!("{:>8.0}", end - s)).collect::<String>());
    for (name, said) in said {
        let one = |&(_, secs): &(&str, f64)| match said[secs as usize] {
            0.0 => format!("{:>8}", "-"),
            left => format!("{left:>8.0}"),
        };
        let (mean, worst) = off(end, said);
        println!("{name:<30}{}{mean:>10.0}{worst:>7.0}", at.iter().map(one).collect::<String>());
    }
}

/// Seconds the step at hand has left (2.2.2 said that one's).
fn left_of_the_step(second: f64) -> f64 {
    [SHADERS, LOOKED, PIPELINES, STORED, END].into_iter().find(|end| second < *end).unwrap_or(END) - second
}

/// How far off `said` and `other` are, on average, in the last two minutes: over the seconds both say a time.
fn at_the_end(end: f64, said: &Said, other: &Said) -> (f64, f64) {
    let last = (end as usize - 120..end as usize).filter(|&s| said[s] > 0.0 && other[s] > 0.0);
    let (a, b, n) = last.fold((0.0, 0.0, 0.0), |(a, b, n), s| {
        let truly = end - s as f64;
        (a + (said[s] - truly).abs(), b + (other[s] - truly).abs(), n + 1.0)
    });
    (a / n, b / n)
}

/// Whether a time that was said goes away before the end.
fn goes_away(end: f64, said: &Said) -> bool {
    said[..end as usize].iter().skip_while(|left| **left == 0.0).any(|left| *left == 0.0)
}

/// The greatest move from one second to the next beyond the clock's own, while a time is said.
fn greatest_jump(said: &Said) -> f64 {
    said.windows(2).filter(|two| two[0] > 0.0 && two[1] > 0.0).map(|two| (two[1] - two[0]).abs()).fold(0.0, f64::max)
}

#[test]
fn the_usual_engines_first_start() {
    let before = said_before();
    let (first, took) = said_now(&[]);
    let (day_before, _) = said_now(&DAY_BEFORE);
    let (same, _) = said_now(&took);
    let slower: Vec<_> = took.iter().map(|&(step, secs, units)| (step, 2.0 * secs, units)).collect();
    let (slower, _) = said_now(&slower);
    let step: Said = (0..=END as usize).map(|second| left_of_the_step(second as f64)).collect();
    let at = [
        ("5 s", 5.0), ("15 s", 15.0), ("30 s", 30.0), ("1 min", 60.0), ("2 min", 120.0), ("3.5 min", 210.0),
        ("25 %", END / 4.0), ("50 %", END / 2.0), ("75 %", END * 0.75), ("90 %", END * 0.9), ("97 %", END * 0.97),
    ];
    let said: [(&str, &Said); 6] = [
        ("  (truly left of its step)", &step),
        ("2.2.2", &before),
        ("now, nothing remembered", &first),
        ("now, the day before's", &day_before),
        ("now, this very preparation's", &same),
        ("now, a PC twice as slow's", &slower),
    ];
    table("Usual engine: seconds left of the whole first start (- : no time is shown)", END, &at, &said);

    // Remembered, the time of the whole is said from the first seconds to the last, a quarter (or half a minute) off at most.
    for (name, said) in [("the day before's", &day_before), ("this one's", &same)] {
        for second in 15..(END - 60.0) as usize {
            let truly = END - second as f64;
            let off = (said[second] - truly).abs();
            assert!(off < (truly / 4.0).max(30.0), "{name}, {second} s: {:.0} said, {truly:.0} left", said[second]);
        }
        assert!(said[15..END as usize].iter().all(|left| *left >= 1.0), "{name}: always a time, never 0");
    }
    // Whatever is remembered, or nothing: no jump, no time that goes away again, and the last two minutes, which a player
    // looks at most, no worse than they were.
    for (name, said, most) in
        [("nothing", &first, 60.0), ("the day before's", &day_before, 60.0), ("this one's", &same, 60.0), ("slower", &slower, 120.0)]
    {
        assert!(greatest_jump(said) < most, "{name}: {:.0} s in one second", greatest_jump(said));
        assert!(!goes_away(END, said), "{name}: the time goes away");
        let (now, then) = at_the_end(END, said, &before);
        println!("the last two minutes, {name}: 2.2.2 {then:.0} s off, now {now:.0} s");
        assert!(now <= then, "{name}: {now:.1} s off at the end, {then:.1} in 2.2.2");
    }
    // Nothing remembered: no time while the shaders are made (2.2.2 said theirs, "3, 2, 1 min", and then "8 min"), then
    // that of the pipelines and what is guessed of the steps behind them. Over the seconds both say one:
    assert!(first[..LOOKED as usize].iter().all(|left| *left == 0.0));
    let both: Vec<usize> = (0..END as usize).filter(|&s| before[s] > 0.0 && first[s] > 0.0).collect();
    let far = |said: &Said, second: usize| (said[second] - (END - second as f64)).abs();
    let mean = |said: &Said| both.iter().map(|&s| far(said, s)).sum::<f64>() / both.len() as f64;
    let farther = both.iter().filter(|&&s| far(&first, s) > far(&before, s) + 1.0);
    let farther: Vec<f64> = farther.map(|&s| far(&first, s) - far(&before, s)).collect();
    println!(
        "nothing remembered: 2.2.2 {:.0} s off on average, now {:.0} s; now farther off in {} of {} seconds, by {:.0} s on average",
        mean(&before),
        mean(&first),
        farther.len(),
        both.len(),
        farther.iter().sum::<f64>() / farther.len().max(1) as f64
    );
    assert!(mean(&first) < mean(&before) / 2.0);
}

/// The pipelines of the native engine's first start. (Its shaders are made in the order of their hashes, big and small
/// alike, so how many are made tells how far they are; no trace of them was kept.)
#[test]
fn the_native_engines_pipelines() {
    let rows = rows(include_str!("data/native-pipelines.tsv"));
    let (end, work) = (rows.last().unwrap()[0], rows.last().unwrap()[2]);
    let mut speed = before::Speed::default();
    let mut lines: [Vec<(f64, f64)>; 5] = Default::default();
    let each = end / work;
    let known = [None, Some(each), Some(2.0 * each), Some(each / 2.0)];
    let mut now = known.map(|known| (Pace::new(known, work, 0.0), leonida_time_left::Countdown::default()));
    // (The log has a line every 10 s, the bar four a second.)
    let done_at = |secs: f64| {
        let next = rows.iter().position(|row| row[0] >= secs).unwrap();
        let (then, before) = if next == 0 { (0.0, 0.0) } else { (rows[next - 1][0], rows[next - 1][2]) };
        before + (rows[next][2] - before) * (secs - then) / (rows[next][0] - then)
    };
    for second in 1..=end as usize {
        let (secs, done) = (second as f64, done_at(second as f64));
        lines[0].push((secs, speed.left(secs, done, work)));
        for (line, (pace, said)) in lines[1..].iter_mut().zip(&mut now) {
            line.push((secs, said.say(secs, pace.left(secs, done, work - done).filter(|left| *left > 0.0))));
        }
    }
    let lines = lines.map(filled);
    let at = [
        ("5 s", 5.0), ("15 s", 15.0), ("30 s", 30.0), ("1 min", 60.0), ("25 %", end / 4.0), ("50 %", end / 2.0), ("75 %", end * 0.75),
        ("80 %", end * 0.8), ("90 %", end * 0.9), ("97 %", end * 0.97),
    ];
    let [speed, nothing, same, slower, faster] = &lines;
    let said: [(&str, &Said); 5] = [
        ("2.2.2", speed),
        ("now, nothing remembered", nothing),
        ("now, this very preparation's", same),
        ("now, a PC twice as slow's", slower),
        ("now, a PC twice as fast's", faster),
    ];
    table("Native engine: seconds left of its pipelines", end, &at, &said);
    assert!(nothing[..30].iter().all(|left| *left == 0.0), "nobody knows yet");
    for (name, said, most) in [("nothing", nothing, 60.0), ("this one's", same, 60.0), ("slower", slower, 120.0), ("faster", faster, 60.0)] {
        assert!(!goes_away(end, said), "{name}: the time goes away");
        assert!(greatest_jump(said) < most, "{name}: {:.0} s in one second", greatest_jump(said));
        let (now, then) = at_the_end(end, said, speed);
        println!("the last two minutes, {name}: 2.2.2 {then:.0} s off, now {now:.0} s");
        assert!(now <= then, "{name}: {now:.1} s off at the end, {then:.1} in 2.2.2");
    }
    assert!(off(end, nothing).0 < 60.0 && off(end, same).0 < 60.0);
}
