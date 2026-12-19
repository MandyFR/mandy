//! The reflections' upscale (the denoiser's opaque upscale, a compute program of a few
//! builds): two changes for a measure, each behind a switch read at the start, both off by
//! default.
//!
//! `LEONIDA_REFLECT_SKIPPED_TEXELS=1`: the program fills a full-resolution pixel from the
//! half-resolution texels around it. Its bilinear path refuses a texel whose flag word (the
//! image of the descriptor at +0xa0 of the program's table) is -1, has bit 29 set (a texel the
//! ray budget left out) or has a colour of 0. When every weight is 0 it falls back to one texel
//! picked by a hash in a 4×4 window and tests only `flag != -1` before it reads that texel's
//! colour (the descriptor at +0x120): a texel the budget left out, whose flag the budget's fill
//! copied from a neighbour, passes, and its colour was not written this frame. With the switch
//! on, the fallback's test is the bilinear path's too: `v_cmpx_ne_u32 -1, flag` becomes
//! `v_lshlrev_b32 flag, 2, flag` ; `v_cmpx_le_i32 0, flag` (bit 29 moved to the sign; -1 has it
//! set), and the branch over the colour read is one word shorter, the word of an `s_nop` in
//! that stretch: the texel is then left with the colour 0 the program gave it before, as a
//! refused one. The flag's register is written before any read after the fallback (checked).
//!
//! `LEONIDA_REFLECT_UPSCALE_DENOM=1`: the same programs turn the filtered colour back into
//! linear light by dividing by `1 - luma × k` (`v_fma_f32 d, -luma, k, 1.0` ; `v_rcp_f32 _, d`),
//! which reaches 0 or goes below it for a bright texel. With the switch on, `d` is first raised
//! to at least 1e-3 (`v_max_f32 d, 1e-3, d`), in the room of two `s_waitcnt` of that stretch
//! (the translation drops them: `ir::DROPPED`).
//!
//! Both are changes of the program's code before it is translated, of the same length, found
//! by their shape only (no hash): a compute program with the hashed fallback above and a
//! bilinear test of bit 29 of the same image elsewhere; no branch of the program may land
//! inside a changed stretch, and a program with a code rule of its own (`by_hash`, keyed by the
//! code as stored) is left as it is. With both switches off nothing here changes a byte of any
//! translation, and the shader cache's key of every program stays as without this file
//! ([`keyed`]); with one on, only the programs it changes get a key of their own.

use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};

use crate::gfx10::{self, Encoding, Fields, Instruction, Operand};
use crate::native::{HwStage, NativeProgram};

/// The two switches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Switches {
    /// `LEONIDA_REFLECT_SKIPPED_TEXELS`.
    texels: bool,
    /// `LEONIDA_REFLECT_UPSCALE_DENOM`.
    denom: bool,
}

impl Switches {
    fn any(self) -> bool {
        self.texels || self.denom
    }
}

/// A switch's value: on for `1`, `on`, `true`, `yes`; off otherwise and unset.
fn parse(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| {
        v == "1"
            || v.eq_ignore_ascii_case("on")
            || v.eq_ignore_ascii_case("true")
            || v.eq_ignore_ascii_case("yes")
    })
}

/// The switches, read once.
fn switches() -> Switches {
    static SET: OnceLock<Switches> = OnceLock::new();
    *SET.get_or_init(|| Switches {
        texels: parse(
            std::env::var("LEONIDA_REFLECT_SKIPPED_TEXELS")
                .ok()
                .as_deref(),
        ),
        denom: parse(
            std::env::var("LEONIDA_REFLECT_UPSCALE_DENOM")
                .ok()
                .as_deref(),
        ),
    })
}

/// One line for the log at the start, when a switch is on.
pub fn summary() -> Option<String> {
    let s = switches();
    s.any().then(|| {
        format!(
            "reflections' upscale: on (LEONIDA_REFLECT_SKIPPED_TEXELS={}, LEONIDA_REFLECT_UPSCALE_DENOM={}); \
             each program changed is named once as it is looked up (REFLECT-UPSCALE, with the count so far)",
            u8::from(s.texels),
            u8::from(s.denom)
        )
    })
}

