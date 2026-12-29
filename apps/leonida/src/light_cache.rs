//! The light cache is cleared after a change of the graphics settings (`leonida_game::hooks::LightCache`,
//! `LEONIDA_LIGHT_CACHE_CLEAR`).
//!
//! A change of the settings during play has the title make the buffers and pictures of its light cache again, with whatever
//! their memory held before, and ask for them to be cleared: it sets a flag. But the preparation of each frame writes that
//! flag anew before anybody reads it, and only from whether a loading screen has just gone. So the request is lost, and
//! light keeps colours that were never there.
//!
//! The request now goes where the preparation looks: into the byte that says that the last frame had a loading screen,
//! which lies right behind the flag. The next frame has none, so its preparation finds that one has just gone and sets the
//! flag itself. One byte of the title's code changes, the distance to what it writes.
//!
//! The defect is in the title's own code, not in how it runs here. On by default: the title means to clear it.
//! `LEONIDA_LIGHT_CACHE_CLEAR=0` (or `off`) leaves its request. Nothing is written unless both places are the ones the table
//! names.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use leonida_game::hooks::LightCache;

/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn place(table: &LightCache, base: usize) -> Result<(), String> {
    let LightCache { asks, decides } = table;
    // SAFETY: the caller's; a few bytes of the image's code.
    if unsafe { decides.entry.read(base + decides.rva) }.is_none() {
        return Err("the title's code is not the one the table names".into());
    }
    // SAFETY: as above; the instruction is compared first and stays one of its length.
    unsafe { leonida_loader::patch_part(base + asks.rva, &asks.old, asks.at, asks.to) }.map_err(|e| e.to_string())
}

/// Makes the change in the image at `base` if there is a table for its build and the switch has not turned it off. Call
/// before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_LIGHT_CACHE_CLEAR") {
        tracing::info!("light cache: not cleared after a change of the settings, as the title leaves it (LEONIDA_LIGHT_CACHE_CLEAR=0)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.light_cache) else {
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::info!("hook: the light cache is cleared after a change of the graphics settings (LEONIDA_LIGHT_CACHE_CLEAR)"),
        Err(e) => tracing::warn!("light cache: not cleared after a change of the settings: {e}"),
    }
}

#[cfg(test)]
mod tests {
    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: the request writes one byte, and
    /// with the change the byte the preparation compares, right behind it.
    #[test]
    fn the_request_goes_where_the_preparation_looks() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic};
        let t = leonida_game::hooks::hooks(crate::hooks::RETAIL_BUILD).and_then(|h| h.light_cache).expect("the build's entry");
        assert_eq!((t.asks.old.length(), t.asks.new.length(), t.asks.at, t.asks.to.len()), (7, 7, 2, 1));
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let at = |rva, len| leonida_core::title_code::in_file(&file, rva, len).expect("in the file").to_vec();
        let one = |code: &[u8], rva: usize| Decoder::with_ip(64, code, rva as u64, DecoderOptions::NONE).decode();
        let mut asks = at(t.asks.rva, 7);
        assert!(t.asks.old.is(&asks));
        let before = one(&asks, t.asks.rva);
        asks[t.asks.at] = t.asks.to[0];
        assert!(t.asks.new.is(&asks));
        let after = one(&asks, t.asks.rva);
        for i in [&before, &after] {
            assert_eq!((i.mnemonic(), i.len(), i.immediate8()), (Mnemonic::Mov, 7, 1));
        }
        let decides = at(t.decides.rva, 6);
        assert!(t.decides.entry.is(&decides));
        let decides = one(&decides, t.decides.rva);
        assert_eq!((decides.mnemonic(), decides.len()), (Mnemonic::Cmp, 6));
        assert_eq!(after.memory_displacement64(), decides.memory_displacement64());
        assert_eq!(before.memory_displacement64() + 1, after.memory_displacement64());
    }
}
