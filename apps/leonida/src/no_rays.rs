//! With ray tracing off (`leonida_gpu::rays_off`), what the title does for its rays alone is not done.
//!
//! The rays find nothing then, and the title goes on as if they might: it sorts them, picks each one's material, runs a
//! dispatch for every material of the game, filters what came back, and asks no shadow map where a ray should have told.
//! It has a way without all that, which it takes by itself wherever a scene has no structure to trace: it asks one
//! function, and where the answer is "no" goes around. Here the calls of [`leonida_game::hooks::NoRays`] are answered
//! "no" for the run:
//! - **the light kept in the world's probes**: gathered from the title's coarse blocks of the world, by a program that
//!   writes what the traced one does, or left to the pass that gives rays of no hit the sky, which still runs;
//! - **the probes of the picture**: their rays are not sorted, and the title's program without structures answers them all;
//! - **the lamps by tile**: by the title's program that traces no shadow;
//! - **the traced shadows**: the title takes its shadow maps instead.
//!
//! And at the probes of the picture and at the reflections, the dispatches for each material are gone around, as the title
//! does where it has no material: they run over lists that no ray fills.
//!
//! Each of these ways is the title's own, so whatever is read after was written, or is what the title has there without
//! rays. The light the title measures at a few places from those probes keeps its "yes": with "no" nobody writes it, it is
//! read all the same, and a phone's screen, which has its brightness from there, would be black. Its program traces nothing.
//! The reflections keep theirs: their "no" takes those of the screen away too. So do the title's waits between
//! its passes, and everything our estimate reads (`leonida_gpu`'s `ambient`): it stands behind passes that run both ways.
//!
//! `LEONIDA_RT_OFF_SKIP=0` leaves the title's code as it is. With ray tracing on nothing here is read or written.
//!
//! The idea is a GPL-3.0 port's (docs/credits.md); the calls were read in the title's code.

use leonida_game::hooks::NoRays;
use leonida_loader::callhook;

/// `xor eax, eax; nop`: what a call of the question becomes.
const NO: [u8; 5] = [0x31, 0xC0, 0x0F, 0x1F, 0x00];

/// Answers the title's calls in the image at `base`, and has its settings go by it, where ray tracing is off. Before the
/// title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_gpu::rays_off() {
        return;
    }
    leonida_hle::settings::without_rays();
    if !leonida_core::switch::on_by_default("LEONIDA_RT_OFF_SKIP") {
        tracing::info!("ray tracing off: the title's passes for its rays run all the same (LEONIDA_RT_OFF_SKIP=0)");
        return;
    }
    let Some(places) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.no_rays) else {
        tracing::warn!("ray tracing off: the title's passes for its rays run all the same, their places are not known for this build");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { answer(&places, base) } {
        Ok(()) => tracing::info!(
            "ray tracing off: the title goes its way without rays for {} (LEONIDA_RT_OFF_SKIP=0 to have it as it was)",
            places.calls.iter().map(|c| c.0).collect::<Vec<_>>().join(", ")
        ),
        Err(why) => tracing::warn!("ray tracing off: the title's passes for its rays run all the same: {why}"),
    }
}