/// `v_cmpx_ne_u32_e32 -1, v<flag>`'s source -1.
const MINUS_ONE: u8 = 0xc1;
/// The inline constant 1.0.
const ONE_F: u8 = 0xf2;
/// The hash's multiplier in the fallback's picking of a texel.
const HASH_MUL: u32 = 0x00c0_83c5;
/// Rec. 709's blue weight, the last term of the luma before the division.
const LUMA_B: u32 = 0x3d93_a92a;
/// 1e-3, the least denominator with `LEONIDA_REFLECT_UPSCALE_DENOM`.
const LEAST_DENOM: u32 = 0x3a83_126f;
/// How far before the fallback's test the hash is looked for, in instructions.
const HASH_WITHIN: usize = 48;

/// `v_lshlrev_b32_e32 v<r>, 2, v<r>`.
fn shift_left_2(r: u8) -> u32 {
    (0x1a << 25) | (u32::from(r) << 17) | (u32::from(r) << 9) | 0x82
}

/// `v_cmpx_le_i32_e32 0, v<r>`: lanes whose `v<r>` is at least 0 as a signed number.
fn at_least_zero(r: u8) -> u32 {
    0x7c00_0000 | (0x93 << 17) | (u32::from(r) << 9) | 0x80
}

/// `v_max_f32_e32 v<r>, LEAST_DENOM, v<r>`.
fn raised(r: u8) -> [u32; 2] {
    [
        (0x10 << 25) | (u32::from(r) << 17) | (u32::from(r) << 9) | 0xff,
        LEAST_DENOM,
    ]
}

/// `s_cbranch_execz` with `imm` words.
fn execz(imm: u16) -> u32 {
    0xbf88_0000 | u32::from(imm)
}

fn bytes(i: &Instruction) -> usize {
    i.words.len() * 4
}

pub(super) fn is_branch(i: &Instruction) -> bool {
    i.encoding == Encoding::Sopp
        && i.name()
            .is_some_and(|n| n == "s_branch" || n.starts_with("s_cbranch_"))
}

/// The byte offset a branch goes to.
pub(super) fn target(i: &Instruction) -> Option<usize> {
    let Fields::Sopp { imm } = i.fields(true) else {
        return None;
    };
    let to = i.offset as i64 + 4 + 4 * i64::from(imm as i16);
    usize::try_from(to).ok()
}

/// `v<r>` is in `o`.
pub(super) fn covers(o: &Operand, r: u8) -> bool {
    matches!(*o, Operand::Vector { reg, dwords } if reg <= r && u16::from(r) < u16::from(reg) + u16::from(dwords))
}

fn vector(o: Option<&Operand>) -> Option<(u8, u8)> {
    match o {
        Some(&Operand::Vector { reg, dwords }) => Some((reg, dwords)),
        _ => None,
    }
}

/// How an instruction touches `v<r>`.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Touch {
    None,
    /// A whole write of it with no read of it.
    Written,
    /// A read, a partial write, or anything not proven to be neither.
    Other,
}

pub(super) fn touch(i: &Instruction, wave64: bool, r: u8) -> Touch {
    let name = i.name().unwrap_or("");
    match i.fields(wave64) {
        Fields::Valu(v) => {
            if v.src.iter().any(|o| covers(o, r)) || v.carry.as_ref().is_some_and(|o| covers(o, r))
            {
                return Touch::Other;
            }
            match v.dst {
                Some(d) if covers(&d, r) => {
                    // (an accumulating form reads its destination; a half or SDWA write keeps
                    // part of it)
                    let partial = v.sdwa.is_some()
                        || v.opsel & 8 != 0
                        || name.contains("mac")
                        || name.contains("_dot");
                    if partial || matches!(i.encoding, Encoding::Vop3p) {
                        Touch::Other
                    } else {
                        Touch::Written
                    }
                }
                _ => Touch::None,
            }
        }
        Fields::Sop { .. } | Fields::Sopp { .. } | Fields::Smem { .. } => Touch::None,
        f => {
            let named = match &f {
                Fields::Vintrp { dst, src, .. } => covers(dst, r) || covers(src, r),
                Fields::Ds {
                    dst, addr, data, ..
                } => dst
                    .iter()
                    .chain(addr.iter())
                    .chain(data.iter())
                    .any(|o| covers(o, r)),
                Fields::Buffer { data, addr, .. } => {
                    data.iter().any(|o| covers(o, r)) || covers(addr, r)
                }
                Fields::Image { data, addr, .. } => {
                    covers(data, r) || addr.iter().any(|o| covers(o, r))
                }
                Fields::Flat {
                    dst, addr, data, ..
                } => dst
                    .iter()
                    .chain(addr.iter())
                    .chain(data.iter())
                    .any(|o| covers(o, r)),
                Fields::Exp { src, .. } => src.iter().flatten().any(|o| covers(o, r)),
                _ => true,
            };
            if named { Touch::Other } else { Touch::None }
        }
    }
}

