//! `LEONIDA_CLASS_BITS` (off unless `1`, `on`, `true` or `yes`): a float class test against a
//! constant mask (`v_cmp_class_f32 x, mask`) as one test of the float's bits.
//!
//! The generic form works out which of the ten classes the float is in and picks that bit of the
//! mask: some twenty operations, for any mask. Every class test of the title's programs has one of
//! four constant masks (36,934 tests in 7,078 of its 26,084 programs), and each of those four
//! sets of classes is a range of the float's bits without the sign: an `and` and a compare
//! ([`TESTS`]). The answer is the same for every one of the 2^32 floats (`tests`); any other mask
//! keeps the generic form.
//!
//! What calls this file is left out of the key's sources (`option-only`,
//! `super::amd::key_sources`): with the switch off nobody translates anything again, with it on
//! the programs with such a test have a key of their own ([`keyed`]).
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use super::bitcode::{Bin, Module, V, pred};
use crate::gfx10::{self, Fields, Operand};
use crate::native::NativeProgram;

/// The bits of a float but its sign, and those of an infinity.
const MAGNITUDE: u32 = 0x7FFF_FFFF;
const INFINITY: u32 = 0x7F80_0000;

/// The masks the title's programs test, and how the float's bits without the sign compare with an
/// infinity's where one of the mask's classes is met: both infinities; both NaNs; everything
/// finite; the infinities and the NaNs.
const TESTS: [(u32, u8); 4] = [
    (0x204, pred::EQ),
    (0x003, pred::IUGT),
    (0x1F8, pred::IULT),
    (0x207, pred::IUGE),
];

#[cfg(test)]
thread_local! {
    /// For tests on this thread: [`on`] as if the switch said so.
    pub(super) static TEST_ON: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the switch is on.
fn on() -> bool {
    #[cfg(test)]
    if let Some(on) = TEST_ON.get() {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| asked(std::env::var("LEONIDA_CLASS_BITS").ok().as_deref()))
}

fn asked(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| {
        v == "1" || ["on", "true", "yes"].iter().any(|w| v.eq_ignore_ascii_case(w))
    })
}

/// The compare that stands for the instruction `name` with `fields`, where it is a test of
/// [`TESTS`] (the switch aside).
fn compare_of(name: &str, fields: &Fields) -> Option<u8> {
    if !matches!(name, "v_cmp_class_f32" | "v_cmpx_class_f32") {
        return None;
    }
    let Fields::Valu(v) = fields else { return None };
    let mask = match *v.src.get(1)? {
        Operand::Literal(mask) => mask,
        // (the inline constants 0 to 64)
        Operand::Const(code @ 128..=192) => u32::from(code) - 128,
        _ => return None,
    };
    if v.sdwa.is_some() || (v.abs | v.neg) & 2 != 0 {
        return None;
    }
    TESTS.iter().find(|(m, _)| *m == mask).map(|&(_, compare)| compare)
}

/// [`compare_of`] with the switch on.
pub(super) fn compare(name: &str, fields: &Fields) -> Option<u8> {
    on().then(|| compare_of(name, fields)).flatten()
}

/// Whether the float of bits `x` is in one of the classes `compare` stands for, in block `block`.
pub(super) fn test(m: &mut Module, block: usize, x: V, compare: u8) -> V {
    let (magnitude, infinity) = (m.i32(MAGNITUDE), m.i32(INFINITY));
    let bits = m.bin(block, Bin::And, x, magnitude);
    m.cmp(block, compare, bits, infinity)
}

/// `digest` (`super::by_hash::rules_for`) of `program` (none: one that does not decode), made
/// another where the switch is on and the program has such a test: every other key stays as it was.
pub(super) fn keyed(digest: [u8; 32], program: Option<&NativeProgram>) -> [u8; 32] {
    if !on() || !program.is_none_or(changes) {
        return digest;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"LEONIDA_CLASS_BITS=1");
    h.update(include_str!("class_bits.rs").as_bytes());
    h.update(&digest);
    *h.finalize().as_bytes()
}

/// Whether the switch changes `program`: it has a test of [`TESTS`].
fn changes(program: &NativeProgram) -> bool {
    gfx10::decode(&program.patched_code()).map_or(true, |code| {
        code.iter()
            .any(|i| i.name().is_some_and(|name| compare_of(name, &i.fields(program.wave64)).is_some()))
    })
}

#[cfg(test)]
mod tests {
    use super::super::bitcode::{Attr, Host};
    use super::super::shader::Shader;
    use super::*;

