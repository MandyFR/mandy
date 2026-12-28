//! "Recommended for your PC", measured: which settings to try next while the player stands still in the game, and what
//! the measures say. Both engines play it ([`Tuner`]), and show the answer with the words of here ([`said`]).
//!
//! Nothing here knows a clock, a card or a file. The engine calls [`Tuner::look`] some ten times a second with what it
//! saw since the last call ([`Seen`]) and does what it is told: a setup is put in front of the player's settings, never
//! into their file, and what is proposed in the end is written on the player's yes alone.
//!
//! How a doubtful answer is kept out:
//! - the player's own settings are measured again after every two others, and each gain is taken against its two
//!   neighbours: a scene that slowly changes cancels out, and one that jumps begins the run anew, once;
//! - a measure in which shaders were made, or whose second half draws something else, does not count and is made again;
//! - what is proposed was measured together, twice, each time beside the player's own;
//! - the slowest frames count as well as the mean: more frames that come less evenly are not proposed;
//! - with the card's memory full nothing that needs more is tried.
//!
//! Ray tracing is never turned off, nor is the light of the rays put at its least ([`LADDERS`]).
//!
//! The idea and the first form of the ladders and of the way back are another port's (origin: native/NOTICE.md).

use crate::settings::{SETTINGS, Setting};
use leonida_core::i18n::{format, text};

/// What can be tried, with its values from the best picture down. `raise`: a better picture is tried as well where the
/// PC has speed left.
struct Ladder {
    key: &'static str,
    raise: bool,
    /// A value, and what the picture loses with it: judged, not measured, and only used to put one before the other.
    steps: &'static [(f64, u32)],
}

const LADDERS: &[Ladder] = &[
    Ladder { key: "upscaler_mode", raise: true, steps: &[(1.0, 0), (0.77, 1), (2.0 / 3.0, 2), (0.58, 4), (0.5, 6)] },
    Ladder { key: "object_detail_distance", raise: true, steps: &[(1.0, 0), (0.75, 2), (0.5, 5)] },
    Ladder { key: "global_illumination_quality", raise: false, steps: &[(2.0, 0), (1.0, 3)] },
    Ladder { key: "directional_shadow_quality", raise: false, steps: &[(2.0, 0), (1.0, 2)] },
];

/// The options a run may try, by their keys.
pub fn keys() -> impl Iterator<Item = &'static str> {
    LADDERS.iter().map(|l| l.key)
}

/// A value of an option in a run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rung {
    /// As the settings file has it; `default` for the player's own where none was chosen.
    pub value: &'static str,
    /// The work it leaves, as a share.
    work: f64,
    loss: u32,
}

/// An option with the values that can be tried here, the player's own among them.
#[derive(Clone, Debug, PartialEq)]
pub struct Lever {
    pub key: &'static str,
    pub rungs: Vec<Rung>,
    /// Which of them is the player's.
    pub own: usize,
    /// The player chose it, rather than leaving it as it was.
    pub chosen: bool,
}

fn work(key: &str, value: f64) -> f64 {
    match key {
        // (Pixels.)
        "upscaler_mode" => value * value,
        "object_detail_distance" => value,
        _ => (value + 1.0) / 3.0,
    }
}

impl Lever {
    /// The option `key`, which has the value `runs` now; `wanted`: the choice the player made, if any. None where there
    /// is nothing to try beside it.
    pub fn of(key: &'static str, wanted: Option<&'static str>, runs: f64) -> Option<Lever> {
        const SAME: f64 = 0.005;
        let ladder = LADDERS.iter().find(|l| l.key == key)?;
        let def: &Setting = SETTINGS.iter().find(|s| s.key == key)?;
        let is_own = |value: f64| (value - runs).abs() < SAME;
        let choice = |value: f64| def.choices.iter().find(|c| (c.value - value).abs() < SAME).map(|c| c.text);
        let mut rungs: Vec<(f64, Rung)> = ladder
            .steps
            .iter()
            .filter(|(value, _)| !is_own(*value) && (ladder.raise || *value < runs))
            .filter_map(|&(value, loss)| Some((value, Rung { value: choice(value)?, work: work(key, value), loss })))
            .collect();
        // (Between two steps it loses what the lower one does; under the last, more than that.)
        let loss = ladder.steps.iter().find(|(value, _)| runs >= value - SAME);
        let loss = loss.map_or_else(|| ladder.steps.last().map_or(0, |s| s.1 + 4), |s| s.1);
        rungs.push((runs, Rung { value: wanted.unwrap_or("default"), work: work(key, runs), loss }));
        rungs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let own = rungs.iter().position(|(value, _)| *value == runs)?;
        let rungs: Vec<Rung> = rungs.into_iter().map(|(_, rung)| rung).collect();
        (rungs.len() > 1).then_some(Lever { key, rungs, own, chosen: wanted.is_some() })
    }

