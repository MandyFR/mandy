//! `LEONIDA_TURNS=<switch>`: one of a few switches goes on and off by turns, so that one run says what it gives.
//!
//! Two runs over the same road differ by a frame a second and more, by what else the PC does and where the traffic
//! stands; what a small change gives is lost in that. Here the switch named is off for [`WINDOW`] frames, on for twice as
//! many, then off again (off, on, on, off), so that a scene that grows heavier weighs on both alike, and each window with
//! it is compared with the one without beside it. A line now and then gives the means, and how far off they may be. The
//! first frames of a window still have some of the one before under way and count for neither.
//!
//! What is compared, a frame: the time from one start of the title's render phases to the next, the time inside them, and
//! the time of all their jobs together (what the recording threads take). `LEONIDA_FRAME_PACER=0` beside it: the steady
//! pacer evens the frames out over seconds, and so the two sides of a turn.
//!
//! Which switches can be named is what asks [`Switch::on`]: one read once at the start cannot. Written for Leonida, after
//! `crate::phasedelay`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// The frames of a window.
const WINDOW: u64 = 64;
/// Those of a window that do not count, at its start.
const SETTLE: u64 = 10;
/// A frame longer than this (ns) is a stall of its own and counts for neither.
const STALL: u64 = 250_000_000;
/// The pairs of windows between two lines.
const SAID_EVERY: usize = 8;

/// What a switch is unless its variable says otherwise.
enum Usual {
    Off,
    On,
    Where(&'static AtomicBool),
}

/// How a switch came to be what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    ByTurns,
    /// Its variable says so.
    Asked(bool),
    /// Its variable is not set.
    Usual(bool),
}

/// A switch that can go by turns, by its variable's name.
pub struct Switch {
    name: &'static str,
    usual: Usual,
    /// None: it goes by turns.
    set: OnceLock<Option<bool>>,
}

impl Switch {
    pub const fn off_by_default(name: &'static str) -> Self {
        Self { name, usual: Usual::Off, set: OnceLock::new() }
    }

    pub const fn on_by_default(name: &'static str) -> Self {
        Self { name, usual: Usual::On, set: OnceLock::new() }
    }

    /// On where `there` says so when the switch is first asked.
    pub const fn on_where(name: &'static str, there: &'static AtomicBool) -> Self {
        Self { name, usual: Usual::Where(there), set: OnceLock::new() }
    }

    pub fn said(&self) -> Said {
        match self.set.get_or_init(|| self.read()) {
            None => Said::ByTurns,
            Some(on) if std::env::var_os(self.name).is_some_and(|value| !value.to_string_lossy().trim().is_empty()) => Said::Asked(*on),
            Some(on) => Said::Usual(*on),
        }
    }

    /// Whether it is on now.
    #[inline]
    pub fn on(&self) -> bool {
        self.set.get_or_init(|| self.read()).unwrap_or_else(|| NOW.load(Relaxed))
    }

    /// Whether it is on now, if it goes by turns: for a switch that has more to say than on or off.
    #[inline]
    pub fn turning(&self) -> Option<bool> {
        self.set.get_or_init(|| self.read()).is_none().then(|| NOW.load(Relaxed))
    }

    /// Whether it is on now, or may be at another turn.
    pub fn ever_on(&self) -> bool {
        self.set.get_or_init(|| self.read()).unwrap_or(true)
    }

    fn read(&self) -> Option<bool> {
        if asked().is_some_and(|asked| asked == self.name) {
            FOUND.store(true, Relaxed);
            tracing::info!("{}: on and off by turns of {WINDOW} frames (LEONIDA_TURNS)", self.name);
            return None;
        }
        let on = match self.usual {
            Usual::Off => false,
            Usual::On => true,
            Usual::Where(there) => there.load(Relaxed),
        };
        Some(if on { leonida_core::switch::on_by_default(self.name) } else { leonida_core::switch::on(self.name) })
    }
}

