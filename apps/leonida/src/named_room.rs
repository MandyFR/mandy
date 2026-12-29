//! More room for what the title has by name (`LEONIDA_NAMED_ROOM`).
//!
//! The title makes one pool of 40,000 places at its start, one for each thing it has by its name while something names
//! it, and ends (`+0x3E425DA`) when one more is wanted. Players' games ended there, two of them with details drawn four
//! times as far and more. It has 60,000 places now, 0.3 MiB more; the table beside it is made after the pool's own
//! number. A place has 16 bits. (The Native engine has the same in its `object_room.rs`.)
//!
//! On by default. `LEONIDA_NAMED_ROOM=0` (or `off`) leaves the title's number.

use leonida_core::title_code::Code;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// Where the title asks its list of pools how many places this one has.
const ASKS: (usize, Code) = (0x5DC_1020, Code::new(5, 0x9EB4_E563_CC5B_33F4));
/// How many there are now.
const PLACES: u32 = 60_000;

/// `mov eax, PLACES`, in the place of the question.
const fn says() -> [u8; 5] {
    let [a, b, c, d] = PLACES.to_le_bytes();
    [0xB8, a, b, c, d]
}

/// Has the title of build `blake3_hex` at `base` make the larger pool, unless the switch has turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_NAMED_ROOM") {
        tracing::info!("things by name: the title's room for them (LEONIDA_NAMED_ROOM)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // SAFETY: the image is this build's (its hash), mapped at `base`, and no title code runs yet. One whole call, compared,
    // whose answer is in the register it is given in here.
    match unsafe { leonida_loader::patch(base + ASKS.0, &ASKS.1, &says()) } {
        Ok(()) => tracing::debug!(PLACES, "things by name: more room"),
        Err(e) => tracing::warn!("things by name: the title's room for them: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, FlowControl, Mnemonic, Register};

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_question_for_forty_thousand_places_is_answered() {
        // (0xfffe ends the list of free places.)
        const { assert!(PLACES > 40_000 && PLACES < 0xFFFE) };
        let ours = Decoder::with_ip(64, &says(), ASKS.0 as u64, DecoderOptions::NONE).decode();
        assert_eq!((ours.mnemonic(), ours.op0_register(), ours.immediate32(), ours.len()), (Mnemonic::Mov, Register::EAX, PLACES, 5));
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let code = leonida_core::title_code::in_file(&file, ASKS.0, 5).expect("in the file");
        assert!(ASKS.1.is(code));
        let theirs = Decoder::with_ip(64, code, ASKS.0 as u64, DecoderOptions::NONE).decode();
        assert_eq!((theirs.flow_control(), theirs.near_branch64()), (FlowControl::Call, 0x50C_EF40));
    }
}