    fn lowest(&self) -> usize {
        self.rungs.len() - 1
    }
}

/// A rung of each lever.
pub type Setup = Vec<usize>;

/// Why a measure does not count, or a run has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsure {
    ShadersMade,
    SceneMoved,
    TooFewFrames,
    NoTime,
}

/// What came of one setup.
#[derive(Clone, Debug, PartialEq)]
struct Trial {
    setup: Setup,
    /// Its middle, in seconds from the start of the run.
    at: f64,
    /// The mean time of a frame without the hitches (ms), and the time 99 of 100 frames stay under.
    ms: f64,
    p99: f64,
    draws: f64,
    /// The card's memory in use over its budget.
    memory: Option<f64>,
    spoiled: Option<Unsure>,
    /// The game did not take it: there is nothing to measure.
    refused: bool,
}

/// What is asked of a run.
#[derive(Clone, Debug)]
pub struct Ask {
    pub levers: Vec<Lever>,
    /// What holds the game's own frames now, if anything (the frame limit, V-Sync).
    pub cap: Option<f64>,
}

/// The frames a second a run aims at, of the game's own; a lower cap goes before it.
const TARGET: f64 = 60.0;
/// Under this share a difference is none.
const SAME: f64 = 0.04;
/// Two measures of the player's settings further apart than this: the scene changed.
const MOVED: f64 = 0.06;
/// The same for the draws of a frame, within one measure too.
const DRAWS: f64 = 0.10;
/// Over the target by this much before it counts as held.
const MARGIN: f64 = 0.05;
/// Where the target stays out of reach, the picture is only given for this much.
const WORTH: f64 = 0.10;
/// The slowest frames may become this much slower with a proposal, no more.
const UNEVEN: f64 = 1.25;
/// The slowest hundredth of the frames of a better picture, against the target's frame time.
const SLOW: f64 = 1.6;
/// The card's memory is tight from here on.
const TIGHT: f64 = 0.90;
/// Setups between two measures of the player's own.
const BETWEEN: usize = 2;
/// Better pictures tried.
const RAISES: usize = 3;
/// Spoiled measures a run may have.
const SPOILED: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Card,
    Processor,
    Neither,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// More frames, with a less fine picture.
    Faster,
    /// A better picture, and the target is still held.
    Finer,
    /// The player's settings are right as they are.
    Already,
    NothingHelps,
    /// It would be faster, and less even.
    Uneven,
    DontKnow(Unsure),
}

/// Frames a second: on average, and for the slowest one in a hundred.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rate {
    pub fps: f64,
    pub low: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub outcome: Outcome,
    /// The player's own where nothing is proposed.
    pub pick: Setup,
    pub limit: Limit,
    pub before: Option<Rate>,
    pub after: Option<Rate>,
    /// Fewer than the target even so.
    pub short: bool,
    pub memory_tight: bool,
    /// For each lever what its lowest value gained by itself, as a logarithm; none where it was not tried.
    gains: Vec<Option<f64>>,
}

impl Verdict {
    /// One with nothing known beside its rates, as a test of a menu needs it.
    #[doc(hidden)]
    pub fn made(outcome: Outcome, pick: Setup, before: Option<Rate>, after: Option<Rate>) -> Verdict {
        let gains = vec![None; pick.len()];
        Verdict { outcome, pick, limit: Limit::Unknown, before, after, short: false, memory_tight: false, gains }
    }
}

/// How many times faster `now` is than `was`, as a logarithm: near the share for small ones.
fn gain(was: f64, now: f64) -> f64 {
    (was / now).ln()
}

#[derive(Clone, Debug, PartialEq)]
enum Step {
    Try(Setup),
    Done(Verdict),
}

impl Ask {
    fn own(&self) -> Setup {
        self.levers.iter().map(|l| l.own).collect()
    }

    fn loss(&self, setup: &Setup) -> u32 {
        self.levers.iter().zip(setup).map(|(l, &r)| l.rungs[r].loss).sum()
    }

    fn target(&self) -> f64 {
        self.cap.map_or(TARGET, |cap| cap.min(TARGET))
    }

    /// The most time a frame may take on average.
    fn goal_ms(&self) -> f64 {
        let held = TARGET * (1.0 + MARGIN);
        1000.0 / self.cap.map_or(held, |cap| (0.97 * cap).min(held))
    }

    /// The same, for one that is left alone: the margin is not worth a less fine picture.
    fn reached(&self, ms: f64) -> bool {
        ms <= (1000.0 / (0.98 * self.target())).max(self.goal_ms())
    }

    /// Good enough to spend speed on the picture.
    fn holds(&self, t: &Trial) -> bool {
        !t.refused && t.ms <= self.goal_ms() && t.p99 <= SLOW * 1000.0 / self.target() && t.memory.is_none_or(|m| m < TIGHT)
    }

