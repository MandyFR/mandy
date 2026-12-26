//! The scripts' objects are collected until none is left as a session ends (`leonida_game::hooks::ScriptEnd`,
//! `LEONIDA_SCRIPT_END`).
//!
//! As a session ends (another save, back to the story, the way out) the title takes its scripts down, has their objects
//! collected, then takes down the pools the objects were in, and stops itself if a pool still has one. An object with
//! something to do at its end keeps all it names until that is done, which is after the collection: another one is
//! needed. The collection says whether any object had something to do, and at the nine other places where the title
//! needs all of them gone it repeats it until none has. Here it does it once.
//!
//! It is repeated here as well, as many times as [`MOST`] says. On by default: at the end of a session alone, and the
//! first collection is the title's. `LEONIDA_SCRIPT_END=0` (or `off`) leaves the title's code. Nothing is placed unless
//! the code the table names is there. (A pool that still has an object: `scripts` of `LEONIDA_FAULT_GUARD`.)

use std::sync::atomic::{AtomicUsize, Ordering};

/// Objects that make new ones at their end could go on for ever.
const MOST: u32 = 64;

/// The title's collection: no arguments; whether any object had something to do at its end.
static COLLECT: AtomicUsize = AtomicUsize::new(0);

/// Repeats `collect` until nothing had to be done; how many times it ran.
fn until_none(mut collect: impl FnMut() -> bool) -> u32 {
    (1..=MOST).find(|_| !collect()).unwrap_or(MOST)
}

/// In place of the title's one collection, whose answer it does not look at.
extern "system" fn collected() -> u8 {
    // SAFETY: the title's function, set before the hook was placed, on the thread and at the point the title calls it.
    let collect = unsafe { std::mem::transmute::<usize, extern "system" fn() -> u8>(COLLECT.load(Ordering::Relaxed)) };
    let times = until_none(|| collect() != 0);
    tracing::info!(times, "script end: the scripts' objects were collected as the session ended (LEONIDA_SCRIPT_END)");
    0
}

/// Places the collection in the image at `base` if there is a table for its build and the switch has not turned it off.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_SCRIPT_END") {
        tracing::info!("script end: off (LEONIDA_SCRIPT_END)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.script_end) else {
        return;
    };
    // SAFETY: mapped code of this image (the table is for its hash), read before anything is written.
    if [table.around, table.collect].iter().any(|f| unsafe { f.entry.read(base + f.rva) }.is_none()) {
        tracing::warn!("script end: the title's code is not the one the table names; left as it is");
        return;
    }
    COLLECT.store(base + table.once.target, Ordering::Relaxed);
    // SAFETY: a direct call of this exact image (`call_site` compares it), of a function without arguments whose answer is
    // not looked at; no title code runs yet.
    match unsafe { leonida_loader::call_site(base + table.once.rva, &table.once.bytes(), collected as *const () as usize) } {
        Ok(()) => tracing::info!("hook: the scripts' objects are collected until none is left (LEONIDA_SCRIPT_END)"),
        Err(e) => tracing::warn!("script end: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_collection_is_repeated_while_an_object_had_something_to_do() {
        let run = |left: u32| {
            let (mut left, mut times) = (left, 0);
            let said = until_none(|| {
                times += 1;
                let some = left != 0;
                left = left.saturating_sub(1);
                some
            });
            assert_eq!(said, times);
            times
        };
        assert_eq!((run(0), run(1), run(3)), (1, 2, 4), "until one that finds nothing");
        assert_eq!(run(1000), MOST, "and not for ever");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: between the scripts' end and
    /// the pools', one call of the collection, whose answer nobody looks at.
    #[test]
    fn the_collection_is_the_title_s() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic};
        const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
        let t = leonida_game::hooks::hooks(BUILD).and_then(|h| h.script_end).expect("the build's entry");
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        for f in [t.around, t.collect] {
            let there = leonida_core::title_code::in_file(&file, f.rva, f.entry.length()).expect("in the file");
            assert!(f.entry.is(there), "title+{:#x}", f.rva);
        }
        assert_eq!(t.collect.rva, t.once.target);
        let there = leonida_core::title_code::in_file(&file, t.once.rva, 10).expect("in the file");
        let code: Vec<_> = Decoder::with_ip(64, there, t.once.rva as u64, DecoderOptions::NONE).iter().collect();
        assert_eq!(code[0].near_branch64(), t.once.target as u64);
        assert_eq!(code[1].mnemonic(), Mnemonic::Call, "the next thing it does");
    }
}
