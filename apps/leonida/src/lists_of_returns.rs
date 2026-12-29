//! The title's lists of what a frame gives back (`LEONIDA_LISTS_OF_RETURNS`).
//!
//! What a frame no longer draws is given back at its end: the title writes its number into one of two lists, one for the
//! draws' records and one for those of its other pools, and empties them two frames later. Each has room for 40,000 a
//! frame, and nothing looks whether it is full. A frame that lets go of more (a change of place, a quarter that goes at
//! once) writes over what lies behind them: the other list, then the counts themselves.
//!
//! Here the two lie in memory of ours with room for 262,144 a frame. Eight instructions say where they are and how long a
//! frame's part is; they are compared first and changed together.
//!
//! On by default. `LEONIDA_LISTS_OF_RETURNS=0` (or `off`) leaves the title's.
// Adapted: see docs/credits.md.

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// The numbers a frame's part has room for in the title, and here.
const BUILT: usize = 40_000;
const ROOM: usize = 1 << 18;

/// The bytes of one list: a part for each of two frames, of a head and a number of 4 bytes for each.
const fn part(room: usize) -> usize {
    8 + 4 * room
}
const LIST: usize = 2 * part(ROOM);

/// Every instruction changed has three bytes that say what it does and four of a number.
const LONG: usize = 7;
type At = (usize, [u8; 3]);

struct List {
    first: usize,
    /// `lea r64, [rip+list]`: where the list is, for who writes and for who empties it.
    leads: [At; 2],
    /// `imul r64, r64, part`: which frame's part.
    parts: [At; 2],
}

const LISTS: [List; 2] = [
    List {
        first: 0x8F2_3D30,
        leads: [(0xB_44B5, [0x4C, 0x8D, 0x0D]), (0x524_4DC6, [0x48, 0x8D, 0x3D])],
        parts: [(0xB_44D3, [0x4D, 0x69, 0xC0]), (0x524_4DE6, [0x48, 0x69, 0xC0])],
    },
    List {
        first: 0x8F7_1F50,
        leads: [(0xB_4485, [0x4C, 0x8D, 0x05]), (0x524_4EA3, [0x48, 0x8D, 0x35])],
        parts: [(0xB_449A, [0x48, 0x69, 0xD2]), (0x524_4EBD, [0x48, 0x69, 0xC0])],
    },
];

struct Change {
    at: usize,
    old: [u8; LONG],
    new: [u8; LONG],
}

fn instruction([a, b, c]: [u8; 3], number: i32) -> [u8; LONG] {
    let [d, e, f, g] = number.to_le_bytes();
    [a, b, c, d, e, f, g]
}

/// What to change in the title at `base` for lists that begin at `ours`; none where they are out of an instruction's reach.
fn changes(base: usize, ours: usize) -> Option<Vec<Change>> {
    let lead = |at: usize, does, to: usize| i32::try_from(to as i64 - (at + LONG) as i64).ok().map(|n| instruction(does, n));
    let mut all = Vec::new();
    for (list, ours) in LISTS.iter().zip([ours, ours + LIST]) {
        for (rva, does) in list.leads {
            let at = base + rva;
            all.push(Change { at, old: lead(at, does, base + list.first)?, new: lead(at, does, ours)? });
        }
        for (rva, does) in list.parts {
            all.push(Change { at: base + rva, old: instruction(does, part(BUILT) as i32), new: instruction(does, part(ROOM) as i32) });
        }
    }
    Some(all)
}

/// # Safety
/// `base` is where the image of [`BUILD`] is mapped, and no title code runs yet.
unsafe fn place(base: usize) -> Result<(), String> {
    let ours = leonida_loader::near_data(base + LISTS[0].first, 2 * LIST).map_err(|e| e.to_string())?;
    let all = changes(base, ours).ok_or("our memory is out of reach")?;
    for c in &all {
        // SAFETY: the caller's: code of this image, only read.
        if unsafe { std::slice::from_raw_parts(c.at as *const u8, LONG) } != c.old {
            return Err(format!("title+{:#x} is not the code this is for", c.at - base));
        }
    }
    for (n, c) in all.iter().enumerate() {
        // SAFETY: whole instructions of this exact image, compared just now; no title code runs yet.
        if let Err(e) = unsafe { leonida_loader::patch(c.at, &c.old, &c.new) } {
            // (Half of them would send a number to one place and look for it in another.)
            for c in &all[..n] {
                // SAFETY: as above, back to what it was.
                let _ = unsafe { leonida_loader::patch(c.at, &c.new, &c.old) };
            }
            return Err(e.to_string());
        }
    }
    Ok(())
}

/// Gives the lists of the title of build `blake3_hex` at `base` more room, unless the switch has turned it off. Call before
/// the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_LISTS_OF_RETURNS") {
        tracing::info!("lists of returns: the title's own, of {BUILT} a frame (LEONIDA_LISTS_OF_RETURNS)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // SAFETY: the image is this build's (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(base) } {
        Ok(()) => tracing::debug!("lists of returns: room for {ROOM} a frame, not {BUILT}"),
        Err(e) => tracing::warn!("lists of returns: left as the title has them: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, Mnemonic};

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_eight_are_the_titles_and_lead_to_ours_after() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let (base, ours) = (0x1_4000_0000, 0x1_5000_0000);
        let all = changes(base, ours).unwrap();
        assert_eq!(all.len(), 8);
        for (n, c) in all.iter().enumerate() {
            let there = leonida_core::title_code::in_file(&file, c.at - base, LONG).expect("in the file");
            assert_eq!(there, c.old, "title+{:#x}", c.at - base);
            let one = |code: &[u8]| Decoder::with_ip(64, code, c.at as u64, DecoderOptions::NONE).decode();
            let (old, new) = (one(&c.old), one(&c.new));
            assert!(old.len() == LONG && new.len() == LONG && old.op0_register() == new.op0_register());
            let home = ours + if n < 4 { 0 } else { LIST };
            match new.mnemonic() {
                Mnemonic::Lea => assert_eq!(new.ip_rel_memory_address(), home as u64),
                Mnemonic::Imul => assert_eq!((old.immediate32to64(), new.immediate32to64()), (0x2_7108, part(ROOM) as i64)),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_list_that_is_full_ends_where_the_next_begins() {
        assert_eq!(LISTS[0].first + 2 * part(BUILT) + 0x10, LISTS[1].first, "(the counts of the first lie between)");
        assert!(LIST == 2 * (8 + 4 * 262_144) && part(ROOM) <= i32::MAX as usize);
        assert!(changes(0, 1 << 40).is_none(), "out of reach");
    }
}