    /// The player's settings but for the lowest value of lever `i`; none where there is nothing below.
    fn probe(&self, i: usize) -> Option<Setup> {
        let mut setup = self.own();
        let lowest = self.levers[i].lowest();
        (setup[i] < lowest).then(|| {
            setup[i] = lowest;
            setup
        })
    }

    /// All setups from the player's down.
    fn below(&self) -> Vec<Setup> {
        self.levers.iter().fold(vec![Vec::new()], |all, lever| {
            all.into_iter()
                .flat_map(|head: Setup| {
                    (lever.own..lever.rungs.len()).map(move |r| {
                        let mut setup = head.clone();
                        setup.push(r);
                        setup
                    })
                })
                .collect()
        })
    }

    /// The gain expected of `setup`: of each lever by itself, by the work it leaves between the player's and the lowest.
    fn guess(&self, gains: &[Option<f64>], setup: &Setup) -> f64 {
        let part = |i: usize| {
            let lever = &self.levers[i];
            let (top, end) = (lever.rungs[lever.own].work, lever.rungs[lever.lowest()].work);
            if top - end > 0.0 { (top - lever.rungs[setup[i]].work) / (top - end) } else { 0.0 }
        };
        gains.iter().enumerate().map(|(i, g)| g.unwrap_or(0.0).max(0.0) * part(i)).sum()
    }

    /// The best picture that is expected to reach the goal from `ms`, else the best among the fastest. `short`: how much
    /// less than guessed the last pick gained. A lever that gained nothing stays as the player has it.
    fn choose(&self, gains: &[Option<f64>], same: f64, ms: f64, short: f64) -> Option<Setup> {
        let helps = |s: &Setup| s.iter().enumerate().all(|(i, &r)| r == self.levers[i].own || gains[i].is_some_and(|g| g >= same));
        let mut ways: Vec<(Setup, f64)> = self.below().into_iter().filter(helps).map(|s| (self.guess(gains, &s) * short, s)).map(|(g, s)| (s, g)).collect();
        ways.sort_by_key(|(s, _)| self.loss(s));
        let own = self.own();
        if let Some((s, _)) = ways.iter().find(|(s, g)| *s != own && *g >= same && ms * (-g).exp() <= self.goal_ms()) {
            return Some(s.clone());
        }
        let most = ways.iter().map(|w| w.1).fold(0.0, f64::max);
        ways.into_iter().find(|(s, g)| *s != own && most - g < SAME && *g >= WORTH).map(|(s, _)| s)
    }
}

/// The measures that count for one scene, and how often it changed.
struct Kept<'a> {
    trials: Vec<&'a Trial>,
    moves: usize,
}

fn kept<'a>(own: &Setup, all: &'a [Trial]) -> Kept<'a> {
    let mut kept = Kept { trials: Vec::new(), moves: 0 };
    for t in all.iter().filter(|t| t.spoiled.is_none()) {
        let before = (t.setup == *own).then(|| kept.trials.iter().rev().find(|o| o.setup == *own)).flatten();
        if before.is_some_and(|o| gain(o.ms, t.ms).abs() > MOVED || gain(o.draws.max(1.0), t.draws.max(1.0)).abs() > DRAWS) {
            // (From here on it is another place: what was measured before says nothing of it.)
            kept.trials.clear();
            kept.moves += 1;
        }
        kept.trials.push(t);
    }
    kept
}

/// What the player's settings took at the time of measure `i`, between the two of them beside it.
fn beside(own: &Setup, run: &[&Trial], i: usize) -> f64 {
    let before = run[..i].iter().rev().find(|t| t.setup == *own);
    let after = run[i..].iter().find(|t| t.setup == *own);
    match (before, after) {
        (Some(a), Some(z)) => {
            let k = ((run[i].at - a.at) / (z.at - a.at).max(1e-3)).clamp(0.0, 1.0);
            (a.ms.ln() * (1.0 - k) + z.ms.ln() * k).exp()
        }
        (Some(one), None) | (None, Some(one)) => one.ms,
        (None, None) => run[i].ms,
    }
}

fn mean(all: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, n) = all.fold((0.0, 0), |(sum, n), v| (sum + v, n + 1));
    (n > 0).then(|| sum / f64::from(n))
}

/// The rate of all measures of `setup` together.
fn rate(run: &[&Trial], setup: &Setup) -> Option<Rate> {
    let of = |what: fn(&Trial) -> f64| mean(run.iter().filter(|t| t.setup == *setup && !t.refused).map(|t| what(t)));
    Some(Rate { fps: 1000.0 / of(|t| t.ms)?, low: 1000.0 / of(|t| t.p99)? })
}

