//! Glass seen from under water shows what is behind it (`leonida_game::hooks::Hooks::glass_under_water`,
//! `LEONIDA_GLASS_UNDER_WATER`).
//!
//! The title draws glass in passes that one function sets up, given the kind of pass and whether a
//! copy of the scene goes with it. Of its five callers one asks for the copy: the pass that draws the
//! glass a second time, after the water, while the camera is under it. The function binds that copy,
//! and then looks at the kind of pass alone to choose what else to bind: for glass, the title's
//! default picture, which is black, over the copy just bound. So a window or a windscreen seen from
//! under water darkens what is behind it, to black where the glass is opaque.
//!
//! The test now reads whether the copy was asked for as well. With it, the pass goes on the way of the
//! passes that are not glass, whose function takes the same answer as an argument and leaves the copy
//! bound; the code after the two ways already tells glass with the copy from glass without. Every other
//! pass takes the way it took. Eight bytes stand for eight, whole instructions that no branch enters but
//! at the first, and `eax`, which they change as the title's did, is written anew on both ways.
//!
//! The defect is in the title's own code, not in how it runs here. On by default: it only shows what the
//! title means to show. `LEONIDA_GLASS_UNDER_WATER=0` (or `off`) leaves its test. Nothing is written
//! unless the test and the jump after it are the ones the table names.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

/// Makes the change in the image at `base` if there is a table for its build and the switch has not
/// turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_GLASS_UNDER_WATER") {
        tracing::info!("glass under water: as the title draws it (LEONIDA_GLASS_UNDER_WATER=0)");
        return;
    }
    let Some(test) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.glass_under_water)
    else {
        tracing::warn!("hook: none for this build (glass seen from under water): it can be black");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, no title code runs yet and the patch
    // compares the test and its jump first; whole instructions give way to whole instructions of their length.
    match unsafe { leonida_loader::patch_part(base + test.rva, &test.old, test.at, test.to) } {
        Ok(()) => tracing::info!(
            "hook: glass seen from under water keeps the scene behind it (title+{:#x}; LEONIDA_GLASS_UNDER_WATER)",
            test.rva
        ),
        Err(e) => tracing::warn!(
            "glass under water: title+{:#x} not changed: {e}; it can be black",
            test.rva
        ),
    }
}

#[cfg(test)]
mod tests {
    use leonida_game::hooks::Load;

    /// The kinds of pass the title sets up.
    const OPAQUE: u32 = 0x0C;
    const SCREEN: u32 = 0x0E;
    const GLASS: u32 = 0x0B;
    const MIRROR_GLASS: u32 = 0x2B;

    fn test() -> Load {
        leonida_game::hooks::hooks(crate::hooks::RETAIL_BUILD)
            .and_then(|h| h.glass_under_water)
            .expect("the build's entry")
    }

    /// Runs `test` as the title does, the kind of pass in `esi` and the copy asked for in the low byte of `edi` (its
    /// callers leave the rest as it was): whether the jump after it would be taken.
    #[cfg(windows)]
    fn black_behind(test: &[u8], kind: u32, copy: bool) -> bool {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        // push rsi; push rdi; mov esi, ecx; mov edi, edx; <the test>; sete al; movzx eax, al; pop rdi; pop rsi; ret
        let mut code = vec![0x56, 0x57, 0x89, 0xCE, 0x89, 0xD7];
        code.extend(test);
        code.extend([0x0F, 0x94, 0xC0, 0x0F, 0xB6, 0xC0, 0x5F, 0x5E, 0xC3]);
        // SAFETY: a page of our own, made executable and freed here; the code follows the ABI.
        unsafe {
            let page = VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            );
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
            let run: extern "system" fn(u32, u32) -> u32 = std::mem::transmute(page);
            let taken = run(kind, 0x5A5A_5A00 | u32::from(copy));
            VirtualFree(page, 0, MEM_RELEASE);
            taken != 0
        }
    }

    #[cfg(windows)]
    #[test]
    fn glass_given_the_copy_keeps_it_and_no_other_pass_changes() {
        let ours = test().to;
        for kind in [OPAQUE, SCREEN, GLASS, MIRROR_GLASS] {
            assert_eq!(
                black_behind(ours, kind, false),
                matches!(kind, GLASS | MIRROR_GLASS),
                "{kind:#x}"
            );
            assert!(!black_behind(ours, kind, true), "{kind:#x} with the copy");
        }
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read, and no byte of it is said:
    /// the title's test does not look at the copy (the defect), one of the function's five callers asks for it, and the
    /// two ways after the test write `eax` before they read it.
    #[cfg(windows)]
    #[test]
    fn the_title_s_own_test_blackens_the_pass_that_asked_for_the_copy() {
        use iced_x86::{Code, Decoder, DecoderOptions, Mnemonic, Register};
        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        let there = |rva: usize, len: usize| {
            leonida_core::title_code::in_file(&file, rva, len).expect("in the file")
        };
        let code = |rva: usize, len: usize| {
            Decoder::with_ip(64, there(rva, len), rva as u64, DecoderOptions::NONE)
                .into_iter()
                .collect::<Vec<_>>()
        };
        let (site, ours) = (test(), test().to);
        assert_eq!(site.at, 0);
        let title = &there(site.rva, site.old.length())[..ours.len()];
        for kind in [OPAQUE, SCREEN, GLASS, MIRROR_GLASS] {
            assert_eq!(
                black_behind(title, kind, false),
                black_behind(ours, kind, false),
                "{kind:#x}"
            );
            assert_eq!(
                black_behind(title, kind, true),
                matches!(kind, GLASS | MIRROR_GLASS),
                "{kind:#x}: the defect"
            );
        }
        let jump = code(site.rva + ours.len(), site.old.length() - ours.len());
        assert_eq!(
            jump.iter()
                .map(iced_x86::Instruction::mnemonic)
                .collect::<Vec<_>>(),
            [Mnemonic::Je]
        );
        assert_eq!(
            code(jump[0].near_branch64() as usize, 6)[0].op0_register(),
            Register::EAX,
            "written first, the glass's way"
        );

        // The function, and what each of its callers passes: the kind in edx, the copy in r9.
        const SET_UP: u64 = 0x20_4CB0;
        let callers = [0x20_4C80, 0x1F8_D650, 0x1F8_D680, 0x1F8_D6B0, 0x25C_F5B0].map(|rva| {
            let code = code(rva, 0x21);
            let call = code
                .iter()
                .find(|i| i.mnemonic() == Mnemonic::Call && i.near_branch64() == SET_UP);
            assert!(call.is_some(), "title+{rva:#x}");
            let kind = code
                .iter()
                .find(|i| i.code() == Code::Mov_r32_imm32 && i.op0_register() == Register::EDX)
                .expect("a kind");
            let copy = code
                .iter()
                .find(|i| i.op0_register().full_register() == Register::R9)
                .expect("an answer");
            (
                kind.immediate32(),
                copy.mnemonic() == Mnemonic::Mov && copy.immediate8() == 1,
            )
        });
        assert_eq!(
            callers,
            [
                (OPAQUE, false),
                (SCREEN, false),
                (GLASS, false),
                (GLASS, true),
                (MIRROR_GLASS, false)
            ]
        );
        // Those two registers are what the test reads.
        let moves = code(SET_UP as usize, 0x34);
        for (to, from) in [
            (Register::ESI, Register::EDX),
            (Register::EDI, Register::R9D),
        ] {
            assert!(moves.iter().any(|i| i.mnemonic() == Mnemonic::Mov
                && i.op0_register() == to
                && i.op1_register() == from));
        }
    }
}
