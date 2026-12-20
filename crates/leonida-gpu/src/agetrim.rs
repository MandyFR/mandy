//! Cold kept mip textures dropped by their age before the card's budget is
//! reached (`LEONIDA_VRAM_AGE_TRIM`, off by default).
//!
//! `crate::mips` keeps the complete mip textures no handle shows any more
//! (its module comment, "Kept textures"), up to a ceiling, and drops the
//! least recently kept ones when the card's use with the heaps' reserve is
//! past its target (`Store::trim`). On a card of 8 GB that runs at its
//! budget, that drop comes late: the use is past the target already when
//! the first kept texture goes.
//!
//! With the switch on, a thread of its own at below-normal priority looks
//! every [`TICK_MS`] at the figures of the frame's last look at the card
//! (`crate::cardmem::figures_held`: it never asks the system itself) and,
//! from 70% of the budget, drops the kept textures nothing asked for in a
//! while, the oldest first, more and sooner as the use climbs ([`Level`]):
//! untouched for 60 s at 70%, 20 s at 80%, 5 s at 88%, 2 s at the budget.
//! Under 70% it does nothing at all. A pass drops at most what brings the
//! use back under the level's line ([`goal`]), and at most a level's count
//! and bytes.
//!
//! What it never does:
//! - wait: the handles' lock is tried, never waited for (a pass that finds
//!   it held is skipped), and no thread of the frame waits for this one;
//! - drop a texture in use: one a handle shows or a change took (it has
//!   users), one another holder still has (a slot that showed it, a copy),
//!   or one whose copies are still on their way, is not a candidate, and
//!   all of that is asked again under the lock at the drop ([`still_cold`]);
//! - free memory the card may still read: the texture goes the way every
//!   dropped kept texture goes (`crate::host::retire`, after the
//!   submissions running at the drop).
//!
//! A texture that was dropped here and is asked for again is made again
//! from the title's data (a read, as any texture not kept): counted as
//! remade, and "soon" when it comes back within [`SOON_MS`]. When many
//! come back soon, the ages are stretched ([`stretch`], 1x, 2x, 4x) and
//! eased back after [`EASE_S`] quiet seconds; a texture made again is
//! protected for [`PROTECT_MS`] below the budget.
//!
//! One INFO line a minute while it has worked (`vram age trim:`): the
//! level, the use, the textures and bytes dropped in the minute, those
//! remade (soon), the mean age of the dropped ones, the passes and the
//! longest pass.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// The thread's period.
pub(crate) const TICK_MS: u64 = 250;
/// A texture dropped here and made again within this is remade "soon".
pub(crate) const SOON_MS: u64 = 30_000;
/// A texture made again after a drop here is left alone this long below
/// the budget.
pub(crate) const PROTECT_MS: u64 = 60_000;
/// Seconds of the window over which drops and soon remakes are compared.
pub(crate) const WINDOW_S: usize = 10;
/// Seconds without a soon remake before the stretch is halved.
pub(crate) const EASE_S: u64 = 30;
/// The largest stretch of the ages.
pub(crate) const STRETCH_MOST: u64 = 4;
/// Points under a level's entry the use must fall to before it is left.
pub(crate) const GAP: u64 = 4;
/// Names of dropped textures remembered for the remade count.
pub(crate) const REMEMBERED: usize = 4096;

const MB: u64 = 1 << 20;

/// How near the card's use is to its budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub(crate) enum Level {
    /// Under 70%: nothing is done.
    Calm = 0,
    /// From 70%.
    Steady,
    /// From 80%.
    Warm,
    /// From 88%.
    Tight,
    /// At or past the budget, or coming back from it and still past the
    /// target.
    Over,
}

/// What a pass of a level does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pass {
    /// Untouched for at least this long, and for [`Pass::frames`] frames.
    pub(crate) ms: u64,
    pub(crate) frames: u64,
    /// At most this many textures and bytes a pass.
    pub(crate) most: usize,
    pub(crate) most_bytes: u64,
    /// One tick in this many.
    pub(crate) every: u64,
}

impl Level {
    const ALL: [Level; 5] = [
        Level::Calm,
        Level::Steady,
        Level::Warm,
        Level::Tight,
        Level::Over,
    ];