/// What to do after the measures `all`, in the order they were made.
fn next(ask: &Ask, all: &[Trial]) -> Step {
    let own = ask.own();
    let Kept { trials: run, moves } = kept(&own, all);
    let tight = run.iter().any(|t| t.setup == own && t.memory.is_some_and(|m| m >= TIGHT));
    let stays = |outcome, limit, gains: Vec<Option<f64>>| {
        let now = rate(&run, &own);
        let short = now.is_some_and(|r| !ask.reached(1000.0 / r.fps));
        Step::Done(Verdict { outcome, pick: own.clone(), limit, before: now, after: now, short, memory_tight: tight, gains })
    };
    let nothing = || vec![None; ask.levers.len()];
    if moves > 1 {
        return stays(Outcome::DontKnow(Unsure::SceneMoved), Limit::Unknown, nothing());
    }
    if let Some((last, why)) = all.last().and_then(|t| Some((t, t.spoiled?))) {
        let bad = all.iter().filter(|t| t.spoiled.is_some()).count();
        return if bad > SPOILED { stays(Outcome::DontKnow(why), Limit::Unknown, nothing()) } else { Step::Try(last.setup.clone()) };
    }
    let Some(first) = run.first() else { return Step::Try(own) };
    let seen = |s: &Setup| run.iter().position(|t| t.setup == *s);
    if ask.reached(first.ms) {
        return raise(ask, &own, &run, stays);
    }
    let since_own = run.iter().rev().take_while(|t| t.setup != own).filter(|t| !t.refused).count();
    let at_own = run.last().is_some_and(|t| t.setup == own);
    let probes: Vec<(usize, Setup)> = (0..ask.levers.len()).filter_map(|i| Some((i, ask.probe(i)?))).collect();
    if let Some((_, probe)) = probes.iter().find(|(_, p)| seen(p).is_none()) {
        return Step::Try(if since_own >= BETWEEN { own } else { probe.clone() });
    }
    // Everything by itself was measured: up to the player's own after them, what follows is the check.
    let last = probes.iter().filter_map(|(_, p)| seen(p)).max();
    let Some(end) = last.map_or(Some(0), |last| run[last..].iter().position(|t| t.setup == own).map(|n| last + n)) else {
        return Step::Try(own);
    };
    let singles = &run[..=end];
    let owns: Vec<&&Trial> = singles.iter().filter(|t| t.setup == own).collect();
    let noise = owns.windows(2).map(|w| gain(w[0].ms, w[1].ms).abs()).fold(0.0, f64::max);
    let same = SAME.max(1.5 * noise);
    let mut gains = nothing();
    for (i, probe) in &probes {
        gains[*i] = seen(probe).filter(|&at| !run[at].refused).map(|at| gain(beside(&own, singles, at), run[at].ms));
    }
    let of = |key: &str| ask.levers.iter().position(|l| l.key == key).and_then(|i| gains[i]);
    let limit = match (of("upscaler_mode"), of("object_detail_distance")) {
        (Some(pixels), _) if pixels >= same => Limit::Card,
        (Some(_), Some(objects)) if objects >= same => Limit::Processor,
        (Some(_), Some(_)) => Limit::Neither,
        _ => Limit::Unknown,
    };
    let was = run[end].ms;
    let Some(mut pick) = ask.choose(&gains, same, was, 1.0) else { return stays(Outcome::NothingHelps, limit, gains) };
    // The checks: the pick between two of the player's own, twice.
    let checks = |pick: &Setup| -> Vec<usize> { (end + 1..run.len()).filter(|&i| run[i].setup == *pick).collect() };
    if let Some(&at) = checks(&pick).first()
        && run[at].ms > ask.goal_ms()
    {
        // (Two that both take load off the same side gain less together than each did alone.)
        // (By the player's own before it alone, so that the answer stays the same once there is one after it.)
        let short = (gain(beside(&own, &run[..=at], at), run[at].ms) / ask.guess(&gains, &pick)).clamp(0.2, 1.0);
        if let Some(lower) = ask.choose(&gains, same, was, short).filter(|lower| ask.loss(lower) > ask.loss(&pick)) {
            pick = lower;
        }
    }
    let done = checks(&pick);
    if run[end + 1..].iter().any(|t| t.setup == pick && t.refused) {
        return stays(Outcome::NothingHelps, limit, gains);
    }
    if !at_own {
        return Step::Try(own);
    }
    if done.len() < 2 {
        return Step::Try(pick);
    }
    let gained: Vec<f64> = done.iter().map(|&at| gain(beside(&own, &run, at), run[at].ms)).collect();
    let least = gained.iter().copied().fold(f64::MAX, f64::min);
    let (Some(before), Some(after)) = (rate(&run, &own), rate(&run[end + 1..], &pick)) else {
        return stays(Outcome::NothingHelps, limit, gains);
    };
    let short = !ask.reached(1000.0 / after.fps);
    if least < same || short && least < WORTH {
        return stays(Outcome::NothingHelps, limit, gains);
    }
    if before.low / after.low > UNEVEN {
        return stays(Outcome::Uneven, limit, gains);
    }
    Step::Done(Verdict { outcome: Outcome::Faster, pick, limit, before: Some(before), after: Some(after), short, memory_tight: tight, gains })
}

