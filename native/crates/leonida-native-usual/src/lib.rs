//! What the usual engine does to the game itself, picture aside, for this one too. The game ends, and goes wrong, in its own code: which engine draws has no
//! part in it. The source is the usual engine's as it stands (`build.rs`), over its own table of places, each compared with the program before a byte changes.
//!
//! Here: all of `apps/leonida`'s fixes whose place this engine leaves alone. Not here, for this engine has its own at the same place:
//!
//! - the pools that run over: `record_sets` (`engine/record_guard.rs`), `draw_records` (`engine/record_room.rs`), `instance_list` (the same name),
//!   `constant_room` (`render`'s own room for the materials' constants), the ranges of the lights and shadows (`engine/ranges.rs`), the rain's height;
//! - the scripts' guard (`leonida-native-loader`'s `script_null.rs`, `script_guard.rs`), the frame's pools asked too early (`frame_pools.rs`);
//! - the lock of the sound's mixer and the spatial output (`leonida-native-sound`);
//! - what follows the usual engine's way of drawing: its recording threads, streaming, copies back, tables of views;
//! - `join_wake`: this engine's workers look on for the next job before they sleep (`engine/jobs.rs`), which changes the very function that one calls.
#![allow(dead_code, private_interfaces, unused_imports, unexpected_cfgs, clippy::all, reason = "another program's source, some of which only that program calls")]

// (That source names the usual engine's parts by that crate's name: here they are the few below.)
extern crate self as leonida_gpu;
extern crate self as leonida_hle;

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use leonida_native_online::game_actions;

pub mod light;
pub mod mods;
mod quit;
pub use light::{hdr, rays_off};
pub use quit::{hooks, modules, mousehook, settings};

// (What that source says goes to this engine's log, as the trainer's does.)
#[path = "../../leonida-native-online/src/out.rs"]
pub mod out;

include!(concat!(env!("OUT_DIR"), "/modules.rs"));

/// Where the photos go that the game takes itself, and whether they are kept.
pub mod photos {
    use std::path::PathBuf;
    use std::sync::OnceLock;

    mod its {
        use super::*;
        include!(concat!(env!("OUT_DIR"), "/photos.rs"));
    }

    pub fn on() -> bool {
        its::on()
    }

    pub fn folder() -> PathBuf {
        its::folder()
    }
}

/// Whether a session is under way: its host then has the say in the weather, and it is left before the game is saved.
pub mod online {
    pub use leonida_native_online::online::{active, connecting, leave, wants_step};
}

mod vehicle {
    pub const BUILD_1_0_2_1: &str = "b99f876b74d4a77f";
}

mod mapmouse {
    /// (The usual engine's mouse on the map knows a camera of its own. The marker's own press has the right one.)
    pub fn live_map_camera() -> usize {
        0
    }
}

/// The build all of it is of.
const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// The engine around all this.
pub struct Host {
    /// Ends the game in good order, for this reason.
    pub end: fn(&str),
    /// [`updated`] is called at the end of each of the game's updates.
    pub updates: bool,
    pub weather: Weather,
    /// Whether rays find anything in this run, and what is done with the settings where they do not.
    pub rays: bool,
    pub without_rays: fn(),
    /// The most the screen shows, in nits, where the picture is in HDR.
    pub screen_peak: fn() -> Option<f32>,
    /// Whether the player chose how bright the lights of an HDR picture get; none: somebody is at the settings this moment.
    pub peak_is_chosen: fn() -> Option<bool>,
}

static HOST: std::sync::OnceLock<Host> = std::sync::OnceLock::new();