    fn of(n: u8) -> Level {
        Level::ALL[usize::from(n).min(Level::ALL.len() - 1)]
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Level::Calm => "calm",
            Level::Steady => "steady",
            Level::Warm => "warm",
            Level::Tight => "tight",
            Level::Over => "over",
        }
    }

    /// The percentage of the budget the level starts at.
    pub(crate) const fn entry(self) -> u64 {
        match self {
            Level::Calm => 0,
            Level::Steady => 70,
            Level::Warm => 80,
            Level::Tight => 88,
            Level::Over => 100,
        }
    }

    pub(crate) const fn pass(self) -> Pass {
        match self {
            Level::Calm => Pass {
                ms: u64::MAX,
                frames: u64::MAX,
                most: 0,
                most_bytes: 0,
                every: 4,
            },
            Level::Steady => Pass {
                ms: 60_000,
                frames: 1_800,
                most: 8,
                most_bytes: 64 * MB,
                every: 4,
            },
            Level::Warm => Pass {
                ms: 20_000,
                frames: 600,
                most: 16,
                most_bytes: 128 * MB,
                every: 2,
            },
            Level::Tight => Pass {
                ms: 5_000,
                frames: 150,
                most: 32,
                most_bytes: 256 * MB,
                every: 1,
            },
            Level::Over => Pass {
                ms: 2_000,
                frames: 60,
                most: 64,
                most_bytes: 512 * MB,
                every: 1,
            },
        }
    }
}

/// The card's memory at a tick: the use and the budget the layer plans
/// with, and its target (`crate::cardmem::Figures`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Load {
    pub(crate) used: u64,
    pub(crate) budget: u64,
    pub(crate) target: u64,
}

impl Load {
    pub(crate) fn percent(&self) -> u64 {
        if self.budget == 0 {
            return 0;
        }
        (u128::from(self.used) * 100 / u128::from(self.budget)) as u64
    }

    fn line(&self, percent: u64) -> u64 {
        (u128::from(self.budget) * u128::from(percent) / 100) as u64
    }
}

/// The level of `load` after `was`: up at once, down only [`GAP`] points
/// under the level held; out of [`Level::Over`] only under the target.
pub(crate) fn level(load: &Load, was: Level) -> Level {
    if load.budget == 0 {
        return Level::Calm;
    }
    if load.used >= load.budget || (was == Level::Over && load.used > load.target) {
        return Level::Over;
    }
    let percent = load.percent();
    let reached = [Level::Tight, Level::Warm, Level::Steady]
        .into_iter()
        .find(|l| percent >= l.entry())
        .unwrap_or(Level::Calm);
    let held = was.min(Level::Tight);
    if reached < held && percent + GAP >= held.entry() {
        held
    } else {
        reached
    }
}

/// The bytes a pass of `level` drops at most: what brings the use under
/// the level's entry less [`GAP`]; at [`Level::Over`], under the target
/// or that line of [`Level::Tight`], whichever is more. None when calm.
pub(crate) fn goal(load: &Load, level: Level) -> u64 {
    match level {
        Level::Calm => 0,
        Level::Steady | Level::Warm | Level::Tight => {
            load.used.saturating_sub(load.line(level.entry() - GAP))
        }
        Level::Over => load.used.saturating_sub(load.target).max(
            load.used
                .saturating_sub(load.line(Level::Tight.entry() - GAP)),
        ),
    }
}

/// A kept texture offered to a pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Candidate {
    /// Its place in the kept side (`Store::kept`'s key).
    pub(crate) key: u64,
    /// When it was last given up by its last user: milliseconds since the
    /// start ([`now_ms`]) and the frame.
    pub(crate) ms: u64,
    pub(crate) frame: u64,
    pub(crate) bytes: u64,
    /// Someone besides the store holds it, or its copies are on their way.
    pub(crate) held: bool,
    /// Made again after a drop here.
    pub(crate) back: bool,
}

/// Whether `c` has been untouched for `ms` and `frames` at `now`.
pub(crate) fn idle(now: (u64, u64), c: &Candidate, ms: u64, frames: u64) -> bool {
    now.0.saturating_sub(c.ms) >= ms && now.1.saturating_sub(c.frame) >= frames
}

