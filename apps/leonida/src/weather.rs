//! The title's weather, put right where its build 1.0.2.1 leaves it wrong: once a frame, after
//! the title's own update of it and on the same thread, so that nothing of the title's reads it
//! meanwhile (`leonida_game::hooks::Weather`).
//!
//! - [`rain`]: rain falls in free roam (`LEONIDA_RAIN_FIX`).

use std::sync::atomic::{AtomicUsize, Ordering};

mod rain;

/// The title's update as it was.
static UPDATE: AtomicUsize = AtomicUsize::new(0);

/// In place of the title's update of its weather.
extern "system" fn updated() {
    // SAFETY: the detour stored the function before the first call could come here.
    let update: extern "system" fn() = unsafe { std::mem::transmute(UPDATE.load(Ordering::Acquire)) };
    update();
    // SAFETY: the title's weather thread, right after its update.
    unsafe { rain::after_update() };
}

/// Hooks the weather's update of the image at `base`, if there is a table for its build and a
/// switch that wants it. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let rain = leonida_core::switch::on_by_default("LEONIDA_RAIN_FIX");
    if !rain {
        tracing::info!("rain: left as the title makes it (LEONIDA_RAIN_FIX=0)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.weather) else {
        tracing::warn!("weather: none known for this build, left as the title makes it");
        return;
    };
    rain::prepare(&table, base);
    let f = &table.update;
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, its entry compared by the call; the
    // replacement has the function's signature and no title code runs yet.
    match unsafe { leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, updated as *const () as usize, &UPDATE) } {
        Ok(()) => tracing::info!("hook: the weather's update at title+{:#x} (rain falls in free roam; LEONIDA_RAIN_FIX=0 leaves it)", f.rva),
        Err(e) => tracing::warn!("hook: the weather's update at title+{:#x} not placed: {e}; it may not rain in free roam", f.rva),
    }
}