/// The switch named by `LEONIDA_TURNS`.
fn asked() -> Option<&'static str> {
    static ASKED: OnceLock<Option<String>> = OnceLock::new();
    ASKED
        .get_or_init(|| std::env::var("LEONIDA_TURNS").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
        .as_deref()
}

/// Whether the switch asked for is on in the turn going on.
static NOW: AtomicBool = AtomicBool::new(false);
/// Whether a switch of that name asked.
static FOUND: AtomicBool = AtomicBool::new(false);
/// The phases' jobs' time since the last frame (ns).
static JOBS: AtomicU64 = AtomicU64::new(0);

/// How many things are compared.
const KINDS: usize = 3;
const NAMES: [&str; KINDS] = ["a frame", "its render phases", "their jobs together"];

/// Whether window `w` has the switch on.
fn on_in(w: u64) -> bool {
    matches!(w % 4, 1 | 2)
}

/// The windows' sums, and the differences found.
#[derive(Default)]
struct Compared {
    began: Option<u64>,
    frames: u64,
    /// The phases' time and the jobs' of the frame going on.
    inside: u64,
    window: ([u64; KINDS], u64),
    /// The first window of the pair: whether the switch was on in it, its means.
    first: Option<(bool, [f64; KINDS])>,
    pairs: Vec<[(f64, f64); KINDS]>,
}

impl Compared {
    /// A frame begins at `at` (ns), after one whose jobs took `jobs`: whether the switch is on in it, and whether a pair of
    /// windows ended.
    fn frame(&mut self, at: u64, jobs: u64) -> (bool, bool) {
        if let Some(began) = self.began.replace(at) {
            let (ended, took) = ((self.frames - 1) % WINDOW, at.saturating_sub(began));
            if ended >= SETTLE && took < STALL {
                for (sum, ns) in self.window.0.iter_mut().zip([took, self.inside, jobs]) {
                    *sum += ns;
                }
                self.window.1 += 1;
            }
        }
        self.inside = 0;
        let mut paired = false;
        if self.frames != 0 && self.frames.is_multiple_of(WINDOW) {
            let w = self.frames / WINDOW - 1;
            let (sums, n) = std::mem::take(&mut self.window);
            let means = (n >= WINDOW / 2).then(|| sums.map(|sum| sum as f64 / n as f64 / 1e6));
            match (w % 2, means) {
                (0, means) => self.first = means.map(|m| (on_in(w), m)),
                (_, Some(second)) => {
                    if let Some((was_on, first)) = self.first.take() {
                        let (without, with) = if was_on { (second, first) } else { (first, second) };
                        self.pairs.push(std::array::from_fn(|k| (without[k], with[k])));
                        paired = true;
                    }
                }
                _ => self.first = None,
            }
        }
        let now = on_in(self.frames / WINDOW);
        self.frames += 1;
        (now, paired)
    }