/// The candidates a pass of `level` drops: not held, idle for the level's
/// age times `stretch` (1 at [`Level::Over`]), a remade one only after
/// [`PROTECT_MS`] (not at [`Level::Over`]); the oldest first, the larger
/// first among equals, until `goal` or the level's count or bytes.
pub(crate) fn choose(
    offered: &[Candidate],
    now: (u64, u64),
    level: Level,
    stretch: u64,
    goal: u64,
) -> Vec<Candidate> {
    if goal == 0 || level == Level::Calm {
        return Vec::new();
    }
    let pass = level.pass();
    let over = level == Level::Over;
    let stretch = if over {
        1
    } else {
        stretch.clamp(1, STRETCH_MOST)
    };
    let (ms, frames) = (
        pass.ms.saturating_mul(stretch),
        pass.frames.saturating_mul(stretch),
    );
    let mut eligible: Vec<Candidate> = offered
        .iter()
        .copied()
        .filter(|c| {
            !c.held
                && c.bytes > 0
                && idle(now, c, ms, frames)
                && (over || !c.back || idle(now, c, PROTECT_MS, 0))
        })
        .collect();
    eligible.sort_by(|a, b| {
        a.ms.cmp(&b.ms)
            .then(b.bytes.cmp(&a.bytes))
            .then(a.key.cmp(&b.key))
    });
    let (mut chosen, mut bytes) = (Vec::new(), 0u64);
    for c in eligible {
        if bytes >= goal || bytes >= pass.most_bytes || chosen.len() >= pass.most {
            break;
        }
        bytes = bytes.saturating_add(c.bytes);
        chosen.push(c);
    }
    chosen
}

/// Whether a chosen texture may still go, asked again under the handles'
/// lock: no user, kept at the same moment as when offered (not found and
/// kept again since), and no other holder.
pub(crate) fn still_cold(users: u32, kept_ms: u64, offered: &Candidate, others_hold: bool) -> bool {
    users == 0 && kept_ms == offered.ms && !others_hold
}

/// The next stretch from `was`, the drops and soon remakes of the last
/// [`WINDOW_S`] seconds, and the quiet seconds: doubled when at least 4
/// came back soon and they are a quarter of the drops or more, halved after
/// [`EASE_S`] quiet seconds. Also whether it was halved.
pub(crate) fn stretch(was: u64, dropped: u64, soon: u64, quiet_s: u64) -> (u64, bool) {
    let was = was.clamp(1, STRETCH_MOST);
    if soon >= 4 && soon * 4 >= dropped {
        ((was * 2).min(STRETCH_MOST), false)
    } else if quiet_s >= EASE_S && was > 1 {
        (was / 2, true)
    } else {
        (was, false)
    }
}

/// What a pass found and did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Tick {
    pub(crate) level: Option<Level>,
    pub(crate) passed: bool,
    pub(crate) goal: u64,
    pub(crate) dropped: u64,
    pub(crate) bytes: u64,
    /// The sum of the dropped textures' ages, in milliseconds.
    pub(crate) age_ms: u64,
    /// Offered old enough, and of those held elsewhere (not dropped).
    pub(crate) offered: u64,
    pub(crate) held: u64,
}

/// Where the candidates come from and go: the kept mip textures, or a
/// test's.
pub(crate) trait Source {
    /// The time now: milliseconds since the start, the frame.
    fn now(&self) -> (u64, u64);
    /// The kept textures idle for `ms` and `frames` at least; nothing when
    /// the store is busy.
    fn offer(&mut self, ms: u64, frames: u64, out: &mut Vec<Candidate>);
    /// Drops those of `chosen` still cold: how many and their bytes.
    fn drop_chosen(&mut self, chosen: &[Candidate]) -> (u64, u64);
}

/// The state of the thread's passes.
pub(crate) struct State {
    level: Level,
    ticks: u64,
    stretch: u64,
    /// This second's drops and soon remakes; the last seconds'.
    second: [u64; 2],
    window: std::collections::VecDeque<[u64; 2]>,
    quiet_s: u64,
}

impl State {
    pub(crate) const fn new() -> Self {
        State {
            level: Level::Calm,
            ticks: 0,
            stretch: 1,
            second: [0; 2],
            window: std::collections::VecDeque::new(),
            quiet_s: 0,
        }
    }

    pub(crate) fn stretch(&self) -> u64 {
        self.stretch
    }
}

