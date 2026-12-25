//! The final composite's permanent vignette, left out when the `no_vignette` option is on
//! (`leonida-game` `settings.rs`, `LEONIDA_NO_VIGNETTE`; the same option also takes the
//! vignette while aiming and at speed out of the title's code, `apps/leonida` `hooks.rs`).
//!
//! The composite pixel programs draw the vignette in one block behind a test of its weight:
//! a constant-buffer read of four dwords at byte 0x220, a wait, `s_cmp_eq_u32` of the fourth
//! of them with 0 and `s_cbranch_scc1 +83` over the block. With the option on, that one
//! branch becomes `s_branch +83` (same displacement) in the program's code before it is
//! translated: the block is always skipped, as the title itself does with a weight of 0.
//! The program is found by that shape only (no hash); any other program, a stage other than
//! pixel, or a program with a code rule of its own (`by_hash`, keyed by the code as stored,
//! which the change would break) is left as it is.
//!
//! With the option off nothing here changes a byte of any translation, and the shader
//! cache's key of a program is the same as without this file ([`keyed`]): with it on, only
//! the programs it changes get a key of their own.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::gfx10::{self, Fields, Operand};
use crate::native::{HwStage, NativeProgram};

/// Whether the vignette is left out of the translations made from now on.
static LEFT_OUT: AtomicBool = AtomicBool::new(false);

/// Leaves the composite's vignette out of the translations (`true`) or keeps it; set once at
/// the start, before the first translation, from the `no_vignette` option.
pub fn leave_out(on: bool) {
    LEFT_OUT.store(on, Ordering::Relaxed);
}

/// Whether [`leave_out`] asked for it.
pub fn left_out() -> bool {
    LEFT_OUT.load(Ordering::Relaxed)
}

/// Byte offset of the weight's constant-buffer read.
const WEIGHT_AT: i32 = 0x220;
/// `s_cbranch_scc1 +83`, the branch over the block, and `s_branch +83`, which replaces it.
const SKIP_IF_ZERO: u32 = 0xbf85_0053;
const SKIP: u32 = 0xbf82_0053;
/// The inline constant 0.
const ZERO: u8 = 0x80;

