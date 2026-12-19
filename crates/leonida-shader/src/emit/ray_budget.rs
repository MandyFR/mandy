//! The reflections' ray budget kept full, for a measure: `LEONIDA_RAY_BUDGET_FULL=1` (off by
//! default, read once at the first lookup) makes CS_RayBudgeting_Cull_RayBinning
//! (`03e3e26783a5799b`, already in `by_hash`'s lists) keep every pixel it traces, none left out.
//!
//! The program gives each pixel it traces (flag not -1, bit 31 set) 0-3 rays (v12), then v20, the
//! pixel kept: `v_mov_b32 v20, 1` at 0x994, and behind `s_and_saveexec_b64 s[4:5]` (0x9a0) for the
//! pixels neither kept outright (bit 29 of the flag read, or v12 = 3) a checkerboard of v12, the
//! pixel and the frame index that sets v20 to 0 for 1 pixel in 4 (v12 = 2), 2 (1) or 3 (0)
//! (0x9a8-0xa00), up to `s_mov_b64 exec, s[4:5]` at 0xa04. A kept pixel adds 1 to its direction's
//! count in LDS (0xa54..) and has bit 29 of its flag cleared, a pixel left out has it set (the
//! `image_store` of the flag after it); the counts then go to the tile's counts
//! (`buffer_atomic_add`, the last stretch), which the bins' offsets are made from, and the bins
//! take the pixels whose flag has bit 31 set and bit 29 clear, the same pixels. With the switch on,
//! `s_cbranch_execz +23` at 0x9a4, which skips the checkerboard when no lane needs it, becomes
//! `s_branch +23` (one word, same displacement, the same target 0xa04): the checkerboard never
//! runs, v20 stays 1 for every pixel traced, each is counted and has bit 29 cleared, and the counts
//! stay those of the pixels binned. The budget's fill then finds no pixel left out. What is not
//! checked: that the title's buffer of binned rays has room for every traced pixel; it has whenever
//! the budget gives 3 rays everywhere, which keeps every pixel too.
//!
//! The program is found by its hash, then by its code: its length and the three words above; a
//! program with a code rule of its own (`by_hash::CODE`, keyed by the code as stored, which the
//! change would break) is left as it is. With the switch off nothing here changes a byte of any
//! translation, and no cache key ([`keyed`]); with it on, only this program gets a key of its own.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::dxbc::Container;
use crate::native::{HwStage, NativeProgram};

/// The variable.
const VARIABLE: &str = "LEONIDA_RAY_BUDGET_FULL";

/// CS_RayBudgeting_Cull_RayBinning's hash (`by_hash::IDLE_LDS_READS`, `by_hash::STRIPPED_GONE`).
pub const CULL_RAY_BINNING: u64 = 0x03e3_e267_83a5_799b;

/// Its code's length in bytes, as the translator holds it (`native.code`; the offsets here are
/// in that code, 0x18 past those of a disassembly of the code from its header's start).
const CODE_LEN: usize = 0xd80;
/// `v_mov_b32_e32 v20, 1`: every pixel kept until the checkerboard says otherwise.
const KEPT_AT: usize = 0x994;
const KEPT: u32 = 0x7e28_0281;
/// `s_cbranch_execz +23` over the checkerboard, and `s_branch +23`, which replaces it.
const SKIP_AT: usize = 0x9a4;
const SKIP_IF_NONE: u32 = 0xbf88_0017;
const SKIP: u32 = 0xbf82_0017;
/// `s_mov_b64 exec, s[4:5]`, the branch's target (0x9a4 + 4 + 23 × 4).
const JOIN_AT: usize = 0xa04;
const JOIN: u32 = 0xbefe_0404;

/// 0 not read yet, 1 off, 2 on.
static STATE: AtomicU8 = AtomicU8::new(0);
/// Whether the line naming the changed program was written.
static NOTED: AtomicBool = AtomicBool::new(false);

/// A value of the variable: on for `1`, `on`, `true`, `yes`; off otherwise and unset.
fn parse(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| {
        v == "1"
            || v.eq_ignore_ascii_case("on")
            || v.eq_ignore_ascii_case("true")
            || v.eq_ignore_ascii_case("yes")
    })
}