/// Writes the answers, all or none: everything is compared first.
///
/// # Safety
/// `base` is where the image `places` are of is mapped, whole, and nothing runs in it.
unsafe fn answer(places: &NoRays, base: usize) -> Result<(), String> {
    let asked = base + places.asked.rva;
    // SAFETY: the function's contract, here and below.
    if !unsafe { places.asked.stands(base) } {
        return Err(format!("title+{:#x} is not the code the table names", places.asked.rva));
    }
    let calls = || places.calls.iter().flat_map(|(_, calls)| calls.iter().copied());
    // SAFETY: five bytes of the image's code.
    let found = |rva: usize| unsafe { std::slice::from_raw_parts((base + rva) as *const u8, NO.len()) };
    if let Some(rva) = calls().find(|&rva| !callhook::is_call_to(found(rva), base + rva, asked)) {
        return Err(format!("title+{rva:#x} is not a call the table names"));
    }
    // SAFETY: as above.
    if let Some(load) = places.around.iter().find(|load| unsafe { load.old.read(base + load.rva) }.is_none()) {
        return Err(format!("title+{:#x} is not the code the table names", load.rva));
    }
    for rva in calls() {
        let call = found(rva).to_vec();
        // SAFETY: a whole call, compared above, in place of which instructions of its length may stand.
        unsafe { leonida_loader::patch(base + rva, &call[..], &NO) }.map_err(|e| format!("title+{rva:#x}: {e}"))?;
    }
    for load in places.around {
        // SAFETY: a whole branch, compared above.
        unsafe { leonida_loader::patch_part(base + load.rva, &load.old, load.at, load.to) }
            .map_err(|e| format!("title+{:#x}: {e}", load.rva))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use iced_x86::{Code, Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, Register};
    use leonida_core::title_code::{self, in_file};
    use leonida_game::hooks::{Function, Load};

    use super::*;

    fn places() -> NoRays {
        leonida_game::hooks::hooks(crate::hooks::RETAIL_BUILD).and_then(|h| h.no_rays).expect("the build's places")
    }

    fn decoded(bytes: &[u8], at: usize) -> Vec<Instruction> {
        Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE).into_iter().collect()
    }

    #[test]
    fn no_is_an_answer_as_long_as_the_call() {
        let code = decoded(&NO, 0);
        assert_eq!(code.iter().map(Instruction::mnemonic).collect::<Vec<_>>(), [Mnemonic::Xor, Mnemonic::Nop]);
        assert_eq!((code[0].op0_register(), code[0].op1_register()), (Register::EAX, Register::EAX));
        assert_eq!(code.iter().map(Instruction::len).sum::<usize>(), NO.len());
    }

    #[test]
    fn each_place_is_there_once_and_the_reflections_are_not() {
        let places = places();
        let mut at: Vec<usize> = places.calls.iter().flat_map(|c| c.1).copied().chain(places.around.iter().map(|l| l.rva)).collect();
        let count = at.len();
        at.sort_unstable();
        assert!(at.windows(2).all(|w| w[1] - w[0] >= 6), "{count}");
        // The calls whose "no" takes the screen's reflections away too, those of the title's order of its passes, and that of
        // the light at a few places.
        for kept in [0x359_A329, 0x359_A3A8, 0x557_98EB, 0x358_EF4F, 0x359_3CB6, 0x359_3D9A, 0x6B_6CF8, 0x6B_6D56, 0xC4_CF8B, 0x15B_4E0F, 0x358_4193] {
            assert!(!at.contains(&kept), "{kept:#x}");
        }
    }

    /// A page of made-up code: every place is answered, or nothing is written.
    #[test]
    fn all_of_them_or_none() {
        const ASKED: [u8; 3] = [0x31, 0xC0, 0xC3];
        const BRANCH: [u8; 6] = [0x0F, 0x84, 1, 2, 3, 4];
        static AROUND: [Load; 1] = [Load {
            rva: 0x60,
            old: title_code::Code::of(&BRANCH),
            at: 0,
            to: &[0x90, 0xE9],
            new: title_code::Code::of(&[0x90, 0xE9, 1, 2, 3, 4]),
        }];
        let places = NoRays {
            asked: Function { rva: 0, entry: title_code::Code::of(&ASKED), rip_relative: &[] },
            calls: &[("one", &[0x20]), ("two", &[0x30, 0x40])],
            around: &AROUND,
        };
        let made = |spoil: usize| {
            let mut page = vec![0xCC_u8; 0x1000];
            page[..3].copy_from_slice(&ASKED);
            for at in [0x20_usize, 0x30, 0x40] {
                page[at] = 0xE8;
                page[at + 1..at + 5].copy_from_slice(&(-(at as i32 + 5)).to_le_bytes());
            }
            page[0x60..0x66].copy_from_slice(&BRANCH);
            page[spoil] ^= u8::from(spoil != 0xFFF);
            let before = page.clone();
            // SAFETY: our page, which nothing runs.
            let done = unsafe { answer(&places, page.as_ptr() as usize) };
            (done, before, page)
        };
        for spoil in [1, 0x31, 0x44, 0x61] {
            let (done, before, page) = made(spoil);
            assert!(done.is_err() && before == page, "{spoil:#x}");
        }
        let (done, _, page) = made(0xFFF);
        assert_eq!(done, Ok(()));
        assert!([0x20_usize, 0x30, 0x40].iter().all(|&at| page[at..at + 5] == NO));
        assert_eq!(page[0x60..0x66], [0x90, 0xE9, 1, 2, 3, 4]);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read, and no byte of it is said.
    #[test]
    fn the_titles_places_ask_that_question_and_branch_on_it() {
        let Some(file) = title_code::player_copy() else { return };
        let places = places();
        let code = |rva: usize, len: usize| in_file(&file, rva, len).expect("in the file");
        let entry = &places.asked.entry;
        assert!(entry.is(code(places.asked.rva, entry.length())));
        for &rva in places.calls.iter().flat_map(|c| c.1) {
            assert!(callhook::is_call_to(code(rva, 5), rva, places.asked.rva), "{rva:#x}");
            // The answer is tested, or kept for a test further on; nothing else is asked of what the call left.
            let after = decoded(code(rva + 5, 32), rva + 5);
            let used = after.iter().find(|i| (0..i.op_count()).any(|n| i.op_register(n).full_register() == Register::RAX)).expect("a use");
            let tested = used.code() == Code::Test_rm8_r8;
            let kept = used.mnemonic() == Mnemonic::Mov && matches!(used.op1_register(), Register::EAX | Register::AL);
            assert!((tested || kept) && used.ip() < rva as u64 + 32, "{rva:#x}: another use of the answer");
        }
        for load in places.around {
            let was = code(load.rva, load.old.length());
            assert!(load.old.is(was), "{:#x}", load.rva);
            let mut then = was.to_vec();
            then[load.at..load.at + load.to.len()].copy_from_slice(load.to);
            assert!(load.new.is(&then), "{:#x}", load.rva);
            let (was, then) = (decoded(was, load.rva), decoded(&then, load.rva));
            match then.last().map(Instruction::flow_control) {
                Some(FlowControl::UnconditionalBranch) => assert_eq!(then[1].near_branch64(), was[0].near_branch64()),
                _ => assert!(then.len() == 1 && then[0].mnemonic() == Mnemonic::Nop),
            }
        }
    }
}
