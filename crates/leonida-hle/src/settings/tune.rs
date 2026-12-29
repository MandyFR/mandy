//! "Measure in the game" of F1's recommended settings (`super::recommend`): the run of `leonida_game::tune` in this
//! engine. The menu closes, a thread looks at the frames (`leonida_gpu::measured`) some twenty times a second and puts
//! one setup after the other in front of the player's settings, and the menu opens again with what came of it.
//!
//! The settings file, and what the menu says is chosen, never have a value that is only tried: a run that is stopped, or
//! lost with the game, leaves nothing to undo. `LEONIDA_TUNE=0`: it is not offered.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use leonida_game::settings::{Target, When};
use leonida_game::tune::{self, Ask, Do, Lever, Place, Seen, Stop, Tuner};
use leonida_gpu::measured;

use super::{Pick, QUEUED, State, menu, parse, recommend, state};

const LOOK: Duration = Duration::from_millis(50);
/// How long the reason stays on the screen where a run ended by itself.
const SAID: Duration = Duration::from_secs(8);
/// The longest the player's settings may take to be in force again before the menu says so.
const BACK: Duration = Duration::from_secs(5);

static RUNS: AtomicBool = AtomicBool::new(false);

/// An option of the run, and what it had in the title before.
type Own = Vec<(usize, Pick)>;

/// What can be tried now: the options whose change is taken while the game runs.
pub(super) fn levers(s: &State) -> Vec<Lever> {
    let resets = leonida_gpu::dlss::resets_in_play();
    levers_where(s, resets, measured::upscales())
}

fn levers_where(s: &State, resets: bool, upscales: bool) -> Vec<Lever> {
    let lever = |key| {
        let o = s.opts.iter().find(|o| o.def.key == key)?;
        let taken = match o.when(s.live) {
            When::Now => true,
            When::Reset => resets,
            When::Start(_) => false,
        };
        if !taken || o.env.is_some() || o.def.target == Target::UpscalerScale && !upscales {
            return None;
        }
        // (The upscaler's mode has no value of the title's: at its default it is the layer's, as `super::ours` asks for it.)
        let runs = o.written().or(o.title).or((o.def.target == Target::UpscalerScale).then_some(leonida_gpu::dlss::DEFAULT_SCALE))?;
        Lever::of(key, o.wanted.map(|i| o.def.choices[i].text), runs)
    };
    tune::keys().filter_map(lever).collect()
}

/// Whether a run could begin now, but for the menu that is open.
pub(super) fn can_begin() -> bool {
    measured::plays() && !RUNS.load(Ordering::Relaxed)
}

/// These values are in the title from now on, and of the others of `own` the player's; neither the menu nor the file hears of it.
fn put(s: &mut State, own: &Own, values: &[(&str, &str)]) {
    for &(o, player) in own {
        let opt = &mut s.opts[o];
        let def = opt.def;
        let tried = values.iter().find(|(key, _)| *key == def.key).and_then(|(_, value)| parse(def, value));
        let to = tried.unwrap_or(player);
        if opt.queued.unwrap_or(opt.running) == to {
            continue;
        }
        if def.target.in_block() {
            opt.queued = Some(to);
            QUEUED.store(true, Ordering::Release);
        } else {
            opt.running = to;
            super::ours(def.target, to.map(|i| def.choices[i].value));
        }
    }
}

fn put_now(own: &Own, values: &[(&str, &str)]) {
    if let Some(s) = state().as_mut() {
        put(s, own, values);
    }
}

/// Closes the menu and begins. False: no thread could be made.
pub(super) fn begin(s: &mut State) -> bool {
    let levers = levers(s);
    if RUNS.swap(true, Ordering::AcqRel) {
        return false;
    }
    let of = |l: &Lever| s.opts.iter().position(|o| o.def.key == l.key);
    let own: Own = levers.iter().filter_map(of).map(|o| (o, s.opts[o].running)).collect();
    let going = Going(own);
    let tuner = Tuner::new(Ask { levers, cap: measured::cap() });
    let made = std::thread::Builder::new().name("F1 measures".into()).spawn(move || run(&going, tuner));
    // (Without a thread `going` went with what it was to do.)
    if made.is_ok() {
        menu::close(s);
    }
    made.is_ok()
}

/// A run under way. However its thread ends, the player's settings are in force again and nothing is counted any more.
struct Going(Own);

