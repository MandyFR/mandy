//! How long a preparation before the game still takes, for the launcher's bar: what this PC needed for each step of
//! earlier ones ([`Times`]), the pace of the step it is at ([`Pace`]), and the time said ([`Countdown`]), one for all
//! the steps that are left. The usual engine (`apps/leonida`) and the native one (`native/`) both use it.

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::Path;

mod first;
mod pipelines;
mod preparation;

pub use first::{Measured, plausible};
pub use pipelines::{Pipelines, WorkLeft};
pub use preparation::{Preparation, ToDo, tells};

/// The steps of a preparation, as [`Times`] names them, each with its unit.
pub mod step {
    /// The shaders' files, by the kilobyte (`translate.rs`: how much of a file is done goes by its shaders' weight).
    pub const SHADERS: &str = "shaders";
    /// The pipelines looked over before any is made (the recipes, the names).
    pub const LOOK_OVER: &str = "look-over";
    /// Pipelines an earlier run drew with, and the others: the time of a process.
    pub const DRAWN: &str = "drawn";
    pub const OTHERS: &str = "others";
    /// The processes that make them: until each begins its first, and what it waits.
    pub const STARTS: &str = "process-starts";
    /// The pipelines gone through for their compiled files.
    pub const STORE: &str = "store";
    /// The pipelines given to the driver for this program.
    pub const DRIVER_BLOBS: &str = "driver-blobs";

    /// The native engine's: the programs of `render.pack`, one like the other (they are made in the order of their
    /// hashes, the long ones among the short).
    pub const NATIVE_PROGRAMS: &str = "native-programs";
    /// Its pipelines, by what they cost (`Pipelines::work`), and the whole list of them by its hundredths.
    pub const NATIVE_PIPELINES: &str = "native-pipelines";
    pub const NATIVE_LIST: &str = "native-list";
    pub const NATIVE_LIST_PARTS: f64 = 100.0;
    /// What its pipelines should take here, by what they cost, as told from the programs of this start ([`crate::Measured`]).
    pub const NATIVE_FORESEEN: &str = "native-pipelines-foreseen";
}

/// What the steps of earlier preparations took on this PC: for each, the seconds and for how many units of its work.
/// Kept in a text file ([`Times::FILE`]), a line each: `<step> <seconds> <units>`. What a unit is belongs to the
/// step's name: a step that is to count another one takes another name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Times(BTreeMap<String, (f64, f64)>);

impl Times {
    /// The file's name, in the cache folder.
    pub const FILE: &'static str = "preparation-times.txt";

    /// What `file` holds. A line that does not read is passed over, and so is a last one without its end, which was
    /// cut: the times are only an estimate's, and a step without one is measured.
    pub fn read(file: &Path) -> Times {
        let bytes = std::fs::read(file).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        let whole = text.rfind('\n').map_or("", |end| &text[..end]);
        let mut times = Times::default();
        for line in whole.lines() {
            let mut words = line.split_whitespace();
            let what = words.next();
            let mut number = || words.next()?.parse::<f64>().ok();
            if let (Some(what), Some(secs), Some(units), None) = (what, number(), number(), words.next())
                && says_something(secs, units)
            {
                times.0.insert(what.to_owned(), (secs, units));
            }
        }
        times
    }

    /// The seconds one unit of `what` took.
    pub fn each(&self, what: &str) -> Option<f64> {
        self.0.get(what).map(|(secs, units)| secs / units)
    }

    /// The seconds `units` of `what` take, those beyond as many as were timed not counted: where units differ much,
    /// what a few took says nothing of many others.
    pub fn of(&self, what: &str, units: f64) -> Option<f64> {
        self.0.get(what).map(|(secs, timed)| secs / timed * units.min(*timed))
    }

    /// `units` of `what` took `secs` just now. What was known of it counts half as much from here on, or more when
    /// this was only a small part of that.
    pub fn note(&mut self, what: &str, secs: f64, units: f64) {
        if !says_something(secs, units) {
            return;
        }
        let known = self.0.entry(what.to_owned()).or_default();
        let stays = if known.1 > 0.0 { 1.0 - 0.5 * (units / known.1).min(1.0) } else { 0.0 };
        *known = (known.0 * stays + secs, known.1 * stays + units);
    }

    /// Notes each `(what, seconds, units)` of `took` in `file`.
    pub fn add(file: &Path, took: &[(&str, f64, f64)]) -> io::Result<()> {
        let mut times = Times::read(file);
        for &(what, secs, units) in took {
            times.note(what, secs, units);
        }
        times.write(file)
    }

    /// [`Self::add`] of steps that a driver does, which may have all of it from somewhere already: that says nothing of the next time. So what took less than a third
    /// of what is known is not noted, and where that was so before, what is known goes.
    pub fn take(file: &Path, took: &[(&str, f64, f64)]) -> io::Result<()> {
        let known = Times::read(file);
        for &(what, secs, units) in took {
            match known.each(what).map(|each| secs / units / each) {
                Some(slower) if slower * 3.0 < 1.0 => {}
                Some(slower) if slower > 3.0 => Times::put(file, what, secs, units)?,
                _ => Times::add(file, &[(what, secs, units)])?,
            }
        }
        Ok(())
    }