/// An image load's (data, address, dmask).
pub(super) fn image_load(i: &Instruction, wave64: bool) -> Option<(Operand, Vec<Operand>, u8)> {
    if i.encoding != Encoding::Mimg || i.name() != Some("image_load") {
        return None;
    }
    match i.fields(wave64) {
        Fields::Image {
            data,
            addr,
            dmask,
            tfe: false,
            lwe: false,
            d16: false,
            ..
        } => Some((data, addr, dmask)),
        _ => None,
    }
}

/// `v_cmpx_ne_u32_e32 -1, v<r>`: `r`.
fn not_minus_one(i: &Instruction, wave64: bool) -> Option<u8> {
    if i.encoding != Encoding::Vopc || i.name() != Some("v_cmpx_ne_u32") {
        return None;
    }
    let Fields::Valu(v) = i.fields(wave64) else {
        return None;
    };
    match v.src.as_slice() {
        [
            Operand::Const(MINUS_ONE),
            Operand::Vector { reg, dwords: 1 },
        ] => Some(*reg),
        _ => None,
    }
}

/// Whether the program tests bit 29 of a flag after `flag != -1`, as the bilinear path does:
/// `v_cmpx_ne_u32 -1, v<g>` then, within a few instructions, `v_lshrrev_b32 _, 29, v<g>` or
/// `v_bfe_u32 _, v<g>, 29, 1`.
fn tests_bit_29(xs: &[Instruction], wave64: bool) -> bool {
    xs.iter().enumerate().any(|(n, i)| {
        let Some(g) = not_minus_one(i, wave64) else {
            return false;
        };
        xs[n + 1..].iter().take(8).any(|j| {
            let Fields::Valu(v) = j.fields(wave64) else {
                return false;
            };
            let flag = Operand::Vector { reg: g, dwords: 1 };
            match j.name() {
                Some("v_lshrrev_b32") => v.src.as_slice() == [Operand::Const(128 + 29), flag],
                Some("v_bfe_u32") => {
                    v.src.as_slice() == [flag, Operand::Const(128 + 29), Operand::Const(128 + 1)]
                }
                _ => false,
            }
        })
    })
}

/// The fallback's test, by instruction index: the compare, its branch, the `s_nop` given up,
/// the flag's register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fallback {
    test: usize,
    branch: usize,
    nop: usize,
    flag: u8,
}

fn fallback(xs: &[Instruction], wave64: bool) -> Option<Fallback> {
    let found = (2..xs.len().saturating_sub(2)).find_map(|n| {
        let flag = not_minus_one(&xs[n], wave64)?;
        // The flag's load just before, of one channel.
        if xs[n - 1].name() != Some("s_waitcnt") {
            return None;
        }
        let (fdata, faddr, 1) = image_load(&xs[n - 2], wave64)? else { return None };
        if fdata != (Operand::Vector { reg: flag, dwords: 1 }) {
            return None;
        }
        // The hash that picked the texel.
        let hashed = xs[n.saturating_sub(HASH_WITHIN)..n].iter().any(|i| {
            i.name() == Some("v_mad_u32_u24")
                && matches!(i.fields(wave64), Fields::Valu(v) if v.src.contains(&Operand::Literal(HASH_MUL)))
        });
        if !hashed {
            return None;
        }
        // Its branch over the colour read: a few scalar loads, waits and `s_nop`, then the
        // three channels of the same texel, and nothing else.
        let branch = n + 1;
        if xs[branch].name() != Some("s_cbranch_execz") {
            return None;
        }
        let to = target(&xs[branch])?;
        let last = (branch + 1..xs.len()).find(|&k| xs[k].offset + bytes(&xs[k]) >= to)?;
        if xs[last].offset + bytes(&xs[last]) != to {
            return None;
        }
        let (cdata, caddr, 7) = image_load(&xs[last], wave64)? else { return None };
        if caddr != faddr || !matches!(cdata, Operand::Vector { dwords: 3, .. }) {
            return None;
        }
        let between = &xs[branch + 1..last];
        if !between.iter().all(|i| {
            matches!(i.name(), Some("s_nop" | "s_waitcnt")) || (i.encoding == Encoding::Smem && i.name().is_some_and(|m| m.starts_with("s_load_dword")))
        }) {
            return None;
        }
        let nop = branch + 1 + between.iter().position(|i| i.name() == Some("s_nop"))?;
        Some((Fallback { test: n, branch, nop, flag }, last))
    });
    let (f, last) = found?;
    flag_dead_after(xs, wave64, last, f.flag).then_some(f)
}

