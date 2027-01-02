//! What is changed in the engine itself, apart from the functions that reached for the console (those are [`crate::render`]'s, [`crate::system`]'s
//! and the sound's): mistakes of its own that a PC brings out, sizes it has for one screen only, and what the player's settings ask of it.
//!
//! All of it is of one build of the game. Every change compares the bytes it replaces first; one that does not fit stops the start, for then the
//! program is not the one these tables are of.
use std::sync::atomic::AtomicUsize;

use leonida_native_game::hooks::{Function, Hooks};

mod asked_for;
mod async_kept;
mod audio_cmd_ring;
pub(crate) mod bones;
mod buffer_deadline;
pub(crate) mod bvh_pool;
pub(crate) mod card_records;
mod image;
mod patch_pair;
mod phone_exposure;
pub mod budget;
pub mod car_detail;
pub mod crowds;
pub mod cutscene_bars;
pub mod finer;
pub mod effects;
mod detail_turns;
mod early_lists;
mod fade_in;
mod fast_sim;
pub mod first_person;
pub mod full_reflections;
mod hair_shadow;
mod held_pages;
pub(crate) mod hour;
mod instance_blocks;
mod instance_list;
mod job_share;
pub(crate) mod jobs;
pub(crate) mod list_room;
pub(crate) mod longest;
pub mod map_cursor;
pub(crate) mod path_tracing;
#[cfg(test)]
pub(crate) mod mapped;
mod no_effects;
pub(crate) mod object_room;
pub(crate) mod order;
mod phase_room;
pub(crate) mod phases;
mod queue_put;
pub mod rain;
mod rain_range;
mod ranges;
mod ray_gather;
pub(crate) mod ray_rows;
mod ray_scene;
mod record_guard;
mod record_room;
mod reflection_tiles;
mod requests;
pub(crate) mod round;
pub mod shapes;
mod shared_pages;
mod shorter;
mod shared_shader;
mod small;
mod sooner;
mod steady_places;
mod tables;
mod textures;
pub mod threads;
mod unheld;
mod uploads;
pub mod view_angle;
pub(crate) mod waits;
mod weather;
mod weathers;
pub mod wide_interface;

pub use small::leave_out_levels;

/// Whether this engine sees to the weather itself, as it was asked to: the usual engine's fixes of it (`leonida-native-usual`) go to the same places.
pub fn own_weather() -> bool {
    let rain = std::env::var("LEONIDA_NATIVE_RAIN_FIX").is_ok_and(|v| matches!(v.trim(), "1" | "on" | "true"));
    rain || weather::asked() || crate::settings::wanted(leonida_native_game::settings::Target::WeatherLook).is_some_and(|look| look != 0.0)
}

/// Whether one of the changes that are on by themselves is: unless its variable says otherwise.
fn enabled(name: &str) -> bool {
    std::env::var_os(name).is_none() || leonida_native_core::switch::on(name)
}

/// Where the engine has its functions and data.
pub fn places() -> Result<&'static Hooks, String> {
    leonida_native_game::hooks::hooks(crate::title::BUILD).ok_or_else(|| "the engine: no table for this build of the game".into())
}

/// What a table must have for this build.
fn known<T>(entry: Option<T>, what: &str) -> Result<T, String> {
    entry.ok_or_else(|| format!("the engine: {what} is not in the table for this build"))
}

/// Puts `ours` before a function of the engine's, which can be called through `original` from then on.
///
/// # Safety
/// `f` is of the program mapped at `base`, of which nothing runs yet, and `ours` has the function's signature.
unsafe fn before(base: usize, f: &Function, ours: usize, original: &AtomicUsize, what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    unsafe { leonida_native_loader::detour(base + f.rva, f.entry, f.rip_relative, ours, original) }.map_err(|e| format!("the engine: {what} at +{:#x}: {e}", f.rva))
}

/// Changes some bytes of the engine's code.
///
/// # Safety
/// `rva` is in the program mapped at `base`, and nobody runs that code now.
unsafe fn change(base: usize, rva: usize, old: &[u8], new: &[u8], what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    unsafe { leonida_native_loader::patch(base + rva, old, new) }.map_err(|e| format!("the engine: {what} at +{rva:#x}: {e}"))
}

/// The same for what only keeps the engine from an error of its own, and on which nothing else of ours rests. Where a mod has changed the place already
/// (some mend the same errors), its change stays, and the game starts.
///
/// # Safety
/// As [`change`].
unsafe fn mend(base: usize, rva: usize, old: &[u8], new: &[u8], what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    match unsafe { leonida_native_loader::patch(base + rva, old, new) } {
        Err(leonida_native_loader::DetourError::OtherCode(_)) => {
            tracing::warn!("the engine: {what}: something, a mod perhaps, has changed the place at +{rva:#x} before us; that stays, ours is left out");
            Ok(())
        }
        done => done.map_err(|e| format!("the engine: {what} at +{rva:#x}: {e}")),
    }
}

