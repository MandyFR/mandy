//! `LEONIDA_DEPTH16_STEPS`: whole numbers the title keeps in a 16-bit depth, read back from 24 bits.
//!
//! The title's deferred lighting keeps the number of each pixel's material (0 to 31) in a depth of
//! 16 bits with a stencil: it writes the number times the float nearest 1/65535 (0x37800080), and
//! reads it back as the depth times 65535, truncated to an integer. No PC format has that depth, so
//! 24 bits stand in for it (`leonida-gpu` `resource::pc_format`), and 65535 does not divide 2^24 - 1:
//! the step that holds number `n` is a hair below it, by up to 1/256 once multiplied. On 16 bits
//! all 65,536 numbers come back; on 24 the truncation gives the number before for 5,589 of them,
//! and for every one the title writes but 0.
//!
//! Such a conversion takes the product 1/64 higher ([`MARGIN`]): more than the rounding of the
//! depth, of its reading and of the product together can take away, too little to reach the next
//! number. Only that shape has it ([`Lower::reads_depth_step`]): one component a texel read gives
//! (`image_load`, no filter), times 65535, truncated to an unsigned integer.
// Adapted: see docs/credits.md.

use super::Lower;
use crate::emit::passes::depth16_steps;
use crate::gfx10::{Fields, Operand, Valu};
use crate::ir::{Inst, Reg};

/// The steps of a 16-bit depth, as the title multiplies by them.
const STEPS: f32 = 65535.0;

/// What is added to a number read back, in numbers. Its largest shortfall is 1/256, or 3/256 where
/// the host's depth is a step of 24 bits off as well.
const MARGIN: f32 = 1.0 / 64.0;

/// `inst`'s operands where it reads them as they are: no sign, clamp, scale, part or other lane.
fn plain(inst: &Inst) -> Option<&Valu> {
    let Fields::Valu(v) = &inst.fields else {
        return None;
    };
    let as_is = v.neg | v.abs | v.neg_hi | v.opsel | v.omod == 0
        && !v.clamp
        && v.sdwa.is_none()
        && v.dpp.is_none();
    as_is.then_some(v)
}

impl Lower<'_> {
    /// The instruction that made the vector register `operand` of `reader`.
    fn maker(&self, reader: &Inst, operand: &Operand) -> Option<&Inst> {
        let &Operand::Vector { reg, .. } = operand else {
            return None;
        };
        let value = reader.read(Reg::V(reg))?;
        let &block = self.def_block.get(&value)?;
        self.x.p.blocks[block]
            .insts
            .iter()
            .find(|i| i.writes.iter().any(|w| w.1 == value))
    }

    /// Whether the conversion `inst` truncates a texel's one component times 65535.
    fn reads_depth_step(&self, inst: &Inst) -> bool {
        let by_steps = |inst: &Inst| {
            let product = self.maker(inst, plain(inst)?.src.first()?)?;
            if !matches!(product.name(), "v_mul_f32" | "v_mul_legacy_f32") {
                return None;
            }
            let texel = match plain(product)?.src[..] {
                [Operand::Literal(k), ref x] | [ref x, Operand::Literal(k)]
                    if k == STEPS.to_bits() =>
                {
                    x
                }
                _ => return None,
            };
            self.maker(product, texel)
        };
        inst.name() == "v_cvt_u32_f32"
            && by_steps(inst).is_some_and(|read| {
                matches!(read.name(), "image_load" | "image_load_mip")
                    && matches!(
                        read.fields,
                        Fields::Image {
                            dmask: 1,
                            d16: false,
                            tfe: false,
                            ..
                        }
                    )
            })
    }

    /// What the conversion `inst` adds to its operand, if it reads a number back from a depth.
    pub(super) fn depth_step_margin(&self, inst: &Inst) -> Option<f32> {
        (depth16_steps() && self.reads_depth_step(inst)).then_some(MARGIN)
    }
}

#[cfg(test)]
mod tests {
    use super::super::int_image_load_tests::{image_load_2d, lower_image_load_cs_with, vop1};
    use super::{MARGIN, STEPS};
    use crate::emit::passes::{FastMath, with_depth16_steps, with_fast_math};

    /// The float nearest 1/65535, which the title multiplies a number by to write it.
    const STEP: f32 = f32::from_bits(0x3780_0080);

    /// Number `n` as a depth of `most` steps gives it back, `off` steps from where it was written.
    fn read(n: u32, most: f64, off: f64) -> f32 {
        let held = ((f64::from(n as f32 * STEP) * most).round() + off).clamp(0.0, most);
        (held / most) as f32 * STEPS
    }

