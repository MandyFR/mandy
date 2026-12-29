//! Trees between near and far (`leonida_game::hooks::Trees`): they stay until their flat stand-ins are there, at every quality
//! (`LEONIDA_TREES_STAY`), and one fades into the other over ten metres (`LEONIDA_TREES_FADE`).
//!
//! The title has a tree give way to its flat stand-in 1, 1, 1.5 and 2 times as far at tree quality low, medium, high and
//! ultra. Nothing moves the end of the tree itself: at high and ultra it was gone before the stand-in began, and trees
//! vanished and came back as one drove. A console never goes above medium. With all four factors 1, high and ultra keep
//! what else they give.
//!
//! The two are drawn over each other for the last five metres, a quarter of a second at 70 km/h, which looks like a jump.
//! The one instruction that takes that length for trees reads the title's own 10 instead of it.
//!
//! Both on by default. `LEONIDA_TREES_STAY=0` and `LEONIDA_TREES_FADE=0` (or `off`) leave the title's. Nothing is written
//! unless what stands in each place is what the table names.
//!
//! Adapted from GPL-3.0-or-later ports (README): the places and what is written there.

use leonida_game::hooks::Trees;
use leonida_loader::patch;

const NEAR: [f32; 4] = [1.0; 4];

fn bytes(factors: [f32; 4]) -> Vec<u8> {
    factors.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// `vmovss xmm0, [rip + ..]` at `at`, which reads the number at `from`, and a byte that does nothing.
fn reads(at: usize, from: usize) -> [u8; 9] {
    let [a, b, c, d] = (from.wrapping_sub(at + 8) as u32).to_le_bytes();
    [0xC5, 0xFA, 0x10, 0x05, a, b, c, d, 0x90]
}

/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn stay(table: &Trees, base: usize) -> Result<(), String> {
    // SAFETY: the caller's; the numbers are compared first.
    unsafe { patch(base + table.factors, &bytes(table.stock), &bytes(NEAR)) }.map_err(|e| e.to_string())
}

/// # Safety
/// As [`stay`].
unsafe fn fade(table: &Trees, base: usize) -> Result<(), String> {
    // SAFETY: the caller's; four bytes of the image's numbers.
    if unsafe { ((base + table.ten) as *const f32).read_unaligned() } != 10.0 {
        return Err("no 10 where the table has one".into());
    }
    // SAFETY: as above; one whole instruction is compared, and two of its length stand there then.
    unsafe { patch(base + table.length.rva, &table.length.entry, &reads(table.length.rva, table.ten)) }.map_err(|e| e.to_string())
}

/// Makes both changes in the image at `base` if there is a table for its build and their switches have not turned them off.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.trees) else {
        return;
    };
    type Place = unsafe fn(&Trees, usize) -> Result<(), String>;
    let both: [(&str, &str, Place); 2] = [
        ("LEONIDA_TREES_STAY", "they stay until their flat stand-ins are there, at every quality", stay),
        ("LEONIDA_TREES_FADE", "they fade into their flat stand-ins over 10 m, not 5", fade),
    ];
    for (name, what, place) in both {
        if !leonida_core::switch::on_by_default(name) {
            tracing::info!("trees: as the title has them ({name}=0)");
            continue;
        }
        // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
        match unsafe { place(&table, base) } {
            Ok(()) => tracing::info!("hook: trees: {what} ({name})"),
            Err(e) => tracing::warn!("trees: left as they are ({name}): {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};

    fn table() -> Trees {
        leonida_game::hooks::hooks(crate::hooks::RETAIL_BUILD).and_then(|h| h.trees).expect("the build's entry")
    }

    /// What is written reads the title's 10 into the same register, and is as long as what stood there.
    #[test]
    fn the_new_load_reads_the_ten() {
        let t = table();
        let code = reads(t.length.rva, t.ten);
        assert_eq!(code.len(), t.length.entry.length());
        let mut code = Decoder::with_ip(64, &code, t.length.rva as u64, DecoderOptions::NONE);
        let load = code.decode();
        assert_eq!((load.mnemonic(), load.op0_register()), (Mnemonic::Vmovss, Register::XMM0));
        assert_eq!((load.memory_base(), load.memory_displacement64()), (Register::RIP, t.ten as u64));
        assert_eq!(code.decode().mnemonic(), Mnemonic::Nop);
    }

    /// Another program's numbers stay.
    #[test]
    fn other_numbers_are_left_alone() {
        let t = Trees { factors: 0, stock: [1.0, 1.0, 1.5, 2.0], ..table() };
        for (stands, stays) in [([1.0, 1.0, 1.5, 2.0], false), ([1.0, 1.0, 1.5, 3.0], true)] {
            let image: [f32; 4] = stands;
            // SAFETY: the test's own numbers.
            assert_eq!(unsafe { stay(&t, &raw const image as usize) }.is_err(), stays);
            // SAFETY: as above, read anew.
            let now = unsafe { (&raw const image).read_volatile() };
            assert_eq!(now, if stays { stands } else { NEAR });
        }
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_places_are_the_ones_the_table_names() {
        let t = table();
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let at = |rva, len| leonida_core::title_code::in_file(&file, rva, len).expect("in the file").to_vec();
        assert_eq!((at(t.factors, 16), at(t.ten, 4)), (bytes(t.stock), 10f32.to_le_bytes().to_vec()));
        let length = at(t.length.rva, 9);
        assert!(t.length.entry.is(&length));
        let load = Decoder::with_ip(64, &length, 0, DecoderOptions::NONE).decode();
        assert_eq!((load.mnemonic(), load.op0_register(), load.len()), (Mnemonic::Vmovss, Register::XMM0, 9));
    }
}
