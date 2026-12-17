//! Emitted straight-line arithmetic run on the CPU, input by input, for tests: a module's
//! instructions back from one value to one input ([`Module::straight_line`]) as a program
//! over 32-bit words ([`Line`]), run as a host of a given kind would run it ([`Host`]).
//!
//! Only tests compile this file, so editing it changes no kept translation's key.

use std::collections::HashMap;

use super::{Bin, Cast, Const, Module, Op, TypeDef, V, pred};

impl Module {
    /// The instructions `out` is computed from, back to `input`, as a program over 32-bit
    /// words ([`Line`]), for tests that run emitted arithmetic on the CPU input by input.
    /// Only straight-line arithmetic is taken: binary operations, casts, compares, selects
    /// and `dx.op.unary` / `dx.op.binary` calls; anything else panics.
    pub(crate) fn straight_line(&self, input: V, out: V) -> Line {
        let mut steps = Vec::new();
        let mut done = HashMap::new();
        let out = self.line_arg(input, out, &mut steps, &mut done);
        Line { steps, out }
    }

    fn line_arg(&self, input: V, v: V, steps: &mut Vec<Step>, done: &mut HashMap<u32, Arg>) -> Arg {
        if v == input {
            return Arg::Input;
        }
        // The words of a narrower integer would not wrap at its width: only i1 and i32 run.
        if let TypeDef::Int(bits) = self.types[self.type_of(v).0 as usize]
            && bits != 1
            && bits != 32
        {
            panic!("an i{bits} value: only i1 and i32 are modelled");
        }
        let i = match v {
            V::Const(c) => {
                return Arg::Const(match &self.consts[c as usize].1 {
                    // (an i1 `true` is -1: a select tests bit 0)
                    &Const::Int(x) => x as u32,
                    &Const::Float(bits) => bits,
                    Const::Half(_) => panic!("a 16-bit operand"),
                    Const::Undef => 0,
                    Const::Aggregate(_) => panic!("an aggregate operand"),
                });
            }
            V::Inst(i) => i,
            other => panic!("{other:?} as an operand"),
        };
        if let Some(&a) = done.get(&i) {
            return a;
        }
        let float = |v: V| matches!(self.types[self.type_of(v).0 as usize], TypeDef::Float);
        let width = |v: V| match self.types[self.type_of(v).0 as usize] {
            TypeDef::Int(bits) => bits,
            _ => 32,
        };
        let step = match self.insts[i as usize].op.clone() {
            Op::Bin(op, a, b, _) => {
                let (fa, a, b) = (float(a), self.line_arg(input, a, steps, done), self.line_arg(input, b, steps, done));
                if fa { Step::Float(op, a, b) } else { Step::Int(op, a, b) }
            }
            Op::Cast(op, a) => {
                let from = if float(a) { 0 } else { width(a) };
                Step::Cast(op, from, self.line_arg(input, a, steps, done))
            }
            Op::Cmp(p, a, b) => Step::Cmp(p, self.line_arg(input, a, steps, done), self.line_arg(input, b, steps, done)),
            Op::Select(c, t, f) => Step::Select(
                self.line_arg(input, c, steps, done),
                self.line_arg(input, t, steps, done),
                self.line_arg(input, f, steps, done),
            ),
            Op::Call(f, args) => {
                let name = self.funcs[f as usize].name.as_str();
                let opcode = self.int_value(args[0]).expect("a dx.op opcode") as u32;
                if name.starts_with("dx.op.binary.") {
                    Step::Binary(opcode, self.line_arg(input, args[1], steps, done), self.line_arg(input, args[2], steps, done))
                } else if name.starts_with("dx.op.unary.") {
                    Step::Unary(opcode, self.line_arg(input, args[1], steps, done))
                } else {
                    panic!("a call of {name}")
                }
            }
            op => panic!("{op:?} in straight-line arithmetic"),
        };
        steps.push(step);
        let a = Arg::Slot(steps.len() - 1);
        done.insert(i, a);
        a
    }
}

