//! What the game's scripts are told of the frame rate (`leonida_game::hooks::Hooks::script_rate`, `LEONIDA_SCRIPT_RATE`).
//!
//! One command of the scripts answers how many frames a second the title runs for: 30, 40 or 60 on a console. With the limit out of the
//! way the title runs for up to 1,000, and that is what the scripts heard. One that turns seconds into frames by it waits many times too
//! long at the rate a PC really has. Above [`HIGHEST`] they hear [`FASTEST`] now, the fastest the title itself has. A limit a player would
//! set for their screen is told as it is, and the rate itself stays as asked for.
//!
//! On by default; `LEONIDA_SCRIPT_RATE=0` (or `off`) leaves the title's code.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use leonida_game::hooks::CallSite;

const HIGHEST: i32 = 300;
const FASTEST: i32 = 60;

/// The title's own answer.
static RATE: AtomicUsize = AtomicUsize::new(0);

fn told(asked: i32) -> i32 {
    if asked > HIGHEST { FASTEST } else { asked }
}

unsafe extern "system" fn rate() -> i32 {
    static SAID: AtomicBool = AtomicBool::new(false);
    // SAFETY: the function the call went to, compared as it was placed: no arguments, a number back.
    let asked = unsafe { std::mem::transmute::<usize, unsafe extern "system" fn() -> i32>(RATE.load(Relaxed))() };
    let told = told(asked);
    if told != asked && !SAID.swap(true, Relaxed) {
        tracing::info!("script rate: the title runs for {asked} frames a second, its scripts are told {told}");
    }
    told
}

/// # Safety
/// `base` is where the image the site is of is mapped, and no title code runs yet.
unsafe fn place(site: CallSite, base: usize) -> Result<(), String> {
    RATE.store(base + site.target, Relaxed);
    // SAFETY: a direct call of this exact image (`call_site` compares it), of a function ours takes and answers the same as.
    unsafe { leonida_loader::call_site(base + site.rva, &site.bytes(), rate as *const () as usize) }.map_err(|e| e.to_string())
}

/// Places it in the image at `base` if there is a table for its build and the switch has not turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_SCRIPT_RATE") {
        tracing::info!("script rate: off (LEONIDA_SCRIPT_RATE)");
        return;
    }
    let Some(site) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.script_rate) else {
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(site, base) } {
        Ok(()) => tracing::info!("hook: scripts are told a frame rate the title has (LEONIDA_SCRIPT_RATE)"),
        Err(e) => tracing::warn!("script rate: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_is_told_as_it_is_and_none_as_the_titles_fastest() {
        assert_eq!([30, 40, 60, 144, 300, 301, 1000].map(told), [30, 40, 60, 144, 300, 60, 60]);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_command_asks_the_titles_rate() {
        const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
        let site = leonida_game::hooks::hooks(BUILD).and_then(|h| h.script_rate).expect("the build's entry");
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let there = leonida_core::title_code::in_file(&file, site.rva, 14).expect("in the file");
        // The call; the scripts' own numbers (rcx = [rsi+8]); the answer made 64 bits wide and written to the first of them.
        assert_eq!(there[..5], site.bytes());
        assert_eq!(there[5..], [0x48, 0x8b, 0x4e, 0x08, 0x48, 0x98, 0x48, 0x89, 0x01]);
    }
}
