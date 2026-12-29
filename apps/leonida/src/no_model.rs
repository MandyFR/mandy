//! Whether a model is there, asked of no model (`LEONIDA_NO_MODEL`).
//!
//! The title looks the model up in a table by its number. For the number that means no model it takes -1, reads 16 GB
//! behind the table, and ends there. It answers now what it says of a model that is not loaded.
//!
//! On by default: it only acts where the title would end. `LEONIDA_NO_MODEL=0` (or `off`) leaves the title's code.
// Adapted: see docs/credits.md.

use leonida_core::title_code::Code;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// The question's beginning, where the number is looked at.
const ASKED: (usize, Code) = (0x4E6_8560, Code::new(38, 0x214d_6ba7_4d56_aa52));
/// Its end: the answer is in `ebx`.
const ANSWERS: (usize, Code) = (0x4E6_8593, Code::new(9, 0x3ab1_45d1_f702_a859));
/// Where it goes with the number of no model.
const NONE: (usize, Code) = (0x4E6_85C1, Code::new(7, 0x25e6_4044_d434_ac72));

/// `xor ebx, ebx; jmp` to the end; three no-ops.
const NOT_THERE: [u8; 7] = [0x31, 0xDB, 0xEB, (ANSWERS.0 as i64 - (NONE.0 as i64 + 4)) as u8, 0x90, 0x90, 0x90];

/// # Safety
/// `base` is where the image of [`BUILD`] is mapped, and no title code runs yet.
unsafe fn place(base: usize) -> Result<(), String> {
    for (rva, code) in [ASKED, ANSWERS] {
        // SAFETY: the caller's: code of this image, only read.
        if unsafe { code.read(base + rva) }.is_none() {
            return Err(format!("title+{rva:#x} is not the code this is for"));
        }
    }
    // SAFETY: whole instructions, compared by the call; they go to the question's own end with its answer where that takes
    // it, and the stack as it is there. No title code runs yet.
    unsafe { leonida_loader::patch(base + NONE.0, &NONE.1, &NOT_THERE) }.map_err(|e| e.to_string())
}

/// Has the title of build `blake3_hex` at `base` answer so, unless the switch has turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_NO_MODEL") {
        tracing::info!("no model: asked about as the title does (LEONIDA_NO_MODEL)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // SAFETY: the image is this build's (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(base) } {
        Ok(()) => tracing::debug!("no model: said not to be there"),
        Err(e) => tracing::warn!("no model: left as the title has it: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, FlowControl, Mnemonic, Register};

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn no_model_is_answered_at_the_questions_own_end() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let bytes = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        for (rva, code) in [ASKED, ANSWERS, NONE] {
            assert!(code.is(bytes(rva, code.length())), "title+{rva:#x}");
        }
        let decoded = |code: &[u8], at: usize| Decoder::with_ip(64, code, at as u64, DecoderOptions::NONE).iter().collect::<Vec<_>>();
        let asked = decoded(bytes(ASKED.0, NONE.0 + 7 - ASKED.0), ASKED.0);
        // One branch goes there, and nothing falls into it.
        let to_it = asked.iter().filter(|i| i.flow_control() != FlowControl::Call && i.near_branch64() == NONE.0 as u64);
        assert_eq!(to_it.map(|i| i.mnemonic()).collect::<Vec<_>>(), [Mnemonic::Je]);
        let before = asked.iter().rfind(|i| i.next_ip() == NONE.0 as u64).unwrap();
        assert_eq!(before.flow_control(), FlowControl::UnconditionalBranch);
        let end = decoded(bytes(ANSWERS.0, 9), ANSWERS.0);
        assert_eq!((end[0].op0_register(), end[0].op1_register(), end.last().unwrap().mnemonic()), (Register::EAX, Register::EBX, Mnemonic::Ret));
        let ours = decoded(&NOT_THERE, NONE.0);
        assert_eq!((ours[0].mnemonic(), ours[0].op0_register(), ours[1].near_branch64()), (Mnemonic::Xor, Register::EBX, ANSWERS.0 as u64));
    }
}