/// The target is held: one step of better picture at a time, as long as it still is, and the last that held it again.
fn raise(ask: &Ask, own: &Setup, run: &[&Trial], stays: impl Fn(Outcome, Limit, Vec<Option<f64>>) -> Step) -> Step {
    let nothing = || vec![None; ask.levers.len()];
    let already = || stays(Outcome::Already, Limit::Unknown, nothing());
    if !ask.holds(run[0]) {
        return already();
    }
    let seen = |s: &Setup| run.iter().find(|t| t.setup == *s);
    let tried = run.iter().map(|t| &t.setup).filter(|s| *s != own).fold(Vec::new(), |mut all: Vec<&Setup>, s| {
        if !all.contains(&s) {
            all.push(s);
        }
        all
    });
    let mut best = own.clone();
    for i in 0..ask.levers.len() {
        while best[i] > 0 {
            let mut finer = best.clone();
            finer[i] -= 1;
            // (More than the game's own distance is no better picture by the losses.)
            if ask.loss(&finer) >= ask.loss(&best) {
                break;
            }
            match seen(&finer) {
                None if tried.len() >= RAISES => break,
                None => return Step::Try(finer),
                Some(t) if ask.holds(t) => best = finer,
                Some(_) => break,
            }
        }
    }
    if best == *own {
        return already();
    }
    let checks: Vec<&&Trial> = run.iter().filter(|t| t.setup == best).collect();
    if checks.len() < 2 {
        let at_own = run.last().is_some_and(|t| t.setup == *own);
        return Step::Try(if at_own { best } else { own.clone() });
    }
    if !checks.iter().all(|t| ask.holds(t)) {
        return already();
    }
    Step::Done(Verdict {
        outcome: Outcome::Finer,
        limit: Limit::Unknown,
        before: rate(run, own),
        after: rate(run, &best),
        pick: best,
        short: false,
        memory_tight: false,
        gains: nothing(),
    })
}

// ---- The run ----------------------------------------------------------------------------------

/// What the game shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The world, with the player in it.
    World,
    /// A menu, a cutscene, a loading screen.
    Elsewhere,
}

/// What an engine saw since the last look.
#[derive(Clone, Copy, Debug)]
pub struct Seen<'a> {
    /// Seconds, from any beginning.
    pub now: f64,
    /// How long each of the game's own frames took that ended since, in ms.
    pub frames: &'a [f32],
    /// The draws of them all.
    pub draws: u64,
    pub place: Place,
    /// The game's window is in front.
    pub front: bool,
    /// What was put last is not in force yet.
    pub changing: bool,
    /// It will not be: the card has no room for it, say.
    pub refused: bool,
    /// Shaders are being made that the picture waits for.
    pub making: bool,
    /// The card's memory in use, and its budget.
    pub memory: Option<(u64, u64)>,
}

/// Why a run ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Cancelled,
    /// A menu, a cutscene or a loading screen came.
    Elsewhere,
    Focus,
    /// Nothing was drawn.
    Stuck,
    /// The game did not go back to the player's settings in time.
    NotTaken,
}

impl Stop {
    /// The key of what the player is told.
    pub fn key(self) -> &'static str {
        match self {
            Stop::Cancelled => "tune.stop.cancelled",
            Stop::Elsewhere => "tune.stop.elsewhere",
            Stop::Focus => "tune.stop.focus",
            Stop::Stuck | Stop::NotTaken => "tune.stop.stuck",
        }
    }
}

/// What the engine is to do now.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Nothing,
    /// These options have these values from now on, in front of the player's (`default`: as if none were chosen); the
    /// others of the run are the player's again.
    Put(Vec<(&'static str, &'static str)>),
    /// It is over, and the player's settings are to be in force again.
    Done(Result<Verdict, Stop>),
}

const COUNTDOWN: f64 = 5.0;
/// Seconds after a change that are not looked at.
const AFTER: f64 = 2.0;
/// Level: three seconds and the three before them no further apart than this.
const LEVEL: f64 = 0.05;
/// (With the recording after it less than the half minute after which the game's idle camera comes: [`Tuner::stick`].)
const SETTLED: f64 = 15.0;
const TAKEN: f64 = 20.0;
const RECORD: f64 = 8.0;
/// A frame of the least that is waited for.
const STUCK: f64 = 8.0;
const LEAST: usize = 60;
/// The whole run at most.
const BUDGET: f64 = 300.0;
/// What a measure takes with its settling, about: for the words alone.
const EACH: f64 = 17.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Countdown,
    Taking,
    Settling,
    Recording,
}

/// How far a run is, for the words on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Told {
    /// Seconds until it begins; 0: it has.
    pub starts_in: u32,
    pub nth: usize,
    pub minutes_left: u32,
}

