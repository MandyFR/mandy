//! Two changes of the reflections' chain for a measure (the bright specks on a specular floor),
//! each behind a switch read at the first lookup, both off by default and diagnostics only.
//!
//! `LEONIDA_REFLECT_FILL_TRACED=1`: the ray budget's fill (a compute program that gives each pixel
//! the budget left out, flag `& 0xa0000000 == 0xa0000000`, the reflection of a neighbour in its
//! 3 × 3 window) picks the neighbour of the nearest depth among those whose flag has bit 29 clear:
//! `v_and_b32 vT, 0x20000000, vF` ; `v_cmpx_eq_u32 0, vT` ; `s_cbranch_execz` over the neighbour's
//! depth read. A pixel that was never traced (bit 31 clear) passes too, and its reflection was not
//! written this frame. With the switch on, the test becomes `v_lshrrev_b32 vT, 29, vF` ;
//! `v_and_b32 vT, 5, vT` ; `v_cmpx_eq_u32 4, vT` (the same three words: bit 31 set and bit 29
//! clear; -1 fails it), so only a pixel traced and kept is copied. Found by its shape only (no
//! hash): a compute program that tests `0xa0000000` (a `v_cmp_eq_u32` with that literal), with
//! sites where the flag's one-channel `image_load` comes just before the test (only `s_waitcnt`
//! and `s_mov_b64` between), and where `vT` is written before any read on every path from the
//! branch on (checked through the program's branches). Every site of such a program is changed,
//! or none. The check counts a write under a narrower EXEC as a write; in the fill (read by
//! hand) each `vT` is next written after its join's `s_mov_b64 exec`, by every lane of the pass.
//!
//! `LEONIDA_REFLECT_HISTORY_CLAMP=1`: CS_TemporalResolve2_Opaque_FrameStatistics
//! (`71883e40620a567a`, already in `by_hash`'s lists) blends the history without testing bit 29
//! of the flag, and its clamp of the history to the neighbourhood (whose width is the constants
//! at 0x88 and 0x8c) runs only when the constant at 0xa0 is not 0: `s_cmp_eq_u32 s4, 0` at
//! 0x1c5c, `s_cbranch_scc1 +51` at 0x1c8c, which goes to 0x1d5c past the clamp (offsets in the
//! code as the translator holds it, 0x18 past those of a disassembly from the header's start).
//! With the switch on, the branch is an `s_nop 0`: the clamp always runs. The constants at 0x88
//! and 0x8c are those the title set, whatever 0xa0 says.
//!
//! Both are made to the code after `by_hash`'s code rules (`NativeProgram::patched_code`), the
//! program's code as stored kept as it is: the rules keyed by it (the resolve's own, which fix
//! its cache of texels in LDS, and its LDS size) still find it. The resolve is told by its code's
//! length and key (those of its `by_hash::CODE` rules) and the three words above, in the code
//! after the rules. With the switches off nothing here changes a byte of any translation, and
//! no cache key ([`keyed`]); with one on, only the programs it changes get a key of their own.
//! One line when a switch is read on (`... : on`), one the first time each program is changed
//! (`REFLECT-FILL-TRACED` / `REFLECT-HISTORY-CLAMP ... patched`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};

use super::reflect::{Touch, covers, image_load, is_branch, target, touch};
use crate::gfx10::{self, Encoding, Fields, Instruction, Operand};
use crate::native::{HwStage, NativeProgram};

const FILL_VARIABLE: &str = "LEONIDA_REFLECT_FILL_TRACED";
const CLAMP_VARIABLE: &str = "LEONIDA_REFLECT_HISTORY_CLAMP";

/// CS_TemporalResolve2_Opaque_FrameStatistics (`71883e40620a567a`): its code as stored: length and `by_hash::code_key` (those of its `by_hash::CODE` rules).
const RESOLVE_LEN: usize = 0x2140;
const RESOLVE_KEY: u64 = 0x425f_4f8e_ab8c_7578;
/// `s_buffer_load_dword s4, s[56:59], 0xa0`'s second word (offset 0xa0, no `soffset`).
const LOAD_AT: usize = 0x1c1c;
const LOAD_A0: u32 = 0xfa00_00a0;
/// `s_cmp_eq_u32 s4, 0`.
const CMP_AT: usize = 0x1c5c;
const CMP: u32 = 0xbf06_8004;
/// `s_cbranch_scc1 +51` over the clamp, to 0x1d5c, and the `s_nop 0` that replaces it.
const SKIP_AT: usize = 0x1c8c;
const SKIP: u32 = 0xbf85_0033;
const S_NOP: u32 = 0xbf80_0000;

