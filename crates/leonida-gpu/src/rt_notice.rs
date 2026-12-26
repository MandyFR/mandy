//! A notice on the screen when the game's ray tracing did not start, or runs and builds nothing: rooms turn blue or
//! white then, and only the log said why.
//!
//! In plain words, in the player's language: what is wrong, what to do, what to send. Not before [`WAIT`] seconds in a
//! row in the world with it still so, as a load builds nothing for a while, and never over a menu, a cutscene or a
//! black screen: it is put away for one and has the rest of its time after it. Once a run, [`SHOWN_FOR`] seconds in all.
//! It has the place of the other notices (`crate::low_commit`, which goes first, `crate::disk` and `crate::fg_notice`)
//! and waits for them. `LEONIDA_RT_NOTICE=0`: never.
//!
//! The idea is a GPL-3.0-or-later port's (docs/credits.md).

use std::sync::Mutex;

use crate::rt::Stands;

/// Seconds in a row in the world before it is said, and before it comes back after a menu.
const WAIT: u32 = 30;
const BACK: u32 = 3;
const SHOWN_FOR: u32 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    /// It could not be made, or the title's calls for it do not come here.
    NotStarted,
    /// The title asks for structures and none has gone to the card.
    NothingBuilt,
}

impl Why {
    fn of(stands: Stands) -> Option<Why> {
        match stands {
            Stands { built: true, .. } => None,
            Stands { hooked: false, .. } | Stands { started: Some(false), .. } => Some(Why::NotStarted),
            Stands { asked: true, .. } => Some(Why::NothingBuilt),
            // The title asked for nothing: nothing is wrong that is known.
            _ => None,
        }
    }

