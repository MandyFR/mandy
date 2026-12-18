//! Hair lit by the sun from behind, put in the sun's hair shadows
//! (`leonida_game::hooks::HairBacklight`).
//!
//! At the title's `rt_local_shadows` of Low (the layer's own hold on it) the strand-hair submit
//! does not set bit 28 of the hair's draw flags, so no hair box is made for the sun's tiled
//! shadows, the hair's tiles go through the alpha program and hair lit from behind or beside
//! glows through its whole volume. The three boot bytes the flag is composed from are left as the
//! title made them (the local lights' ray-traced shadows depend on them); the block that reads
//! them is made to set the bit.
//!
//! Off unless `LEONIDA_HAIR_BACKLIGHT` is `1`, `on`, `true` or `yes`: it runs, on hair, shadow
//! programs that are special cases of the translator (`stripped_gone.rs`, `whole.rs`) and that no
//! hair has gone through yet, so it waits for a checked run. Nothing is written unless the block
//! holds the bytes the table names.

use leonida_game::hooks::HairBacklight;

/// Whether `LEONIDA_HAIR_BACKLIGHT` sets the fix (only `1`, `on`, `true` or `yes` does).
fn enabled(value: Option<&str>) -> bool {
    matches!(
        value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "on" | "true" | "yes")
    )
}

/// Whether the code at the block is the one the table names.
fn is_stock(code: &[u8], table: &HairBacklight) -> bool {
    code == table.block
}

/// Sets bit 28 of the hair's draw flags in the image at `base`, if it is a build the table is for
/// and the switch has not turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !enabled(std::env::var("LEONIDA_HAIR_BACKLIGHT").ok().as_deref()) {
        tracing::info!(
            "hair backlight: left as the title has it (default; LEONIDA_HAIR_BACKLIGHT=1 sets it)"
        );
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.hair_backlight) else {
        tracing::debug!("hook: none for this build (hair backlight)");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; a read of its code.
    let code =
        unsafe { std::slice::from_raw_parts((base + table.rva) as *const u8, table.block.len()) };
    if !is_stock(code, &table) {
        tracing::warn!(
            "hook: hair backlight not set: title+{:#x} is not the code the table names \
             (another build?)",
            table.rva
        );
        return;
    }
    // SAFETY: the start of a block of this image, compared above, that the title enters only at
    // its first byte; the bytes replaced are three whole instructions, those written are whole
    // instructions ending in a jump to where the block ends; no title code runs yet.
    let old = &table.block[..table.new.len()];
    match unsafe { leonida_loader::patch(base + table.rva, old, table.new) } {
        Ok(()) => tracing::info!(
            "hook: hair backlight set: hair is in the sun's hair shadows whatever \
             rt_local_shadows is (title+{:#x}; LEONIDA_HAIR_BACKLIGHT=1)",
            table.rva
        ),
        Err(e) => tracing::warn!(
            "hook: hair backlight at title+{:#x} not set: {e}",
            table.rva
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, Mnemonic};

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    fn table() -> HairBacklight {
        leonida_game::hooks::hooks(BUILD)
            .and_then(|h| h.hair_backlight)
            .expect("the build's hair_backlight entry")
    }

    fn decode(bytes: &[u8], at: u64) -> Vec<iced_x86::Instruction> {
        let mut d = Decoder::with_ip(64, bytes, at, DecoderOptions::NONE);
        let mut out = Vec::new();
        while d.can_decode() {
            out.push(d.decode());
        }
        out
    }

    #[test]
    fn the_switch_is_off_unless_asked() {
        for no in [
            None,
            Some(""),
            Some("0"),
            Some(" off "),
            Some("FALSE"),
            Some("no"),
            Some("2"),
        ] {
            assert!(!enabled(no), "{no:?}");
        }
        for yes in ["1", " on ", "TRUE", "yes"] {
            assert!(enabled(Some(yes)), "{yes}");
        }
    }

    /// The patch's jump lands where the block's own last jump lands.
    #[test]
    fn both_jumps_land_where_the_block_ends() {
        let t = table();
        let ours = decode(t.new, t.rva as u64);
        let jmp = ours
            .iter()
            .find(|i| i.mnemonic() == Mnemonic::Jmp)
            .expect("a jmp");
        assert_eq!(jmp.near_branch_target(), t.join as u64);
        let stock = decode(t.block, t.rva as u64);
        let last = stock.last().expect("instructions");
        assert_eq!(last.mnemonic(), Mnemonic::Jmp);
        assert_eq!(last.near_branch_target(), t.join as u64);
    }

    /// The bytes replaced are whole instructions, and the ones written are whole instructions
    /// that set bit 28 alone.
    #[test]
    fn the_replaced_bytes_are_whole_instructions_and_the_bit_is_28() {
        let t = table();
        let stock = decode(t.block, t.rva as u64);
        let mut len = 0;
        let mut names = Vec::new();
        for i in &stock {
            if len >= t.new.len() {
                break;
            }
            len += i.len();
            names.push(i.mnemonic());
        }
        assert_eq!(
            len,
            t.new.len(),
            "the patch ends on an instruction boundary"
        );
        assert_eq!(names, [Mnemonic::Cmp, Mnemonic::Je, Mnemonic::Mov]);
        let ours = decode(t.new, t.rva as u64);
        assert_eq!(ours.iter().map(|i| i.len()).sum::<usize>(), t.new.len());
        let set = ours
            .iter()
            .find(|i| i.mnemonic() == Mnemonic::Mov && i.op0_register() == iced_x86::Register::ECX)
            .expect("mov ecx, imm");
        assert_eq!(set.immediate32(), 1 << 28);
    }

    #[test]
    fn the_block_composes_bit_28_from_boot_bytes() {
        let t = table();
        let stock = decode(t.block, t.rva as u64);
        assert!(stock
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Shl && i.immediate8() == 28));
    }

    #[test]
    fn only_the_stock_block_is_accepted() {
        let t = table();
        assert!(is_stock(t.block, &t));
        for at in [0, 7, t.block.len() - 1] {
            let mut other = t.block.to_vec();
            other[at] ^= 1;
            assert!(!is_stock(&other, &t), "byte {at}");
        }
        // Already patched (a second run in the same process) is not the stock code either.
        let mut done = t.block.to_vec();
        done[..t.new.len()].copy_from_slice(t.new);
        assert!(!is_stock(&done, &t));
    }
}
