//! "Measure in the game" of the settings menu: the run of the usual engine's `leonida_game::tune` here. A thread looks at the frames some twenty times
//! a second and has one setup after the other in front of the player's settings; no file ever has a value that is only tried. What came of it goes to
//! the menu, which opens again with it. `LEONIDA_TUNE=0`: it is not offered.
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::time::{Duration, Instant};

use leonida_core::i18n::text as t;
use leonida_game::tune::{self, Do, Lever, Place, Seen, Stop, Verdict};
use leonida_native_menu::{Measuring, trainer};

use crate::{panels, render, settings};

const LOOK: Duration = Duration::from_millis(50);
/// So many pipelines on their way are what a measure shows, and not the settings.
const MAKING: u64 = 4;

static RUNS: AtomicBool = AtomicBool::new(false);

/// Whether a run could begin, but for the menu that is open; if so, the frames a second the game is held to.
pub(crate) fn can_begin() -> Option<Option<f64>> {
    let there = render::frames::world_drawn() && !leonida_native_input::paused() && !RUNS.load(Relaxed);
    there.then(|| settings::wanted_by_name("frame_rate").or_else(|| settings::own("frame_rate")).filter(|&cap| cap > 0.0))
}

/// The settings that go before the player's, and however the thread ends the player's again.
struct Tried(Measuring);

impl Tried {
    fn put(&self, values: &[(&'static str, &'static str)]) {
        for (key, word) in self.0.words(values) {
            if let Err(why) = settings::try_out(key, word) {
                tracing::warn!("measuring: {key} = {word}: {why}");
            }
        }
    }
}

impl Drop for Tried {
    fn drop(&mut self) {
        self.put(&[]);
        leonida_native_input::set_step(0.0);
        panels::holds(None);
        RUNS.store(false, Release);
    }
}

/// Begins. The player's key for the menu ends it.
pub(crate) fn begin(run: Measuring) {
    if RUNS.swap(true, AcqRel) {
        return;
    }
    let (key, tried) = (run.key.clone(), Tried(run));
    let go = move || {
        let (levers, end) = runs(tried, &key);
        match &end {
            Err(why) if *why != Stop::Cancelled => panels::notice(t("tune.stopped"), t(why.key())),
            _ => panels::measured(levers, end),
        }
    };
    if let Err(e) = std::thread::Builder::new().name("pc-measures".into()).spawn(go) {
        tracing::warn!("measuring: {e}");
    }
}

fn runs(mut tried: Tried, key: &str) -> (Vec<Lever>, Result<Verdict, Stop>) {
    let (began, mut shown, mut drawn) = (Instant::now(), render::frames::so_far(), render::frames::drawn());
    let (mut said, mut measures) = ([const { String::new() }; 2], 0);
    let levers = tried.0.tuner.levers().to_vec();
    tracing::info!("measuring in the game: {} options, about {} minutes", levers.len(), tune::length(&levers));
    // (The menu it was begun from closes with the same press.)
    std::thread::sleep(2 * LOOK);
    let end = loop {
        std::thread::sleep(LOOK);
        if panels::menu_is_open() {
            break Err(Stop::Cancelled);
        }
        let (all, now) = (render::frames::so_far(), began.elapsed().as_secs_f64());
        let frames = render::frames::last(all.saturating_sub(std::mem::replace(&mut shown, all)));
        let draws = render::frames::drawn();
        let seen = Seen {
            now,
            frames: &frames,
            draws: draws.saturating_sub(std::mem::replace(&mut drawn, draws)),
            place: if leonida_native_input::elsewhere() { Place::Elsewhere } else { Place::World },
            front: trainer::poll::focused(),
            changing: settings::changes(),
            refused: false,
            making: render::pipelines_waiting() >= MAKING,
            memory: render::card_memory_used().map(|[used, room]| (used, room)),
        };
        let to_do = tried.0.tuner.look(&seen);
        if tried.0.tuner.measured_so_far() != measures {
            measures = tried.0.tuner.measured_so_far();
            tracing::info!("measuring in the game: {}", tried.0.tuner.last_line().unwrap_or_default());
        }
        leonida_native_input::set_step(tried.0.tuner.stick(now));
        match to_do {
            Do::Nothing => {}
            Do::Put(values) => tried.put(&values),
            Do::Done(end) => break end,
        }
        let card = tune::card(tried.0.tuner.told(now), key);
        if card != said {
            panels::holds(Some(card.clone()));
            said = card;
        }
    };
    tracing::info!("measuring in the game: {end:?}; the player's settings are in force again");
    (levers, end)
}
