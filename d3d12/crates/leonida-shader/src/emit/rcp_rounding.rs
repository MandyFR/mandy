//! The reciprocals whose last bit can show: a `v_rcp_f32` whose result is rounded to a whole
//! number soon after.
//!
//! `v_rcp_f32` lowers to a host divide `1.0 / a`, which D3D lets the host compute to 2.5 ULP. A
//! reciprocal one ULP off is invisible almost everywhere, but not where a rounding reads it: the
//! title sizes its screen-space reflection bins as `ceil(w * rcp(w / 2))`, and at a 1968-pixel
//! render width an NVIDIA host's `1/984`, one ULP high, gave 3 bins where the console gives 2
//! (reflections resolved in 4 x 4 squares). Rounding every reciprocal correctly costs some fifty
//! integer operations each, so only the reciprocals this finds get it ([`super::lower`]'s
//! `rcp_nearest`): those a rounding (`v_ceil/floor/trunc/rndne/fract_f32`, a float-to-integer
//! convert) reads through copies, selects and joins and at most one float add, multiply or
//! multiply-add.

use std::collections::{HashMap, HashSet};

use crate::ir::{Program, Reg, Value};

/// What reading a value does with it on the way to a rounding.
enum Step {
    /// Rounds it: the reciprocal's last bit can show.
    Rounds,
    /// Passes it on unchanged (a copy, a select, a join).
    Copies,
    /// Passes on one float operation of it.
    Arithmetic,
    /// Anything else: the chain ends.
    Other,
}

fn step(name: &str) -> Step {
    match name {
        "v_ceil_f32" | "v_floor_f32" | "v_trunc_f32" | "v_rndne_f32" | "v_fract_f32" | "v_cvt_i32_f32"
        | "v_cvt_u32_f32" | "v_cvt_flr_i32_f32" | "v_cvt_rpi_i32_f32" => Step::Rounds,
        "v_mov_b32" | "v_cndmask_b32" | "s_mov_b32" | "v_readfirstlane_b32" => Step::Copies,
        "v_mul_f32" | "v_add_f32" | "v_sub_f32" | "v_subrev_f32" | "v_mac_f32" | "v_mad_f32" | "v_fma_f32"
        | "v_fmac_f32" | "v_madak_f32" | "v_madmk_f32" | "v_fmaak_f32" | "v_fmamk_f32" => Step::Arithmetic,
        _ => Step::Other,
    }
}

/// The dword an instruction writes (not SCC or VCC-style masks), if it writes one.
fn result(writes: &[(Reg, Value)]) -> Option<Value> {
    let mut w = writes.iter().filter(|w| w.0 != Reg::Scc);
    match (w.next(), w.next()) {
        (Some(&(_, v)), None) => Some(v),
        _ => None,
    }
}

/// The results of the `v_rcp_f32` of `p` a rounding reads (see the module's text).
pub(super) fn find(p: &Program) -> HashSet<Value> {
    // Who reads each value: instructions (their name and result) and joins (their value).
    let mut readers: HashMap<Value, Vec<(&'static str, Option<Value>)>> = HashMap::new();
    let mut rcps = Vec::new();
    for block in &p.blocks {
        for phi in &block.phis {
            for &a in &phi.args {
                readers.entry(a).or_default().push(("phi", Some(phi.value)));
            }
        }
        for inst in &block.insts {
            let name = inst.name();
            let out = result(&inst.writes);
            for &(_, v) in &inst.reads {
                let list = readers.entry(v).or_default();
                if !list.iter().any(|&(n, o)| n == name && o == out) {
                    list.push((name, out));
                }
            }
            if name == "v_rcp_f32"
                && let Some(v) = out
            {
                rcps.push(v);
            }
        }
    }
    let mut found = HashSet::new();
    for r in rcps {
        // (value, float operations taken so far); a value is looked at once.
        let mut work = vec![(r, 0u8)];
        let mut seen = HashSet::new();
        'search: while let Some((v, ops)) = work.pop() {
            if !seen.insert((v, ops)) || seen.len() > 256 {
                continue;
            }
            for &(name, out) in readers.get(&v).into_iter().flatten() {
                let next = match (name, step(name)) {
                    ("phi", _) | (_, Step::Copies) => ops,
                    (_, Step::Rounds) => {
                        found.insert(r);
                        break 'search;
                    }
                    (_, Step::Arithmetic) if ops == 0 => 1,
                    _ => continue,
                };
                if let Some(o) = out {
                    work.push((o, next));
                }
            }
        }
    }
    found
}