    /// Of the pairs so far, for kind `k`: the mean without the switch, the mean of the differences, and how far off that
    /// may be (its standard error).
    fn answer(&self, k: usize) -> (f64, f64, f64) {
        let n = self.pairs.len().max(1) as f64;
        let without = self.pairs.iter().map(|p| p[k].0).sum::<f64>() / n;
        let mean = self.pairs.iter().map(|p| p[k].1 - p[k].0).sum::<f64>() / n;
        let spread = self.pairs.iter().map(|p| (p[k].1 - p[k].0 - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0);
        (without, mean, (spread / n).sqrt())
    }
}

static COMPARED: Mutex<Option<Compared>> = Mutex::new(None);

fn now() -> u64 {
    static FROM: OnceLock<std::time::Instant> = OnceLock::new();
    FROM.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
}

/// The render thread begins the title's render phases: when, to be given to [`run_ended`]. `None`: nothing goes by turns.
pub fn run_started() -> Option<u64> {
    let name = asked()?;
    let at = now();
    let mut compared = COMPARED.lock().unwrap_or_else(|e| e.into_inner());
    let c = compared.get_or_insert_with(|| {
        tracing::info!("turns: {name} goes on and off (LEONIDA_TURNS); a line every {SAID_EVERY} pairs of {WINDOW} frames");
        Compared::default()
    });
    let (on, paired) = c.frame(at, JOBS.swap(0, Relaxed));
    NOW.store(on, Relaxed);
    if paired && c.pairs.len().is_multiple_of(SAID_EVERY) {
        let text = (0..KINDS)
            .map(|k| {
                let (without, mean, off) = c.answer(k);
                format!("{} {without:.2} ms without, {mean:+.2} with (give or take {off:.2})", NAMES[k])
            })
            .collect::<Vec<_>>()
            .join("; ");
        tracing::info!(
            "turns (LEONIDA_TURNS={name}{}), {} pairs of {WINDOW} frames: {text}",
            if FOUND.load(Relaxed) { "" } else { ", which nothing asks for: no switch of that name goes by turns" },
            c.pairs.len(),
        );
    }
    Some(at)
}

/// The render phases that began at `began` ended.
pub fn run_ended(began: Option<u64>) {
    let Some(began) = began else { return };
    let took = now().saturating_sub(began);
    if let Some(c) = COMPARED.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        c.inside = took;
    }
}

/// A recording thread was `us` in a job of a render phase.
#[inline]
pub fn recorded(us: u64) {
    if asked().is_some() {
        JOBS.fetch_add(us * 1000, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames that grow longer all along, 2 ms shorter with the switch, their phases 1 ms: found as they are.
    #[test]
    fn what_a_switch_gives_is_found_in_a_scene_that_grows_heavier() {
        let mut c = Compared::default();
        let (mut at, mut pairs) = (0u64, 0);
        for n in 0..WINDOW * 40 + 1 {
            let (on, paired) = c.frame(at, 100_000_000);
            assert_eq!(on, on_in(n / WINDOW));
            pairs += usize::from(paired);
            c.inside = 20_000_000 + n * 1_000 - u64::from(on) * 1_000_000;
            at += if n % 97 == 50 { 600_000_000 } else { 30_000_000 + n * 2_000 - u64::from(on) * 2_000_000 };
        }
        assert_eq!((pairs, c.pairs.len()), (20, 20));
        let (without, mean, off) = c.answer(0);
        assert!((mean + 2.0).abs() < 0.02 && off < 0.1 && without > 30.0, "{without} {mean} {off}");
        let (_, mean, off) = c.answer(1);
        assert!((mean + 1.0).abs() < 0.02 && off < 0.05, "{mean} {off}");
        let (without, mean, _) = c.answer(2);
        assert_eq!((without.round(), mean), (100.0, 0.0));
    }

    #[test]
    fn a_window_of_stalls_makes_no_pair() {
        let mut c = Compared::default();
        for n in 0..WINDOW * 9 {
            c.frame(n * (STALL + 1), 0);
        }
        assert!(c.pairs.is_empty());
    }

    #[test]
    fn a_switch_nobody_names_is_what_its_variable_says() {
        static UNSET: Switch = Switch::off_by_default("LEONIDA_A_SWITCH_OF_THE_TESTS");
        assert!(!UNSET.on() && !UNSET.ever_on());
    }

    #[test]
    fn a_switch_nobody_sets_is_on_where_it_is_said_to_be() {
        static HERE: AtomicBool = AtomicBool::new(false);
        let said = || Switch::on_where("LEONIDA_NO_SUCH_SWITCH_EITHER", &HERE).said();
        assert_eq!(said(), Said::Usual(false));
        HERE.store(true, Relaxed);
        assert_eq!(said(), Said::Usual(true));
        // (A variable every process on Windows has, and no switch word: read as on, and asked for.)
        assert_eq!(Switch::off_by_default("SystemRoot").said(), Said::Asked(true));
    }
}