    /// The keys of its lines (`locales/*.json`).
    fn lines(self) -> [&'static str; 3] {
        let what = match self {
            Why::NotStarted => "notice.rt.not_started",
            Why::NothingBuilt => "notice.rt.nothing_built",
        };
        [what, "notice.rt.what_to_do", "notice.rt.send_logs"]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change<W> {
    Show(W),
    Hide,
}

/// The turn on the screen of one thing to say, for the reason `W` (this one, and `crate::disk`'s).
pub(crate) struct Watch {
    /// Those it takes before it is said ([`WAIT`]).
    wait: u32,
    /// Seconds in a row in the world with a reason.
    world: u32,
    /// Seconds it has yet to be on the screen.
    left: u32,
    shown: bool,
}

impl Watch {
    pub(crate) const fn new() -> Watch {
        Watch::after(WAIT)
    }

    /// One whose reason has had its time already: said after `wait` seconds of it.
    pub(crate) const fn after(wait: u32) -> Watch {
        Watch { wait, world: 0, left: SHOWN_FOR, shown: false }
    }

    /// A second: `why`, whether the player is in the world, and whether another notice has the place.
    pub(crate) fn second<W>(&mut self, why: Option<W>, world: bool, taken: bool) -> Option<Change<W>> {
        if taken {
            // Its box took the place of ours.
            (self.shown, self.world) = (false, 0);
            return None;
        }
        self.world = if world && why.is_some() { self.world.saturating_add(1) } else { 0 };
        if self.shown {
            self.left -= 1;
            if self.world == 0 || self.left == 0 {
                self.shown = false;
                return Some(Change::Hide);
            }
            return None;
        }
        let wait = if self.left == SHOWN_FOR { self.wait } else { BACK };
        let why = why.filter(|_| self.left > 0 && self.world >= wait)?;
        self.shown = true;
        Some(Change::Show(why))
    }
}

static WATCH: Mutex<Watch> = Mutex::new(Watch::new());

fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_RT_NOTICE"))
}

/// Whether the player has the world before them: the title in play, with no menu of its own, cutscene or black screen
/// (not known on another build: no), and none of ours.
pub fn in_the_world() -> bool {
    crate::pipeline::in_play()
        && leonida_menu::knobs::title_menu() == Some(false)
        && !leonida_menu::knobs::keyboard_elsewhere()
        && !leonida_menu::is_open()
}

/// Once a second, by the notices' turn (`crate::fg_notice::second`), `taken` when another has the place. Whether this
/// one is on the screen.
pub(crate) fn second(taken: bool) -> bool {
    if !wanted() || crate::rtmode::chosen_off() {
        return false;
    }
    turn(&WATCH, Why::of(crate::rt::stands()), taken, |why| {
        tracing::warn!(?why, "ray tracing: the player is told on the screen that it does not work (LEONIDA_RT_NOTICE=0: never)");
        why.lines().map(|line| leonida_core::i18n::text(line).to_owned()).to_vec()
    })
}

/// A second of `watch`, `why` its reason now and `lines` what it says: put on the screen, or away. Whether it is there.
pub(crate) fn turn<W>(watch: &Mutex<Watch>, why: Option<W>, taken: bool, lines: impl FnOnce(W) -> Vec<String>) -> bool {
    let mut watch = watch.lock().unwrap_or_else(|e| e.into_inner());
    // (The title's own memory is read for it: only where there is something to say.)
    let world = why.is_some() && in_the_world();
    let change = watch.second(why, world, taken);
    let shown = watch.shown;
    drop(watch);
    match change {
        None => {}
        Some(Change::Show(why)) => {
            let lines = lines(why);
            crate::low_commit::show(crate::low_commit::boxed(&lines.iter().map(String::as_str).collect::<Vec<_>>()));
        }
        Some(Change::Hide) => crate::low_commit::show(Vec::new()),
    }
    shown
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const WELL: Stands = Stands { hooked: true, started: Some(true), asked: true, built: true };

    #[test]
    fn only_what_failed_is_a_reason() {
        assert_eq!(Why::of(WELL), None);
        assert_eq!(Why::of(Stands { built: false, ..WELL }), Some(Why::NothingBuilt));
        assert_eq!(Why::of(Stands { started: Some(false), asked: false, built: false, ..WELL }), Some(Why::NotStarted));
        assert_eq!(Why::of(Stands { hooked: false, started: None, asked: false, built: false }), Some(Why::NotStarted));
        // Before the title's first call, and where it asks for no structure at all.
        assert_eq!(Why::of(Stands { started: None, asked: false, built: false, ..WELL }), None);
        assert_eq!(Why::of(Stands { asked: false, built: false, ..WELL }), None);
    }

    #[test]
    fn it_is_said_once_after_a_fair_wait_in_the_world_and_never_over_a_menu() {
        let mut w = Watch::new();
        let why = Some(Why::NothingBuilt);
        let mut run = |why, world, taken, n: u32| (0..n).filter_map(|_| w.second(why, world, taken)).collect::<Vec<_>>();
        // The menu, the loads and a cutscene, for as long as they like; and the world for less than the wait.
        assert_eq!(run(why, false, false, 600), []);
        assert_eq!(run(why, true, false, WAIT - 1), []);
        assert_eq!(run(why, false, false, 1), []);
        assert_eq!(run(why, true, false, WAIT - 1), []);
        assert_eq!(run(why, true, false, 1), [Change::Show(Why::NothingBuilt)]);
        // A cutscene: gone at once, and back a little after it for the time it had left.
        assert_eq!(run(why, true, false, 4), []);
        assert_eq!(run(why, false, false, 1), [Change::Hide]);
        assert_eq!(run(why, false, false, 100), []);
        assert_eq!(run(why, true, false, BACK - 1), []);
        assert_eq!(run(why, true, false, 1), [Change::Show(Why::NothingBuilt)]);
        assert_eq!(run(why, true, false, SHOWN_FOR - 6), []);
        assert_eq!(run(why, true, false, 1), [Change::Hide]);
        assert_eq!(run(why, true, false, 3600), [], "once a run");
    }

    #[test]
    fn it_goes_when_a_structure_is_built_and_waits_for_the_other_notices() {
        let mut w = Watch::new();
        let why = Some(Why::NotStarted);
        let mut run = |why, taken, n: u32| (0..n).filter_map(|_| w.second(why, true, taken)).collect::<Vec<_>>();
        assert_eq!(run(why, false, WAIT), [Change::Show(Why::NotStarted)]);
        // Another box in its place: not taken away by us, and ours is shown again after it.
        assert_eq!(run(why, true, 30), []);
        assert_eq!(run(why, false, WAIT), [Change::Show(Why::NotStarted)]);
        assert_eq!(run(None, false, 1), [Change::Hide]);
        assert_eq!(run(None, false, 600), []);
        // Nothing wrong: nothing ever.
        let mut well = Watch::new();
        assert!((0..3600).all(|_| well.second(None::<Why>, true, false).is_none()));
    }

    /// Each language has its own words for every line, and they fit beside a 4:3 picture.
    #[test]
    fn every_line_is_there_in_every_language_and_fits() {
        fit(&[Why::NotStarted, Why::NothingBuilt].map(Why::lines).concat());
    }

    /// The lines of `keys` in every language: words of its own, no wider than the place.
    pub(crate) fn fit(keys: &[&str]) {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let mut languages = 0;
        let line = |text: &str, key: &str| {
            let at = text.find(&format!("\"{key}\": \"")).unwrap_or_else(|| panic!("{key}")) + key.len() + 5;
            text[at..at + text[at..].find('"').unwrap()].to_owned()
        };
        let english = std::fs::read_to_string(folder.join("en.json")).unwrap();
        for file in std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()) {
            let text = std::fs::read_to_string(&file).unwrap();
            languages += 1;
            for key in keys {
                let said = line(&text, key);
                assert!(file.ends_with("en.json") || said != line(&english, key), "{file:?}: {key}");
                assert!(crate::low_commit::columns(&said) <= 92, "{file:?}: {said}");
            }
        }
        assert_eq!(languages, 11);
    }
}