/// One tick: the level of `load` (none: no figures, calm), the stretch
/// moved once a second by `soon` (soon remakes since the last tick), and,
/// on the level's ticks, a pass when the goal is not zero. Below 70% no
/// candidate is asked for.
pub(crate) fn step(
    state: &mut State,
    load: Option<Load>,
    source: &mut impl Source,
    soon: u64,
) -> Tick {
    state.ticks += 1;
    state.second[1] += soon;
    if state.ticks.is_multiple_of(1000 / TICK_MS) {
        state.window.push_back(state.second);
        if state.window.len() > WINDOW_S {
            state.window.pop_front();
        }
        state.quiet_s = if state.second[1] > 0 {
            0
        } else {
            state.quiet_s + 1
        };
        let [dropped, back] = state
            .window
            .iter()
            .fold([0u64; 2], |s, w| [s[0] + w[0], s[1] + w[1]]);
        let (next, eased) = stretch(state.stretch, dropped, back, state.quiet_s);
        state.stretch = next;
        if eased {
            state.quiet_s = 0;
        }
        state.second = [0; 2];
    }
    let was = state.level;
    let level = load.map_or(Level::Calm, |l| level(&l, was));
    state.level = level;
    let mut tick = Tick {
        level: Some(level),
        ..Tick::default()
    };
    let Some(load) = load else { return tick };
    if level == Level::Calm || !(level > was || state.ticks.is_multiple_of(level.pass().every)) {
        return tick;
    }
    tick.goal = goal(&load, level);
    if tick.goal == 0 {
        return tick;
    }
    tick.passed = true;
    let pass = level.pass();
    let stretch = if level == Level::Over {
        1
    } else {
        state.stretch
    };
    let mut offered = Vec::new();
    source.offer(
        pass.ms.saturating_mul(stretch),
        pass.frames.saturating_mul(stretch),
        &mut offered,
    );
    let now = source.now();
    tick.offered = offered.len() as u64;
    tick.held = offered.iter().filter(|c| c.held).count() as u64;
    let chosen = choose(&offered, now, level, state.stretch, tick.goal);
    if chosen.is_empty() {
        return tick;
    }
    let (dropped, bytes) = source.drop_chosen(&chosen);
    tick.dropped = dropped;
    tick.bytes = bytes;
    // The mean age is of what was chosen: those that went are among them.
    if dropped > 0 {
        let sum: u64 = chosen.iter().map(|c| now.0.saturating_sub(c.ms)).sum();
        tick.age_ms = sum / chosen.len() as u64 * dropped;
    }
    state.second[0] += dropped;
    tick
}

// ---------------------------------------------------------------------------
// The thread.

/// `LEONIDA_VRAM_AGE_TRIM`: the thread above; off by default, read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_VRAM_AGE_TRIM");
        if on {
            tracing::info!(
                "vram age trim: cold kept mip textures dropped by age from 70% of the card's budget \
                 (60 s; 80%: 20 s; 88%: 5 s; at the budget: 2 s), on a thread of its own that never waits \
                 (LEONIDA_VRAM_AGE_TRIM)"
            );
        }
        on
    })
}

/// Milliseconds since the first ask.
pub(crate) fn now_ms() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Since the start: textures dropped, their bytes, the sum of their ages
/// (ms), remade, remade soon, passes, passes skipped (the lock held), the
/// longest pass (µs).
static TOTAL: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
const DROPPED: usize = 0;
const BYTES: usize = 1;
const AGE_MS: usize = 2;
const REMADE: usize = 3;
const SOON: usize = 4;
const PASSES: usize = 5;
const SKIPPED: usize = 6;
const LONGEST_US: usize = 7;

/// Soon remakes not yet seen by a tick.
static SOON_PENDING: AtomicU64 = AtomicU64::new(0);
/// The last pass's offered and held ([`Tick`]).
static LAST_OFFER: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static LEVEL: AtomicU8 = AtomicU8::new(Level::Calm as u8);
static STARTED: AtomicBool = AtomicBool::new(false);

/// A texture dropped here `ago_ms` ago is asked for again (`crate::mips`).
pub(crate) fn remade(ago_ms: u64) {
    TOTAL[REMADE].fetch_add(1, Relaxed);
    if ago_ms < SOON_MS {
        TOTAL[SOON].fetch_add(1, Relaxed);
        SOON_PENDING.fetch_add(1, Relaxed);
    }
}