/// The fill's tests: the bit kept out and both bits of the centre's test.
const BIT_29: u32 = 0x2000_0000;
const CENTRE: u32 = 0xa000_0000;
/// The inline constants 0, 4, 5 and 29.
const ZERO: u8 = 0x80;
const FOUR: u8 = 0x84;
const FIVE: u8 = 0x85;
const TWENTY_NINE: u8 = 0x9d;

/// 0 not read yet, 1 off, 2 on.
static FILL: AtomicU8 = AtomicU8::new(0);
static CLAMP: AtomicU8 = AtomicU8::new(0);

/// A value of a variable: on for `1`, `on`, `true`, `yes`; off otherwise and unset.
fn parse(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| {
        v == "1"
            || v.eq_ignore_ascii_case("on")
            || v.eq_ignore_ascii_case("true")
            || v.eq_ignore_ascii_case("yes")
    })
}

/// A switch: its variable read at the first call (a line then if on), or what a `set_` said.
fn read(state: &AtomicU8, variable: &str, line: &str) -> bool {
    match state.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let on = parse(std::env::var(variable).ok().as_deref());
            if state
                .compare_exchange(0, if on { 2 } else { 1 }, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
                && on
            {
                eprintln!("{line}");
            }
            state.load(Ordering::Relaxed) == 2
        }
    }
}

/// `LEONIDA_REFLECT_FILL_TRACED`.
pub fn fill_traced() -> bool {
    read(
        &FILL,
        FILL_VARIABLE,
        "reflect fill traced: on (LEONIDA_REFLECT_FILL_TRACED=1, diagnostic): the ray budget's fill copies \
         only neighbours traced and kept (bit 31 set, bit 29 clear); each program changed is named once \
         (REFLECT-FILL-TRACED)",
    )
}

/// `LEONIDA_REFLECT_HISTORY_CLAMP`.
pub fn history_clamp() -> bool {
    read(
        &CLAMP,
        CLAMP_VARIABLE,
        "reflect history clamp: on (LEONIDA_REFLECT_HISTORY_CLAMP=1, diagnostic): \
         CS_TemporalResolve2_Opaque_FrameStatistics 71883e40620a567a clamps its history to the \
         neighbourhood whatever its constant at 0xa0 says; named once when changed (REFLECT-HISTORY-CLAMP)",
    )
}

/// Sets the switches whatever the variables say (for tests and tools), before the first lookup.
pub fn set(fill: bool, clamp: bool) {
    FILL.store(if fill { 2 } else { 1 }, Ordering::Relaxed);
    CLAMP.store(if clamp { 2 } else { 1 }, Ordering::Relaxed);
}

fn word(code: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(code.get(at..at + 4)?.try_into().ok()?))
}

// --- The resolve's clamp.

/// Whether `stored` (a program's code as stored) is the resolve's: a compute program of its
/// length and key.
fn is_resolve(stored: &NativeProgram) -> bool {
    stored.stage == HwStage::Cs
        && stored.code.len() == RESOLVE_LEN
        && super::by_hash::code_key(&stored.code) == RESOLVE_KEY
}

/// The branch made an `s_nop` in `code` (the resolve's code after the rules), when it has the
/// length and the three words: whether it was made.
fn clamp_words(code: &mut [u8]) -> bool {
    if code.len() != RESOLVE_LEN
        || word(code, LOAD_AT) != Some(LOAD_A0)
        || word(code, CMP_AT) != Some(CMP)
        || word(code, SKIP_AT) != Some(SKIP)
    {
        return false;
    }
    code[SKIP_AT..SKIP_AT + 4].copy_from_slice(&S_NOP.to_le_bytes());
    true
}

/// The clamp's change, whatever the switch says: whether it was made.
fn clamp_to(stored: &NativeProgram, code: &mut [u8]) -> bool {
    is_resolve(stored) && clamp_words(code)
}

// --- The fill's neighbours.

/// `v_lshrrev_b32_e32 v<t>, 29, v<f>`.
fn top_bits(t: u8, f: u8) -> u32 {
    (0x16 << 25) | (u32::from(t) << 17) | (u32::from(f) << 9) | u32::from(TWENTY_NINE)
}

