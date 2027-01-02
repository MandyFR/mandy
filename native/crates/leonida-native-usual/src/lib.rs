//! What the usual engine does to the game itself, picture aside, for this one too. The game ends, and goes wrong, in its own code: which engine draws has no
//! part in it. The source is the usual engine's as it stands (`build.rs`), over its own table of places, each compared with the program before a byte changes.
//!
//! Here: all of `apps/leonida`'s fixes whose place this engine leaves alone. Not here, for this engine has its own at the same place:
//!
//! - the pools that run over: `record_sets` (`engine/record_guard.rs`), `draw_records` (`engine/record_room.rs`), `instance_list` (the same name),
//!   `constant_room` (`render`'s own room for the materials' constants), the ranges of the lights and shadows (`engine/ranges.rs`), the rain's height;
//! - the frame's pools asked too early (`frame_pools.rs`);
//! - the lock of the sound's mixer and the spatial output (`leonida-native-sound`);
//! - what follows the usual engine's way of drawing: its recording threads, streaming, copies back, tables of views;
//! - `join_wake`: this engine's workers look on for the next job before they sleep (`engine/jobs.rs`), which changes the very function that one calls.
//!
//! The scripts have a guard of this engine's own (`leonida-native-loader`'s `script_null.rs`, `script_guard.rs`), which is asked first; what it has no answer
//! for goes to the usual engine's two ([`scripts`]).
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

/// How full the game's pools were seen that it ends itself for when one is full, for what the log says of a crash. (Nothing of the game is read.)
pub fn rooms() -> Option<String> {
    crowd_room::seen()
}

/// Whether drops of rain fall, whoever sees to the weather; none: not known, before [`install`] or on another build of the game.
pub fn drops_fall() -> Option<bool> {
    weather::drops_fall()
}

/// Who sees to the weather.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weather {
    /// This engine's own fixes or its choice of weathers are on: they are at the same places.
    Theirs,
    Ours,
}

/// What has to be in place before this engine changes anything: [`detail_points`], whose place is known by the whole of a function beside it. With
/// `LEONIDA_NATIVE_FAST_SIM=1` that function is hooked, and left out in most frames for a car that stands (`parked.rs`); it empties the lists the fix keeps
/// short, so they grow faster there than in the usual engine.
///
/// # Safety
/// As [`install`].
pub unsafe fn ahead(base: usize) {
    if leonida_core::switch::on_by_default("LEONIDA_USUAL_FIXES") {
        detail_points::install(BUILD, base);
    }
}

/// Puts all of it in place, behind everything this engine changes itself: what does not fit there any more is left out and said, and the game plays without
/// it. `LEONIDA_USUAL_FIXES=0` leaves all of it out; each has its own switch besides, the usual engine's.
///
/// # Safety
/// The program of [`BUILD`] is mapped at `base` for good, and none of its code runs yet.
pub unsafe fn install(base: usize, host: Host) {
    let weather = host.weather;
    let _ = HOST.set(host);
    // SAFETY: by contract.
    unsafe { crate::weather::drops_fall_at(BUILD, base) };
    if !leonida_core::switch::on_by_default("LEONIDA_USUAL_FIXES") {
        tracing::warn!("the usual engine's fixes of the game are left out (LEONIDA_USUAL_FIXES=0)");
        return;
    }
    // The ones that keep the game from ending.
    let scripts = scripts(base);
    let faults = faults(base);
    if scripts || faults {
        leonida_native_loader::also_answer(leonida_native_loader::Known {
            answers: leonida_loader::answer_known_fault,
            says: leonida_loader::known_faults_in_a_report,
            reports: leonida_loader::reports_first_chance,
        });
    }
    for place in [
        jobpool::install,
        pool_take::install,
        in_place::install,
        crowd_room::install,
        child_guard::install,
        late_unsubscribe::install,
        slot_pools::install,
        spare_jobs::install,
        half_done::install,
        node_step::install,
        gone_job::install,
        list_search::install,
        late_mark::install,
        world_clear::install,
        texture_room::install,
        reset_pass::install,
        broken_halves::install,
        missing_part::install,
        wheel_contacts::install,
        script_end::install,
        cutscene_question::install,
        many_doors::install,
        no_model::install,
        old_page::install,
        early_heap::install,
        sound_effects::install,
        lists_of_returns::install,
        vehicle_search::install,
    ] {
        place(BUILD, base);
    }
    // And from going wrong. (Not `phone_exposure`: the native engine has a correction of its own in that place.)
    for place in [first_move::install, drawn_beside::install, water_order::install, water_clock::install, street_lamps::install, world_light::install, glass_under_water::install, light_cache::install, trees::install, tree_reflections::install, near_detail::install, no_rays::install, hdr_peak::install, light::hair_sun_shadows, photo_flash::install, script_rate::install, script_repairs::install] {
        place(BUILD, base);
    }
    if weather == Weather::Ours {
        crate::weather::install(BUILD, base);
    } else {
        tracing::warn!("weather: this engine's own weather is asked for (`weather` on rain or varied, LEONIDA_NATIVE_RAIN_FIX or LEONIDA_NATIVE_WEATHER_FIX), so LEONIDA_RAIN_FIX, LEONIDA_WEATHER_FIX and LEONIDA_WET_GROUND do nothing");
    }
    // SAFETY: the caller's promise.
    unsafe { mapmark::install_for(BUILD, base) };
    // « Save & quit » in the pause menu.
    mousehook::known(base);
    pause_entry::install(BUILD, base);
    says_what_they_did();
    tracing::info!("the usual engine's fixes of the game are in place");
}