/// Whether `v<r>` is written before any read once the fallback (ending at `last`) is over: the
/// fallback's exec is restored, the other branch (the bilinear path) skipped to its join, and
/// from the join on, which every lane runs and no branch goes back before, the first
/// instruction that touches `v<r>` writes the whole of it without reading it.
fn flag_dead_after(xs: &[Instruction], wave64: bool, last: usize, r: u8) -> bool {
    // `s_mov_b64 exec, …`, `s_waitcnt`, `s_andn2_b64 exec, …`, `s_cbranch_execz` to the join.
    let Some(els) =
        (last + 1..xs.len().min(last + 6)).find(|&k| xs[k].name() == Some("s_cbranch_execz"))
    else {
        return false;
    };
    if xs[last + 1..els].iter().any(|i| {
        i.encoding != Encoding::Sop1
            && i.encoding != Encoding::Sop2
            && i.name() != Some("s_waitcnt")
    }) {
        return false;
    }
    let Some(join) = target(&xs[els]) else {
        return false;
    };
    let Some(first) = xs.iter().position(|i| i.offset == join) else {
        return false;
    };
    if xs[first..]
        .iter()
        .any(|i| is_branch(i) && target(i).is_none_or(|t| t < join))
    {
        return false;
    }
    for i in &xs[first..] {
        match touch(i, wave64, r) {
            Touch::None => {}
            Touch::Written => return true,
            Touch::Other => return false,
        }
    }
    true
}

/// The division's stretch, by instruction index: the `s_waitcnt` before, the `v_fma_f32` of the
/// denominator, the `s_waitcnt` after, the denominator's register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Denom {
    first_wait: usize,
    fma: usize,
    second_wait: usize,
    d: u8,
}

fn denominator(xs: &[Instruction], wave64: bool) -> Option<Denom> {
    (1..xs.len().saturating_sub(1)).find_map(|n| {
        if xs[n].name() != Some("v_fma_f32") || xs[n].encoding != Encoding::Vop3 {
            return None;
        }
        let Fields::Valu(v) = xs[n].fields(wave64) else {
            return None;
        };
        let (d, 1) = vector(v.dst.as_ref())? else {
            return None;
        };
        let [
            Operand::Vector {
                reg: luma,
                dwords: 1,
            },
            Operand::Vector { dwords: 1, .. },
            Operand::Const(ONE_F),
        ] = v.src.as_slice()
        else {
            return None;
        };
        if v.neg != 1 || v.abs != 0 || v.clamp || v.omod != 0 || v.opsel != 0 {
            return None;
        }
        // The luma's last term just before, and the reciprocal of `d` just after.
        let Fields::Valu(l) = xs[n - 1].fields(wave64) else {
            return None;
        };
        if xs[n - 1].name() != Some("v_fmac_f32")
            || vector(l.dst.as_ref()) != Some((*luma, 1))
            || !l.src.contains(&Operand::Literal(LUMA_B))
        {
            return None;
        }
        let Fields::Valu(r) = xs[n + 1].fields(wave64) else {
            return None;
        };
        if xs[n + 1].name() != Some("v_rcp_f32")
            || r.src.as_slice() != [Operand::Vector { reg: d, dwords: 1 }]
        {
            return None;
        }
        // An `s_waitcnt` on each side, near, with nothing between that branches.
        let first_wait = (n.saturating_sub(4)..n)
            .rev()
            .find(|&k| xs[k].name() == Some("s_waitcnt"))?;
        let second_wait =
            (n + 2..xs.len().min(n + 8)).find(|&k| xs[k].name() == Some("s_waitcnt"))?;
        if xs[first_wait..=second_wait].iter().any(is_branch) {
            return None;
        }
        Some(Denom {
            first_wait,
            fma: n,
            second_wait,
            d,
        })
    })
}