/// `v_and_b32_e32 v<t>, 5, v<t>`: bits 31 and 29 of the flag, as 4 and 1.
fn bits_31_29(t: u8) -> u32 {
    (0x1b << 25) | (u32::from(t) << 17) | (u32::from(t) << 9) | u32::from(FIVE)
}

/// A VOPC word with its first source the inline constant `c` in place of the one it has.
fn with_first_source(vopc: u32, c: u8) -> u32 {
    (vopc & !0x1ff) | u32::from(c)
}

/// `v_and_b32_e32 v<t>, lit, v<f>` with `lit`: (t, f).
fn and_with(i: &Instruction, wave64: bool, lit: u32) -> Option<(u8, u8)> {
    if i.encoding != Encoding::Vop2 || i.name() != Some("v_and_b32") {
        return None;
    }
    let Fields::Valu(v) = i.fields(wave64) else { return None };
    let Some(Operand::Vector { reg: t, dwords: 1 }) = v.dst else { return None };
    match v.src.as_slice() {
        [Operand::Literal(l), Operand::Vector { reg: f, dwords: 1 }] if *l == lit => Some((t, *f)),
        _ => None,
    }
}

/// `v_cmpx_eq_u32_e32 0, v<t>`.
fn is_zero_test(i: &Instruction, wave64: bool, t: u8) -> bool {
    if i.encoding != Encoding::Vopc || i.name() != Some("v_cmpx_eq_u32") {
        return false;
    }
    matches!(i.fields(wave64), Fields::Valu(v)
        if v.src.as_slice() == [Operand::Const(ZERO), Operand::Vector { reg: t, dwords: 1 }])
}

/// Whether the program tests the centre's two bits: a `v_cmp_eq_u32` (any form) with `0xa0000000`.
fn tests_centre(xs: &[Instruction], wave64: bool) -> bool {
    xs.iter().any(|i| {
        i.name() == Some("v_cmp_eq_u32")
            && matches!(i.fields(wave64), Fields::Valu(v) if v.src.contains(&Operand::Literal(CENTRE)))
    })
}

/// How `i` touches `v<r>`, an `image_load` that writes it whole (and does not read it as an
/// address) counted as a write.
fn touch_or_load(i: &Instruction, wave64: bool, r: u8) -> Touch {
    if let Some((data, addr, _)) = image_load(i, wave64)
        && covers(&data, r)
        && !addr.iter().any(|a| covers(a, r))
    {
        return Touch::Written;
    }
    touch(i, wave64, r)
}

/// Whether, on every path from instruction `from` on (through the program's branches), `v<r>`
/// is written whole before it is read.
fn dead_from(xs: &[Instruction], wave64: bool, from: usize, r: u8) -> bool {
    let at: BTreeMap<usize, usize> = xs.iter().enumerate().map(|(k, i)| (i.offset, k)).collect();
    let mut todo = vec![from];
    let mut seen = BTreeSet::new();
    while let Some(k) = todo.pop() {
        if !seen.insert(k) {
            continue;
        }
        let Some(i) = xs.get(k) else { return false };
        match touch_or_load(i, wave64, r) {
            Touch::Written => continue,
            Touch::Other => return false,
            Touch::None => {}
        }
        if i.name() == Some("s_endpgm") {
            continue;
        }
        if is_branch(i) {
            let Some(&t) = target(i).and_then(|t| at.get(&t)) else { return false };
            todo.push(t);
            if i.name() == Some("s_branch") {
                continue;
            }
        }
        todo.push(k + 1);
    }
    true
}

/// A site of the neighbour test, by instruction index: the `v_and_b32`, and (t, f).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Site {
    and: usize,
    t: u8,
    f: u8,
}

