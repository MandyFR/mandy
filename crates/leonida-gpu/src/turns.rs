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

use leonida_core::turns::{Compared, KINDS, SAID_EVERY, WINDOW, now};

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

const NAMES: [&str; KINDS] = ["a frame", "its render phases", "their jobs together"];

static COMPARED: Mutex<Option<Compared>> = Mutex::new(None);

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
        let text = c.said(NAMES);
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