/// The changes the switches ask for in `native`: (byte offset, the words for the same number of
/// bytes). None for a program of another shape or stage, or one with a code rule of its own.
fn edits(native: &NativeProgram, s: Switches) -> Vec<(usize, Vec<u32>)> {
    if !s.any() || native.stage != HwStage::Cs || native.code.len() % 4 != 0 {
        return Vec::new();
    }
    if super::by_hash::code_rules(&native.code).next().is_some() {
        return Vec::new();
    }
    let Ok(xs) = gfx10::decode(&native.code) else {
        return Vec::new();
    };
    let w = native.wave64;
    if xs
        .iter()
        .any(|i| matches!(i.name(), Some("s_setpc_b64" | "s_swappc_b64")))
        || !tests_bit_29(&xs, w)
    {
        return Vec::new();
    }
    let Some(f) = fallback(&xs, w) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // Every branch target of the program: none may land inside a changed stretch.
    let targets: BTreeSet<usize> = xs
        .iter()
        .filter(|i| is_branch(i))
        .filter_map(target)
        .collect();
    let free = |from: usize, to: usize| targets.range(from + 1..to).next().is_none();

    if s.texels {
        let (start, end) = (xs[f.test].offset, xs[f.nop].offset + 4);
        let Fields::Sopp { imm } = xs[f.branch].fields(w) else {
            return Vec::new();
        };
        if free(start, end) && imm > 1 {
            let mut words = vec![shift_left_2(f.flag), at_least_zero(f.flag), execz(imm - 1)];
            for i in &xs[f.branch + 1..f.nop] {
                words.extend_from_slice(&i.words);
            }
            debug_assert_eq!(words.len() * 4, end - start);
            out.push((start, words));
        }
    }
    if s.denom
        && let Some(d) = denominator(&xs, w)
    {
        let (start, end) = (xs[d.first_wait].offset, xs[d.second_wait].offset + 4);
        if free(start, end) {
            let mut words = Vec::new();
            for (k, i) in xs
                .iter()
                .enumerate()
                .take(d.second_wait)
                .skip(d.first_wait + 1)
            {
                words.extend_from_slice(&i.words);
                if k == d.fma {
                    words.extend_from_slice(&raised(d.d));
                }
            }
            debug_assert_eq!(words.len() * 4, end - start);
            out.push((start, words));
        }
    }
    out
}

/// `native` with the changes [`switches`] ask for; as it is otherwise.
pub(crate) fn apply(native: &mut NativeProgram) {
    let s = switches();
    if s.any() {
        apply_with(native, s);
    }
}

/// The changes of `s`, whatever the switches say: how many stretches were changed.
fn apply_with(native: &mut NativeProgram, s: Switches) -> usize {
    let edits = edits(native, s);
    for (at, words) in &edits {
        for (k, word) in words.iter().enumerate() {
            native.code[at + 4 * k..at + 4 * k + 4].copy_from_slice(&word.to_le_bytes());
        }
    }
    edits.len()
}

/// What the switches change in the program of `container`: (fallback, denominator).
fn changed(container: &[u8], s: Switches) -> (bool, bool) {
    if !s.any() {
        return (false, false);
    }
    let Some(p) = crate::dxbc::Container::parse(container)
        .ok()
        .and_then(|c| super::translated_program(&c).ok())
    else {
        return (false, false);
    };
    let texels = s.texels
        && !edits(
            &p,
            Switches {
                texels: true,
                denom: false,
            },
        )
        .is_empty();
    let denom = s.denom
        && !edits(
            &p,
            Switches {
                texels: false,
                denom: true,
            },
        )
        .is_empty();
    (texels, denom)
}

/// What the two switches would change in the program of `container`, whatever they say:
/// (fallback's test, denominator). For a count over a corpus.
pub fn found(container: &[u8]) -> (bool, bool) {
    changed(
        container,
        Switches {
            texels: true,
            denom: true,
        },
    )
}

/// Whether the translation of `container` differs from the one with both switches off.
pub fn changes(container: &[u8]) -> bool {
    let (t, d) = changed(container, switches());
    t || d
}

/// The shader cache's rules digest of `container` (`rules`, `by_hash::rules_for`), made another
/// only for a program the switches change (and another for each of the changes): every other
/// key stays as it was. The first time a program is changed, one line names it.
pub fn keyed(container: &[u8], rules: [u8; 32]) -> [u8; 32] {
    let (t, d) = changed(container, switches());
    if !t && !d {
        return rules;
    }
    note(container, t, d);
    let mut h = blake3::Hasher::new();
    h.update(b"leonida reflections' upscale");
    h.update(&[u8::from(t), u8::from(d)]);
    h.update(&rules);
    *h.finalize().as_bytes()
}