pub struct Tuner {
    ask: Ask,
    trials: Vec<Trial>,
    now: Setup,
    phase: Phase,
    began: Option<f64>,
    /// When the phase did.
    since: f64,
    last_frame: f64,
    frames: Vec<f32>,
    /// Seconds of the recording, and the draws and frames of each look.
    draws: Vec<(f64, u64, usize)>,
    made: bool,
    memory: Option<f64>,
    over: bool,
}

fn measures(levers: &[Lever]) -> f64 {
    let probes = levers.iter().filter(|l| l.own < l.lowest()).count();
    // (The player's own first, and after every two; then the pick twice, each time followed by it.)
    1.0 + probes as f64 + probes.div_ceil(BETWEEN) as f64 + 4.0
}

fn minutes(seconds: f64) -> u32 {
    (seconds / 60.0).ceil().max(1.0) as u32
}

/// How long a run takes, about, in minutes.
pub fn length(levers: &[Lever]) -> u32 {
    minutes(COUNTDOWN + EACH * measures(levers))
}

impl Tuner {
    pub fn new(ask: Ask) -> Tuner {
        Tuner {
            now: ask.own(),
            ask,
            trials: Vec::new(),
            phase: Phase::Countdown,
            began: None,
            since: 0.0,
            last_frame: 0.0,
            frames: Vec::new(),
            draws: Vec::new(),
            made: false,
            memory: None,
            over: false,
        }
    }

    pub fn told(&self, now: f64) -> Told {
        let gone = self.began.map_or(0.0, |began| now - began);
        let starts_in = if self.phase == Phase::Countdown { (COUNTDOWN - gone).ceil().max(1.0) as u32 } else { 0 };
        let left = (measures(&self.ask.levers) - self.trials.len() as f64).max(1.0) * EACH;
        Told { starts_in, nth: self.trials.len() + 1, minutes_left: minutes(left) }
    }

    fn goes(&mut self, phase: Phase, now: f64) {
        (self.phase, self.since) = (phase, now);
        self.frames.clear();
        self.draws.clear();
        (self.made, self.memory) = (false, None);
    }

    fn ends(&mut self, with: Result<Verdict, Stop>) -> Do {
        self.over = true;
        Do::Done(with)
    }

    pub fn look(&mut self, seen: &Seen) -> Do {
        let now = seen.now;
        if self.over {
            return Do::Nothing;
        }
        let began = *self.began.get_or_insert(now);
        if began == now {
            (self.since, self.last_frame) = (now, now);
        }
        if !seen.front {
            return self.ends(Err(Stop::Focus));
        }
        // (Right after a frame reset the game may say that it loads.)
        let fresh = self.phase == Phase::Taking || self.phase == Phase::Settling && now - self.since < AFTER;
        if seen.place == Place::Elsewhere && !fresh && !(self.phase == Phase::Countdown && now - began < 1.0) {
            return self.ends(Err(Stop::Elsewhere));
        }
        if !seen.frames.is_empty() || fresh {
            self.last_frame = now;
        }
        if now - self.last_frame > STUCK {
            return self.ends(Err(Stop::Stuck));
        }
        match self.phase {
            Phase::Countdown if now - began >= COUNTDOWN => self.step(now),
            Phase::Countdown => Do::Nothing,
            Phase::Taking => {
                let refused = seen.refused || now - self.since > TAKEN;
                if refused && self.now == self.ask.own() {
                    return self.ends(Err(Stop::NotTaken));
                }
                if refused {
                    let own = self.trials.iter().rev().find(|t| !t.refused);
                    let (ms, p99, draws) = own.map_or((0.0, 0.0, 0.0), |t| (t.ms, t.p99, t.draws));
                    self.trials.push(Trial { setup: self.now.clone(), at: now - began, ms, p99, draws, memory: None, spoiled: None, refused: true });
                    return self.step(now);
                }
                if !seen.changing {
                    self.goes(Phase::Settling, now);
                }
                Do::Nothing
            }
            Phase::Settling => {
                if now - self.since >= AFTER {
                    self.frames.extend(seen.frames);
                }
                let level = !seen.making && !seen.changing && level(&self.frames);
                if level || now - self.since > SETTLED {
                    self.goes(Phase::Recording, now);
                }
                Do::Nothing
            }
            Phase::Recording => {
                self.frames.extend(seen.frames);
                self.draws.push((now - self.since, seen.draws, seen.frames.len()));
                self.made |= seen.making;
                let used = seen.memory.filter(|m| m.1 > 0).map(|(used, budget)| used as f64 / budget as f64);
                self.memory = self.memory.into_iter().chain(used).reduce(f64::max);
                if now - self.since < RECORD {
                    return Do::Nothing;
                }
                let trial = self.measured(now - began);
                self.trials.push(trial);
                self.step(now)
            }
        }
    }