/// A text of the usual engine's, in the player's language.
pub fn words(key: &'static str) -> &'static str {
    leonida_core::i18n::text(key)
}

/// Writes into the log what this PC could do better with: memory that runs under its own speed. (The other thing the usual engine looks at there, NVIDIA's
/// store of shaders, this one asks the driver for by itself.) `LEONIDA_NO_ADVISOR=1` keeps it quiet.
pub fn advice() {
    advisor::check(None);
}

/// The end of one of the game's updates, on its thread.
pub fn updated() {
    static UPDATES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    leonida_loader::last_steps::update(UPDATES.fetch_add(1, Relaxed) + 1);
    pause_entry::updated();
}

/// What the game did last goes to this file from now on, which is whole however it ends (`leonida-loader`'s `last_steps.rs`). The usual engine's file: those of
/// the runs before stay beside it, whichever engine they were of.
pub fn keep_last_steps(file: std::path::PathBuf) {
    leonida_loader::last_steps::keep_in(file);
    last_step("this run is the native engine's");
}

/// Something that happened, and is seldom. (No name, no address.)
pub fn last_step(what: &str) {
    leonida_loader::last_steps::said(format_args!("{what}"));
}

/// Who sees to the weather.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weather {
    /// This engine's own fixes or its choice of weathers are on: they are at the same places.
    Theirs,
    Ours,
}

/// Puts all of it in place, behind everything this engine changes itself: what does not fit there any more is left out and said, and the game plays without
/// it. `LEONIDA_USUAL_FIXES=0` leaves all of it out; each has its own switch besides, the usual engine's.
///
/// # Safety
/// The program of [`BUILD`] is mapped at `base` for good, and none of its code runs yet.
pub unsafe fn install(base: usize, host: Host) {
    let weather = host.weather;
    let _ = HOST.set(host);
    if !leonida_core::switch::on_by_default("LEONIDA_USUAL_FIXES") {
        tracing::warn!("the usual engine's fixes of the game are left out (LEONIDA_USUAL_FIXES=0)");
        return;
    }
    // The ones that keep the game from ending.
    faults(base);
    for place in [
        jobpool::install,
        pool_take::install,
        child_guard::install,
        late_unsubscribe::install,
        slot_pools::install,
        spare_jobs::install,
        list_search::install,
        late_mark::install,
        texture_room::install,
        reset_pass::install,
        broken_halves::install,
        missing_part::install,
        script_end::install,
    ] {
        place(BUILD, base);
    }
    // And from going wrong. (Not `phone_exposure`: the native engine has a correction of its own in that place.)
    for place in [first_move::install, water_order::install, world_light::install, glass_under_water::install, near_detail::install, no_rays::install, hdr_peak::install, light::hair_sun_shadows] {
        place(BUILD, base);
    }
    if weather == Weather::Ours {
        crate::weather::install(BUILD, base);
    }
    // SAFETY: the caller's promise.
    unsafe { mapmark::install_for(BUILD, base) };
    // « Quit game » in the pause menu.
    mousehook::known(base);
    pause_entry::install(BUILD, base);
    says_what_they_did();
    tracing::info!("the usual engine's fixes of the game are in place");
}

/// Known faults of the game's own code, which goes on with an answer of its own (`leonida-loader`'s `title_faults.rs`). Nothing of the game is changed.
fn faults(base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_FAULT_GUARD") {
        tracing::info!("fault guard: off (LEONIDA_FAULT_GUARD)");
        return;
    }
    let skip = std::env::var("LEONIDA_FAULT_GUARD_SKIP").unwrap_or_default();
    let (on, unknown) = leonida_loader::enable_title_faults(BUILD, base, &skip);
    if !unknown.is_empty() {
        tracing::warn!("fault guard: LEONIDA_FAULT_GUARD_SKIP names no place {}", unknown.join(", "));
    }
    if on {
        leonida_native_loader::also_answer(leonida_native_loader::Known {
            answers: leonida_loader::answer_known_fault,
            says: leonida_loader::known_faults_in_a_report,
            reports: leonida_loader::reports_first_chance,
        });
        tracing::info!(left_alone = skip, "fault guard: on, for known crashes of the title's own code");
    }
}

/// Where they act they only count: a thread of ours says it now and then.
fn says_what_they_did() {
    static BEGUN: AtomicBool = AtomicBool::new(false);
    if BEGUN.swap(true, Relaxed) {
        return;
    }
    let says = || loop {
        std::thread::sleep(Duration::from_secs(5));
        for said in [leonida_loader::title_fault_notice(), list_search::notice(), spare_jobs::notice()].into_iter().flatten() {
            tracing::warn!("{said}");
        }
    };
    if let Err(e) = std::thread::Builder::new().name("fixes' notices".into()).stack_size(256 << 10).spawn(says) {
        tracing::warn!("what the fixes did is not said: {e}");
    }
}