/// One line for each program changed, the first time it is looked up, with the count so far.
fn note(container: &[u8], texels: bool, denom: bool) {
    static SEEN: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());
    let Ok(c) = crate::dxbc::Container::parse(container) else {
        return;
    };
    let hash = super::by_hash::hash(&c);
    let Ok(mut seen) = SEEN.lock() else { return };
    if seen.insert(hash) {
        eprintln!(
            "REFLECT-UPSCALE {hash:016x}: changed (skipped texels {}, bounded denominator {}); {} program(s) so far",
            if texels { "tested" } else { "-" },
            if denom { "on" } else { "-" },
            seen.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT_VM: u32 = 0xbf8c_3f70;
    const WAIT_LGKM: u32 = 0xbf8c_c07f;
    const NOP: u32 = 0xbf80_0000;
    const END: u32 = 0xbf81_0000;
    /// `v_mad_u32_u24 v3, HASH_MUL, v0, s0`.
    const HASH: [u32; 3] = [0xd543_0003, 0x0002_00ff, HASH_MUL];
    /// `image_load v9, v[10:11], s[24:31] dmask:0x1 dim:2D unorm`.
    const LOAD_FLAG: [u32; 2] = [0xf000_1108, 0x0006_090a];
    /// `image_load v[3:5], v[10:11], s[16:23] dmask:0x7 dim:2D unorm`.
    const LOAD_COLOUR: [u32; 2] = [0xf000_1708, 0x0004_030a];
    /// `v_cmpx_ne_u32_e32 -1, v<r>`.
    fn ne_minus_one(r: u8) -> u32 {
        0x7c00_0000 | (0xd5 << 17) | (u32::from(r) << 9) | u32::from(MINUS_ONE)
    }
    /// `v_lshrrev_b32_e32 v20, 29, v<r>`.
    fn shift_29(r: u8) -> u32 {
        (0x16 << 25) | (20 << 17) | (u32::from(r) << 9) | (128 + 29)
    }
    /// `v_mov_b32_e32 v<r>, 0`.
    fn zero(r: u8) -> u32 {
        0x7e00_0000 | (u32::from(r) << 17) | (0x01 << 9) | 0x80
    }
    /// `v_mov_b32_e32 v20, v<r>`: a read of `v<r>`.
    fn read(r: u8) -> u32 {
        0x7e00_0000 | (20 << 17) | (0x01 << 9) | (256 + u32::from(r))
    }
    const S_MOV_EXEC: u32 = 0xbefe_0400; // s_mov_b64 exec, s[0:1]
    const ANDN2_EXEC: u32 = 0x8afe_7e06; // s_andn2_b64 exec, s[6:7], exec

    /// The shape, written by hand: (a bilinear test of bit 29: `v_cmpx_ne_u32 -1, v17` ;
    /// `v_lshrrev_b32 v20, 29, v17`), the hash, the flag's load, `s_waitcnt`, the test, a branch
    /// over `nops` `s_nop` and the colour's load, the exec restored, the other branch over two
    /// words to the join, then `after` and `s_endpgm`. The flag is v9.
    fn program_with(nops: usize, bit29: bool, after: &[u32]) -> Vec<u32> {
        let mut w = Vec::new();
        if bit29 {
            w.extend([ne_minus_one(17), shift_29(17)]);
        }
        w.extend(HASH);
        w.extend(LOAD_FLAG);
        w.extend([WAIT_VM, ne_minus_one(9), execz(nops as u16 + 2)]);
        w.extend(std::iter::repeat_n(NOP, nops));
        w.extend(LOAD_COLOUR);
        w.extend([S_MOV_EXEC, WAIT_VM, ANDN2_EXEC, execz(2), zero(9), NOP]);
        w.extend(after);
        w.push(END);
        w
    }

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

    fn upscale() -> NativeProgram {
        native(&program_with(3, true, &[zero(9), read(9)]), HwStage::Cs)
    }

    const TEXELS: Switches = Switches {
        texels: true,
        denom: false,
    };
    const DENOM: Switches = Switches {
        texels: false,
        denom: true,
    };

    #[test]
    fn the_hand_written_words_decode_as_their_comments_say() {
        let p = upscale();
        let xs = gfx10::decode(&p.code).unwrap();
        let names: Vec<_> = xs.iter().map(|i| i.name().unwrap()).collect();
        assert_eq!(
            names[..8],
            [
                "v_cmpx_ne_u32",
                "v_lshrrev_b32",
                "v_mad_u32_u24",
                "image_load",
                "s_waitcnt",
                "v_cmpx_ne_u32",
                "s_cbranch_execz",
                "s_nop"
            ]
        );
        assert_eq!(names[10], "image_load");
        assert_eq!(not_minus_one(&xs[5], true), Some(9));
        assert!(tests_bit_29(&xs, true));
        // And the words the rule writes.
        let new = [
            shift_left_2(9),
            at_least_zero(9),
            raised(6)[0],
            raised(6)[1],
            execz(0),
            END,
        ];
        let ys =
            gfx10::decode(&new.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        let names: Vec<_> = ys.iter().map(|i| i.name().unwrap()).collect();
        assert_eq!(
            names,
            [
                "v_lshlrev_b32",
                "v_cmpx_le_i32",
                "v_max_f32",
                "s_cbranch_execz",
                "s_endpgm"
            ]
        );
        let Fields::Valu(v) = ys[0].fields(true) else {
            panic!()
        };
        assert_eq!(
            (v.dst, v.src.as_slice()),
            (
                Some(Operand::Vector { reg: 9, dwords: 1 }),
                &[Operand::Const(130), Operand::Vector { reg: 9, dwords: 1 }][..]
            )
        );
        let Fields::Valu(v) = ys[1].fields(true) else {
            panic!()
        };
        assert_eq!(
            v.src.as_slice(),
            [Operand::Const(128), Operand::Vector { reg: 9, dwords: 1 }]
        );
        let Fields::Valu(v) = ys[2].fields(true) else {
            panic!()
        };
        assert_eq!(
            v.src.as_slice(),
            [
                Operand::Literal(LEAST_DENOM),
                Operand::Vector { reg: 6, dwords: 1 }
            ]
        );
    }

    #[test]
    fn the_new_test_is_the_old_one_and_bit_29_clear() {
        // `flag << 2 >= 0` (signed) is bit 29 clear; -1 has it set.
        for flag in [
            0u32,
            1,
            0x00ff_ffff,
            0x0300_0000,
            0x1fff_ffff,
            0x2000_0000,
            0x2000_0001,
            0x4000_0000,
            0x8000_0000,
            0xdfff_ffff,
            u32::MAX,
        ] {
            let old = flag != u32::MAX;
            let bilinear = old && flag >> 29 & 1 == 0;
            assert_eq!(((flag << 2) as i32) >= 0, bilinear, "{flag:#x}");
        }
    }

    #[test]
    fn the_fallback_test_gains_bit_29_in_the_room_of_one_nop() {
        for nops in [1, 3] {
            let mut p = native(&program_with(nops, true, &[zero(9), read(9)]), HwStage::Cs);
            let before = gfx10::decode(&p.code).unwrap();
            let len = p.code.len();
            assert_eq!(apply_with(&mut p, TEXELS), 1, "{nops}");
            assert_eq!(p.code.len(), len);
            let after = gfx10::decode(&p.code).unwrap();
            let names: Vec<_> = after.iter().map(|i| i.name().unwrap()).collect();
            assert_eq!(
                names[5..9],
                [
                    "v_lshlrev_b32",
                    "v_cmpx_le_i32",
                    "s_cbranch_execz",
                    if nops == 1 { "image_load" } else { "s_nop" }
                ]
            );
            // The branch still lands just after the colour's load.
            let load = after
                .iter()
                .position(|i| i.offset > after[7].offset && i.name() == Some("image_load"))
                .unwrap();
            assert_eq!(target(&after[7]), Some(after[load].offset + 8));
            assert_eq!(target(&before[6]), target(&after[7]));
            // Everything from the colour's load on is where it was, word for word.
            let at = after[load].offset;
            assert_eq!(
                p.code[at..],
                native(&program_with(nops, true, &[zero(9), read(9)]), HwStage::Cs).code[at..]
            );
            // Once made, it is no longer of the shape.
            assert_eq!(apply_with(&mut p, TEXELS), 0);
        }
    }

    #[test]
    fn other_shapes_are_left_alone() {
        let cases = [
            (
                "no bilinear bit-29 test",
                program_with(3, false, &[zero(9), read(9)]),
                HwStage::Cs,
            ),
            (
                "no nop to take",
                program_with(0, true, &[zero(9), read(9)]),
                HwStage::Cs,
            ),
            (
                "the flag read after the join",
                program_with(3, true, &[read(9)]),
                HwStage::Cs,
            ),
            (
                "a pixel program",
                program_with(3, true, &[zero(9), read(9)]),
                HwStage::Ps,
            ),
            (
                "no hash",
                {
                    let mut w = program_with(3, true, &[zero(9), read(9)]);
                    w[4] = 0x0000_0001;
                    w
                },
                HwStage::Cs,
            ),
            (
                "a branch into the stretch",
                {
                    // (`s_cbranch_scc1` at the start to the test's branch)
                    let mut w = vec![0xbf85_0000 | 9];
                    w.extend(program_with(3, true, &[zero(9), read(9)]));
                    w
                },
                HwStage::Cs,
            ),
            (
                "the branch skips more than the colour",
                {
                    let mut w = program_with(3, true, &[zero(9), read(9)]);
                    let at = w.iter().position(|&x| x == execz(5)).unwrap();
                    w[at] = execz(6);
                    w
                },
                HwStage::Cs,
            ),
        ];
        for (what, words, stage) in cases {
            let mut p = native(&words, stage);
            let before = p.code.clone();
            assert!(gfx10::decode(&p.code).is_ok(), "{what}");
            assert_eq!(
                apply_with(
                    &mut p,
                    Switches {
                        texels: true,
                        denom: true
                    }
                ),
                0,
                "{what}"
            );
            assert_eq!(p.code, before, "{what}");
        }
    }

    /// `s_waitcnt` ; `v_fmac_f32 v11, LUMA_B, v2` ; `v_fma_f32 v6, -v11, v60, 1.0` ;
    /// `v_rcp_f32 v11, v6` ; `v_mul_legacy_f32 v5, v11, v5` ; `s_waitcnt`.
    fn division() -> Vec<u32> {
        vec![
            WAIT_LGKM,
            0x5616_04ff,
            LUMA_B,
            0xd54b_0006,
            0x23ca_790b,
            0x7e16_5506,
            0x0e0a_0b0b,
            WAIT_LGKM,
        ]
    }

    #[test]
    fn the_denominator_is_raised_in_the_room_of_the_two_waits() {
        let mut words = division();
        words.extend(program_with(3, true, &[zero(9), read(9)]));
        let mut p = native(&words, HwStage::Cs);
        let xs = gfx10::decode(&p.code).unwrap();
        let names: Vec<_> = xs.iter().take(6).map(|i| i.name().unwrap()).collect();
        assert_eq!(
            names,
            [
                "s_waitcnt",
                "v_fmac_f32",
                "v_fma_f32",
                "v_rcp_f32",
                "v_mul_legacy_f32",
                "s_waitcnt"
            ]
        );
        assert_eq!(
            denominator(&xs, true),
            Some(Denom {
                first_wait: 0,
                fma: 2,
                second_wait: 5,
                d: 6
            })
        );
        let tail = p.code[32..].to_vec();
        assert_eq!(apply_with(&mut p, DENOM), 1);
        let ys = gfx10::decode(&p.code).unwrap();
        let names: Vec<_> = ys.iter().take(5).map(|i| i.name().unwrap()).collect();
        assert_eq!(
            names,
            [
                "v_fmac_f32",
                "v_fma_f32",
                "v_max_f32",
                "v_rcp_f32",
                "v_mul_legacy_f32"
            ]
        );
        assert_eq!(ys[5].offset, 32);
        assert_eq!(p.code[32..], tail[..]);
        // Without the fallback's shape in the same program, nothing.
        let mut q = native(&[division(), vec![END]].concat(), HwStage::Cs);
        assert_eq!(apply_with(&mut q, DENOM), 0);
        // Both at once: two stretches.
        let mut r = native(&words, HwStage::Cs);
        assert_eq!(
            apply_with(
                &mut r,
                Switches {
                    texels: true,
                    denom: true
                }
            ),
            2
        );
    }

    #[test]
    fn a_forward_tone_map_is_not_the_division() {
        // `v_fma_f32 v6, v11, v60, 1.0` (no negation): the bilinear path's tone map.
        let mut words = division();
        words[3] = 0xd54b_0006;
        words[4] = 0x03ca_790b;
        words.extend(program_with(3, true, &[zero(9), read(9)]));
        let xs = gfx10::decode(
            &words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(xs[2].name(), Some("v_fma_f32"));
        assert_eq!(denominator(&xs, true), None);
    }

    #[test]
    fn with_the_switches_off_nothing_changes_and_keys_stay() {
        assert_eq!(switches(), Switches::default(), "no test turns a switch on");
        let mut p = upscale();
        let before = p.code.clone();
        apply(&mut p);
        assert_eq!(p.code, before);
        assert_eq!(apply_with(&mut p, Switches::default()), 0);
        let rules = [7u8; 32];
        assert_eq!(keyed(b"not a container", rules), rules);
        assert!(!changes(b"not a container"));
        assert!(summary().is_none());
    }

    #[test]
    fn values_read_as_documented() {
        assert!(!parse(None));
        assert!(!parse(Some("0")));
        assert!(!parse(Some("")));
        assert!(!parse(Some("off")));
        assert!(parse(Some("1")));
        assert!(parse(Some(" on ")));
        assert!(parse(Some("TRUE")));
    }
}