/// Whether the switch is on: the variable, read at the first call (one log line then if it is
/// on), or what [`set_full`] said.
pub fn full() -> bool {
    match STATE.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let on = parse(std::env::var(VARIABLE).ok().as_deref());
            if STATE
                .compare_exchange(
                    0,
                    if on { 2 } else { 1 },
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                )
                .is_ok()
                && on
            {
                eprintln!(
                    "ray budget full: on ({VARIABLE}=1, diagnostic): CS_RayBudgeting_Cull_RayBinning \
                     {CULL_RAY_BINNING:016x} keeps every pixel it traces; the program is named once when changed (RAY-BUDGET-FULL)"
                );
            }
            STATE.load(Ordering::Relaxed) == 2
        }
    }
}

/// Sets the switch whatever the variable says (for tests and tools), before the first lookup.
pub fn set_full(on: bool) {
    STATE.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

fn word(code: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(code.get(at..at + 4)?.try_into().ok()?))
}

/// Whether `native`'s code is the program's, as stored: a compute program of the length, with
/// the three words.
fn shaped(native: &NativeProgram) -> bool {
    native.stage == HwStage::Cs
        && native.code.len() == CODE_LEN
        && word(&native.code, KEPT_AT) == Some(KEPT)
        && word(&native.code, SKIP_AT) == Some(SKIP_IF_NONE)
        && word(&native.code, JOIN_AT) == Some(JOIN)
}

/// Whether the change is made to the program of hash `hash`: the program's, of its shape, with
/// no code rule of its own.
fn changeable(hash: u64, native: &NativeProgram) -> bool {
    hash == CULL_RAY_BINNING
        && shaped(native)
        && super::by_hash::code_rules(&native.code).next().is_none()
}

/// The change itself, whatever the switch says: whether it was made.
fn apply_to(hash: u64, native: &mut NativeProgram) -> bool {
    if !changeable(hash, native) {
        return false;
    }
    native.code[SKIP_AT..SKIP_AT + 4].copy_from_slice(&SKIP.to_le_bytes());
    true
}

/// `native` (the program of `c`) with every traced pixel kept when [`full`]; as it is otherwise.
pub(crate) fn apply(c: &Container, native: &mut NativeProgram) {
    if full() && apply_to(super::by_hash::hash(c), native) {
        note();
    }
}

/// One line the first time the program is changed or looked up changed.
fn note() {
    if !NOTED.swap(true, Ordering::Relaxed) {
        eprintln!(
            "RAY-BUDGET-FULL {CULL_RAY_BINNING:016x}: patched (s_cbranch_execz at 0x9a4 -> s_branch; every traced pixel kept)"
        );
    }
}

/// Whether the change applies to `container`'s program, whatever the switch says. For a check
/// over the user's carved shaders.
pub fn found(container: &[u8]) -> bool {
    let Ok(c) = Container::parse(container) else {
        return false;
    };
    if super::by_hash::hash(&c) != CULL_RAY_BINNING {
        return false;
    }
    super::translated_program(&c).is_ok_and(|p| changeable(CULL_RAY_BINNING, &p))
}

/// Whether the translation of `container` differs from the one with the switch off.
pub fn changes(container: &[u8]) -> bool {
    full() && found(container)
}

