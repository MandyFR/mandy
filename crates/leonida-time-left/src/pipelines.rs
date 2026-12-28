//! The time left of a precompile: pipelines made by processes that take a few each, one after another.

use crate::{Times, step};

/// What a precompile has to make, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pipelines {
    /// The pipelines earlier runs drew with (`early-pipelines.txt`), and the others.
    pub drawn: usize,
    pub others: usize,
    /// So many processes at once, each for so many pipelines.
    pub at_once: usize,
    pub each: usize,
}

/// The pipelines of a precompile that take about the same time: how many there are, how many are made, and how long
/// the last ones took.
#[derive(Clone, Copy, Debug, Default)]
struct Alike {
    all: usize,
    made: usize,
    /// Milliseconds those made took, together.
    took: f64,
    /// How many of those made `ms` is from.
    timed: usize,
    ms: f64,
}

/// The work left of a precompile, in time of its processes: what the pipelines take and what starting the processes
/// takes.
///
/// The pipelines earlier runs drew with, made first, take longer than the others, and by how much depends on the PC
/// (7.5 times on an RTX 4070 Laptop, 3.6 to 14 on an RTX 5090). Their pace given to all the others said three hours for
/// a precompile of 28 min. So each kind has its own time, measured here (`warm.rs` `sampled` has some of the others made
/// among the first).
///
/// The first others say nothing of the rest: every program is new to the driver then. In a whole first precompile on an
/// RTX 4070 Laptop (61,399 pipelines in 20 min) the first 40 took 11 to 16 times what those around the 2,000th did, those
/// around the 120th 5 times, around the 240th 2.2 and around the 800th 1.4; taken as they are, they said 222 min, and 45
/// hours on a PC that makes four at once. So the first ones are left out, and the next count for less
/// ([`WorkLeft::cold`]).
///
/// The processes' starts count apart. After an update of the translation 91,462 pipelines (half of them in 17 ms or
/// less) took 728 s in 16 processes at once, and only 4,706 s of the processes' 11,650 were the pipelines': the rest
/// went into starting 2,287 processes, 3 s each. Going by the pipelines' own time said 3 min where 11 were left.
#[derive(Debug, Default)]
pub struct WorkLeft {
    drawn: Alike,
    others: Alike,
    at_once: usize,
    each: usize,
    /// When the first process was started (seconds).
    began: f64,
    /// The processes that run, and the seconds all of them ran, those that run counted as if they had begun at 0.
    running: usize,
    ran: f64,
    /// The processes that ended, and the milliseconds of theirs that were not their pipelines'.
    ended: usize,
    starts: f64,
    /// The milliseconds a process's start took at earlier precompiles, if any was timed.
    start: Option<f64>,
}

impl WorkLeft {
    /// The fewest drawn before that are timed before their time is known, and the fewest others: a few of these take a
    /// hundred times longer than most, so it takes many to know what they take together (fewer, a twentieth, when there
    /// are few).
    const DRAWN_KNOWN: usize = 40;
    const OTHERS_KNOWN: usize = 240;
    /// No pipeline takes longer (milliseconds; `warm.rs` ends a process that is silent for so long): the PC slept.
    const LONGEST: f64 = 180_000.0;
    /// How many of the last ones a kind's time follows.
    const FOLLOWS: usize = 1000;
    /// How many are made before the others are timed (a tenth at most).
    const COLD: usize = 160;
    /// So many of the others among the first are enough for their time to be known in whatever order they end: those that
    /// are timed, and as many as may be made before any is.
    pub const SAMPLE: usize = Self::COLD + Self::OTHERS_KNOWN;
    /// A precompile of at least this many begins with programs new to the driver. (Fewer come with an update of the
    /// list or of the translation: 1,498 of them went at one pace from the first on.)
    const WHOLE: usize = 10_000;
    /// The others take less and less time as a precompile goes on, more of their programs being compiled already: over
    /// a whole one they took 0.83 of what the first of them did on an RTX 4070 Laptop, 0.80 on an RTX 5090 and 0.47 on
    /// an RTX 4060. So all of them are taken for this much less than the last ones made, and those left for less as
    /// they are fewer.
    const QUICKENS: f64 = 0.25;
    /// With nothing remembered, no time is known in the first seconds.
    const SETTLES: f64 = 15.0;
    /// A remembered start counts as much as those of this many processes.
    const STARTS_TRUSTED: f64 = 16.0;

