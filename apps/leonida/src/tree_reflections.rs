//! Trees keep their meshes farther into the ray-traced reflections (`LEONIDA_RT_TREE_DISTANCE`).
//!
//! The scene rays are traced in has a distance of its own at which a tree is replaced by its flat stand-in: that of its
//! kind, times the tree's scale and never less than once. The stand-in is two crossed cards of coarse squares, and a ray
//! stops at such a square whether the tree's picture has leaves there or not. In a window or a car's glass that is a tree
//! made of blocks, from a few tens of metres on. The console has it too, where reflections are too soft to show it.
//!
//! The least factor is 4 now, or 2 or 3: another of the title's own constants, so one load is changed. What the picture
//! itself draws stays, and so does every other kind of object.
//!
//! On by default. `LEONIDA_RT_TREE_DISTANCE=1` (or `0`, `off`) keeps the title's distance.
// Adapted: see native/NOTICE.md.

use leonida_core::title_code::Code;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// The load of the least factor, and what follows it: the larger of it and the scale, and the product with the distance.
const LOAD: (usize, Code) = (0x326_49B9, Code::new(8, 0xACA2_84B8_680C_8E15));
const AFTER: (usize, Code) = (0x326_49C1, Code::new(16, 0x05CB_B8F7_9241_111D));

/// The factors there are, and one of the title's constants of each value.
const FACTORS: [(f32, usize); 3] = [(2.0, 0x620_34C4), (3.0, 0x614_F808), (4.0, 0x5FC_6F88)];

/// `vmovss xmm2, [rip + ...]`, from the constant at `from`.
fn load(from: usize) -> [u8; 8] {
    let [a, b, c, d] = ((from - (LOAD.0 + LOAD.1.length())) as u32).to_le_bytes();
    [0xC5, 0xFA, 0x10, 0x15, a, b, c, d]
}

/// The factor asked for; `None`: the title's own.
fn asked(said: Option<&str>) -> Option<(f32, usize)> {
    match said.map(str::trim) {
        Some("0" | "1" | "off" | "false" | "no") => None,
        Some("2") => Some(FACTORS[0]),
        Some("3") => Some(FACTORS[1]),
        _ => Some(FACTORS[2]),
    }
}

/// # Safety
/// `base` is where the image of [`BUILD`] is mapped, and no title code runs yet.
unsafe fn place(base: usize, (factor, constant): (f32, usize)) -> Result<(), String> {
    // SAFETY: the caller's: code of this image, only read.
    if unsafe { AFTER.1.read(base + AFTER.0) }.is_none() {
        return Err(format!("title+{:#x} is not the code this is for", AFTER.0));
    }
    // SAFETY: the caller's: four bytes of this image's constants, only read.
    if unsafe { ((base + constant) as *const f32).read_unaligned() } != factor {
        return Err(format!("title+{constant:#x} is not the constant this is for"));
    }
    // SAFETY: one whole instruction, compared by the call, for the same with another place to read. No title code runs yet.
    unsafe { leonida_loader::patch(base + LOAD.0, &LOAD.1, &load(constant)) }.map_err(|e| e.to_string())
}

/// Has the title of build `blake3_hex` at `base` keep them, unless the switch has turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let Some(factor) = asked(std::env::var("LEONIDA_RT_TREE_DISTANCE").ok().as_deref()) else {
        tracing::info!("trees in reflections: the title's distance (LEONIDA_RT_TREE_DISTANCE)");
        return;
    };
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // SAFETY: the image is this build's (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(base, factor) } {
        Ok(()) => tracing::info!(times = factor.0, "trees in reflections: their meshes so many times as far (LEONIDA_RT_TREE_DISTANCE)"),
        Err(e) => tracing::warn!("trees in reflections: left as the title has them: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};

    #[test]
    fn four_times_unless_told() {
        for said in [None, Some(""), Some(" 4 "), Some("on")] {
            assert_eq!(asked(said), Some(FACTORS[2]), "{said:?}");
        }
        assert_eq!([asked(Some("2")), asked(Some("3"))], [Some(FACTORS[0]), Some(FACTORS[1])]);
        assert!(["0", "1", "off", "false", "no"].into_iter().all(|said| asked(Some(said)).is_none()));
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_load_reads_another_of_the_titles_constants() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let bytes = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        let number = |rva: usize| f32::from_le_bytes(bytes(rva, 4).try_into().unwrap());
        assert!(LOAD.1.is(bytes(LOAD.0, 8)) && AFTER.1.is(bytes(AFTER.0, 16)));
        let one = |code: &[u8]| Decoder::with_ip(64, code, LOAD.0 as u64, DecoderOptions::NONE).decode();
        let theirs = one(bytes(LOAD.0, 8));
        assert_eq!((theirs.mnemonic(), theirs.op0_register(), theirs.len()), (Mnemonic::Vmovss, Register::XMM2, 8));
        assert_eq!(number(theirs.memory_displacement64() as usize), 1.0);
        for (factor, constant) in FACTORS {
            let ours = one(&load(constant));
            assert_eq!((ours.code(), ours.op0_register(), ours.memory_displacement64()), (theirs.code(), Register::XMM2, constant as u64));
            assert_eq!(number(constant), factor);
        }
    }
}