    /// The class of the float of bits `x`, as the console numbers them: signalling NaN, quiet
    /// NaN, -inf, -normal, -denormal, -0, +0, +denormal, +normal, +inf.
    fn class(x: u32) -> u32 {
        let (exponent, mantissa, negative) = (x >> 23 & 0xFF, x & 0x7F_FFFF, x >> 31 != 0);
        let positive = match (exponent, mantissa) {
            (0xFF, 0) => 9,
            (0xFF, m) => return u32::from(m & 0x40_0000 != 0),
            (0, 0) => 6,
            (0, _) => 7,
            _ => 8,
        };
        if negative { 11 - positive } else { positive }
    }

    fn holds(compare: u8, x: u32) -> bool {
        let bits = x & MAGNITUDE;
        match compare {
            pred::EQ => bits == INFINITY,
            pred::IUGT => bits > INFINITY,
            pred::IUGE => bits >= INFINITY,
            pred::IULT => bits < INFINITY,
            _ => unreachable!(),
        }
    }

    #[test]
    fn each_test_answers_as_the_classes_do_for_every_float() {
        for (mask, compare) in TESTS {
            assert!((0..=u32::MAX).all(|x| holds(compare, x) == (mask >> class(x) & 1 != 0)), "{mask:#x}");
        }
    }

    /// The operations made, run on the CPU over every exponent and the mantissas at the edges.
    #[test]
    fn the_operations_made_are_those_tests() {
        for (mask, compare) in TESTS {
            let mut s = Shader::new(false);
            let (c, i32t, k0) = (s.entry, s.t.i32, s.m.i32(0));
            let x = s.op(c, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
            let r = test(&mut s.m, c, x, compare);
            let line = s.m.straight_line(x, r);
            let mut slots = Vec::new();
            for high in 0..0x200u32 {
                for mantissa in [0, 1, 0x3F_FFFF, 0x40_0000, 0x40_0001, 0x7F_FFFF] {
                    let x = high << 23 | mantissa;
                    let said = line.run(x, Host::IEEE, &mut slots);
                    assert_eq!(said & 1 != 0, mask >> class(x) & 1 != 0, "{mask:#x} {x:#x}");
                }
            }
        }
    }

    fn valu(mask: Operand) -> gfx10::Valu {
        gfx10::Valu { src: vec![Operand::Vector { reg: 1, dwords: 1 }, mask], ..Default::default() }
    }

    #[test]
    fn only_a_constant_mask_of_the_list_is_taken() {
        let of = |name: &str, mask| compare_of(name, &Fields::Valu(valu(mask)));
        assert_eq!(of("v_cmp_class_f32", Operand::Literal(0x204)), Some(pred::EQ));
        assert_eq!(of("v_cmpx_class_f32", Operand::Const(131)), Some(pred::IUGT));
        assert_eq!(of("v_cmp_class_f32", Operand::Literal(0x200)), None);
        assert_eq!(of("v_cmp_class_f32", Operand::Const(193)), None, "-1");
        assert_eq!(of("v_cmp_class_f32", Operand::Vector { reg: 3, dwords: 1 }), None);
        assert_eq!(of("v_cmp_class_f16", Operand::Literal(0x204)), None);
        assert_eq!(of("v_cmp_eq_f32", Operand::Literal(0x204)), None);
        let selected = gfx10::Valu {
            sdwa: Some(gfx10::Sdwa { dst_sel: 6, dst_unused: 0, src_sel: [6, 4], sext: 0 }),
            ..valu(Operand::Literal(0x204))
        };
        assert_eq!(compare_of("v_cmp_class_f32", &Fields::Valu(selected)), None);
    }

    #[test]
    fn the_switch_is_off_unless_asked_and_keys_only_when_on() {
        for v in [None, Some(""), Some("0"), Some("off"), Some("2")] {
            assert!(!asked(v), "{v:?}");
        }
        for v in ["1", " 1 ", "ON", "true", "yes"] {
            assert!(asked(Some(v)), "{v}");
        }
        let digest = [7; 32];
        TEST_ON.set(Some(false));
        assert_eq!(keyed(digest, None), digest);
        assert_eq!(compare("v_cmp_class_f32", &Fields::Valu(valu(Operand::Literal(0x204)))), None);
        TEST_ON.set(Some(true));
        assert_ne!(keyed(digest, None), digest);
        assert_eq!(compare("v_cmp_class_f32", &Fields::Valu(valu(Operand::Literal(0x204)))), Some(pred::EQ));
        TEST_ON.set(None);
    }
}