    #[test]
    fn every_number_comes_back_from_16_bits_and_from_24_with_the_margin() {
        const BITS_16: f64 = 65535.0;
        const BITS_24: f64 = 16_777_215.0;
        let wrong = |most, margin| {
            (0..=65535)
                .filter(|&n| (read(n, most, 0.0) + margin) as u32 != n)
                .collect::<Vec<_>>()
        };
        // The console's depth: right without the margin, and with it.
        assert_eq!(wrong(BITS_16, 0.0).len() + wrong(BITS_16, MARGIN).len(), 0);
        // The host's: wrong without it, for every material the title numbers but 0.
        let before = wrong(BITS_24, 0.0);
        assert_eq!(before.len(), 5589);
        assert!((1..32).all(|n| before.contains(&n)) && !before.contains(&0));
        assert_eq!(wrong(BITS_24, MARGIN), []);
        // The same where the host rounds the depth to the step beside.
        for off in [-1.0, 1.0] {
            assert!(
                (1..65535).all(|n| (read(n, BITS_24, off) + MARGIN) as u32 == n),
                "{off}"
            );
        }
        // And a depth kept as a 32-bit float (`leonida-gpu` `depth16`).
        assert!((0..=65535).all(|n| ((n as f32 * STEP) * STEPS + MARGIN) as u32 == n));
    }

    // v_mul_legacy_f32 v5, lit, v5
    const TIMES: u32 = 0x0E0A_0AFF;
    // v_cvt_u32_f32 v0, v5
    const TO_U32: u32 = vop1(0x007, 0, 256 + 5);

    /// The DXIL of a program that loads component `dmask` of a texel into v5, runs `body` and
    /// stores v0, with the rule on or off.
    fn dxil(on: bool, dmask: u8, body: &[u32]) -> Vec<u8> {
        with_depth16_steps(on, || {
            lower_image_load_cs_with(image_load_2d(5, 1, 16, dmask), body).dxil
        })
    }

    #[test]
    fn a_number_read_from_a_texel_is_converted_with_the_margin() {
        let number = [TIMES, STEPS.to_bits(), TO_U32];
        assert_ne!(dxil(true, 1, &number), dxil(false, 1, &number));
        // v_mul_f32 v5, v5, lit: the plain product, the factors the other way round.
        let plain = [0xD508_0005, 255 << 9 | (256 + 5), STEPS.to_bits(), TO_U32];
        assert_ne!(dxil(true, 1, &plain), dxil(false, 1, &plain));
        // In the host's own arithmetic too.
        let full = |on| with_fast_math(FastMath::Full, || dxil(on, 1, &number));
        assert_ne!(full(true), full(false));
        if let Ok(mut v) = crate::emit::validator::Validator::load(
            crate::emit::validator::Validator::default_path().as_deref(),
        ) {
            for mut made in [dxil(true, 1, &number), full(true)] {
                v.validate(&mut made).expect("DXIL validation failed");
            }
        }
    }

    #[test]
    fn every_other_conversion_is_left_as_it_is() {
        let shapes: [(&str, u8, &[u32]); 8] = [
            ("a texel of 8 bits", 1, &[TIMES, 255.0f32.to_bits(), TO_U32]),
            ("a texel as it is", 1, &[TO_U32]),
            ("its second component", 2, &[TIMES, STEPS.to_bits(), TO_U32]),
            // v_mov_b32 v5, v1: a constant of the title's in the texel's place
            (
                "not a texel",
                1,
                &[vop1(0x001, 5, 256 + 1), TIMES, STEPS.to_bits(), TO_U32],
            ),
            // v_mul_legacy_f32 v5, lit, v5 clamp
            (
                "a product held to 1",
                1,
                &[0xD507_8005, (256 + 5) << 9 | 255, STEPS.to_bits(), TO_U32],
            ),
            (
                "rounded to nearest",
                1,
                &[TIMES, STEPS.to_bits(), vop1(0x023, 5, 256 + 5), TO_U32],
            ),
            (
                "a signed number",
                1,
                &[TIMES, STEPS.to_bits(), vop1(0x008, 0, 256 + 5)],
            ),
            (
                "no conversion",
                1,
                &[TIMES, STEPS.to_bits(), vop1(0x001, 0, 256 + 5)],
            ),
        ];
        for (what, dmask, body) in shapes {
            assert_eq!(dxil(true, dmask, body), dxil(false, dmask, body), "{what}");
        }
    }
}