impl Drop for Going {
    fn drop(&mut self) {
        measured::listen(false);
        crate::modules::gameinput::set_step(0.0);
        // (Without a thread the menu's state is still held by whoever began: nothing was tried then.)
        let state = match super::STATE.try_lock() {
            Ok(state) => Some(state),
            Err(std::sync::TryLockError::Poisoned(state)) => Some(state.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        };
        if let Some(mut state) = state
            && let Some(s) = state.as_mut()
        {
            put(s, &self.0, &[]);
        }
        RUNS.store(false, Ordering::Release);
    }
}

fn run(going: &Going, mut tuner: Tuner) {
    let own = &going.0;
    let began = Instant::now();
    let key = leonida_gpu::overlay::advisor::menu_key_name();
    let (mut said, mut measures) = ([const { String::new() }; 2], 0);
    println!("settings       measuring in the game: {} options, about {} minutes", own.len(), tune::length(tuner.levers()));
    measured::listen(true);
    let end = loop {
        std::thread::sleep(LOOK);
        if super::menu_open() {
            break Err(Stop::Cancelled);
        }
        let look = measured::look();
        let now = began.elapsed().as_secs_f64();
        let seen = Seen {
            now,
            frames: &look.frames,
            draws: look.draws,
            place: if leonida_gpu::in_the_world() { Place::World } else { Place::Elsewhere },
            front: crate::modules::gameinput::in_front(),
            changing: look.changing || QUEUED.load(Ordering::Acquire),
            refused: look.refused,
            making: look.making,
            memory: look.memory,
        };
        let to_do = tuner.look(&seen);
        if tuner.measured_so_far() != measures {
            measures = tuner.measured_so_far();
            println!("settings       {}", tuner.last_line().unwrap_or_default());
        }
        crate::modules::gameinput::set_step(tuner.stick(now));
        match to_do {
            Do::Nothing => {}
            Do::Put(values) => put_now(own, &values),
            Do::Done(end) => break end,
        }
        let card = tune::card(tuner.told(now), &key);
        if card != said {
            measured::say(&card.each_ref().map(String::as_str));
            said = card;
        }
    };
    measured::listen(false);
    crate::modules::gameinput::set_step(0.0);
    put_now(own, &[]);
    println!("settings       measuring in the game: {end:?}; the player's settings are in force again");
    match end {
        Err(why) if why != Stop::Cancelled => {
            let text = leonida_core::i18n::text;
            measured::say(&[text("tune.stopped"), text(why.key()), text("tune.unchanged")]);
            std::thread::sleep(SAID);
            measured::say(&[]);
        }
        end => {
            measured::say(&[]);
            // (The menu is painted over the picture as the player had it.)
            let since = Instant::now();
            while end.is_ok() && since.elapsed() < BACK && (measured::look().changing || QUEUED.load(Ordering::Acquire)) {
                std::thread::sleep(LOOK);
            }
            if let Some(s) = state().as_mut() {
                recommend::answered(s, tuner.levers(), &end);
                menu::open(s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Opt;
    use super::*;

    fn opt(key: &str, wanted: Option<&str>, title: Option<f64>) -> Opt {
        let def = leonida_game::settings::SETTINGS.iter().find(|s| s.key == key).unwrap();
        let pick = wanted.and_then(|w| parse(def, w).unwrap());
        Opt { def, wanted: pick, running: pick, queued: None, title, env: None, auto: None, preset: None, own: None }
    }

    fn with(opts: Vec<Opt>) -> State {
        let path = std::env::temp_dir().join(format!("leonida-tune-{}", std::process::id())).join("settings.ini");
        State { path, file: super::super::file::File::parse(""), opts, menu: Default::default(), manager: None, live: true, applied: true }
    }

    #[test]
    fn only_what_is_taken_in_play_and_is_the_players_to_change_is_tried() {
        let mut s = with(vec![
            opt("object_detail_distance", None, Some(1.0)),
            opt("global_illumination_quality", Some("high"), Some(1.0)),
            opt("directional_shadow_quality", None, Some(2.0)),
        ]);
        let keys = |s: &State, resets| levers_where(s, resets, true).iter().map(|l| (l.key, l.chosen)).collect::<Vec<_>>();
        assert_eq!(keys(&s, true), [("object_detail_distance", false), ("global_illumination_quality", true), ("directional_shadow_quality", false)]);
        // Where a frame reset in play is not to be had (some cards), only what needs none.
        assert_eq!(keys(&s, false), [("object_detail_distance", false)]);
        s.opts[0].env = Some(("0.5".into(), 0.5));
        assert_eq!(keys(&s, false), [], "a variable of the player's fixes it");
        s.opts[0].env = None;
        s.live = false;
        assert_eq!(keys(&s, true), [], "without the hook nothing changes in play");
    }

    /// What is tried goes to the title alone, and all of it goes back.
    #[test]
    fn the_menu_and_the_file_never_have_what_is_tried() {
        let mut s = with(vec![opt("object_detail_distance", None, Some(1.0)), opt("directional_shadow_quality", Some("high"), Some(1.0))]);
        let own: Own = s.opts.iter().map(|o| o.running).enumerate().collect();
        let (before, file) = (s.opts.iter().map(|o| o.wanted).collect::<Vec<_>>(), s.file.text());
        put(&mut s, &own, &[("object_detail_distance", "0.5")]);
        let half = parse(s.opts[0].def, "0.5").unwrap();
        assert_eq!((s.opts[0].queued, s.opts[1].queued), (Some(half), None));
        // The title took it; the next setup has the other option, and the first is the player's again.
        s.opts[0].running = s.opts[0].queued.take().unwrap();
        put(&mut s, &own, &[("directional_shadow_quality", "medium")]);
        assert_eq!(s.opts[0].queued, Some(None));
        assert!(s.opts[1].queued.is_some());
        // Stopped before it was taken.
        put(&mut s, &own, &[]);
        assert_eq!((s.opts[0].queued, s.opts[1].queued), (Some(own[0].1), Some(own[1].1)));
        assert_eq!((s.opts.iter().map(|o| o.wanted).collect::<Vec<_>>(), s.file.text()), (before, file));
        assert!(!s.path.exists());
    }
}