/// An operand of a [`Line`] step: the input, a constant's bits, or an earlier step's result.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Arg {
    Input,
    Const(u32),
    Slot(usize),
}

/// One instruction of a [`Line`].
#[derive(Debug, Clone, Copy)]
pub(crate) enum Step {
    Int(Bin, Arg, Arg),
    Float(Bin, Arg, Arg),
    /// The operand's width in bits, 0 for an `f32`.
    Cast(Cast, u32, Arg),
    Cmp(u8, Arg, Arg),
    Select(Arg, Arg, Arg),
    /// `dx.op.binary` and `dx.op.unary`, by opcode.
    Binary(u32, Arg, Arg),
    Unary(u32, Arg),
}

/// How a host's f32 add, subtract and multiply round an inexact result: to nearest with
/// ties to even (what D3D11.3 3.1.3.1 asks: IEEE-754's rule, "within 0.5 ULP"), to nearest
/// with ties away from zero (also within 0.5 ULP), or toward zero (what a Vulkan host may do:
/// without a rounding-mode declaration the SPIR-V environment leaves the mode to the driver).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Round {
    Even,
    TiesAway,
    TowardZero,
}

/// The host a [`Line`] runs as: how its f32 arithmetic rounds ([`Round`]), whether it
/// flushes f32 denormal operands and results to zeros of their sign (DXIL's default denormal
/// mode, `any`, allows either, for operands and results apart), and what its FMax and FMin give
/// for a NaN operand ([`MinMaxNan`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Host {
    pub round: Round,
    pub flush_operands: bool,
    pub flush_results: bool,
    pub min_max_nan: MinMaxNan,
}

/// What a host's FMax and FMin give where an operand is a NaN: the other operand (D3D's rule),
/// the NaN, or +0. Vulkan's `FMax`/`FMin` (GLSL.std.450) leave it undefined, and a translation
/// of DXIL to SPIR-V may take those: the last two stand for what such a host may give.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MinMaxNan {
    Other,
    Nan,
    Zero,
}

impl Host {
    /// IEEE-754: ties to even, denormals kept.
    pub const IEEE: Host = Host {
        round: Round::Even,
        flush_operands: false,
        flush_results: false,
        min_max_nan: MinMaxNan::Other,
    };
    /// Ties to even, every f32 denormal flushed.
    pub const FLUSHING: Host = Host {
        round: Round::Even,
        flush_operands: true,
        flush_results: true,
        min_max_nan: MinMaxNan::Other,
    };

    /// `r`, the f32 nearest (ties to even) to the exact result `r + err`, as this host rounds
    /// that result (`err` exact, at most half a unit of `r` in its last place).
    fn rounded(self, r: f32, err: f64) -> f32 {
        if err == 0.0 || !r.is_finite() || self.round == Round::Even {
            return r;
        }
        if r == 0.0 {
            // below the least denormal: zero either way
            return r;
        }
        // `r`'s neighbour on the side of the exact result
        let outward = (err > 0.0) == (r > 0.0);
        let other = f32::from_bits(if outward { r.to_bits() + 1 } else { r.to_bits() - 1 });
        match self.round {
            Round::TowardZero if !outward => other,
            Round::TiesAway if outward && 2.0 * err.abs() == (f64::from(other) - f64::from(r)).abs() => other,
            _ => r,
        }
    }
}

/// Emitted straight-line arithmetic as a CPU program over 32-bit words
/// ([`Module::straight_line`]): every value is its bits, an `i1` is 0 or 1.
pub(crate) struct Line {
    pub steps: Vec<Step>,
    pub out: Arg,
}

impl Line {
    /// The instructions of the program, bitcasts included.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// How many of them are bitcasts (no work on a GPU, whose registers have no type).
    pub fn bitcasts(&self) -> usize {
        self.steps.iter().filter(|s| matches!(s, Step::Cast(Cast::Bitcast, ..))).count()
    }