/// The sites of the fill's neighbour test in `xs`; empty for a program of another shape, or if
/// one site of it cannot be changed.
fn fill_sites(xs: &[Instruction], wave64: bool) -> Vec<Site> {
    if xs.iter().any(|i| matches!(i.name(), Some("s_setpc_b64" | "s_swappc_b64"))) || !tests_centre(xs, wave64) {
        return Vec::new();
    }
    let mut sites = Vec::new();
    for n in 1..xs.len().saturating_sub(2) {
        let Some((t, f)) = and_with(&xs[n], wave64, BIT_29) else { continue };
        if !is_zero_test(&xs[n + 1], wave64, t) || xs[n + 2].name() != Some("s_cbranch_execz") {
            continue;
        }
        // The flag's load just before: one channel into v<f>, only waits and exec saves between.
        let load = (n.saturating_sub(4)..n).rev().find(|&k| image_load(&xs[k], wave64).is_some());
        let Some(load) = load else { return Vec::new() };
        let Some((data, _, 1)) = image_load(&xs[load], wave64) else { return Vec::new() };
        if data != (Operand::Vector { reg: f, dwords: 1 })
            || !xs[load + 1..n].iter().all(|i| matches!(i.name(), Some("s_waitcnt" | "s_mov_b64")))
            || t == f
            || !dead_from(xs, wave64, n + 2, t)
        {
            return Vec::new();
        }
        sites.push(Site { and: n, t, f });
    }
    // No branch lands inside a changed stretch (between the `v_and_b32` and the compare).
    let targets: BTreeSet<usize> = xs.iter().filter(|i| is_branch(i)).filter_map(target).collect();
    if sites.iter().any(|s| targets.range(xs[s.and].offset + 1..xs[s.and + 2].offset).next().is_some()) {
        return Vec::new();
    }
    sites
}

/// The fill's change to `code` (the code after the rules of a program of `stage`), whatever
/// the switch says: how many sites were changed.
fn fill_to(stage: HwStage, wave64: bool, code: &mut [u8]) -> usize {
    if stage != HwStage::Cs || code.len() % 4 != 0 {
        return 0;
    }
    let Ok(xs) = gfx10::decode(code) else { return 0 };
    let sites = fill_sites(&xs, wave64);
    for s in &sites {
        let at = xs[s.and].offset;
        let cmp = with_first_source(xs[s.and + 1].words[0], FOUR);
        for (k, w) in [top_bits(s.t, s.f), bits_31_29(s.t), cmp].into_iter().enumerate() {
            code[at + 4 * k..at + 4 * k + 4].copy_from_slice(&w.to_le_bytes());
        }
    }
    sites.len()
}

// --- Applied, found, keyed.

/// `code`, the code of `stored` after `by_hash`'s code rules, with the changes the switches ask
/// for (`NativeProgram::patched_code`); as it is otherwise.
pub(crate) fn apply(stored: &NativeProgram, code: &mut [u8]) {
    let clamp = history_clamp();
    let fill = fill_traced();
    if clamp && clamp_to(stored, code) {
        note("REFLECT-HISTORY-CLAMP", super::by_hash::code_key(&stored.code), "s_cbranch_scc1 at 0x1c8c -> s_nop; the clamp always runs".to_owned());
    }
    if fill {
        let n = fill_to(stored.stage, stored.wave64, code);
        if n > 0 {
            note("REFLECT-FILL-TRACED", super::by_hash::code_key(&stored.code), format!("{n} neighbour test(s): bit 31 set and bit 29 clear"));
        }
    }
}

/// One line the first time each program is changed (by its code's key: no container here).
fn note(what: &str, key: u64, how: String) {
    static SEEN: Mutex<BTreeSet<(u8, u64)>> = Mutex::new(BTreeSet::new());
    let tag = u8::from(what == "REFLECT-FILL-TRACED");
    let Ok(mut seen) = SEEN.lock() else { return };
    if seen.insert((tag, key)) {
        eprintln!("{what} code {key:016x}: patched ({how})");
    }
}

/// What the two changes would do to the program of `container`, whatever the switches say:
/// (fill's neighbour tests changed, resolve's clamp forced). For a count over a corpus.
pub fn found(container: &[u8]) -> (usize, bool) {
    let Some(p) = crate::dxbc::Container::parse(container)
        .ok()
        .and_then(|c| super::translated_program(&c).ok())
    else {
        return (0, false);
    };
    let mut code = p.code.clone();
    super::by_hash::replace_code(&mut code);
    let clamp = {
        let mut c = code.clone();
        clamp_to(&p, &mut c)
    };
    (fill_to(p.stage, p.wave64, &mut code), clamp)
}

/// What the switches as set change in the program of `container`: (fill, clamp).
fn changed(container: &[u8]) -> (bool, bool) {
    let (fill, clamp) = (fill_traced(), history_clamp());
    if !fill && !clamp {
        return (false, false);
    }
    let (f, c) = found(container);
    (fill && f > 0, clamp && c)
}