    fn step(&mut self, now: f64) -> Do {
        let to = match next(&self.ask, &self.trials) {
            Step::Done(verdict) => return self.ends(Ok(verdict)),
            Step::Try(to) => to,
        };
        if self.began.is_some_and(|began| now - began > BUDGET) {
            let own = self.ask.own();
            let run = kept(&own, &self.trials).trials;
            let before = rate(&run, &own);
            let gains = vec![None; own.len()];
            let outcome = Outcome::DontKnow(Unsure::NoTime);
            return self.ends(Ok(Verdict { outcome, pick: own, limit: Limit::Unknown, before, after: before, short: false, memory_tight: false, gains }));
        }
        let same = to == self.now;
        self.now = to;
        // (The same again needs nothing but the look whether it is level.)
        self.goes(if same { Phase::Settling } else { Phase::Taking }, now);
        if same { Do::Nothing } else { Do::Put(self.values(&self.now)) }
    }

    /// The options of a setup that are not the player's own.
    fn values(&self, setup: &Setup) -> Vec<(&'static str, &'static str)> {
        values(&self.ask.levers, setup)
    }

    fn measured(&self, now: f64) -> Trial {
        let mut sorted: Vec<f64> = self.frames.iter().map(|&ms| f64::from(ms)).filter(|ms| ms.is_finite() && *ms > 0.0).collect();
        sorted.sort_by(f64::total_cmp);
        let n = sorted.len();
        let at = |part: f64| if n == 0 { 0.0 } else { sorted[((n as f64 * part).ceil() as usize).clamp(1, n) - 1] };
        let (median, p99) = (at(0.5), at(0.99));
        // (A hitch of the game's own loading is not the setup's: it is in the slow frames, and not in the mean.)
        let ms = mean(sorted.iter().copied().filter(|&ms| ms <= 3.0 * median)).unwrap_or(0.0);
        let half = |later: bool| {
            let part = self.draws.iter().filter(|(t, ..)| (*t > RECORD / 2.0) == later);
            let (draws, frames) = part.fold((0, 0), |(d, f), &(_, draws, frames)| (d + draws, f + frames));
            draws as f64 / frames.max(1) as f64
        };
        let (one, two) = (half(false), half(true));
        let spoiled = if n < LEAST {
            Some(Unsure::TooFewFrames)
        } else if self.made {
            Some(Unsure::ShadersMade)
        } else if gain(one.max(1.0), two.max(1.0)).abs() > DRAWS {
            Some(Unsure::SceneMoved)
        } else {
            None
        };
        let draws = f64::midpoint(one, two);
        Trial { setup: self.now.clone(), at: now - RECORD / 2.0, ms, p99, draws, memory: self.memory, spoiled, refused: false }
    }

    /// What the log says of the last measure.
    pub fn last_line(&self) -> Option<String> {
        let t = self.trials.last()?;
        let what = self.values(&t.setup).iter().map(|(key, value)| format!("{key} = {value}")).collect::<Vec<_>>().join(", ");
        let what = if what.is_empty() { "the player's own" } else { &what };
        Some(match (t.refused, t.spoiled) {
            (true, _) => format!("measure {}: {what}: not taken", self.trials.len()),
            (_, why) => format!(
                "measure {}: {what}: {:.1} ms a frame, 99 of 100 within {:.1}, {:.0} draws, memory {:.0}%{}",
                self.trials.len(),
                t.ms,
                t.p99,
                t.draws,
                100.0 * t.memory.unwrap_or(0.0),
                why.map_or(String::new(), |why| format!("; does not count: {why:?}"))
            ),
        })
    }

    /// How far the left stick is to be pushed now, forward: before each measure the player takes the smallest step there
    /// and back. Left alone for half a minute the game shows the place through its idle camera, and what that looks at
    /// says nothing of the settings. (Turning the camera does not keep it away, a step does.)
    pub fn stick(&self, now: f64) -> f32 {
        const PUSH: f32 = 0.35;
        const LONG: f64 = 0.15;
        match now - self.since {
            _ if self.over || self.phase != Phase::Settling => 0.0,
            gone if gone < LONG => PUSH,
            gone if gone < 2.0 * LONG => -PUSH,
            _ => 0.0,
        }
    }

    /// How many measures there are.
    pub fn measured_so_far(&self) -> usize {
        self.trials.len()
    }

    pub fn levers(&self) -> &[Lever] {
        &self.ask.levers
    }
}

/// Whether the last three seconds of `frames` are like the three before them.
fn level(frames: &[f32]) -> bool {
    let mut parts = [(0.0, 0u32); 2];
    let mut at = 0;
    for &ms in frames.iter().rev() {
        if parts[at].0 >= 3000.0 {
            at += 1;
        }
        let Some(part) = parts.get_mut(at) else { break };
        part.0 += f64::from(ms);
        part.1 += 1;
    }
    let [now, was] = parts.map(|(ms, n)| ms / f64::from(n.max(1)));
    parts[1].0 >= 3000.0 && gain(was, now).abs() <= LEVEL
}