    /// How many of them do float arithmetic: an add, subtract or multiply of floats, or a
    /// `dx.op.unary` (a rounding of a float to an integral one and the like).
    pub fn floats(&self) -> usize {
        self.steps.iter().filter(|s| matches!(s, Step::Float(..) | Step::Unary(..))).count()
    }

    /// The word the program gives for input `x` on `host`. Float add, subtract and multiply
    /// round as the host does ([`Round`]); everything else is exact or rounds to nearest even.
    /// A flushing host reads denormal operands, and gives denormal results, as zeros of their
    /// sign. Shift amounts are taken modulo 32 as GPUs do (LLVM leaves amounts from 32 on
    /// undefined) and a float converted to an integer it does not fit saturates (NaN: 0), as
    /// D3D's `ftou` and `ftoi` do. `slots` is scratch space.
    pub fn run(&self, x: u32, host: Host, slots: &mut Vec<u32>) -> u32 {
        fn arg(x: u32, slots: &[u32], a: Arg) -> u32 {
            match a {
                Arg::Input => x,
                Arg::Const(c) => c,
                Arg::Slot(i) => slots[i],
            }
        }
        let flushed = |flush: bool, bits: u32| if flush && bits & 0x7F80_0000 == 0 { bits & 0x8000_0000 } else { bits };
        let operand = |bits: u32| f32::from_bits(flushed(host.flush_operands, bits));
        let result = |r: f32| flushed(host.flush_results, r.to_bits());
        slots.clear();
        for step in &self.steps {
            let v = match *step {
                Step::Int(op, a, b) => {
                    let (a, b) = (arg(x, slots, a), arg(x, slots, b));
                    match op {
                        Bin::Add => a.wrapping_add(b),
                        Bin::Sub => a.wrapping_sub(b),
                        Bin::Mul => a.wrapping_mul(b),
                        Bin::UDiv => a.checked_div(b).unwrap_or(u32::MAX),
                        Bin::SDiv => (a as i32).checked_div(b as i32).unwrap_or(-1) as u32,
                        Bin::URem => a.checked_rem(b).unwrap_or(a),
                        Bin::Shl => a.wrapping_shl(b),
                        Bin::LShr => a.wrapping_shr(b),
                        Bin::AShr => (a as i32).wrapping_shr(b) as u32,
                        Bin::And => a & b,
                        Bin::Or => a | b,
                        Bin::Xor => a ^ b,
                    }
                }
                Step::Float(op, a, b) => {
                    let (a, b) = (operand(arg(x, slots, a)), operand(arg(x, slots, b)));
                    // the result to nearest even and its error, both exact: an f32 product
                    // is exact in f64; a sum's error is Knuth's two-sum
                    let (r, err) = match op {
                        Bin::Add | Bin::Sub => {
                            let b = if op == Bin::Sub { -b } else { b };
                            let r = a + b;
                            let bb = r - a;
                            (r, f64::from((a - (r - bb)) + (b - bb)))
                        }
                        Bin::Mul => {
                            let exact = f64::from(a) * f64::from(b);
                            let r = a * b;
                            (r, exact - f64::from(r))
                        }
                        op => panic!("float {op:?}"),
                    };
                    result(host.rounded(r, err))
                }
                Step::Cast(op, from, a) => {
                    let a = arg(x, slots, a);
                    match op {
                        Cast::Bitcast => a,
                        // (to an i1, the one integer narrower than an i32 taken)
                        Cast::Trunc => a & 1,
                        Cast::ZExt if from < 32 => a & ((1 << from) - 1),
                        Cast::ZExt => a,
                        Cast::SExt if from < 32 => (((a << (32 - from)) as i32) >> (32 - from)) as u32,
                        Cast::SExt => a,
                        Cast::FpToUi => operand(a) as u32,
                        Cast::FpToSi => operand(a) as i32 as u32,
                        Cast::UiToFp => result(a as f32),
                        Cast::SiToFp => result(a as i32 as f32),
                        Cast::FpTrunc | Cast::FpExt => panic!("a 16-bit conversion"),
                    }
                }
                Step::Cmp(p, a, b) => {
                    let (a, b) = (arg(x, slots, a), arg(x, slots, b));
                    let (fa, fb) = (operand(a), operand(b));
                    let unordered = fa.is_nan() || fb.is_nan();
                    u32::from(match p {
                        pred::OEQ => fa == fb,
                        pred::OGT => fa > fb,
                        pred::OGE => fa >= fb,
                        pred::OLT => fa < fb,
                        pred::OLE => fa <= fb,
                        pred::ORD => !unordered,
                        pred::UNO => unordered,
                        pred::UEQ => unordered || fa == fb,
                        pred::UGT => unordered || fa > fb,
                        pred::UGE => unordered || fa >= fb,
                        pred::ULT => unordered || fa < fb,
                        pred::ULE => unordered || fa <= fb,
                        pred::UNE => unordered || fa != fb,
                        pred::EQ => a == b,
                        pred::NE => a != b,
                        pred::IUGT => a > b,
                        pred::IUGE => a >= b,
                        pred::IULT => a < b,
                        pred::IULE => a <= b,
                        pred::SGT => (a as i32) > b as i32,
                        pred::SGE => (a as i32) >= b as i32,
                        pred::SLT => (a as i32) < b as i32,
                        pred::SLE => (a as i32) <= b as i32,
                        p => panic!("compare predicate {p}"),
                    })
                }
                Step::Select(c, t, e) => {
                    if arg(x, slots, c) & 1 != 0 { arg(x, slots, t) } else { arg(x, slots, e) }
                }
                Step::Binary(op, a, b) => {
                    let (a, b) = (arg(x, slots, a), arg(x, slots, b));
                    match op {
                        // FMax, FMin: a NaN operand gives what the host gives for one
                        // ([`MinMaxNan`]; two NaNs: a NaN), denormal operands compare as the host
                        // reads them, and the operand chosen comes back as a result (of two that
                        // compare equal, the second).
                        35 | 36 => {
                            let (fa, fb) = (operand(a), operand(b));
                            let r = if fa.is_nan() || fb.is_nan() {
                                let (nan, other) = if fa.is_nan() { (a, b) } else { (b, a) };
                                match host.min_max_nan {
                                    _ if fa.is_nan() && fb.is_nan() => b,
                                    MinMaxNan::Other => other,
                                    MinMaxNan::Nan => nan,
                                    MinMaxNan::Zero => 0,
                                }
                            } else if fa != fb && (fa > fb) == (op == 35) {
                                a
                            } else {
                                b
                            };
                            flushed(host.flush_results, r)
                        }
                        37 => (a as i32).max(b as i32) as u32,
                        38 => (a as i32).min(b as i32) as u32,
                        39 => a.max(b),
                        40 => a.min(b),
                        op => panic!("dx.op.binary {op}"),
                    }
                }
                Step::Unary(op, a) => {
                    let a = operand(arg(x, slots, a));
                    let r = match op {
                        6 => a.abs(),
                        26 => a.round_ties_even(),
                        27 => a.floor(),
                        28 => a.ceil(),
                        29 => a.trunc(),
                        op => panic!("dx.op.unary {op}"),
                    };
                    result(r)
                }
            };
            slots.push(v);
        }
        arg(x, slots, self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Attr, Bin, Cast};
    use super::{Host, Round};
    use crate::emit::shader::Shader;

    fn host(round: Round) -> Host {
        Host { round, ..Host::IEEE }
    }

    /// The one-instruction program `x op k` (`k` an f32 constant), run on `x`.
    fn float_op(op: Bin, x: f32, k: f32, round: Round) -> f32 {
        let mut s = Shader::new(false);
        let (c, i32t, f32t) = (s.entry, s.t.i32, s.t.f32);
        let k0 = s.m.i32(0);
        let input = s.op(c, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
        let xf = s.m.cast(c, Cast::Bitcast, input, f32t);
        let kf = s.m.f32(k.to_bits());
        let r = s.m.bin(c, op, xf, kf);
        let r = s.m.cast(c, Cast::Bitcast, r, i32t);
        let line = s.m.straight_line(input, r);
        f32::from_bits(line.run(x.to_bits(), host(round), &mut Vec::new()))
    }

    #[test]
    fn hosts_round_adds_and_multiplies_as_named() {
        let ulp = f32::EPSILON; // of 1.0
        let next = |x: f32| f32::from_bits(x.to_bits() + 1);
        // 1 + half an ulp: a tie; 1 + 3/4 ulp: above it
        for (sign, round, tie, above) in [
            (1.0, Round::Even, 1.0, 1.0 + ulp),
            (1.0, Round::TiesAway, 1.0 + ulp, 1.0 + ulp),
            (1.0, Round::TowardZero, 1.0, 1.0),
            (-1.0, Round::Even, -1.0, -1.0 - ulp),
            (-1.0, Round::TiesAway, -1.0 - ulp, -1.0 - ulp),
            (-1.0, Round::TowardZero, -1.0, -1.0),
        ] {
            assert_eq!(float_op(Bin::Add, sign, sign * ulp / 2.0, round), tie, "{sign} {round:?}");
            assert_eq!(float_op(Bin::Add, sign, sign * ulp * 0.75, round), above, "{sign} {round:?}");
            assert_eq!(float_op(Bin::Sub, sign, -sign * ulp / 2.0, round), tie, "{sign} {round:?} sub");
        }
        // 1.5 * (1 + ulp) = 1.5 + 1.5 ulp: between 1.5 + ulp and 1.5 + 2 ulp, a tie (the
        // units of 1.5's last place are ulp); to even: 1.5 + 2 ulp
        let x = next(1.0);
        assert_eq!(float_op(Bin::Mul, x, 1.5, Round::Even), 1.5 + 2.0 * ulp);
        assert_eq!(float_op(Bin::Mul, x, 1.5, Round::TiesAway), 1.5 + 2.0 * ulp);
        assert_eq!(float_op(Bin::Mul, x, 1.5, Round::TowardZero), 1.5 + ulp);
        // 1.25 * (1 + ulp) = 1.25 + 1.25 ulp: not a tie, nearest is 1.25 + ulp
        assert_eq!(float_op(Bin::Mul, x, 1.25, Round::TiesAway), 1.25 + ulp);
        assert_eq!(float_op(Bin::Mul, x, 1.25, Round::TowardZero), 1.25 + ulp);
        // exact results stay
        assert_eq!(float_op(Bin::Mul, 3.0, 0.5, Round::TowardZero), 1.5);
    }

    /// A value of an integer type other than i1 and i32 is not modelled (the program's words
    /// would not wrap at its width): taking one panics instead of giving wrong words.
    #[test]
    #[should_panic(expected = "i16")]
    fn straight_line_refuses_integers_other_than_i1_and_i32() {
        let mut s = Shader::new(false);
        let (c, i32t) = (s.entry, s.t.i32);
        let i16t = s.m.int(16);
        let k0 = s.m.i32(0);
        let input = s.op(c, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
        let narrow = s.m.cast(c, Cast::Trunc, input, i16t);
        let eight = s.m.int_const(i16t, 8);
        let shifted = s.m.bin(c, Bin::LShr, narrow, eight);
        let wide = s.m.cast(c, Cast::ZExt, shifted, i32t);
        s.m.straight_line(input, wide);
    }
}