/// The calling thread's block of the program's thread-local data (nought: it has none).
pub(crate) fn thread_block() -> usize {
    let array: usize;
    // SAFETY: the thread's own pointer to its array of blocks.
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags)) };
    match leonida_native_loader::title_tls_index() {
        // SAFETY: the array has a place for every module with such data.
        Some(slot) if array != 0 => unsafe { ((array + slot as usize * 8) as *const usize).read() },
        _ => 0,
    }
}

/// What comes last: [`ray_gather`], because it compares all the code it does the work of, and what others put in there counts; and the calls of [`waits`], one of which
/// stands in a function that another change compares.
///
/// # Safety
/// As [`install`], with all other changes in place.
pub unsafe fn finish(base: usize) {
    // SAFETY: by contract.
    if let Err(why) = unsafe { waits::install_calls(base) } {
        tracing::warn!("{why}; the two threads' waits for each other are not looked at");
    }
    if crate::title::BUILD == image::BUILD && crate::render::finds_with_rays() {
        ray_gather::install(base);
    }
}

/// Puts all of them in place.
///
/// # Safety
/// The program of this build ([`crate::title::BUILD`]) is mapped at `base` and nothing of it runs yet; the settings are loaded.
pub unsafe fn install(base: usize) -> Result<(), String> {
    let hooks = places()?;
    // SAFETY: by contract.
    unsafe {
        audio_cmd_ring::start(crate::title::BUILD, base)?;
        buffer_deadline::install(crate::title::BUILD, base)?;
        bvh_pool::install(crate::title::BUILD, base, crate::render::card_memory());
        ray_scene::install(crate::title::BUILD, base);
        phone_exposure::install(crate::title::BUILD, base)?;
        ranges::install(base, hooks)?;
        tables::install(base, hooks)?;
        bones::install(base)?;
        textures::install(base)?;
        if let Err(e) = asked_for::install(base) {
            tracing::warn!("LEONIDA_NATIVE_ASKED_FOR: {e}");
        }
        small::install(base, hooks)?;
        jobs::install(base)?;
        job_share::install(base)?;
        // (A frame less early at the worst: no reason not to start.)
        if let Err(why) = waits::install(base) {
            tracing::warn!("{why}; the engine waits as it did");
        }
        detail_turns::install(base);
        early_lists::install(base);
        order::install(base, hooks)?;
        phase_room::install(base)?;
        queue_put::install(base)?;
        effects::install(base, known(hooks.aim_vignette.as_ref(), "the dark corners while aiming")?)?;
        first_person::install(base, hooks)?;
        view_angle::install(base)?;
        crowds::install(base, hooks)?;
        steady_places::install(crate::title::BUILD, base);
        car_detail::install(base, hooks)?;
        rain_range::install(base, hooks)?;
        reflection_tiles::install(base, hooks)?;
        full_reflections::install(base);
        weathers::install(base)?;
        requests::install(base)?;
        uploads::install(base)?;
        object_room::install(base)?;
        list_room::install(base)?;
        shared_shader::install(base)?;
        shared_pages::install(base);
        fade_in::install(base);
        hair_shadow::install(base)?;
        no_effects::install(base)?;
        unheld::install(base, hooks);
    }
    cutscene_bars::install(base);
    hour::install(base);
    // SAFETY: by contract.
    unsafe { finer::install(base) };
    // (Ends of the game players met, kept from happening.)
    record_guard::install(crate::title::BUILD, base);
    record_room::install(crate::title::BUILD, base);
    instance_list::install(crate::title::BUILD, base);
    // (Only looked at.)
    // SAFETY: by contract.
    unsafe { card_records::install(base) };
    // (Only if it is asked for: `LEONIDA_NATIVE_FAST_SIM=1`.)
    // SAFETY: all engine sites are still idle. Abort startup on a partial installation.
    unsafe { fast_sim::install(base)? };
    // SAFETY: by contract.
    unsafe { sooner::install(base) };
    // SAFETY: by contract. (Behind `fast_sim`, which does all of one of these functions if it is asked for.)
    unsafe { shorter::install(base)? };
    // SAFETY: by contract.
    unsafe {
        instance_blocks::install(base);
        held_pages::install(base);
    }
    // (These two only if they are asked for: `LEONIDA_NATIVE_WEATHER_FIX=1`, `LEONIDA_NATIVE_RAIN_FIX=1` or the setting. Else the usual engine's are there.)
    if own_weather() {
        weather::install(base);
        rain::install(base, weather::installed());
    }
    tracing::info!("the engine: every change is in place");
    Ok(())
}