    /// Has `what` in `file` as it is now, whatever was there: for what nobody timed.
    pub fn put(file: &Path, what: &str, secs: f64, units: f64) -> io::Result<()> {
        let mut times = Times::read(file);
        times.0.remove(what);
        times.note(what, secs, units);
        times.write(file)
    }

    fn write(&self, file: &Path) -> io::Result<()> {
        let text: String =
            self.0.iter().map(|(what, (secs, units))| format!("{what} {secs:.3} {units:.0}\n")).collect();
        // (Whole or not at all: a preparation can be ended at any time.)
        let new = file.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, file)).inspect_err(|_| {
            let _ = std::fs::remove_file(&new);
        })
    }
}

/// Whether somebody can have measured that: a week at most, and an hour a unit. (A line of the file may hold anything.)
fn says_something(secs: f64, units: f64) -> bool {
    const WEEK: f64 = 7.0 * 24.0 * 3600.0;
    const EACH: f64 = 3600.0;
    let each = secs / units;
    secs > 0.0 && secs <= WEEK && units > 0.0 && each > 0.0 && each <= EACH
}

/// Seconds the PC was awake since it was started: a night asleep is no work. (An [`std::time::Instant`] counts it on
/// Windows.)
#[cfg(windows)]
pub fn awake() -> f64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryUnbiasedInterruptTime(time: *mut u64) -> i32;
    }
    let mut time = 0;
    // SAFETY: it writes the one number it is given a place for (tenths of a microsecond).
    unsafe { QueryUnbiasedInterruptTime(&mut time) };
    time as f64 / 1e7
}

/// Seconds since the first call. (An [`std::time::Instant`] leaves out a night asleep on Linux.)
#[cfg(not(windows))]
pub fn awake() -> f64 {
    static FIRST: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
    FIRST.elapsed().as_secs_f64()
}

/// How fast a step goes, and so how long the rest of it takes.
#[derive(Debug)]
pub struct Pace {
    /// The seconds a unit took before, if that is known.
    known: Option<f64>,
    /// The seconds and the work the pace is from, with one that is known: that one first, for a tenth of the step
    /// ([`Pace::TRUSTED`]), then what is measured. Older seconds count less ([`Pace::FORGETS`]).
    from: (f64, f64),
    /// The seconds and the work since it was last looked at how fast it goes: a second at least, for one dear pipeline
    /// that ends is much work in no time.
    since: (f64, f64),
    /// The seconds and the work it has gone far too fast for that pace, up to now without a stop ([`Pace::THERE`]).
    fast: (f64, f64),
    /// Whether it was looked at yet, and whether it ever went as it did before.
    looked: bool,
    fits: bool,
    /// The time and the work done of the call before, and the seconds left out ([`Pace::GAP`]).
    last: (f64, f64),
    out: f64,
    /// The time and the work done of the first call, and of each second of the last half minute.
    first: Option<(f64, f64)>,
    seen: VecDeque<(f64, f64)>,
    /// No time is known before.
    silent: f64,
}

impl Pace {
    /// A remembered pace counts as much as so many seconds of the step itself: at least, for in its first ones much is
    /// begun and little done, and at most, for one that is far too slow makes the step look long.
    const TRUSTED: (f64, f64) = (20.0, 70.0);
    /// And that of another PC.
    const OF_ANOTHER: f64 = 2.0;
    const SILENT: f64 = 10.0;
    /// After this many seconds what was measured counts a third.
    const FORGETS: f64 = 300.0;
    /// What goes so many times faster than it did was there already, from a start that was stopped or of an earlier
    /// version: no time is known while that lasts. After [`Pace::LASTS`] seconds of it, what was remembered is wrong.
    const THERE: f64 = 10.0;
    const LASTS: f64 = 30.0;
    /// So many seconds without a call are no work, whatever was between.
    const GAP: f64 = 30.0;
    /// The seconds that tell how it goes just now, and how long it takes to know a pace nobody remembers.
    const LATELY: f64 = 30.0;

    /// The pace of a step of `all` work that begins at `began` (seconds), `known`: the seconds a unit took before.
    pub fn new(known: Option<f64>, all: f64, began: f64) -> Pace {
        let known = known.filter(|known| *known > 0.0);
        let from = known.map_or((0.0, 0.0), |known| {
            let trusted = (all * known / 10.0).clamp(Self::TRUSTED.0, Self::TRUSTED.1);
            (trusted, trusted / known)
        });
        Pace {
            known,
            from,
            since: (0.0, 0.0),
            fast: (0.0, 0.0),
            looked: false,
            fits: false,
            last: (began, 0.0),
            out: 0.0,
            first: None,
            seen: VecDeque::new(),
            silent: 0.0,
        }
    }