/// A pass found the handles' lock held and did nothing.
pub(crate) fn skipped() {
    TOTAL[SKIPPED].fetch_add(1, Relaxed);
}

/// Starts the thread once, with the switch on. Called at each submission:
/// after the first, an atomic load.
pub(crate) fn start() {
    if STARTED.load(Relaxed) || !on() || STARTED.swap(true, Relaxed) {
        return;
    }
    let made = std::thread::Builder::new()
        .name("leonida vram age trim".into())
        .spawn(|| {
            set_priority(false);
            let mut state = State::new();
            let mut said = Said {
                at: Instant::now(),
                total: [0; 8],
            };
            loop {
                std::thread::sleep(Duration::from_millis(TICK_MS));
                run_tick(&mut state, &mut said);
            }
        });
    if let Err(e) = made {
        tracing::warn!(error = %e, "vram age trim: its thread could not start; nothing is trimmed by age");
    }
}

/// Below normal, or normal while the handles' lock is held (`raised`), so
/// that a frame's thread never waits behind this one preempted.
fn set_priority(raised: bool) {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
    };
    // SAFETY: changes this thread's own priority only.
    unsafe {
        let _ = SetThreadPriority(
            GetCurrentThread(),
            if raised {
                THREAD_PRIORITY_NORMAL
            } else {
                THREAD_PRIORITY_BELOW_NORMAL
            },
        );
    }
}

/// Normal priority for as long as it lives.
struct Raised;

impl Raised {
    fn new() -> Self {
        set_priority(true);
        Raised
    }
}

impl Drop for Raised {
    fn drop(&mut self) {
        set_priority(false);
    }
}

/// The kept mip textures.
struct Kept;

impl Source for Kept {
    fn now(&self) -> (u64, u64) {
        (now_ms(), crate::frame::current())
    }

    fn offer(&mut self, ms: u64, frames: u64, out: &mut Vec<Candidate>) {
        let _raised = Raised::new();
        crate::mips::age_trim_offer(self.now(), ms, frames, out);
    }

    fn drop_chosen(&mut self, chosen: &[Candidate]) -> (u64, u64) {
        let gone = {
            let _raised = Raised::new();
            crate::mips::age_trim_drop(chosen)
        };
        // The textures go here, out of the lock: each is retired after the
        // submissions running now (`crate::texevents`, `Hosted`'s drop).
        let n = gone.len() as u64;
        let bytes = gone.iter().map(|g| g.1).sum();
        drop(gone);
        (n, bytes)
    }
}

/// The last line's time and totals.
struct Said {
    at: Instant,
    total: [u64; 8],
}

fn run_tick(state: &mut State, said: &mut Said) {
    let load = crate::cardmem::figures_held().map(|f| Load {
        used: f.used,
        budget: f.budget,
        target: f.target(),
    });
    let began = Instant::now();
    let tick = step(state, load, &mut Kept, SOON_PENDING.swap(0, Relaxed));
    let level = tick.level.unwrap_or(Level::Calm);
    LEVEL.store(level as u8, Relaxed);
    if tick.passed {
        TOTAL[PASSES].fetch_add(1, Relaxed);
        TOTAL[LONGEST_US].fetch_max(began.elapsed().as_micros() as u64, Relaxed);
        LAST_OFFER[0].store(tick.offered, Relaxed);
        LAST_OFFER[1].store(tick.held, Relaxed);
    }
    if tick.dropped > 0 {
        TOTAL[DROPPED].fetch_add(tick.dropped, Relaxed);
        TOTAL[BYTES].fetch_add(tick.bytes, Relaxed);
        TOTAL[AGE_MS].fetch_add(tick.age_ms, Relaxed);
    }
    if said.at.elapsed() >= Duration::from_secs(60) {
        said.at = Instant::now();
        let total: [u64; 8] = std::array::from_fn(|i| TOTAL[i].load(Relaxed));
        let d: [u64; 8] = std::array::from_fn(|i| total[i].saturating_sub(said.total[i]));
        // Quiet while nothing happens and the card is calm.
        if d[PASSES] > 0 || d[REMADE] > 0 || level != Level::Calm {
            let offer = [LAST_OFFER[0].load(Relaxed), LAST_OFFER[1].load(Relaxed)];
            tracing::info!("{}", line(level, load, state.stretch(), &d, &total, offer));
        }
        said.total = total;
    }
}