/// What the game's scripts read through nothing, and a part of an object that goes between two looks at it (`leonida-loader`'s `script_reads.rs`,
/// `script_guard.rs`). Nothing of the game is changed. Whether any of it is on.
fn scripts(base: usize) -> bool {
    let turn_on = |name: &str, on: fn(&str, usize) -> bool, what: &str| {
        let asked = leonida_core::switch::on_by_default(name);
        let on = asked && on(BUILD, base);
        let so = if on { "on" } else if asked { "not for this program" } else { "off" };
        tracing::info!("{what}: {so} ({name})");
        on
    };
    let guard = turn_on("LEONIDA_SCRIPT_GUARD", leonida_loader::enable_script_guard, "script guard, for what this engine's own leaves");
    let reads = turn_on("LEONIDA_SCRIPT_READS", leonida_loader::enable_script_reads, "script reads, what a script reads through nothing is 0");
    guard || reads
}

/// Known faults of the game's own code, which goes on with an answer of its own (`leonida-loader`'s `title_faults.rs`). Nothing of the game is changed.
/// Whether they are on.
fn faults(base: usize) -> bool {
    if !leonida_core::switch::on_by_default("LEONIDA_FAULT_GUARD") {
        tracing::info!("fault guard: off (LEONIDA_FAULT_GUARD)");
        return false;
    }
    let skip = std::env::var("LEONIDA_FAULT_GUARD_SKIP").unwrap_or_default();
    let (on, unknown) = leonida_loader::enable_title_faults(BUILD, base, &skip);
    if !unknown.is_empty() {
        tracing::warn!("fault guard: LEONIDA_FAULT_GUARD_SKIP names no place {}", unknown.join(", "));
    }
    if on {
        tracing::info!(left_alone = skip, "fault guard: on, for known crashes of the title's own code");
    }
    on
}

/// Where they act they only count: a thread of ours says it now and then.
fn says_what_they_did() {
    static BEGUN: AtomicBool = AtomicBool::new(false);
    if BEGUN.swap(true, Relaxed) {
        return;
    }
    let says = || loop {
        std::thread::sleep(Duration::from_secs(5));
        script_repairs::say();
        for said in [leonida_loader::script_guard_notice(), leonida_loader::script_reads_notice(), leonida_loader::title_fault_notice(), detail_points::notice(), list_search::notice(), spare_jobs::notice()].into_iter().flatten() {
            tracing::warn!("{said}");
        }
    };
    if let Err(e) = std::thread::Builder::new().name("fixes' notices".into()).stack_size(256 << 10).spawn(says) {
        tracing::warn!("what the fixes did is not said: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_core::title_code::{in_file, player_copy};
    use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
    use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD};

    /// A read of `from` that failed at `at`.
    fn read_at(at: usize, from: usize) -> (EXCEPTION_RECORD, CONTEXT) {
        // SAFETY: both hold numbers and addresses alone.
        let (mut fault, mut ctx): (EXCEPTION_RECORD, CONTEXT) = unsafe { std::mem::zeroed() };
        (fault.ExceptionCode, fault.ExceptionAddress, fault.NumberParameters) = (EXCEPTION_ACCESS_VIOLATION, at as *mut _, 2);
        fault.ExceptionInformation[1] = from;
        ctx.Rip = at as u64;
        (fault, ctx)
    }

    /// The repairs of the scripts are the usual engine's, and find their place here.
    #[test]
    fn the_scripts_are_repaired_here_too() {
        const LINKS: leonida_game::hooks::CallSite = leonida_game::hooks::CallSite { rva: 0x299_4ACF, target: 0x3E0_91C0 };
        const CALL: usize = LINKS.rva;
        let mut image = vec![0_u8; CALL + 0x1000];
        image[CALL..CALL + 5].copy_from_slice(&LINKS.bytes());
        script_repairs::install(BUILD, image.as_mut_ptr() as usize);
        assert_eq!(image[CALL], 0xE8);
        assert_ne!(image[CALL..CALL + 5], LINKS.bytes());
    }

    /// What this engine's own guard of the scripts leaves, over the game's own code: a part that went between two looks (a player's stop in the city), and
    /// the reads of a script through nothing that ended the game for players of the usual engine. And nothing that is a real address.
    #[test]
    fn what_the_engines_own_guard_leaves_is_answered() {
        const INTERPRETER: std::ops::Range<usize> = 0x3de_2000..0x3de_a000;
        const PART: usize = 0x19b_b7f5;
        const READS: [usize; 3] = [0x3de_5030, 0x3de_527d, 0x3de_915c];
        let Some(file) = player_copy() else { return };
        let mut image = vec![0_u8; 0x4ab_0000];
        for (at, length) in [(INTERPRETER.start, INTERPRETER.len()), (0x19b_b000, 0x1000), (0x4aa_d000, 0x1000)] {
            image[at..at + length].copy_from_slice(in_file(&file, at, length).unwrap());
        }
        let base = image.as_ptr() as usize;
        let answers = |at: usize, from: usize| {
            let (fault, mut ctx) = read_at(base + at, from);
            let on = leonida_loader::answer_known_fault(&fault, &mut ctx);
            assert_eq!(on, ctx.Rip as usize != base + at, "{at:#x}");
            on
        };
        assert!(!answers(PART, 0x9c), "before it is turned on");
        assert!(scripts(base));
        assert!(answers(PART, 0x9c) && !answers(PART, 0x5000_0000));
        for at in READS {
            assert!(answers(at, 0x30), "{at:#x}");
            assert!(!answers(at, 0x5000_0000), "{at:#x}: an address that may have been there");
        }
        assert!(!answers(0x19b_b7c0, 0x9c), "a place nobody knows");
        let (_, ctx) = read_at(0, 0);
        assert_eq!(leonida_loader::known_faults_in_a_report(&ctx).iter().filter(|line| line.contains("script ")).count(), 2);
    }
}
