//! The doors in sight, however many (`LEONIDA_MANY_DOORS`).
//!
//! For each picture the title goes through the doors and windows it sees, up to 350 of them, and counts them in a byte:
//! with more than 255 in sight the count is back at 0 before it reaches the last, and the loop has no end. The thread
//! never comes back and the picture stands still for good. It counts in the whole register now.
//!
//! On by default: with 255 or fewer nothing is another. `LEONIDA_MANY_DOORS=0` (or `off`) leaves the title's code.
// Adapted: see docs/credits.md.

use leonida_core::title_code::Code;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// What it goes by, left as it is: how many there are, the count at nought (all of its register), and where it is kept.
const KNOWN: [(usize, Code); 3] =
    [(0x4D_B3BC, Code::new(7, 0x9d57_922f_8fe7_510a)), (0x4D_B448, Code::new(3, 0xd828_a319_8d5a_33af)), (0x4D_B549, Code::new(5, 0x6827_31dc_27da_a092))];

/// Where the byte of the count is read, and what stands there now: the count, whole.
const PLACES: [(usize, Code, &[u8]); 2] = [
    // mov eax, r14d; nop.
    (0x4D_B4E2, Code::new(4, 0x5b9e_fb8c_a6f5_17c1), &[0x44, 0x89, 0xF0, 0x90]),
    // inc r14d; mov eax, r14d; nop.
    (0x4D_BD4E, Code::new(7, 0xa448_9b14_e956_f2f0), &[0x41, 0xFF, 0xC6, 0x44, 0x89, 0xF0, 0x90]),
];

/// # Safety
/// `base` is where the image of [`BUILD`] is mapped, and no title code runs yet.
unsafe fn place(base: usize) -> Result<(), String> {
    let all = KNOWN.iter().copied().chain(PLACES.iter().map(|&(rva, code, _)| (rva, code)));
    for (rva, code) in all {
        // SAFETY: the caller's: code of this image, only read.
        if unsafe { code.read(base + rva) }.is_none() {
            return Err(format!("title+{rva:#x} is not the code this is for"));
        }
    }
    // (The first alone changes nothing the title does: where the second is refused, all is as it was.)
    for (rva, code, new) in PLACES {
        // SAFETY: whole instructions of the same length, compared above; the register's upper part is nought where the
        // count begins, and nothing else in the loop writes it. No title code runs yet.
        unsafe { leonida_loader::patch(base + rva, &code, new) }.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Has the title of build `blake3_hex` at `base` count them so, unless the switch has turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_MANY_DOORS") {
        tracing::info!("doors in sight: counted as the title does (LEONIDA_MANY_DOORS)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // SAFETY: the image is this build's (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(base) } {
        Ok(()) => tracing::debug!("doors in sight: each is gone through once, however many there are"),
        Err(e) => tracing::warn!("doors in sight: left as the title has it: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind, Register};

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_count_is_a_byte_in_the_title_and_whole_here() {
        const FUNCTION: std::ops::Range<usize> = 0x4D_B220..0x4D_C2DB;
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let bytes = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        for (rva, code) in KNOWN.into_iter().chain(PLACES.map(|(rva, code, _)| (rva, code))) {
            assert!(code.is(bytes(rva, code.length())), "title+{rva:#x}");
        }
        let decoded = |code: &[u8]| Decoder::with_ip(64, code, FUNCTION.start as u64, DecoderOptions::NONE).iter().collect::<Vec<_>>();
        let of_a_byte = |code: &[u8]| -> Vec<u64> {
            let byte = |i: &iced_x86::Instruction| (0..i.op_count()).any(|o| i.op_kind(o) == OpKind::Register && i.op_register(o) == Register::R14L);
            decoded(code).iter().filter(|i| byte(i)).map(|i| i.ip()).collect()
        };
        let mut code = bytes(FUNCTION.start, FUNCTION.len()).to_vec();
        let before = decoded(&code);
        // As a count the byte is read in the two places alone. (The others: the register is lent to something else there.)
        let (count, lent): (Vec<_>, Vec<_>) = of_a_byte(&code).into_iter().partition(|&ip| ip < 0x4D_BD55);
        assert_eq!(count, [0x4D_B4E2, 0x4D_BD4E, 0x4D_BD51]);
        // Meanwhile it is kept whole, and it is whole again wherever the register was another's.
        let of = |i: &iced_x86::Instruction, o: u32| i.op_kind(o) == OpKind::Memory && i.memory_base() == Register::RSP && i.memory_displacement64() == 0x58;
        let moves = |to: u32| before.iter().filter(move |i| i.mnemonic() == Mnemonic::Mov && of(i, to)).collect::<Vec<_>>();
        assert_eq!(moves(0).iter().map(|i| (i.ip(), i.op1_register())).collect::<Vec<_>>(), [(0x4D_B549, Register::R14D)]);
        let back = moves(1);
        assert!(back.len() == 3 && back.iter().all(|i| i.op0_register() == Register::R14D));
        assert!(lent.iter().all(|&ip| back.iter().any(|i| i.ip() > ip)), "{lent:x?}");
        for (rva, code_there, new) in PLACES {
            assert_eq!(code_there.length(), new.len());
            code[rva - FUNCTION.start..][..new.len()].copy_from_slice(new);
        }
        assert_eq!(of_a_byte(&code), lent);
        let after = decoded(&code);
        let at = |ip: u64| after.iter().find(|i| i.ip() == ip).unwrap();
        assert_eq!((at(0x4D_BD4E).mnemonic(), at(0x4D_BD4E).op0_register()), (Mnemonic::Inc, Register::R14D));
        for ip in [0x4D_B4E2, 0x4D_BD51] {
            assert_eq!((at(ip).mnemonic(), at(ip).op0_register(), at(ip).op1_register()), (Mnemonic::Mov, Register::EAX, Register::R14D));
        }
        // What comes behind compares the count with how many there are, as before.
        let behind = |code: &[iced_x86::Instruction]| code.iter().filter(|i| i.ip() >= 0x4D_BD55).take(3).copied().collect::<Vec<_>>();
        assert_eq!(behind(&before), behind(&after));
    }
}