/// The minute's line: `d` the counts of the minute, `total` since the start.
/// `offer`: the last pass's old enough candidates and those held elsewhere.
fn line(
    level: Level,
    load: Option<Load>,
    stretch: u64,
    d: &[u64; 8],
    total: &[u64; 8],
    offer: [u64; 2],
) -> String {
    let (used, budget, percent) =
        load.map_or((0, 0, 0), |l| (l.used >> 20, l.budget >> 20, l.percent()));
    let mean_s = |n: u64, sum: u64| {
        if n == 0 {
            0.0
        } else {
            sum as f64 / n as f64 / 1000.0
        }
    };
    format!(
        "vram age trim: {} at {percent}% ({used} / {budget} MB), stretch x{stretch}; this minute: {} kept mip \
         textures dropped ({} MB, mean age {:.1} s), {} remade ({} soon), {} passes ({} skipped, lock held), \
         last pass {} old enough ({} held elsewhere); \
         since the start: {} dropped ({} MB, mean age {:.1} s), {} remade ({} soon), longest pass {} us \
         (LEONIDA_VRAM_AGE_TRIM)",
        level.name(),
        d[DROPPED],
        d[BYTES] >> 20,
        mean_s(d[DROPPED], d[AGE_MS]),
        d[REMADE],
        d[SOON],
        d[PASSES],
        d[SKIPPED],
        offer[0],
        offer[1],
        total[DROPPED],
        total[BYTES] >> 20,
        mean_s(total[DROPPED], total[AGE_MS]),
        total[REMADE],
        total[SOON],
        total[LONGEST_US],
    )
}