    /// The work of `of`, its first process started at `began` (seconds); `times`: what earlier ones took.
    pub fn new(of: Pipelines, began: f64, times: &Times) -> Self {
        let start = times.each(step::STARTS).map(|secs| secs * 1000.0);
        // (What is remembered of them counts as if as many had just been made as a kind's time follows.)
        let kind = |all: usize, step, quickens: f64| {
            let Some(secs) = times.of(step, all as f64) else { return Alike { all, ..Alike::default() } };
            let ms = secs * 1000.0 / all.max(1) as f64 / (1.0 - quickens);
            Alike { all, timed: Self::FOLLOWS, ms, ..Alike::default() }
        };
        Self {
            drawn: kind(of.drawn, step::DRAWN, 0.0),
            others: kind(of.others, step::OTHERS, Self::QUICKENS),
            at_once: of.at_once.min((of.drawn + of.others).div_ceil(of.each.max(1))),
            each: of.each.max(1),
            began,
            start,
            ..Self::default()
        }
    }

    /// How many times longer one of the others takes, made after `before` pipelines, than once the driver knows most of
    /// the programs: drawn through the times above.
    fn cold(before: usize) -> f64 {
        1.0 + 10.0 / (1.0 + (before as f64 / 70.0).powf(1.5))
    }

    /// A pipeline (`drawn`: an earlier run drew with it) made in `ms`.
    pub fn made(&mut self, drawn: bool, ms: f64) {
        let (all, before) = (self.drawn.all + self.others.all, self.drawn.made + self.others.made);
        let kind = if drawn { &mut self.drawn } else { &mut self.others };
        kind.made += 1;
        if ms > Self::LONGEST {
            return;
        }
        kind.took += ms;
        if !drawn && before < Self::COLD.min(all / 10) {
            return;
        }
        let ms = if drawn || all < Self::WHOLE { ms } else { ms / Self::cold(before) };
        kind.timed += 1;
        kind.ms += (ms - kind.ms) / kind.timed.min(Self::FOLLOWS) as f64;
    }

    /// A process is started at `secs`.
    pub fn begins(&mut self, secs: f64) {
        self.running += 1;
        self.ran -= secs;
    }

    /// One has ended at `secs`; `start`: the milliseconds it ran beside those of the pipelines it made.
    pub fn ends(&mut self, secs: f64, start: f64) {
        self.running = self.running.saturating_sub(1);
        self.ran += secs;
        self.ended += 1;
        self.starts += start.max(0.0);
    }

    /// So many processes ran at once until `secs`: fewer than asked while the PC is short of memory.
    fn at_once(&self, secs: f64) -> f64 {
        let (asked, since) = (self.at_once.max(1) as f64, secs - self.began);
        if since < Self::SETTLES { asked } else { ((self.ran + self.running as f64 * secs) / since).clamp(1.0, asked) }
    }

    /// The seconds left at `secs`; none while a kind with some left has too few made to tell.
    pub fn left(&self, secs: f64) -> Option<f64> {
        let of = |kind: &Alike, known: usize, quickens: f64| match kind.all.saturating_sub(kind.made) {
            0 => Some(0.0),
            // (With a start remembered, a kind nobody timed counts for its processes alone until it is measured.)
            _ if kind.timed < known && self.start.is_none() => None,
            left => Some(left as f64 * kind.ms * (1.0 - quickens * left as f64 / kind.all as f64)),
        };
        let to_make = (self.drawn.all + self.others.all).saturating_sub(self.drawn.made + self.others.made);
        if to_make > 0 && self.start.is_none() && secs - self.began < Self::SETTLES {
            return None;
        }
        let others_known = Self::OTHERS_KNOWN.min(self.others.all / 20).max(20);
        let pipelines = of(&self.drawn, Self::DRAWN_KNOWN, 0.0)? + of(&self.others, others_known, Self::QUICKENS)?;
        let (before, trusted) = self.start.map_or((0.0, 0.0), |start| (start, Self::STARTS_TRUSTED));
        let start = (before * trusted + self.starts) / (trusted + self.ended as f64).max(1.0);
        // (One that runs has begun but not made all of its own: it counts for what it still has to make.)
        let starts = start * to_make as f64 / self.each as f64;
        Some((pipelines + starts) / 1000.0 / self.at_once(secs))
    }

    /// What it took, for [`Times`]: (step, seconds of a process, how many). Nothing when it was a small one: a handful of
    /// pipelines the game met, in one process, do not tell what a list takes.
    pub fn took(&self) -> Vec<(&'static str, f64, f64)> {
        if self.drawn.made + self.others.made < Self::FOLLOWS {
            return Vec::new();
        }
        let of = |step, kind: &Alike| (step, kind.took / 1000.0, kind.made as f64);
        vec![
            of(step::DRAWN, &self.drawn),
            of(step::OTHERS, &self.others),
            (step::STARTS, self.starts / 1000.0, self.ended as f64),
        ]
    }
}

#[cfg(test)]
#[path = "pipelines_tests.rs"]
mod tests;