    /// One that nobody timed on this PC: `each` is another's. It counts for a few seconds alone, in which much is begun and little done, and nothing is said in them.
    pub fn of_another(each: f64) -> Pace {
        let mut pace = Pace::new(Some(each), 0.0, 0.0);
        pace.from = (Self::OF_ANOTHER, Self::OF_ANOTHER / each);
        pace.silent = Self::SILENT;
        pace
    }

    /// The seconds `more` work takes, at `secs` with `work` done so far; none while the pace is not known.
    ///
    /// The lower of two: the pace of the step as a whole, and that of its last half minute. A list is given out with
    /// what takes long first, so its end goes faster than the whole did: in the recorded ones it was said to take twice
    /// as long as it did.
    pub fn left(&mut self, secs: f64, work: f64, more: f64) -> Option<f64> {
        let (time, done) = (secs - self.last.0, work - self.last.1);
        self.last = (secs, work);
        if time > Self::GAP {
            self.out += time;
        } else {
            self.since = (self.since.0 + time, self.since.1 + done);
        }
        let now = secs - self.out;
        let lately = self.lately(now, work);
        let whole = match self.known {
            Some(known) => self.remembered(known),
            None => self.measured(now, work),
        }?;
        (now >= self.silent).then(|| more * lately.map_or(whole, |lately| whole.min(lately)))
    }

    /// The seconds a unit takes, by what is remembered (`known`) and measured. None in the first second, nor while it
    /// has only met what was there already.
    fn remembered(&mut self, known: f64) -> Option<f64> {
        if self.since.0 >= 1.0 {
            self.went(known);
        }
        let ((secs, work), told) = if self.fast.0 > 0.0 { (self.fast, self.fits) } else { (self.from, self.looked) };
        told.then(|| secs / work)
    }

    /// Takes in what was done [`since`](Self::since), beside a pace of `known`.
    fn went(&mut self, known: f64) {
        let (time, done) = std::mem::take(&mut self.since);
        self.looked = true;
        if done * known <= time * Self::THERE {
            let stays = (-time / Self::FORGETS).exp();
            self.from = (self.from.0 * stays + time, self.from.1 * stays + done);
            self.fast = (0.0, 0.0);
            self.fits = true;
            return;
        }
        self.fast = (self.fast.0 + time, self.fast.1 + done);
        if !self.fits {
            // (What was there already is not how it goes lately either.)
            self.seen.clear();
        }
        if self.fast.0 >= Self::LASTS {
            self.from = std::mem::take(&mut self.fast);
            self.known = Some(self.from.0 / self.from.1);
        }
    }

    /// The seconds a unit took since the first call; none in the first half minute: a few pipelines made while the
    /// processes start said days.
    fn measured(&mut self, now: f64, work: f64) -> Option<f64> {
        let first = *self.first.get_or_insert((now, work));
        let (time, done) = (now - first.0, work - first.1);
        (time >= Self::LATELY && done > 0.0).then(|| time / done)
    }

    /// The seconds a unit took in the last half minute, once there was one.
    fn lately(&mut self, now: f64, work: f64) -> Option<f64> {
        if self.seen.back().is_none_or(|(then, _)| now - then >= 1.0) {
            self.seen.push_back((now, work));
        }
        while self.seen.get(1).is_some_and(|(then, _)| now - then >= Self::LATELY) {
            self.seen.pop_front();
        }
        let &(then, before) = self.seen.front()?;
        let (time, done) = (now - then, work - before);
        (time >= Self::LATELY && done > 0.0).then(|| time / done)
    }
}

/// The time left as it is said: it goes down with the clock and moves to a new estimate a little at a time, whatever
/// step that comes from, so that it never jumps. Once there is one it goes on, estimate or not.
#[derive(Debug, Default)]
pub struct Countdown {
    /// When it was said last (seconds), and what.
    said: Option<(f64, f64)>,
}

impl Countdown {
    /// It moves to a lower estimate in about this many seconds, and to a higher one: the end of a step comes faster
    /// than the estimates before it said, and behind them by 20 s it said 106 s where 62 were left.
    const EASE: (f64, f64) = (5.0, 20.0);
    /// The most it says: a hundred hours.
    pub const MOST: f64 = 359_999.0;

    /// The seconds to say at `secs` for an estimate of `left`, or without one just now. 0 when there never was one,
    /// else 1 at least.
    pub fn say(&mut self, secs: f64, left: Option<f64>) -> f64 {
        let left = left.map(|left| left.min(Self::MOST));
        let now = match (self.said, left) {
            (None, None) => return 0.0,
            (None, Some(left)) => left,
            (Some((then, said)), left) => {
                let since = (secs - then).max(0.0);
                let said = (said - since).max(0.0);
                let left = left.unwrap_or(said);
                let ease = if left < said { Self::EASE.0 } else { Self::EASE.1 };
                // (A quarter of the way at most: after a step that said nothing for long it would be a jump.)
                said + (left - said) * (since / ease).min(0.25)
            }
        };
        self.said = Some((secs, now));
        now.max(1.0)
    }

    /// Nobody knows how long the rest takes any more: nothing is said until there is another estimate.
    pub fn forget(&mut self) {
        self.said = None;
    }
}

#[cfg(test)]
mod tests;