/// The vignette's branch in `native`: its byte offset in the code and the word that replaces
/// it; `None` for any program without that exact shape.
fn branch(native: &NativeProgram) -> Option<(usize, u32)> {
    if native.stage != HwStage::Ps || native.code.len() % 4 != 0 {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    insns.windows(4).find_map(|w| {
        let [read, wait, test, jump] = w else { return None };
        let shape = read.name() == Some("s_buffer_load_dwordx4")
            && wait.name() == Some("s_waitcnt")
            && test.name() == Some("s_cmp_eq_u32")
            && jump.name() == Some("s_cbranch_scc1")
            && jump.words.as_slice() == [SKIP_IF_ZERO];
        if !shape {
            return None;
        }
        let Fields::Smem { data: Some(Operand::Scalar { code: first, dwords: 4 }), offset: WEIGHT_AT, .. } =
            read.fields(native.wave64)
        else {
            return None;
        };
        let Fields::Sop { src, .. } = test.fields(native.wave64) else { return None };
        let weight = Operand::Scalar { code: first.checked_add(3)?, dwords: 1 };
        (src.as_slice() == [weight, Operand::Const(ZERO)]).then_some((jump.offset, SKIP))
    })
}

/// [`branch`] of a program the change may be made to: none with a code rule of its own.
fn change(native: &NativeProgram) -> Option<(usize, u32)> {
    if super::by_hash::code_rules(&native.code).next().is_some() {
        return None;
    }
    branch(native)
}

/// `native` with the vignette left out when [`left_out`]; as it is otherwise.
pub(crate) fn apply(native: &mut NativeProgram) {
    if left_out() {
        apply_to(native);
    }
}

/// The change itself, whatever [`left_out`] says.
fn apply_to(native: &mut NativeProgram) -> bool {
    let Some((at, word)) = change(native) else { return false };
    native.code[at..at + 4].copy_from_slice(&word.to_le_bytes());
    true
}

/// Whether the translation of `container` differs from the one without the option: the
/// option on and its program of the shape changed.
pub fn changes(container: &[u8]) -> bool {
    left_out()
        && crate::dxbc::Container::parse(container)
            .ok()
            .and_then(|c| super::translated_program(&c).ok())
            .is_some_and(|p| change(&p).is_some())
}

/// The shader cache's rules digest of `container` (`rules`, `by_hash::rules_for`), made
/// another only for a program [`changes`] changes: every other key stays as it was.
pub fn keyed(container: &[u8], rules: [u8; 32]) -> [u8; 32] {
    // option-only: begin
    let rules = super::postfx::keyed(container, rules);
    let rules = super::raw_reflections::keyed(container, rules);
    // option-only: end
    if !changes(container) {
        return rules;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"leonida composite vignette left out");
    h.update(&rules);
    *h.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: u32 = 0xbf8c_0000;
    const NOP: u32 = 0xbf80_0000;
    const END: u32 = 0xbf81_0000;

    /// `s_buffer_load_dwordx4 s[8:11], s[0:3], offset` ; `s_waitcnt` ; `s_cmp_eq_u32 s<test>, 0` ;
    /// `branch` ; 83 `s_nop` (the block) ; `s_endpgm`. Written by hand.
    fn program(stage: HwStage, offset: u32, test: u32, branch: u32) -> NativeProgram {
        let mut words = vec![0xf428_0200, 0xfa00_0000 | offset, WAIT, 0xbf06_8000 | test, branch];
        words.extend(std::iter::repeat_n(NOP, 83));
        words.push(END);
        NativeProgram {
            stage,
            wave64: true,
            vgprs: 4,
            layout: Vec::new(),
            used: Vec::new(),
            io: Default::default(),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        }
    }

    fn composite() -> NativeProgram {
        program(HwStage::Ps, 0x220, 11, SKIP_IF_ZERO)
    }

    #[test]
    fn the_hand_written_program_decodes_as_its_comment_says() {
        let p = composite();
        let insns = gfx10::decode(&p.code).unwrap();
        let names: Vec<_> = insns.iter().take(4).map(|i| i.name().unwrap()).collect();
        assert_eq!(names, ["s_buffer_load_dwordx4", "s_waitcnt", "s_cmp_eq_u32", "s_cbranch_scc1"]);
    }

    #[test]
    fn the_weight_test_becomes_an_unconditional_skip_of_the_same_length() {
        let mut p = composite();
        let before = p.code.clone();
        assert_eq!(branch(&p), Some((16, SKIP)));
        assert!(apply_to(&mut p));
        let after = gfx10::decode(&p.code).unwrap();
        assert_eq!(after[3].name(), Some("s_branch"));
        assert_eq!(after[3].words, [SKIP]);
        // Only that word changed.
        assert_eq!(p.code[..16], before[..16]);
        assert_eq!(p.code[20..], before[20..]);
        // And once made, it is no longer of the shape: a second pass changes nothing.
        assert!(!apply_to(&mut p));
    }

    #[test]
    fn any_other_shape_is_left_alone() {
        for p in [
            program(HwStage::Ps, 0x210, 11, SKIP_IF_ZERO),      // another constant
            program(HwStage::Ps, 0x220, 10, SKIP_IF_ZERO),      // another dword of the four
            program(HwStage::Ps, 0x220, 11, 0xbf85_0052),       // another length of block
            program(HwStage::Ps, 0x220, 11, 0xbf84_0053),       // s_cbranch_scc0
            program(HwStage::Cs, 0x220, 11, SKIP_IF_ZERO),      // not a pixel program
            program(HwStage::Vs, 0x220, 11, SKIP_IF_ZERO),
        ] {
            let mut q = p.clone();
            assert_eq!(branch(&p), None);
            assert!(!apply_to(&mut q));
            assert_eq!(q.code, p.code);
        }
    }

    #[test]
    fn with_the_option_off_nothing_changes_and_keys_stay() {
        // (the switch is off in every test: nothing in this crate's tests turns it on)
        assert!(!left_out());
        let mut p = composite();
        let before = p.code.clone();
        apply(&mut p);
        assert_eq!(p.code, before);
        let rules = [7u8; 32];
        assert_eq!(keyed(b"not a container", rules), rules);
        assert!(!changes(b"not a container"));
    }
}
