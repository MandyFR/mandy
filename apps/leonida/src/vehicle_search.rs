//! The title's search for the nearest vehicle passes over one whose model is gone (`LEONIDA_VEHICLE_SEARCH`).
//!
//! It asks each vehicle's model for its information and reads on in it at once. Where the model was let go a moment ago, as
//! on a busy road that the player leaves behind, there is none: the title read at 0x650 and ended (`+0x4bebb60`). Scripts
//! and mods search so all the time. Such a vehicle is now one that the search does not want.
//!
//! On by default. `LEONIDA_VEHICLE_SEARCH=0` (or `off`) leaves the title's code.
// Adapted: see docs/credits.md.

use leonida_core::title_code::Code;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// `mov rax, [rax+650h]`, behind the call that finds the information.
const READS: (usize, Code) = (0x4BE_BB60, Code::new(7, 0xd5fe_c840_20af_4336));
/// Where the search goes on after a vehicle that it does not want.
const NOT_THIS: usize = 0x4BE_BBB1;

/// In its place: the same, and on to [`NOT_THIS`] with no information or nothing in it (which is read next).
const READS_IF_THERE: [u8; 24] = [
    0x48, 0x85, 0xC0, // test rax, rax
    0x74, 0x0D, // jz not
    0x48, 0x8B, 0x80, 0x50, 0x06, 0, 0, // mov rax, [rax+650h]
    0x48, 0x85, 0xC0, // test rax, rax
    0x74, 0x01, // jz not
    0xC3, // ret
    0x48, 0x83, 0x04, 0x24, (NOT_THIS - READS.0 - 5) as u8, // not: add qword [rsp], ..
    0xC3, // ret
];

/// Puts the check in the title of build `blake3_hex` at `base`, unless the switch has turned it off. Call before the title
/// runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_VEHICLE_SEARCH") {
        tracing::info!("vehicle search: as the title has it (LEONIDA_VEHICLE_SEARCH)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // SAFETY: the image is this build's (its hash), mapped at `base`; one whole instruction, compared first; no title code
    // runs yet.
    match unsafe { leonida_loader::call_stub(base + READS.0, &READS.1, &READS_IF_THERE) } {
        Ok(()) => tracing::debug!("vehicle search: a vehicle whose model is gone is passed over"),
        Err(e) => tracing::warn!("vehicle search: left as the title has it: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, FlowControl, Mnemonic, Register};

    fn decoded(code: &[u8], at: usize) -> Vec<iced_x86::Instruction> {
        Decoder::with_ip(64, code, at as u64, DecoderOptions::NONE).iter().collect()
    }

    #[test]
    fn ours_reads_the_same_and_leaves_by_two_ways() {
        let code = decoded(&READS_IF_THERE, 0);
        assert!(code.iter().all(|i| !i.is_invalid()) && code.last().unwrap().next_ip() == READS_IF_THERE.len() as u64);
        let jumps: Vec<_> = code.iter().filter(|i| i.flow_control() == FlowControl::ConditionalBranch).map(|i| i.near_branch64()).collect();
        assert_eq!(jumps, [18, 18]);
        assert_eq!(code.iter().filter(|i| i.mnemonic() == Mnemonic::Ret).map(|i| i.ip()).collect::<Vec<_>>(), [17, 23]);
        let add = code.iter().find(|i| i.ip() == 18).unwrap();
        assert_eq!((add.mnemonic(), add.immediate8to64() as usize), (Mnemonic::Add, NOT_THIS - (READS.0 + 5)), "from behind the call");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn it_is_the_titles_search_and_goes_on_where_others_do() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let bytes = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        assert!(READS.1.is(bytes(READS.0, READS.1.length())));
        let code = decoded(bytes(READS.0 - 5, 0x100), READS.0 - 5);
        assert_eq!(code[0].flow_control(), FlowControl::Call, "the information is what it gives back");
        let read = &code[1];
        assert_eq!((read.op0_register(), read.memory_base(), read.memory_displacement64()), (Register::RAX, Register::RAX, 0x650));
        let next = &code[2];
        assert!(next.memory_base() == Register::RAX && next.memory_displacement64() == 0x10, "read next");
        // A vehicle that is not wanted goes there from elsewhere too, and nothing but the call comes to the read.
        let search = 0x4BE_BA70;
        let whole = decoded(bytes(search, 0x200), search);
        assert!(whole.iter().any(|i| i.near_branch64() == NOT_THIS as u64) && whole.iter().any(|i| i.ip() == NOT_THIS as u64));
        assert!(whole.iter().all(|i| i.near_branch64() != READS.0 as u64));
    }
}
