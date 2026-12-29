//! Whether a cutscene plays, asked while the world loads (`leonida_game::hooks::CutsceneQuestion`,
//! `LEONIDA_CUTSCENE_QUESTION`).
//!
//! The title answers by the script that runs on the thread that asks, and reads through what it finds of it without a look.
//! While the world loads there is none, and the title ended there, at +0x1D7B3B0; a mod that asks at every tick does so
//! some seconds after the start. Without a script no cutscene plays that the question could mean, so the answer is no.
//!
//! On by default: it only acts where the title would end. `LEONIDA_CUTSCENE_QUESTION=0` (or `off`) leaves the title's code.
// Adapted: see docs/credits.md.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use leonida_game::hooks::CutsceneQuestion;

/// The function as it was.
static TITLES: AtomicUsize = AtomicUsize::new(0);
/// What it looks at first, the script's number and what is kept of it, as addresses.
static PLACES: OnceLock<[usize; 3]> = OnceLock::new();

/// Whether the function finds what it reads through.
fn can_answer(there: bool, script: impl FnOnce() -> usize) -> bool {
    there || script() != 0
}

extern "system" fn asked() -> u8 {
    if let Some(&[there, number, script]) = PLACES.get() {
        // SAFETY: a pointer of the title's image, which stays mapped, read once.
        let there = unsafe { (there as *const usize).read_volatile() } != 0;
        let script = || {
            // SAFETY: the title's two functions, compared before the hook was placed, asked as the title asks them there.
            unsafe {
                let number_of: extern "system" fn(*mut u32) = std::mem::transmute(number);
                let kept_of: extern "system" fn(u32) -> usize = std::mem::transmute(script);
                let mut number = 0;
                number_of(&mut number);
                kept_of(number)
            }
        };
        if !can_answer(there, script) {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!("cutscene question: asked where no script runs, the answer is no (said once)"));
            return 0;
        }
    }
    // SAFETY: what the detour stored before this could be reached: the function as it was, without arguments.
    let title: extern "system" fn() -> u8 = unsafe { std::mem::transmute(TITLES.load(Ordering::Acquire)) };
    title()
}

/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn place(table: &CutsceneQuestion, base: usize) -> Result<(), String> {
    // SAFETY: the caller's: code of this image, only read.
    if [table.number, table.script].iter().any(|f| unsafe { f.entry.read(base + f.rva) }.is_none()) {
        return Err("the title's code is not the one the table names".into());
    }
    let _ = PLACES.set([base + table.there, base + table.number.rva, base + table.script.rva]);
    let f = &table.asked;
    // SAFETY: a function of this exact image, compared first, of the same signature; no title code runs yet.
    unsafe { leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, asked as *const () as usize, &TITLES) }.map_err(|e| e.to_string())
}

/// Guards the question in the image at `base` if there is a table for its build and the switch has not turned it off. Call
/// before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_CUTSCENE_QUESTION") {
        tracing::info!("cutscene question: the title's own (LEONIDA_CUTSCENE_QUESTION)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.cutscene_question) else {
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::debug!("hook: whether a cutscene plays, at title+{:#x}, can be asked while the world loads", table.asked.rva),
        Err(e) => tracing::warn!("cutscene question: left as the title has it: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_asked_only_where_there_is_something_to_read() {
        assert!(!can_answer(false, || 0));
        assert!(can_answer(false, || 0x1000));
        assert!(can_answer(true, || unreachable!()), "no script is looked up then");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: the pointer is compared first,
    /// then come the two calls, and what the second gives is read through.
    #[test]
    fn the_question_is_the_titles() {
        use iced_x86::{Decoder, DecoderOptions, FlowControl, Register};
        const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
        let t = leonida_game::hooks::hooks(BUILD).and_then(|h| h.cutscene_question).expect("the build's entry");
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let bytes = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        for f in [t.asked, t.number, t.script] {
            assert!(f.entry.is(bytes(f.rva, f.entry.length())), "title+{:#x}", f.rva);
        }
        let code: Vec<_> = Decoder::with_ip(64, bytes(t.asked.rva, 0x60), t.asked.rva as u64, DecoderOptions::NONE).iter().collect();
        assert!(code.iter().any(|i| i.is_ip_rel_memory_operand() && i.ip_rel_memory_address() == t.there as u64));
        let calls: Vec<_> = code.iter().filter(|i| i.flow_control() == FlowControl::Call).map(|i| i.near_branch64()).collect();
        assert_eq!(calls[..2], [t.number.rva as u64, t.script.rva as u64]);
        let read = code.iter().find(|i| i.memory_displacement64() == 0x248).expect("read through at once");
        assert_eq!((read.memory_base(), read.ip()), (Register::RAX, 0x1D7_B3B0));
    }
}
