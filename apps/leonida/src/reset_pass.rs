//! A pass the title makes again only where what it is made from is there (`leonida_game::hooks::ResetPass`,
//! `LEONIDA_RESET_PASS`).
//!
//! An option of F1 that makes the renderer's textures again (the upscaler, the render size, a quality level) has the title
//! run its frame reset: 48 callbacks, one behind another. One makes a pass's states again from the pass's render target and
//! its effect and reads through both without a look: with either missing at that moment the title ended at +0x577D480.
//!
//! The callback is left out then. The pass keeps the states it had, which go by the target's format and not by its size, and
//! the next reset makes them again.
//!
//! On by default: it only acts where the title would end. `LEONIDA_RESET_PASS=0` (or `off`) leaves the title's callback.
// Adapted: see docs/credits.md.

use std::sync::atomic::{AtomicUsize, Ordering};

use leonida_game::hooks::{Loaded, ResetPass};

/// The callback as it was.
static PASS: AtomicUsize = AtomicUsize::new(0);
/// Where the title keeps the pointers to the pass's target and to its effect.
static POINTERS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// Whether both are there. (None are known before the hook is placed: the title then does as it always did.)
fn there(pointers: &[AtomicUsize; 2]) -> bool {
    pointers.iter().map(|p| p.load(Ordering::Acquire)).all(|at| {
        // SAFETY: a global of the title's image, which stays mapped; its threads write it, so it is read once.
        at == 0 || unsafe { (at as *const usize).read_volatile() } != 0
    })
}

extern "system" fn made_again() {
    if !there(&POINTERS) {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!("frame reset: a pass is not made again, its render target or its effect is not there; it keeps what it had (said once)");
        });
        return;
    }
    // SAFETY: what the detour stored before this could be reached: the callback as it was, which takes nothing.
    let title: extern "system" fn() = unsafe { std::mem::transmute(PASS.load(Ordering::Acquire)) };
    title();
}

/// Whether the code in the image at `base` loads `of` where the table says.
///
/// # Safety
/// The image the table is for is mapped at `base`.
unsafe fn loads(of: &Loaded, base: usize) -> bool {
    let (at, distance) = of.distance();
    // SAFETY: by the contract; four bytes of the image's code.
    unsafe { ((base + at) as *const [u8; 4]).read_unaligned() == distance }
}

/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn place(table: &ResetPass, base: usize) -> Result<(), String> {
    let of = [table.target, table.effect];
    // SAFETY: the caller's.
    if !of.iter().all(|of| unsafe { loads(of, base) }) {
        return Err("the title's code is not the one the table names".into());
    }
    for (place, of) in POINTERS.iter().zip(of) {
        place.store(base + of.at, Ordering::Release);
    }
    let f = &table.pass;
    // SAFETY: a function of this exact image, compared first, that takes nothing; no title code runs yet.
    unsafe { leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, made_again as *const () as usize, &PASS) }.map_err(|e| e.to_string())
}

/// Guards the callback in the image at `base` if there is a table for its build and the switch has not turned it off. Call
/// before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_RESET_PASS") {
        tracing::info!("frame reset: its passes made again whatever is there (LEONIDA_RESET_PASS)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.reset_pass) else {
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::debug!("hook: a pass of the frame reset at title+{:#x} is made again where it can be", table.pass.rva),
        Err(e) => tracing::warn!("frame reset: a pass's callback left as the title has it: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    #[test]
    fn the_pass_is_made_again_only_with_both() {
        for (values, made) in [([1usize, 1], true), ([0, 1], false), ([1, 0], false)] {
            let pointers = [0, 1].map(|i| AtomicUsize::new(&raw const values[i] as usize));
            assert_eq!(there(&pointers), made, "{values:?}");
        }
        assert!(there(&[const { AtomicUsize::new(0) }; 2]), "nothing known of them");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: both pointers are loaded inside
    /// the callback, and each is read through right behind its load.
    #[test]
    fn the_pointers_are_the_titles() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic};
        let t = leonida_game::hooks::hooks(BUILD).and_then(|h| h.reset_pass).expect("the build's entry");
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let bytes = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        assert!(t.pass.entry.is(bytes(t.pass.rva, t.pass.entry.length())));
        for of in [t.target, t.effect] {
            assert!((t.pass.rva..t.pass.rva + 0x400).contains(&of.by));
            let load = Decoder::with_ip(64, bytes(of.by, 7), of.by as u64, DecoderOptions::NONE).decode();
            assert_eq!((load.mnemonic(), load.len(), load.memory_displacement64()), (Mnemonic::Mov, 7, of.at as u64));
            assert_eq!(bytes(of.distance().0, 4), of.distance().1);
        }
    }
}