/// The options of `setup` that are not the player's own.
fn values(levers: &[Lever], setup: &Setup) -> Vec<(&'static str, &'static str)> {
    levers.iter().zip(setup).filter(|(l, r)| **r != l.own).map(|(l, &r)| (l.key, l.rungs[r].value)).collect()
}

// ---- What is said of it ------------------------------------------------------------------------

/// The switch of both engines: `LEONIDA_TUNE=0`, and nothing is measured from F1.
pub fn offered() -> bool {
    leonida_core::switch::on_by_default("LEONIDA_TUNE")
}

/// An answer as F1 shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// The options and their proposed values.
    pub changes: Vec<Change>,
    /// The words over them, then what is to be known beside them.
    pub title: String,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub key: &'static str,
    pub value: &'static str,
    /// What it did, in the player's language.
    pub why: String,
}

/// What the player is told of a run. `can_generate`: frame generation is there and off.
pub fn said(levers: &[Lever], end: &Result<Verdict, Stop>, can_generate: bool) -> Answer {
    let v = match end {
        Ok(v) => v,
        Err(why) => return Answer { changes: Vec::new(), title: text("tune.stopped").into(), lines: vec![text(why.key()).into(), text("tune.unchanged").into()] },
    };
    let mut lines = Vec::new();
    let whole = |n: f64| format!("{n:.0}");
    if let (Some(a), Some(z)) = (v.before, v.after) {
        lines.push(if matches!(v.outcome, Outcome::Faster | Outcome::Finer) {
            format("tune.measured", &[&whole(a.fps), &whole(z.fps), &whole(a.low), &whole(z.low)])
        } else {
            format("tune.measured.now", &[&whole(a.fps), &whole(a.low)])
        });
    }
    let title = text(match v.outcome {
        Outcome::Faster => "tune.faster",
        Outcome::Finer => "tune.finer",
        Outcome::Already => "tune.already",
        Outcome::NothingHelps => "tune.nothing_helps",
        Outcome::Uneven => "tune.uneven",
        Outcome::DontKnow(_) => "tune.unsure",
    });
    if let Outcome::DontKnow(why) = v.outcome {
        lines.push(
            text(match why {
                Unsure::ShadersMade => "tune.unsure.shaders",
                Unsure::SceneMoved => "tune.unsure.moved",
                Unsure::TooFewFrames => "tune.unsure.frames",
                Unsure::NoTime => "tune.unsure.time",
            })
            .into(),
        );
    }
    match v.limit {
        Limit::Processor => lines.push(text("tune.limit.processor").into()),
        Limit::Card => lines.push(text("tune.limit.card").into()),
        Limit::Neither | Limit::Unknown => {}
    }
    if v.memory_tight {
        lines.push(text("tune.memory").into());
    }
    if v.short && can_generate {
        lines.push(text("tune.generate").into());
    }
    let changes = levers.iter().enumerate().filter(|(i, l)| v.pick[*i] != l.own).map(|(i, l)| {
        let mut why = Vec::new();
        let lower = v.pick[i] > l.own;
        why.push(text(if lower { "tune.why.lower" } else { "tune.why.finer" }).to_owned());
        // (Only what was measured: a value between the player's and the lowest was not, by itself.)
        if let Some(gain) = v.gains[i].filter(|_| lower && v.pick[i] == l.lowest()) {
            why.push(format("tune.why.alone", &[&whole(100.0 * (gain.exp() - 1.0))]));
        }
        if l.chosen {
            why.push(text("tune.why.chosen").to_owned());
        }
        Change { key: l.key, value: l.rungs[v.pick[i]].value, why: why.join(" ") }
    });
    Answer { changes: changes.collect(), title: title.into(), lines }
}

/// The two lines on the screen while it measures; `key`: the player's key for the settings menu, which ends it.
pub fn card(told: Told, key: &str) -> [String; 2] {
    let first = if told.starts_in > 0 { format("tune.card.starts", &[&told.starts_in]) } else { format("tune.card.measures", &[&told.nth, &told.minutes_left]) };
    [first, format("tune.card.still", &[&key])]
}

// ---- The way back ------------------------------------------------------------------------------

/// The menu file's key for what the settings were before a recommendation was taken.
pub const UNDO_KEY: &str = "recommend_undo";

/// The values before, as the menu's file keeps them: `settings.ini/upscaler_mode=quality; menu_style.ini/console=series-x`.
pub fn undo_text<'a>(before: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>) -> String {
    before.into_iter().map(|(file, key, value)| format!("{file}/{key}={value}")).collect::<Vec<_>>().join("; ")
}

/// The same read back: file, key and value.
pub fn undo_of(text: &str) -> Vec<(&str, &str, &str)> {
    let one = |part| {
        let (at, value) = str::split_once(part, '=')?;
        let (file, key) = at.split_once('/')?;
        Some((file.trim(), key.trim(), value.trim()))
    };
    text.split(';').filter_map(one).collect()
}

#[cfg(test)]
mod tests;