/// The shader cache's rules digest of `container` (`rules`, `by_hash::rules_for`), made another
/// only for the program [`changes`] changes: every other key stays as it was.
pub fn keyed(container: &[u8], rules: [u8; 32]) -> [u8; 32] {
    if !changes(container) {
        return rules;
    }
    note();
    let mut h = blake3::Hasher::new();
    h.update(b"leonida ray budget full");
    h.update(&rules);
    *h.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx10;

    const NOP: u32 = 0xbf80_0000;
    const END: u32 = 0xbf81_0000;

    /// `s_nop` up to the program's length, the three words in their places, `s_endpgm` last.
    /// Written by hand: only the words the change looks at are the program's.
    fn program(stage: HwStage, len: usize) -> NativeProgram {
        let mut words = vec![NOP; len / 4];
        for (at, w) in [(KEPT_AT, KEPT), (SKIP_AT, SKIP_IF_NONE), (JOIN_AT, JOIN)] {
            if at / 4 < words.len() {
                words[at / 4] = w;
            }
        }
        if let Some(last) = words.last_mut() {
            *last = END;
        }
        NativeProgram {
            stage,
            wave64: true,
            vgprs: 32,
            layout: Vec::new(),
            used: Vec::new(),
            io: Default::default(),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        }
    }

    fn cull() -> NativeProgram {
        program(HwStage::Cs, CODE_LEN)
    }

    #[test]
    fn the_words_decode_as_the_comments_say() {
        let p = cull();
        let insns = gfx10::decode(&p.code).unwrap();
        let at = |off: usize| insns.iter().find(|i| i.offset == off).unwrap();
        assert_eq!(at(KEPT_AT).name(), Some("v_mov_b32"));
        assert_eq!(at(SKIP_AT).name(), Some("s_cbranch_execz"));
        assert_eq!(at(JOIN_AT).name(), Some("s_mov_b64"));
        // The branch's target: the join.
        assert_eq!(SKIP_AT + 4 + 4 * (SKIP_IF_NONE & 0xffff) as usize, JOIN_AT);
    }

    #[test]
    fn the_skip_becomes_an_unconditional_branch_of_the_same_displacement() {
        let mut p = cull();
        let before = p.code.clone();
        assert!(apply_to(CULL_RAY_BINNING, &mut p));
        let insns = gfx10::decode(&p.code).unwrap();
        let skip = insns.iter().find(|i| i.offset == SKIP_AT).unwrap();
        assert_eq!(skip.name(), Some("s_branch"));
        assert_eq!(skip.words, [SKIP]);
        assert_eq!(SKIP & 0xffff, SKIP_IF_NONE & 0xffff);
        // Only that word changed.
        assert_eq!(p.code[..SKIP_AT], before[..SKIP_AT]);
        assert_eq!(p.code[SKIP_AT + 4..], before[SKIP_AT + 4..]);
        // Once made, the code is no longer of the shape: a second pass changes nothing.
        assert!(!apply_to(CULL_RAY_BINNING, &mut p));
    }

    #[test]
    fn another_hash_or_shape_is_left_alone() {
        let mut other_words = cull();
        other_words.code[KEPT_AT..KEPT_AT + 4].copy_from_slice(&NOP.to_le_bytes());
        let mut other_join = cull();
        other_join.code[JOIN_AT..JOIN_AT + 4].copy_from_slice(&NOP.to_le_bytes());
        let mut other_skip = cull();
        other_skip.code[SKIP_AT..SKIP_AT + 4].copy_from_slice(&0xbf88_0016u32.to_le_bytes());
        for (hash, p) in [
            (0x03e3_e267_83a5_799a, cull()), // another program
            (CULL_RAY_BINNING, program(HwStage::Cs, CODE_LEN + 4)), // another length
            (CULL_RAY_BINNING, program(HwStage::Ps, CODE_LEN)), // not a compute program
            (CULL_RAY_BINNING, other_words),
            (CULL_RAY_BINNING, other_join),
            (CULL_RAY_BINNING, other_skip),
        ] {
            let mut q = p.clone();
            assert!(!apply_to(hash, &mut q));
            assert_eq!(q.code, p.code);
        }
    }

    #[test]
    fn the_variable_is_on_only_when_asked() {
        for v in [
            None,
            Some(""),
            Some("0"),
            Some("off"),
            Some("no"),
            Some("2"),
        ] {
            assert!(!parse(v), "{v:?}");
        }
        for v in ["1", " 1 ", "on", "ON", "true", "yes"] {
            assert!(parse(Some(v)), "{v}");
        }
    }

    #[test]
    fn with_the_switch_off_nothing_changes_and_keys_stay() {
        // (nothing in this crate's unit tests turns the switch on, nor sets the variable)
        assert!(!full());
        let rules = [5u8; 32];
        assert_eq!(keyed(b"not a container", rules), rules);
        assert!(!changes(b"not a container"));
        assert!(!found(b"not a container"));
    }
}