/// The level of the last tick (calm with the switch off).
#[allow(dead_code)]
pub(crate) fn current_level() -> Level {
    Level::of(LEVEL.load(Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    fn load(used_mb: u64) -> Load {
        // A budget of 7,000 MB, its target 7,000 less a sixteenth.
        let budget = 7_000 * MB;
        Load {
            used: used_mb * MB,
            budget,
            target: budget - budget / 16,
        }
    }

    fn cand(key: u64, ms: u64, frame: u64, bytes: u64) -> Candidate {
        Candidate {
            key,
            ms,
            frame,
            bytes,
            held: false,
            back: false,
        }
    }

    /// A store of candidates for [`step`]: what it drops is taken out.
    struct Fake {
        now: (u64, u64),
        kept: Vec<Candidate>,
        /// Keys that gained a user between the offer and the drop.
        taken_meanwhile: Vec<u64>,
        offers: u64,
        dropped: Vec<u64>,
    }

    impl Fake {
        fn new(now: (u64, u64), kept: Vec<Candidate>) -> Self {
            Fake {
                now,
                kept,
                taken_meanwhile: Vec::new(),
                offers: 0,
                dropped: Vec::new(),
            }
        }
    }

    impl Source for Fake {
        fn now(&self) -> (u64, u64) {
            self.now
        }
        fn offer(&mut self, ms: u64, frames: u64, out: &mut Vec<Candidate>) {
            self.offers += 1;
            out.extend(self.kept.iter().filter(|c| idle(self.now, c, ms, frames)));
        }
        fn drop_chosen(&mut self, chosen: &[Candidate]) -> (u64, u64) {
            let (mut n, mut bytes) = (0, 0);
            for c in chosen {
                let users = u32::from(self.taken_meanwhile.contains(&c.key));
                let Some(i) = self.kept.iter().position(|k| k.key == c.key) else {
                    continue;
                };
                if !still_cold(users, self.kept[i].ms, c, self.kept[i].held) {
                    continue;
                }
                let k = self.kept.remove(i);
                self.dropped.push(k.key);
                n += 1;
                bytes += k.bytes;
            }
            (n, bytes)
        }
    }

    #[test]
    fn levels_go_up_at_once_and_down_past_the_gap() {
        assert_eq!(level(&load(4_000), Level::Calm), Level::Calm);
        assert_eq!(level(&load(4_900), Level::Calm), Level::Steady);
        assert_eq!(level(&load(5_600), Level::Calm), Level::Warm);
        assert_eq!(level(&load(6_200), Level::Calm), Level::Tight);
        assert_eq!(level(&load(7_000), Level::Calm), Level::Over);
        // 78% from warm: within the gap, held.
        assert_eq!(level(&load(5_460), Level::Warm), Level::Warm);
        // 75%: down to steady.
        assert_eq!(level(&load(5_250), Level::Warm), Level::Steady);
        // Over is left only under the target (6,562 MB).
        assert_eq!(level(&load(6_800), Level::Over), Level::Over);
        assert_eq!(level(&load(6_500), Level::Over), Level::Tight);
        // No budget: calm.
        assert_eq!(
            level(
                &Load {
                    used: GB,
                    budget: 0,
                    target: 0
                },
                Level::Over
            ),
            Level::Calm
        );
    }

    #[test]
    fn the_goal_is_down_to_the_level_line_and_none_when_calm() {
        assert_eq!(goal(&load(4_000), Level::Calm), 0);
        // Steady: down to 66% of 7,000 MB = 4,620 MB.
        assert_eq!(
            goal(&load(5_000), Level::Steady),
            5_000 * MB - (7_000 * MB) * 66 / 100
        );
        // Over: the larger of the way to the target and to 84%.
        let l = load(7_200);
        assert_eq!(goal(&l, Level::Over), l.used - (7_000 * MB) * 84 / 100);
    }

    #[test]
    fn victims_are_the_oldest_idle_ones_and_never_held_ones() {
        let now = (100_000, 10_000);
        let offered = [
            cand(1, 30_000, 7_000, 8 * MB),  // 70 s idle
            cand(2, 10_000, 1_000, 4 * MB),  // 90 s idle: first
            cand(3, 90_000, 9_800, 16 * MB), // 10 s: too young for steady
            Candidate {
                held: true,
                ..cand(4, 0, 0, 32 * MB)
            }, // held: never
            cand(5, 30_000, 9_900, 8 * MB),  // old in ms but 100 frames: young
            cand(6, 0, 0, 0),                // nothing to gain
        ];
        let chosen = choose(&offered, now, Level::Steady, 1, GB);
        assert_eq!(chosen.iter().map(|c| c.key).collect::<Vec<_>>(), vec![2, 1]);
        // Over: 2 s and 60 frames.
        let chosen = choose(&offered, now, Level::Over, 4, GB);
        assert_eq!(
            chosen.iter().map(|c| c.key).collect::<Vec<_>>(),
            vec![2, 1, 5, 3]
        );
    }

    #[test]
    fn a_pass_stops_at_its_goal_count_and_bytes() {
        let now = (1_000_000, 100_000);
        let offered: Vec<Candidate> = (0..100).map(|i| cand(i, i, 0, 10 * MB)).collect();
        assert_eq!(choose(&offered, now, Level::Steady, 1, 25 * MB).len(), 3);
        assert_eq!(choose(&offered, now, Level::Steady, 1, GB).len(), 7); // 64 MB
        assert_eq!(choose(&offered, now, Level::Warm, 1, GB).len(), 13); // 128 MB
        let small: Vec<Candidate> = (0..100).map(|i| cand(i, i, 0, MB)).collect();
        assert_eq!(choose(&small, now, Level::Tight, 1, GB).len(), 32);
        assert!(choose(&offered, now, Level::Calm, 1, GB).is_empty());
        assert!(choose(&offered, now, Level::Over, 1, 0).is_empty());
    }

    #[test]
    fn ages_stretch_and_remade_textures_are_protected_below_the_budget() {
        let now = (100_000, 10_000);
        let c = cand(1, 50_000, 0, MB); // 50 s idle
        assert_eq!(choose(&[c], now, Level::Warm, 1, GB).len(), 1);
        assert!(choose(&[c], now, Level::Warm, 4, GB).is_empty()); // 80 s asked
        assert_eq!(choose(&[c], now, Level::Over, 4, GB).len(), 1); // no stretch over
        let back = Candidate { back: true, ..c };
        assert!(choose(&[back], now, Level::Tight, 1, GB).is_empty()); // under 60 s
        assert_eq!(choose(&[back], now, Level::Over, 1, GB).len(), 1);
    }

    #[test]
    fn the_stretch_doubles_on_soon_remakes_and_eases_when_quiet() {
        assert_eq!(stretch(1, 10, 4, 0), (2, false));
        assert_eq!(stretch(2, 10, 4, 0), (4, false));
        assert_eq!(stretch(4, 10, 9, 0), (4, false));
        assert_eq!(stretch(2, 100, 4, 0), (2, false)); // few against the drops
        assert_eq!(stretch(4, 0, 0, EASE_S), (2, true));
        assert_eq!(stretch(1, 0, 0, EASE_S), (1, false));
    }

    #[test]
    fn nothing_is_asked_for_or_dropped_while_calm_or_without_figures() {
        let mut state = State::new();
        let mut fake = Fake::new((1_000_000, 100_000), vec![cand(1, 0, 0, 64 * MB)]);
        for _ in 0..100 {
            let t = step(&mut state, Some(load(4_000)), &mut fake, 0);
            assert!(!t.passed);
            let t = step(&mut state, None, &mut fake, 0);
            assert!(!t.passed);
        }
        assert_eq!(fake.offers, 0);
        assert!(fake.dropped.is_empty());
    }

    #[test]
    fn a_pass_drops_only_what_is_still_cold_at_the_drop() {
        let mut state = State::new();
        let mut fake = Fake::new(
            (1_000_000, 100_000),
            vec![
                cand(1, 0, 0, 8 * MB),
                cand(2, 1, 0, 8 * MB),
                Candidate {
                    held: true,
                    ..cand(3, 2, 0, 8 * MB)
                },
            ],
        );
        // Key 2 is found by a handle between the offer and the drop.
        fake.taken_meanwhile.push(2);
        let t = step(&mut state, Some(load(6_300)), &mut fake, 0);
        assert!(t.passed);
        assert_eq!(fake.dropped, vec![1]);
        assert_eq!((t.offered, t.held), (3, 1));
        assert_eq!((t.dropped, t.bytes), (1, 8 * MB));
        assert_eq!(t.age_ms, 1_000_000 - 1); // the mean of 1,000 s and 999.999 s, for one
        assert_eq!(fake.kept.len(), 2);
    }

    #[test]
    fn still_cold_wants_no_user_the_same_keep_and_no_other_holder() {
        let c = cand(1, 500, 0, MB);
        assert!(still_cold(0, 500, &c, false));
        assert!(!still_cold(1, 500, &c, false));
        assert!(!still_cold(0, 501, &c, false));
        assert!(!still_cold(0, 500, &c, true));
    }

    #[test]
    fn steady_passes_run_one_tick_in_four_and_at_once_on_a_rise() {
        let mut state = State::new();
        let mut fake = Fake::new(
            (10_000_000, 1_000_000),
            (0..1000).map(|i| cand(i, i, 0, MB)).collect(),
        );
        let passes: Vec<bool> = (0..8)
            .map(|_| step(&mut state, Some(load(5_000)), &mut fake, 0).passed)
            .collect();
        // The first tick is a rise from calm.
        assert_eq!(
            passes,
            vec![true, false, false, true, false, false, false, true]
        );
    }

    #[test]
    fn soon_remakes_fed_to_the_ticks_stretch_the_ages() {
        let mut state = State::new();
        let mut fake = Fake::new((0, 0), Vec::new());
        for _ in 0..4 {
            step(&mut state, Some(load(4_000)), &mut fake, 2);
        }
        assert_eq!(state.stretch(), 2);
    }

    #[test]
    fn the_minute_line_says_counts_and_mean_ages() {
        let mut d = [0u64; 8];
        d[DROPPED] = 4;
        d[BYTES] = 40 * MB;
        d[AGE_MS] = 100_000;
        d[REMADE] = 2;
        d[SOON] = 1;
        d[PASSES] = 10;
        let s = line(Level::Warm, Some(load(5_700)), 2, &d, &d, [12, 3]);
        assert!(
            s.contains("warm at 81% (5700 / 7000 MB), stretch x2"),
            "{s}"
        );
        assert!(
            s.contains("4 kept mip textures dropped (40 MB, mean age 25.0 s), 2 remade (1 soon)"),
            "{s}"
        );
        assert!(
            s.contains("last pass 12 old enough (3 held elsewhere)"),
            "{s}"
        );
    }
}