/// What `rcp_nearest` emits, on the bits of `a` and of the host's quotient `q`: the tests hold the
/// lowering's integer steps to it.
#[cfg(test)]
pub(super) fn nearest_bits(a: u32, q: u32) -> u32 {
    let (a_mag, mut q_mag) = (a & 0x7FFF_FFFF, q & 0x7FFF_FFFF);
    let normal = |mag: u32, top: u32| (mag >> 23).wrapping_sub(1) < top;
    if !(normal(a_mag, 252) && normal(q_mag, 254)) {
        return q;
    }
    let m = u64::from(a_mag & 0x007F_FFFF | 0x0080_0000);
    for _ in 0..3 {
        let qq = u64::from(q_mag & 0x007F_FFFF | 0x0080_0000);
        let mq = m * qq;
        let two_t: u64 = if mq >= 3 << 45 { 1 << 48 } else { 1 << 47 };
        let (lo, hi) = (2 * mq - m, 2 * mq + m);
        q_mag = if hi < two_t {
            q_mag + 1
        } else if lo > two_t {
            q_mag - 1
        } else {
            q_mag
        };
    }
    q_mag | q & 0x8000_0000
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reciprocal rounded to the nearest float: a double's quotient is rounded once more, which
    /// is exact for a quotient (53 bits >= 2 x 24 + 2).
    fn exact(a: f32) -> u32 {
        ((1.0f64 / f64::from(a)) as f32).to_bits()
    }

    #[test]
    fn three_ulp_off_either_way_comes_back_to_the_nearest() {
        let mut x = 0x1234_5678u32;
        let mut inputs = vec![984.0f32, 1968.0 / 2.0, 3.0, 0.1, 1.0, 2.0, -7.0, 1.0e-30, 3.0e37, 8.5e37];
        for _ in 0..20_000 {
            // A small xorshift: inputs over every normal exponent below 2^126, both signs.
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let bits = (x & 0x807F_FFFF) | ((1 + (x >> 8) % 252) << 23);
            inputs.push(f32::from_bits(bits));
        }
        for a in inputs {
            let want = exact(a);
            for off in -3i32..=3 {
                let q = want.wrapping_add_signed(off);
                if !(1..=254).contains(&((q & 0x7FFF_FFFF) >> 23)) {
                    continue; // a quotient that is not a normal float is kept as it is
                }
                assert_eq!(nearest_bits(a.to_bits(), q), want, "a {a:e} q {:e}", f32::from_bits(q));
            }
        }
    }

    #[test]
    fn the_reflection_bins_divide_again_as_on_the_console() {
        // ceil(1968 * rcp(1968 / 2)): one ULP high gave 3.
        let w = 1968.0f32;
        let high = exact(w / 2.0) + 1;
        assert_eq!((w * f32::from_bits(high)).ceil(), 3.0);
        let fixed = f32::from_bits(nearest_bits((w / 2.0).to_bits(), high));
        assert_eq!((w * fixed).ceil(), 2.0);
    }

    #[test]
    fn what_has_no_normal_reciprocal_keeps_the_quotient() {
        for a in [0.0f32, -0.0, f32::INFINITY, f32::NAN, f32::from_bits(1), 2.0f32.powi(126), f32::MAX] {
            let q = (1.0 / a).to_bits();
            assert_eq!(nearest_bits(a.to_bits(), q), q, "{a:e}");
        }
    }

    fn program(words: &[u32]) -> Program {
        let code: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        crate::ir::build(&code, false, 8).expect("ir::build")
    }

    const RCP_V1_V0: u32 = 0x7E02_5500; // v_rcp_f32 v1, v0
    const ENDPGM: u32 = 0xBF81_0000; // s_endpgm

    #[test]
    fn a_reciprocal_a_rounding_reads_is_found() {
        // v_ceil_f32 v2, v1
        assert_eq!(find(&program(&[RCP_V1_V0, 0x7E04_4501, ENDPGM])).len(), 1);
        // v_mul_f32 v2, v1, v1; v_ceil_f32 v3, v2: one float operation between.
        assert_eq!(find(&program(&[RCP_V1_V0, 0x1004_0301, 0x7E06_4502, ENDPGM])).len(), 1);
    }

    #[test]
    fn a_reciprocal_nothing_rounds_soon_is_left() {
        // v_sqrt_f32 v2, v1
        assert!(find(&program(&[RCP_V1_V0, 0x7E04_6701, ENDPGM])).is_empty());
        // v_mul_f32 v2, v1, v1; v_mul_f32 v3, v2, v2; v_ceil_f32 v4, v3: two operations between.
        assert!(find(&program(&[RCP_V1_V0, 0x1004_0301, 0x1006_0502, 0x7E08_4503, ENDPGM])).is_empty());
    }
}