/// Whether the translation of `container` differs from the one with both switches off.
pub fn changes(container: &[u8]) -> bool {
    let (f, c) = changed(container);
    f || c
}

/// The shader cache's rules digest of `container` (`rules`, `by_hash::rules_for`), made another
/// only for a program the switches change (and another for each change): every other key stays.
pub fn keyed(container: &[u8], rules: [u8; 32]) -> [u8; 32] {
    let (f, c) = changed(container);
    if !f && !c {
        return rules;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"leonida reflections' chain");
    h.update(&[u8::from(f), u8::from(c)]);
    h.update(&rules);
    *h.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOP: u32 = 0xbf80_0000;
    const END: u32 = 0xbf81_0000;
    const WAIT_VM: u32 = 0xbf8c_3f70;
    const S_MOV_SAVE: u32 = 0xbe80_047e; // s_mov_b64 s[0:1], exec
    const S_MOV_EXEC: u32 = 0xbefe_0400; // s_mov_b64 exec, s[0:1]
    /// `v_cmp_eq_u32_e64 s[0:1], 0xa0000000, v3`.
    const CENTRE_TEST: [u32; 3] = [0xd4c2_0000, 0x0002_06ff, CENTRE];
    /// `image_load v9, v[15:16], s[4:11] dmask:0x1 dim:2D unorm`: the neighbour's flag.
    const LOAD_FLAG: [u32; 2] = [0xf000_1108, 0x0001_090f];
    /// `image_load v10, v[15:16], s[12:19] dmask:0x1 dim:2D unorm`: the neighbour's depth.
    const LOAD_DEPTH: [u32; 2] = [0xf000_1108, 0x0003_0a0f];
    /// `v_and_b32_e32 v10, 0x20000000, v9`.
    const AND_29: [u32; 2] = [0x3614_12ff, BIT_29];
    /// `v_cmpx_eq_u32_e32 0, v10`.
    const ZERO_10: u32 = 0x7da4_1480;
    /// `v_mov_b32_e32 v10, 0`: a whole write of v10.
    const WRITE_10: u32 = 0x7e14_0280;
    /// `v_mov_b32_e32 v20, v10`: a read of v10.
    const READ_10: u32 = 0x7e28_030a;

    fn native(words: &[u32], stage: HwStage) -> NativeProgram {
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

    fn code(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// The fill's shape, written by hand: the centre's test, then a neighbour's flag load, the
    /// test of bit 29, a branch over 2 `s_nop` and the depth load, exec restored, then `after`.
    fn fill(centre: bool, after: &[u32]) -> Vec<u32> {
        let mut w = Vec::new();
        if centre {
            w.extend(CENTRE_TEST);
        }
        w.extend([S_MOV_SAVE]);
        w.extend(LOAD_FLAG);
        w.extend([WAIT_VM]);
        w.extend(AND_29);
        w.extend([ZERO_10, 0xbf88_0004, NOP, NOP]); // s_cbranch_execz +4
        w.extend(LOAD_DEPTH);
        w.extend([S_MOV_EXEC]);
        w.extend(after);
        w.push(END);
        w
    }

    #[test]
    fn the_hand_written_words_decode_as_their_comments_say() {
        let xs = gfx10::decode(&code(&fill(true, &[WRITE_10, READ_10]))).unwrap();
        let names: Vec<_> = xs.iter().map(|i| i.name().unwrap()).collect();
        assert_eq!(
            names,
            [
                "v_cmp_eq_u32",
                "s_mov_b64",
                "image_load",
                "s_waitcnt",
                "v_and_b32",
                "v_cmpx_eq_u32",
                "s_cbranch_execz",
                "s_nop",
                "s_nop",
                "image_load",
                "s_mov_b64",
                "v_mov_b32",
                "v_mov_b32",
                "s_endpgm"
            ]
        );
        assert!(tests_centre(&xs, true));
        assert_eq!(and_with(&xs[4], true, BIT_29), Some((10, 9)));
        assert!(is_zero_test(&xs[5], true, 10));
        assert_eq!(image_load(&xs[2], true).map(|l| (l.0, l.2)), Some((Operand::Vector { reg: 9, dwords: 1 }, 1)));
        assert_eq!(touch_or_load(&xs[9], true, 10), Touch::Written);
        assert_eq!(touch(&xs[11], true, 10), Touch::Written);
        assert_eq!(touch(&xs[12], true, 10), Touch::Other);
        // The branch lands just past the depth load.
        assert_eq!(target(&xs[6]), Some(xs[10].offset));
        // And the words the rule writes.
        let ys = gfx10::decode(&code(&[top_bits(10, 9), bits_31_29(10), with_first_source(ZERO_10, FOUR), END])).unwrap();
        let names: Vec<_> = ys.iter().map(|i| i.name().unwrap()).collect();
        assert_eq!(names, ["v_lshrrev_b32", "v_and_b32", "v_cmpx_eq_u32", "s_endpgm"]);
        let src = |k: usize| match ys[k].fields(true) {
            Fields::Valu(v) => (v.dst, v.src),
            _ => panic!(),
        };
        let v = |reg| Operand::Vector { reg, dwords: 1 };
        assert_eq!(src(0), (Some(v(10)), vec![Operand::Const(TWENTY_NINE), v(9)]));
        assert_eq!(src(1), (Some(v(10)), vec![Operand::Const(FIVE), v(10)]));
        assert_eq!(src(2).1, vec![Operand::Const(FOUR), v(10)]);
        assert_eq!(TWENTY_NINE, 128 + 29);
    }

    #[test]
    fn the_new_test_is_bit_31_set_and_bit_29_clear() {
        for flag in [0u32, 1, 0x2000_0000, 0x4000_0000, 0x8000_0000, 0x8000_1234, 0xc000_0000, 0xa000_0000, 0xe000_0000, 0x7fff_ffff, u32::MAX] {
            let old = flag & BIT_29 == 0;
            let wanted = old && flag & 0x8000_0000 != 0;
            assert_eq!((flag >> 29) & 5 == 4, wanted, "{flag:#x}");
        }
    }

    #[test]
    fn the_fill_test_is_changed_in_its_three_words() {
        let words = fill(true, &[WRITE_10, READ_10]);
        let before = code(&words);
        let mut c = before.clone();
        assert_eq!(fill_to(HwStage::Cs, true, &mut c), 1);
        assert_eq!(c.len(), before.len());
        // Only the three words of the test (from the `v_and_b32`, word 7) changed.
        assert_eq!(c[..28], before[..28]);
        assert_eq!(c[40..], before[40..]);
        let xs = gfx10::decode(&c).unwrap();
        let names: Vec<_> = xs.iter().map(|i| i.name().unwrap()).collect();
        assert_eq!(names[4..7], ["v_lshrrev_b32", "v_and_b32", "v_cmpx_eq_u32"]);
        // Once made, the program is no longer of the shape.
        assert_eq!(fill_to(HwStage::Cs, true, &mut c), 0);
    }

    #[test]
    fn other_fill_shapes_are_left_alone() {
        let cases: [(&str, Vec<u32>, HwStage); 5] = [
            ("no centre test", fill(false, &[WRITE_10, READ_10]), HwStage::Cs),
            ("the temporary read after the join", fill(true, &[READ_10]), HwStage::Cs),
            ("a pixel program", fill(true, &[WRITE_10, READ_10]), HwStage::Ps),
            ("another bit", {
                let mut w = fill(true, &[WRITE_10, READ_10]);
                let at = w.iter().position(|&x| x == BIT_29).unwrap();
                w[at] = 0x4000_0000;
                w
            }, HwStage::Cs),
            ("a branch into the stretch", {
                // (`s_cbranch_scc1` at the start to the compare)
                let mut w = vec![0xbf85_0000 | 9];
                w.extend(fill(true, &[WRITE_10, READ_10]));
                w
            }, HwStage::Cs),
        ];
        for (what, words, stage) in cases {
            let before = code(&words);
            let mut c = before.clone();
            assert!(gfx10::decode(&c).is_ok(), "{what}");
            assert_eq!(fill_to(stage, true, &mut c), 0, "{what}");
            assert_eq!(c, before, "{what}");
        }
    }

    #[test]
    fn a_read_on_a_loop_back_edge_is_seen() {
        // After the join, a branch back to the start: the next pass's first touch of v10 is the
        // `v_and_b32` (a write), so the program is changed; with a read before the branch back, not.
        let mut w = fill(true, &[]);
        w.pop();
        let back = |len: usize| 0xbf82_0000 | u32::from((-(len as i32 + 1)) as i16 as u16);
        let mut ok = w.clone();
        ok.push(back(ok.len()));
        ok.push(END);
        let mut c = code(&ok);
        assert_eq!(fill_to(HwStage::Cs, true, &mut c), 1);
        let mut bad = w.clone();
        bad.push(READ_10);
        bad.push(back(bad.len()));
        bad.push(END);
        let mut c = code(&bad);
        assert_eq!(fill_to(HwStage::Cs, true, &mut c), 0);
    }

    /// The resolve's code after the rules, written by hand: `s_nop` of its length with its three
    /// words in their places, `s_endpgm` last.
    fn resolve_code() -> Vec<u8> {
        let mut words = vec![NOP; RESOLVE_LEN / 4];
        for (at, w) in [(LOAD_AT, LOAD_A0), (CMP_AT, CMP), (SKIP_AT, SKIP)] {
            words[at / 4] = w;
        }
        *words.last_mut().unwrap() = END;
        code(&words)
    }

    #[test]
    fn the_resolve_words_decode_as_the_comments_say() {
        let c = resolve_code();
        let xs = gfx10::decode(&c).unwrap();
        let at = |off: usize| xs.iter().find(|i| i.offset == off).unwrap();
        assert_eq!(at(CMP_AT).name(), Some("s_cmp_eq_u32"));
        assert_eq!(at(SKIP_AT).name(), Some("s_cbranch_scc1"));
        assert_eq!(target(at(SKIP_AT)), Some(0x1d5c));
        let Fields::Sop { .. } = at(CMP_AT).fields(true) else { panic!("{:?}", at(CMP_AT).fields(true)) };
        let n = gfx10::decode(&code(&[S_NOP, END])).unwrap();
        assert_eq!(n[0].name(), Some("s_nop"));
    }

    #[test]
    fn the_resolve_is_told_by_its_stored_key() {
        // A stored code of the resolve's length whose key is another: refused, code kept.
        let stored = native(&vec![NOP; RESOLVE_LEN / 4], HwStage::Cs);
        assert!(!is_resolve(&stored));
        let mut c = resolve_code();
        let before = c.clone();
        assert!(!clamp_to(&stored, &mut c));
        assert_eq!(c, before);
    }

    #[test]
    fn the_clamp_change_is_one_word() {
        let mut c = resolve_code();
        let before = c.clone();
        assert!(clamp_words(&mut c));
        assert_eq!(c[..SKIP_AT], before[..SKIP_AT]);
        assert_eq!(c[SKIP_AT + 4..], before[SKIP_AT + 4..]);
        let xs = gfx10::decode(&c).unwrap();
        assert_eq!(xs.iter().find(|i| i.offset == SKIP_AT).unwrap().name(), Some("s_nop"));
        // Once made, no longer of the shape; another word or length, left alone.
        assert!(!clamp_words(&mut c));
        for (at, w) in [(LOAD_AT, 0xfa00_00a4), (CMP_AT, 0xbf06_8005), (SKIP_AT, 0xbf85_0032)] {
            let mut d = resolve_code();
            d[at..at + 4].copy_from_slice(&u32::to_le_bytes(w));
            let kept = d.clone();
            assert!(!clamp_words(&mut d), "{at:#x}");
            assert_eq!(d, kept);
        }
        let mut longer = resolve_code();
        longer.extend(END.to_le_bytes());
        assert!(!clamp_words(&mut longer));
    }

    #[test]
    fn values_read_as_documented() {
        for v in [None, Some(""), Some("0"), Some("off"), Some("no"), Some("2")] {
            assert!(!parse(v), "{v:?}");
        }
        for v in ["1", " 1 ", "on", "ON", "true", "yes"] {
            assert!(parse(Some(v)), "{v}");
        }
    }

    #[test]
    fn with_the_switches_off_nothing_changes_and_keys_stay() {
        // (nothing in this crate's unit tests turns a switch on, nor sets a variable)
        assert!(!fill_traced() && !history_clamp());
        let p = native(&fill(true, &[WRITE_10, READ_10]), HwStage::Cs);
        let mut c = p.code.clone();
        apply(&p, &mut c);
        assert_eq!(c, p.code);
        let rules = [3u8; 32];
        assert_eq!(keyed(b"not a container", rules), rules);
        assert!(!changes(b"not a container"));
        assert_eq!(found(b"not a container"), (0, false));
    }
}
