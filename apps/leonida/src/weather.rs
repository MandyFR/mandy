//! The title's weather, put right where its build 1.0.2.1 leaves it wrong: once a frame, after
//! the title's own update of it and on the same thread, so that nothing of the title's reads it
//! meanwhile (`leonida_game::hooks::Weather`).
//!
//! - [`rain`]: rain falls in free roam (`LEONIDA_RAIN_FIX`);
//! - [`ground`]: the ground gets wet under it (`LEONIDA_WET_GROUND`);
//! - [`schedule`]: the season's weather goes on after a script has changed it
//!   (`LEONIDA_WEATHER_FIX`).

use std::sync::atomic::{AtomicUsize, Ordering};

mod ground;
mod rain;
mod schedule;

#[allow(unused_imports)]
pub use ground::drops_fall;

/// Has [`drops_fall`] know, whatever of this is in place, for the image mapped at `base` for good.
///
/// # Safety
/// It is: the build of that hash.
#[allow(dead_code)]
pub unsafe fn drops_fall_at(blake3_hex: &str, base: usize) {
    if let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.weather) {
        // SAFETY: by contract.
        unsafe { ground::look_at(&table, base) };
    }
}

/// The title's update as it was.
static UPDATE: AtomicUsize = AtomicUsize::new(0);

/// In place of the title's update of its weather.
extern "system" fn updated() {
    // SAFETY: the detour stored the function before the first call could come here.
    let update: extern "system" fn() = unsafe { std::mem::transmute(UPDATE.load(Ordering::Acquire)) };
    schedule::before_update();
    update();
    schedule::after_update();
    // SAFETY: the title's weather thread, right after its update.
    unsafe {
        let asked = rain::after_update();
        ground::after_update(asked);
    }
}

/// Hooks the weather's update of the image at `base`, if there is a table for its build and a
/// switch that wants it. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let on = |name: &str, what: &str| {
        let on = leonida_core::switch::on_by_default(name);
        if !on {
            tracing::info!("weather: {what} left as the title has it ({name}=0)");
        }
        on
    };
    let (rain, schedule) = (on("LEONIDA_RAIN_FIX", "the rain"), on("LEONIDA_WEATHER_FIX", "the schedule"));
    let ground = on("LEONIDA_WET_GROUND", "how wet the ground gets");
    if !rain && !schedule && !ground {
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.weather) else {
        tracing::warn!("weather: none known for this build, left as the title has it");
        return;
    };
    if schedule {
        // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
        match unsafe { schedule::install(&table, base) } {
            Ok(()) => tracing::info!("hook: the weather's schedule goes on after a script's change (LEONIDA_WEATHER_FIX=0 leaves it)"),
            Err(e) => tracing::warn!("hook: the weather's schedule: {e}; a script's weather may stay for good"),
        }
    }
    if rain {
        rain::prepare(&table, base, ground);
    }
    if ground {
        // SAFETY: as above.
        match unsafe { ground::install(&table, base) } {
            Ok(()) => tracing::info!("hook: the ground gets wet while it rains in free roam (LEONIDA_WET_GROUND=0 leaves it)"),
            Err(e) => tracing::warn!("hook: the wet ground: {e}; it may stay dry under the rain"),
        }
    }
    let f = &table.update;
    // SAFETY: as above, its entry compared by the call; the replacement has the function's signature.
    match unsafe { leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, updated as *const () as usize, &UPDATE) } {
        Ok(()) if rain => tracing::info!("hook: the weather's update at title+{:#x} (rain falls in free roam; LEONIDA_RAIN_FIX=0 leaves it)", f.rva),
        Ok(()) => tracing::info!("hook: the weather's update at title+{:#x}", f.rva),
        Err(e) => tracing::warn!("hook: the weather's update at title+{:#x} not placed: {e}; it may not rain in free roam", f.rva),
    }
}
