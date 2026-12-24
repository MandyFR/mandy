//! The rules of `LEONIDA_FAST_MATH=full` over a module ([`crate::emit::passes::FastMath::Full`];
//! `docs/shader_passes.md` says what they suppose). None is exact.
//!
//! Every f32 sum, difference and product is marked as one the host's compiler may reorder, fuse
//! and suppose finite ([`Module::mark_fast_ops`]) but where that could be seen: what the position,
//! the depth, the clip distances and the target of a triangle are computed from (two passes
//! compare those bit for bit), what a test for an infinity or a NaN reads, a quotient, and an
//! operation right after one that makes an infinity ([`Module::strict_floats`]).
//!
//! The zero test of the console's legacy product (`0 * x = 0`) goes where neither factor comes
//! right from an operation that makes an infinity ([`Module::may_be_non_finite`]), in the lowering
//! (`lower::Lower::legacy_mul_of_host`) and after the clean-up ([`Module::simplify_fast_products`]),
//! never in what a test for an infinity or a NaN reads ([`Module::relax_class_products`]).
// Adapted: see docs/credits.md.

use super::super::fmf;
use super::*;

/// `dx.op.unary.f32`, by its operation.
const FABS: i64 = 6;
const SATURATE: i64 = 7;
const EXP: i64 = 21;
const LOG: i64 = 23;
const SQRT: i64 = 24;
const RSQRT: i64 = 25;
/// `dx.op.binary.f32`.
const FMAX: i64 = 35;
const FMIN: i64 = 36;
/// `dx.op.tertiary.f32`.
const FMAD: i64 = 46;

/// The largest number of joined values the bounds follow through one join.
const JOINED: usize = 4;

impl Module {
    /// The operands after the operation number of a `dx.op.<name>` call of operation `opcode`.
    fn dx_args(&self, v: V, name: &str, opcode: i64) -> Option<&[V]> {
        let Op::Call(f, args) = self.op_of_v(v)? else {
            return None;
        };
        (self.funcs[*f as usize].name.strip_prefix("dx.op.") == Some(name)
            && self.int_value(*args.first()?) == Some(opcode))
        .then_some(&args[1..])
    }

    fn unary_f32(&self, v: V, opcode: i64) -> Option<V> {
        self.dx_args(v, "unary.f32", opcode)?.first().copied()
    }

    /// The operation number and the operands of a `dx.op.<name>` call.
    fn dx_call<'a>(&'a self, op: &'a Op) -> Option<(&'a str, i64, &'a [V])> {
        let Op::Call(f, args) = op else { return None };
        let code = self.int_value(*args.first()?)?;
        Some((self.funcs[*f as usize].name.strip_prefix("dx.op.")?, code, &args[1..]))
    }

    /// `x` where the float `v` is `-x` (`0 - x`).
    fn negated_float(&self, v: V) -> Option<V> {
        let &Op::Bin(Bin::Sub, zero, x, _) = self.op_of_v(v)? else {
            return None;
        };
        (self.float_k(zero) == Some(0.0)).then_some(x)
    }

    /// Never below 0 nor a NaN (+infinity is possible).
    fn nonneg_number(&self, v: V, depth: u32) -> bool {
        if let Some(k) = self.float_k(v) {
            return k.is_finite() && k >= 0.0;
        }
        let V::Inst(i) = v else { return false };
        let Some(next) = depth.checked_sub(1) else { return false };
        let inst = &self.insts[i as usize];
        let square_or_both = |a: V, b: V| {
            (a == b && !self.may_be_non_finite(a, next)) || (self.nonneg_number(a, next) && self.nonneg_number(b, next))
        };
        match &inst.op {
            Op::Cast(Cast::UiToFp, _) => true,
            Op::Bin(Bin::Mul, a, b, _) if self.is_f32(inst.ty) => square_or_both(*a, *b),
            Op::Bin(Bin::Add, a, b, _) if self.is_f32(inst.ty) => {
                self.nonneg_number(*a, next) && self.nonneg_number(*b, next)
            }
            Op::Select(_, t, f) => self.nonneg_number(*t, next) && self.nonneg_number(*f, next),
            op => match self.dx_call(op) {
                Some(("unary.f32", SATURATE, _)) => true,
                // (an absolute value, a power of two, a fraction of a number)
                Some(("unary.f32", FABS | EXP | 22, &[a])) => !self.may_be_non_finite(a, next),
                Some(("unary.f32", SQRT | RSQRT, &[a])) => self.nonneg_number(a, next),
                Some(("binary.f32", FMAX, &[a, b])) => self.nonneg_number(a, next) || self.nonneg_number(b, next),
                Some(("tertiary.f32", FMAD, &[a, b, c])) => square_or_both(a, b) && self.nonneg_number(c, next),
                _ => false,
            },
        }
    }

    /// Never above 0 nor a NaN (-infinity is possible).
    fn nonpos_number(&self, v: V, depth: u32) -> bool {
        let nonpos_k = |v: V| self.float_k(v).is_some_and(|k| k.is_finite() && k <= 0.0);
        if self.float_k(v).is_some() {
            return nonpos_k(v);
        }
        let V::Inst(i) = v else { return false };
        let Some(next) = depth.checked_sub(1) else { return false };
        let inst = &self.insts[i as usize];
        match &inst.op {
            Op::Bin(Bin::Sub, a, b, _) if self.is_f32(inst.ty) && self.float_k(*a) == Some(0.0) => {
                self.nonneg_number(*b, next)
            }
            Op::Bin(Bin::Mul, a, b, _) if self.is_f32(inst.ty) => {
                (nonpos_k(*a) && self.nonneg_number(*b, next)) || (nonpos_k(*b) && self.nonneg_number(*a, next))
            }
            Op::Select(_, t, f) => self.nonpos_number(*t, next) && self.nonpos_number(*f, next),
            op => match self.dx_call(op) {
                Some(("binary.f32", FMIN, &[a, b])) => self.nonpos_number(a, next) || self.nonpos_number(b, next),
                _ => false,
            },
        }
    }

    /// Two finite numbers the f32 `v` lies between, whatever the program reads.
    fn float_bounds(&self, v: V, depth: u32) -> Option<(f32, f32)> {
        if let Some(k) = self.float_k(v) {
            return k.is_finite().then_some((k, k));
        }
        let V::Inst(i) = v else { return None };
        let next = depth.checked_sub(1)?;
        let inst = &self.insts[i as usize];
        if !self.is_f32(inst.ty) {
            return None;
        }
        let of = |v: V| self.float_bounds(v, next);
        let finite = |lo: f32, hi: f32| (lo.is_finite() && hi.is_finite() && lo <= hi).then_some((lo, hi));
        let product = |a: V, b: V| {
            let ((l1, h1), (l2, h2)) = (of(a)?, of(b)?);
            let p = [l1 * l2, l1 * h2, h1 * l2, h1 * h2];
            if !p.iter().all(|x| x.is_finite()) {
                return None;
            }
            let hi = p.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let lo = if a == b && l1 <= 0.0 && h1 >= 0.0 {
                0.0
            } else {
                p.iter().copied().fold(f32::INFINITY, f32::min)
            };
            finite(lo, hi)
        };
        match &inst.op {
            Op::Bin(Bin::Add, a, b, _) => {
                let ((l1, h1), (l2, h2)) = (of(*a)?, of(*b)?);
                finite(l1 + l2, h1 + h2)
            }
            Op::Bin(Bin::Sub, a, b, _) => {
                let ((l1, h1), (l2, h2)) = (of(*a)?, of(*b)?);
                finite(l1 - h2, h1 - l2)
            }
            Op::Bin(Bin::Mul, a, b, _) => product(*a, *b),
            Op::Cast(Cast::UiToFp, x) => {
                let bits = self.int_bits(self.type_of(*x))?;
                let hi = if bits >= 32 { 4_294_967_296.0 } else { ((1u64 << bits) - 1) as f32 };
                // (a bit always set: at least 1)
                let set = |v: V| self.int_k(v).is_some_and(|(_, k)| k != 0);
                let lo = match self.op_of_v(*x) {
                    Some(&Op::Bin(Bin::Or, a, b, _)) if set(a) || set(b) => 1.0,
                    _ => 0.0,
                };
                Some((lo, hi))
            }
            Op::Cast(Cast::SiToFp, x) => {
                let bits = self.int_bits(self.type_of(*x))?;
                let hi = if bits >= 32 { 2_147_483_648.0 } else { (1u64 << (bits - 1)) as f32 };
                Some((-hi, hi))
            }
            Op::Select(_, t, f) => {
                let ((l1, h1), (l2, h2)) = (of(*t)?, of(*f)?);
                Some((l1.min(l2), h1.max(h2)))
            }
            Op::Phi(arms) if (1..=JOINED).contains(&arms.len()) => {
                let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
                for &(a, _) in arms {
                    let (l, h) = of(a)?;
                    (lo, hi) = (lo.min(l), hi.max(h));
                }
                finite(lo, hi)
            }
            op => match self.dx_call(op)? {
                ("unary.f32", SATURATE, _) => Some((0.0, 1.0)),
                ("unary.f32", FABS, &[a]) => {
                    let (l, h) = of(a)?;
                    let lo = if l <= 0.0 && h >= 0.0 { 0.0 } else { l.abs().min(h.abs()) };
                    Some((lo, l.abs().max(h.abs())))
                }
                // (a cosine or a sine of a number)
                ("unary.f32", 12 | 13, &[a]) => of(a).map(|_| (-1.0, 1.0)),
                ("unary.f32", EXP, &[a]) => {
                    let (l, h) = of(a)?;
                    if h > 120.0 {
                        return None;
                    }
                    finite(if l < -150.0 { 0.0 } else { l.exp2() }, h.exp2())
                }
                ("unary.f32", SQRT, &[a]) => {
                    let (l, h) = of(a)?;
                    (l >= 0.0).then(|| (l.sqrt(), h.sqrt()))
                }
                ("binary.f32", FMAX, &[a, b]) => {
                    let ((l1, h1), (l2, h2)) = (of(a)?, of(b)?);
                    Some((l1.max(l2), h1.max(h2)))
                }
                ("binary.f32", FMIN, &[a, b]) => {
                    let ((l1, h1), (l2, h2)) = (of(a)?, of(b)?);
                    Some((l1.min(l2), h1.min(h2)))
                }
                ("tertiary.f32", FMAD, &[a, b, c]) => {
                    let ((l1, h1), (l2, h2)) = (product(a, b)?, of(c)?);
                    finite(l1 + l2, h1 + h2)
                }
                _ => None,
            },
        }
    }

    /// A number above 0 the f32 `v` is never below (nor a NaN), whatever the program reads.
    fn least_positive(&self, v: V, depth: u32) -> Option<f32> {
        if let Some(k) = self.float_k(v) {
            return (k.is_finite() && k > 0.0).then_some(k);
        }
        let V::Inst(i) = v else { return None };
        let next = depth.checked_sub(1)?;
        let inst = &self.insts[i as usize];
        let of = |v: V| self.least_positive(v, next);
        let found = match &inst.op {
            Op::Bin(Bin::Add, a, b, _) if self.is_f32(inst.ty) => {
                of(*a).filter(|_| self.nonneg_number(*b, next)).or_else(|| of(*b).filter(|_| self.nonneg_number(*a, next)))
            }
            Op::Select(_, t, f) => of(*t).zip(of(*f)).map(|(a, b)| a.min(b)),
            Op::Phi(arms) if (1..=JOINED).contains(&arms.len()) => {
                arms.iter().map(|&(a, _)| of(a)).collect::<Option<Vec<f32>>>().map(|k| k.into_iter().fold(f32::INFINITY, f32::min))
            }
            op => match self.dx_call(op) {
                Some(("binary.f32", FMAX, &[a, b])) => match (of(a), of(b)) {
                    (Some(x), Some(y)) => Some(x.max(y)),
                    (x, y) => x.or(y),
                },
                Some(("tertiary.f32", FMAD, &[a, b, c])) => of(c).filter(|_| {
                    (a == b && !self.may_be_non_finite(a, next))
                        || (self.nonneg_number(a, next) && self.nonneg_number(b, next))
                }),
                _ => None,
            },
        };
        found.or_else(|| self.float_bounds(v, depth).and_then(|(lo, _)| (lo > 0.0).then_some(lo)))
    }

    /// Whether the f32 `v` is never ±0.
    fn never_zero(&self, v: V, depth: u32) -> bool {
        if let Some(k) = self.float_k(v) {
            return k.is_finite() && k != 0.0;
        }
        if self.least_positive(v, depth).is_some()
            || self.float_bounds(v, depth).is_some_and(|(lo, hi)| lo > 0.0 || hi < 0.0)
        {
            return true;
        }
        let V::Inst(i) = v else { return false };
        let Some(next) = depth.checked_sub(1) else { return false };
        let inst = &self.insts[i as usize];
        let below = |v: V| self.float_k(v).is_some_and(|k| k.is_finite() && k < 0.0);
        match &inst.op {
            Op::Select(_, t, f) => self.never_zero(*t, next) && self.never_zero(*f, next),
            Op::Bin(Bin::Sub, a, b, _) if self.is_f32(inst.ty) && self.float_k(*a) == Some(0.0) => {
                self.never_zero(*b, next)
            }
            op => matches!(self.dx_call(op), Some(("binary.f32", FMIN, &[a, b])) if below(a) || below(b)),
        }
    }

    /// Whether the f32 `v` may be an infinity or a NaN that an operation made right before: a
    /// quotient, a logarithm, a power of two, the reciprocal of a square root or a constant,
    /// followed for `depth` steps through selections, joins, bit casts, negations and absolute
    /// values. What a sum or a product makes, and what the program reads, is supposed finite.
    pub(crate) fn may_be_non_finite(&self, v: V, depth: u32) -> bool {
        if let Some(k) = self.float_k(v) {
            return !k.is_finite();
        }
        let V::Inst(i) = v else { return false };
        let inst = &self.insts[i as usize];
        let next = depth.checked_sub(1);
        let of = |v: V| next.is_some_and(|d| self.may_be_non_finite(v, d));
        match &inst.op {
            Op::Bin(Bin::SDiv, a, b, _) => {
                self.is_f32(inst.ty)
                    && !next.is_some_and(|d| {
                        !self.may_be_non_finite(*a, d)
                            && (self.least_positive(*b, d).is_some()
                                || self.float_bounds(*b, d).is_some_and(|(_, hi)| hi < 0.0))
                    })
            }
            Op::Bin(Bin::Sub, a, b, _) => self.is_f32(inst.ty) && self.float_k(*a) == Some(0.0) && of(*b),
            Op::Select(_, t, f) => of(*t) || of(*f),
            Op::Phi(arms) => arms.iter().any(|&(a, _)| of(a)),
            Op::Cast(Cast::Bitcast, x) => of(*x),
            op => match self.dx_call(op) {
                Some(("unary.f32", EXP, &[a])) => !next.is_some_and(|d| {
                    self.nonpos_number(a, d) || self.float_bounds(a, d).is_some_and(|(_, hi)| hi <= 120.0)
                }),
                Some(("unary.f32", LOG, &[a])) => {
                    !next.is_some_and(|d| !self.may_be_non_finite(a, d) && self.least_positive(a, d).is_some())
                }
                Some(("unary.f32", RSQRT, &[a])) => !next.is_some_and(|d| self.least_positive(a, d).is_some()),
                Some(("unary.f32", FABS, &[a])) => of(a),
                _ => false,
            },
        }
    }

    /// How many instructions were made so far ([`Self::keep_exact_from`]).
    pub(crate) fn instruction_count(&self) -> u32 {
        self.insts.len() as u32
    }

    /// The instructions made since there were `first` are the translation's own and count on their
    /// exact form: a ray's test of a box or a triangle (a NaN is a miss, the signs of the edges
    /// two triangles share agree), a hit's normal of no length.
    pub(crate) fn keep_exact_from(&mut self, first: u32) {
        let last = self.instruction_count();
        if first < last {
            self.exact_code.push(first..last);
        }
    }

    fn kept_exact(&self, i: u32) -> bool {
        self.exact_code.iter().any(|r| r.contains(&i))
    }

    /// The program's outputs whose values two passes compare bit for bit: signature rows of the
    /// position, the depth, the clip and cull distances, the target slice and the viewport.
    pub(crate) fn set_strict_outputs(&mut self, rows: Vec<u32>) {
        self.strict_outputs = rows;
    }

    /// `v`, an exact legacy product whose factors pass the host product's test: exact only for a
    /// float class test somewhere in the program ([`Self::relax_class_products`]).
    pub(crate) fn note_class_product(&mut self, v: V) {
        if let V::Inst(i) = v {
            self.class_products.push(i);
        }
    }

    /// `v` holds the bits a float class test of the program asks.
    pub(crate) fn note_class_input(&mut self, v: V) {
        self.class_inputs.push(v);
    }

    /// Marks in `cone` every instruction `seeds` are computed from, through joins, and through
    /// everything the program stores in its own memory once a load of it is among them.
    fn backward_cone(&self, seeds: &[V], cone: &mut [bool]) {
        let mut work: Vec<u32> = Vec::new();
        let mark = |v: V, cone: &mut [bool], work: &mut Vec<u32>| {
            if let V::Inst(i) = v
                && !std::mem::replace(&mut cone[i as usize], true)
            {
                work.push(i);
            }
        };
        for &v in seeds {
            mark(v, cone, &mut work);
        }
        let mut stores_marked = false;
        while let Some(i) = work.pop() {
            if matches!(self.insts[i as usize].op, Op::Load(..)) && !std::mem::replace(&mut stores_marked, true) {
                for &s in self.blocks.iter().flat_map(|b| &b.body) {
                    if let Op::Store(_, v) = self.insts[s as usize].op {
                        mark(v, cone, &mut work);
                    }
                }
            }
            super::super::for_each_operand(&self.insts[i as usize].op, |v| mark(v, cone, &mut work));
        }
    }

    /// Whether the integer `v` is the exponent field of a float's bits.
    fn exponent_field(&self, v: V) -> bool {
        let shifted = |v: V| {
            matches!(self.op_of_v(v), Some(&Op::Bin(Bin::LShr, _, k, _)) if self.int_k(k) == Some((32, 23)))
        };
        match self.op_of_v(v) {
            Some(&Op::Bin(Bin::And, a, b, _)) => {
                (shifted(a) && self.int_k(b) == Some((32, 0xFF))) || (shifted(b) && self.int_k(a) == Some((32, 0xFF)))
            }
            Some(&Op::Bin(Bin::LShr, a, k, _)) if self.int_k(k) == Some((32, 23)) => {
                let mask = |k: V| matches!(self.int_k(k), Some((32, 0x7FFF_FFFF | 0x7F80_0000)));
                matches!(self.op_of_v(a), Some(&Op::Bin(Bin::And, x, y, _)) if mask(x) || mask(y))
            }
            _ => false,
        }
    }

    /// What tests for an infinity or a NaN read: an ordered or unordered compare, a special float
    /// test, and an integer compare of a float's bits with an infinity's (or a bit beside) or of
    /// its exponent field with all ones, as the translation makes its own and the console's class
    /// tests.
    fn checked_floats(&self) -> Vec<V> {
        let mut seeds = Vec::new();
        for &i in self.blocks.iter().flat_map(|b| &b.body) {
            match &self.insts[i as usize].op {
                Op::Cmp(pred::ORD | pred::UNO, a, b) => seeds.extend([*a, *b]),
                Op::Cmp(p, a, b) if *p >= pred::EQ => {
                    for (x, k) in [(*a, *b), (*b, *a)] {
                        let Some((32, k)) = self.int_k(k) else { continue };
                        let infinite = matches!(k & 0x7FFF_FFFF, 0x7F7F_FFFF..=0x7F80_0001);
                        if infinite || (k == 0xFF && self.exponent_field(x)) {
                            seeds.push(x);
                        }
                    }
                }
                Op::Call(f, args) if self.funcs[*f as usize].name.starts_with("dx.op.isSpecialFloat.") => {
                    seeds.extend(args.get(1));
                }
                _ => {}
            }
        }
        seeds
    }

    /// What the strict outputs ([`Self::set_strict_outputs`]) are given.
    fn strict_output_values(&self) -> Vec<V> {
        if self.strict_outputs.is_empty() {
            return Vec::new();
        }
        let stored = |i: u32| {
            let Op::Call(f, args) = &self.insts[i as usize].op else {
                return None;
            };
            let name = &self.funcs[*f as usize].name;
            let store = name.starts_with("dx.op.storeOutput.") || name.starts_with("dx.op.storeVertexOutput.");
            let row = u32::try_from(self.int_value(*args.get(1)?)?).ok()?;
            (store && self.strict_outputs.contains(&row)).then(|| args.get(4).copied()).flatten()
        };
        self.blocks.iter().flat_map(|b| &b.body).filter_map(|&i| stored(i)).collect()
    }

    /// Every instruction the strict outputs or a test for an infinity or a NaN are computed from.
    fn strict_cone(&self) -> Vec<bool> {
        let mut seeds = self.strict_output_values();
        seeds.extend(self.checked_floats());
        let mut strict = vec![false; self.insts.len()];
        self.backward_cone(&seeds, &mut strict);
        strict
    }

    /// The instructions that keep the console's arithmetic: [`Self::strict_cone`], the
    /// translation's own exact code ([`Self::keep_exact_from`]), every quotient, and a sum,
    /// difference or product right after an operation that makes infinities.
    fn strict_floats(&self) -> Vec<bool> {
        // (The cone first, whole: a local mark set before would stop its walk.)
        let mut strict = self.strict_cone();
        for &i in self.blocks.iter().flat_map(|b| &b.body) {
            let inst = &self.insts[i as usize];
            if strict[i as usize] || !self.is_f32(inst.ty) {
                continue;
            }
            strict[i as usize] = match &inst.op {
                _ if self.kept_exact(i) => true,
                Op::Bin(Bin::SDiv, ..) => true,
                Op::Bin(Bin::Add | Bin::Sub | Bin::Mul, a, b, _) => {
                    self.may_be_non_finite(*a, 2) || self.may_be_non_finite(*b, 2)
                }
                _ => false,
            };
        }
        strict
    }

    /// Marks the f32 sums, differences and products the host's compiler may reorder, fuse and
    /// suppose finite: all but [`Self::strict_floats`] and the negations (`0 - x`, a sign). Run
    /// last, over the code as it is written. Returns how many.
    pub(crate) fn mark_fast_ops(&mut self) -> u32 {
        let strict = self.strict_floats();
        let mut marked = 0;
        for i in self.blocks.iter().flat_map(|b| b.body.iter().copied()).collect::<Vec<u32>>() {
            let inst = &self.insts[i as usize];
            let Op::Bin(Bin::Add | Bin::Sub | Bin::Mul, a, ..) = inst.op else {
                continue;
            };
            let negation = matches!(inst.op, Op::Bin(Bin::Sub, ..)) && self.float_k(a) == Some(0.0);
            if strict[i as usize] || negation || !self.is_f32(inst.ty) {
                continue;
            }
            if let Op::Bin(.., flags) = &mut self.insts[i as usize].op {
                *flags = fmf::FAST;
                marked += 1;
            }
        }
        marked
    }

    /// Replaces each instruction by its `repl` and takes it out of its block.
    fn replace_all(&mut self, repl: &[Option<V>]) {
        for blk in &mut self.blocks {
            blk.phis.retain(|&i| repl[i as usize].is_none());
            blk.body.retain(|&i| repl[i as usize].is_none());
            if let Some(Term::CondBr(c, t, f)) = blk.term {
                blk.term = Some(Term::CondBr(resolve(repl, c), t, f));
            }
        }
        let (blocks, insts) = (&self.blocks, &mut self.insts);
        for &i in blocks.iter().flat_map(|b| b.phis.iter().chain(&b.body)) {
            map_operands(&mut insts[i as usize].op, |v| resolve(repl, v));
        }
    }

    /// Takes the plain product for the exact legacy products a class test somewhere kept
    /// ([`Self::note_class_product`]) where no such test, nor a strict output, reads them. Before
    /// any other pass: the notes are instructions as the lowering made them.
    pub(super) fn relax_class_products(&mut self) -> bool {
        let noted = std::mem::take(&mut self.class_products);
        let inputs = std::mem::take(&mut self.class_inputs);
        if noted.is_empty() {
            return false;
        }
        let strict = self.strict_floats();
        let mut asked = vec![false; self.insts.len()];
        self.backward_cone(&inputs, &mut asked);
        let mut repl = vec![None; self.insts.len()];
        let mut changed = false;
        for i in noted {
            if !strict[i as usize]
                && !asked[i as usize]
                && let Op::Select(_, zero, product) = self.insts[i as usize].op
                && self.float_bits(zero) == Some(0)
                && let Some(Op::Bin(Bin::Mul, ..)) = self.op_of_v(product)
            {
                repl[i as usize] = Some(product);
                changed = true;
            }
        }
        if changed {
            self.replace_all(&repl);
        }
        changed
    }

    /// The values whose squares make up `v`, a sum of squares of numbers and nothing else.
    fn square_terms(&self, v: V, terms: &mut Vec<V>, depth: u32) -> bool {
        let Some(next) = depth.checked_sub(1) else {
            return false;
        };
        if let Some(k) = self.float_k(v) {
            return k == 0.0;
        }
        let V::Inst(i) = v else { return false };
        let inst = &self.insts[i as usize];
        let square = |a: V, b: V, terms: &mut Vec<V>| {
            let is = a == b && !self.may_be_non_finite(a, 4);
            if is && !terms.contains(&a) {
                terms.push(a);
            }
            is
        };
        match &inst.op {
            Op::Bin(Bin::Mul, a, b, _) if self.is_f32(inst.ty) => square(*a, *b, terms),
            Op::Bin(Bin::Add, a, b, _) if self.is_f32(inst.ty) => {
                self.square_terms(*a, terms, next) && self.square_terms(*b, terms, next)
            }
            op => match self.dx_call(op) {
                Some(("tertiary.f32", FMAD, &[a, b, c])) => square(a, b, terms) && self.square_terms(c, terms, next),
                Some(("dot2.f32" | "dot3.f32" | "dot4.f32", _, args)) => {
                    let n = args.len() / 2;
                    n >= 2 && args.len() == 2 * n && (0..n).all(|k| square(args[k], args[n + k], terms))
                }
                _ => false,
            },
        }
    }

    /// Whether `v` is 0 where every one of `terms` is: `dot` (their squares' sum), one of them, or
    /// one of those negated, made positive or multiplied by a constant.
    fn zero_with(&self, v: V, dot: V, terms: &[V], depth: u32) -> bool {
        if v == dot || terms.contains(&v) {
            return true;
        }
        let Some(next) = depth.checked_sub(1) else {
            return false;
        };
        let V::Inst(i) = v else { return false };
        let inst = &self.insts[i as usize];
        let number = |v: V| self.float_k(v).is_some_and(f32::is_finite);
        match &inst.op {
            Op::Bin(Bin::Sub, a, b, _) if self.is_f32(inst.ty) && self.float_k(*a) == Some(0.0) => {
                self.zero_with(*b, dot, terms, next)
            }
            Op::Bin(Bin::Mul, a, b, _) if self.is_f32(inst.ty) => {
                (number(*a) && self.zero_with(*b, dot, terms, next)) || (number(*b) && self.zero_with(*a, dot, terms, next))
            }
            _ => self.unary_f32(v, FABS).is_some_and(|x| self.zero_with(x, dot, terms, next)),
        }
    }

    /// Holds `1 / sqrt(dot)` finite (`dot` at least the least normal) where `dot` is a sum of
    /// squares and every reader multiplies it by something that is 0 with the squares, or asks
    /// whether it is 0: a normalised null vector is null with no zero test.
    fn hold_reciprocal_lengths(&mut self, protected: &mut Vec<bool>) -> bool {
        let reached = self.reached();
        let mut users: Vec<Vec<u32>> = vec![Vec::new(); self.insts.len()];
        let mut branched = vec![false; self.insts.len()];
        for (_, blk) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &i in blk.phis.iter().chain(&blk.body) {
                super::super::for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(u) = v {
                        users[u as usize].push(i);
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(u), _, _)) = blk.term {
                branched[u as usize] = true;
            }
        }
        let mut held: Vec<(usize, u32, V)> = Vec::new();
        for (b, blk) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &r in &blk.body {
                if protected[r as usize] || branched[r as usize] {
                    continue;
                }
                let root = V::Inst(r);
                let Some(dot) = self.unary_f32(root, RSQRT) else { continue };
                let mut terms = Vec::new();
                if self.least_positive(dot, 4).is_some() || !self.square_terms(dot, &mut terms, 6) || terms.is_empty() {
                    continue;
                }
                let mut multiplied = false;
                let safe = users[r as usize].iter().all(|&u| match self.insts[u as usize].op {
                    _ if protected[u as usize] => false,
                    Op::Bin(Bin::Mul, x, y, _) if (x == root) != (y == root) => {
                        multiplied = true;
                        self.zero_with(if x == root { y } else { x }, dot, &terms, 3)
                    }
                    Op::Cmp(pred::OEQ, x, y) => {
                        (x == root && self.float_k(y) == Some(0.0)) || (y == root && self.float_k(x) == Some(0.0))
                    }
                    _ => false,
                });
                if multiplied && safe {
                    held.push((b, r, dot));
                }
            }
        }
        if held.is_empty() {
            return false;
        }
        let (f32t, i32t) = (self.float(), self.int(32));
        let ty = self.func_ty(f32t, vec![i32t, f32t, f32t]);
        self.ptr(ty);
        let V::Func(max) = self.function("dx.op.binary.f32", ty, Some(Attr::ReadNone), false) else {
            unreachable!()
        };
        let (code, least) = (self.i32(FMAX as u32), self.f32(f32::MIN_POSITIVE.to_bits()));
        for (b, r, dot) in held {
            let at_least = self.insts.len() as u32;
            self.insts.push(Inst { ty: f32t, op: Op::Call(max, vec![code, dot, least]) });
            protected.push(false);
            if let Op::Call(_, args) = &mut self.insts[r as usize].op {
                args[1] = V::Inst(at_least);
            }
            let body = &mut self.blocks[b].body;
            let at = body.iter().position(|&i| i == r).expect("in its block");
            body.insert(at, at_least);
        }
        true
    }

    /// `x` where `v` is `x == 0`.
    fn asked_zero(&self, v: V) -> Option<V> {
        let &Op::Cmp(pred::OEQ, x, y) = self.op_of_v(v)? else {
            return None;
        };
        if self.float_bits(y) == Some(0) {
            Some(x)
        } else {
            (self.float_bits(x) == Some(0)).then_some(y)
        }
    }

    /// Takes the zero test out of the legacy products left (`x == 0 || y == 0 ? 0 : x * y`, or one
    /// of the two tests) where neither factor may be an infinity or a NaN, or asks only the factor
    /// whose 0 can meet one. Not for what the strict outputs or a test for an infinity or a NaN
    /// read. Returns whether anything changed.
    pub(super) fn simplify_fast_products(&mut self) -> bool {
        let mut protected = self.strict_cone();
        let mut changed = self.hold_reciprocal_lengths(&mut protected);
        let reached = self.reached();
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut replaced = false;
        for b in (0..self.blocks.len()).filter(|&b| reached[b]) {
            for at in 0..self.blocks[b].body.len() {
                let i = self.blocks[b].body[at];
                if protected[i as usize] {
                    continue;
                }
                let Op::Select(asked, zero, product) = self.insts[i as usize].op else {
                    continue;
                };
                if self.float_bits(zero) != Some(0) {
                    continue;
                }
                let Some(&Op::Bin(Bin::Mul, x, y, _)) = self.op_of_v(product) else {
                    continue;
                };
                let finite = |v: V| {
                    self.bounded(v, 8).is_some() || self.float_bounds(v, 6).is_some() || !self.may_be_non_finite(v, 4)
                };
                let (finite_x, finite_y) = (finite(x), finite(y));
                // The one test left of the two, if any; or the plain product.
                let both = match self.op_of_v(asked) {
                    Some(&Op::Bin(Bin::Or, c, d, _)) => match (self.asked_zero(c), self.asked_zero(d)) {
                        (Some(u), Some(v)) if u == x && v == y => Some((c, d)),
                        (Some(u), Some(v)) if u == y && v == x => Some((d, c)),
                        _ => None,
                    },
                    _ => None,
                };
                let keep = if let Some((of_x, of_y)) = both {
                    match (finite_x, finite_y) {
                        _ if x == y => None,
                        (true, true) => None,
                        (true, false) if self.never_zero(x, 4) => None,
                        (false, true) if self.never_zero(y, 4) => None,
                        (true, false) => Some(of_x),
                        (false, true) => Some(of_y),
                        (false, false) => continue,
                    }
                } else if let Some(u) = self.asked_zero(asked).filter(|&u| u == x || u == y) {
                    let other_finite = if u == x { finite_y } else { finite_x };
                    if x == y || other_finite || self.never_zero(u, 4) {
                        None
                    } else {
                        continue;
                    }
                } else {
                    continue;
                };
                changed = true;
                match keep {
                    Some(test) => self.insts[i as usize].op = Op::Select(test, zero, product),
                    None => {
                        repl[i as usize] = Some(product);
                        replaced = true;
                    }
                }
            }
        }
        if replaced {
            self.replace_all(&repl);
        }
        changed
    }

    /// Makes one multiply-add of a product and the sum (or the difference with a constant) that
    /// alone reads it, in one block, outside [`Self::strict_floats`]: the position of a depth pass
    /// and of the pass drawn over it keep the same bits.
    pub(super) fn contract_multiply_adds(&mut self) -> bool {
        let strict = self.strict_floats();
        let reached = self.reached();
        let mut uses = vec![0u32; self.insts.len()];
        let mut block_of = vec![usize::MAX; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &i in blk.phis.iter().chain(&blk.body) {
                block_of[i as usize] = b;
                super::super::for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(u) = v {
                        uses[u as usize] += 1;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(u), _, _)) = blk.term {
                uses[u as usize] += 1;
            }
        }
        // Each sum with its two factors, one of them negated in place (a constant) or not, and the
        // term added.
        enum Term3 {
            As(V),
            Number(f32),
        }
        let mut plan: Vec<(u32, [Term3; 3])> = Vec::new();
        for (b, blk) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &i in &blk.body {
                let inst = &self.insts[i as usize];
                if strict[i as usize] || !self.is_f32(inst.ty) {
                    continue;
                }
                let product = |v: V| match v {
                    V::Inst(m) if uses[m as usize] == 1 && block_of[m as usize] == b && !strict[m as usize] => {
                        match self.insts[m as usize].op {
                            Op::Bin(Bin::Mul, x, y, _) => Some((x, y)),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                let number = |v: V| self.float_k(v).filter(|k| k.is_finite());
                use Term3::{As, Number};
                let found = match inst.op {
                    Op::Bin(Bin::Add, x, y, _) => match (product(x), product(y)) {
                        (Some((p, q)), _) => Some([As(p), As(q), As(y)]),
                        (None, Some((p, q))) => Some([As(p), As(q), As(x)]),
                        _ => None,
                    },
                    Op::Bin(Bin::Sub, x, y, _) => match (product(x), number(y), product(y)) {
                        (Some((p, q)), Some(k), _) => Some([As(p), As(q), Number(-k)]),
                        (_, _, Some((p, q))) => match (number(p), number(q)) {
                            (Some(k), _) => Some([Number(-k), As(q), As(x)]),
                            (None, Some(k)) => Some([As(p), Number(-k), As(x)]),
                            _ => None,
                        },
                        _ => None,
                    },
                    _ => None,
                };
                plan.extend(found.map(|args| (i, args)));
            }
        }
        if plan.is_empty() {
            return false;
        }
        let (f32t, i32t) = (self.float(), self.int(32));
        let ty = self.func_ty(f32t, vec![i32t, f32t, f32t, f32t]);
        self.ptr(ty);
        let V::Func(mad) = self.function("dx.op.tertiary.f32", ty, Some(Attr::ReadNone), false) else {
            unreachable!()
        };
        let code = self.i32(FMAD as u32);
        for (i, terms) in plan {
            let mut args = vec![code];
            for t in terms {
                args.push(match t {
                    Term3::As(v) => v,
                    Term3::Number(k) => self.f32(k.to_bits()),
                });
            }
            self.insts[i as usize].op = Op::Call(mad, args);
        }
        true
    }

    /// Whether the f32 `v` is a saturated value, a constant between 0 and 1, or a choice of those.
    fn in_unit_interval(&self, v: V, depth: u32) -> bool {
        if let Some(k) = self.float_k(v) {
            return (0.0..=1.0).contains(&k);
        }
        if self.unary_f32(v, SATURATE).is_some() {
            return true;
        }
        let Some(next) = depth.checked_sub(1) else {
            return false;
        };
        match self.op_of_v(v) {
            Some(Op::Select(_, a, b)) => self.in_unit_interval(*a, next) && self.in_unit_interval(*b, next),
            Some(Op::Phi(arms)) => {
                (1..=JOINED).contains(&arms.len()) && arms.iter().all(|&(a, _)| self.in_unit_interval(a, next))
            }
            _ => false,
        }
    }

    /// [`Module::simplify`] for the f32 instruction `i` as numbers compute: `x + 0`, `x * 1`,
    /// `x * 0`, a quotient by a constant as a product, constants. The value `i` is known to have
    /// without it, if any; `Err` where the exact rules go on.
    pub(super) fn simplify_fast_float(&mut self, i: u32, changed: &mut bool) -> Result<Option<V>, ()> {
        if self.kept_exact(i) {
            return Err(());
        }
        let ty = self.insts[i as usize].ty;
        let number = |m: &Self, v: V| m.float_k(v).filter(|k| k.is_finite());
        match self.insts[i as usize].op {
            Op::Bin(op, a, b, flags) if self.is_f32(ty) => {
                let (ka, kb) = (number(self, a), number(self, b));
                if let (Some(x), Some(y)) = (ka, kb) {
                    let r = match op {
                        Bin::Add => x + y,
                        Bin::Sub => x - y,
                        Bin::Mul => x * y,
                        Bin::SDiv if y != 0.0 => x / y,
                        _ => f32::NAN,
                    };
                    if r.is_finite() {
                        return Ok(Some(self.f32(r.to_bits())));
                    }
                }
                // `-x * k` as `x * -k`.
                let mut scaled = |m: &mut Self, x: V, k: f32| {
                    if let Some(x) = m.negated_float(x) {
                        let k = m.f32((-k).to_bits());
                        m.insts[i as usize].op = Op::Bin(Bin::Mul, x, k, flags);
                        *changed = true;
                    }
                };
                Ok(match (op, ka, kb) {
                    (Bin::Add | Bin::Sub, _, Some(0.0)) => Some(a),
                    (Bin::Add, Some(0.0), _) => Some(b),
                    (Bin::Sub, Some(0.0), _) => self.negated_float(b),
                    (Bin::Sub, ..) if a == b => Some(self.f32(0)),
                    (Bin::Mul | Bin::SDiv, _, Some(1.0)) => Some(a),
                    (Bin::Mul, Some(1.0), _) => Some(b),
                    (Bin::Mul, _, Some(0.0)) | (Bin::Mul, Some(0.0), _) => Some(self.f32(0)),
                    (Bin::Mul, None, Some(k)) => {
                        scaled(self, a, k);
                        None
                    }
                    (Bin::Mul, Some(k), None) => {
                        scaled(self, b, k);
                        None
                    }
                    (Bin::SDiv, None, Some(k)) if k.is_normal() && (1.0 / k).is_normal() => {
                        let inverse = self.f32((1.0 / k).to_bits());
                        self.insts[i as usize].op = Op::Bin(Bin::Mul, a, inverse, flags);
                        *changed = true;
                        None
                    }
                    _ => None,
                })
            }
            Op::Call(f, ref args) => {
                /// The calls with a rule.
                enum Known {
                    Extremum(V, V),
                    MultiplyAdd(V, V, V),
                    Saturate(V),
                    Abs(V),
                    Widen(V),
                }
                let Some(&opcode) = args.first() else { return Err(()) };
                let Some(code) = self.int_value(opcode) else { return Err(()) };
                let known = match (self.funcs[f as usize].name.as_str(), code, &args[1..]) {
                    ("dx.op.binary.f32", FMAX | FMIN, &[a, b]) => Known::Extremum(a, b),
                    ("dx.op.tertiary.f32", FMAD, &[a, b, c]) => Known::MultiplyAdd(a, b, c),
                    ("dx.op.unary.f32", SATURATE, &[a]) => Known::Saturate(a),
                    ("dx.op.unary.f32", FABS, &[a]) => Known::Abs(a),
                    ("dx.op.legacyF16ToF32", 131, &[bits]) => Known::Widen(bits),
                    _ => return Err(()),
                };
                match known {
                    Known::Extremum(a, b) => self.simplify_fast_extremum(i, code, a, b, changed),
                    Known::MultiplyAdd(a, b, c) => {
                        Ok(self.simplify_fast_multiply_add(i, f, [opcode, a, b, c], changed))
                    }
                    Known::Saturate(a) => {
                        if let Some(k) = number(self, a) {
                            return Ok(Some(self.f32(k.clamp(0.0, 1.0).to_bits())));
                        }
                        if self.unary_f32(a, SATURATE).is_some() {
                            return Ok(Some(a));
                        }
                        // A bound the saturation gives already.
                        if let Some(&[x, y]) = self.dx_args(a, "binary.f32", FMAX)
                            && let Some(v) = [(x, y), (y, x)].into_iter().find_map(|(v, k)| {
                                number(self, k).is_some_and(|k| k <= 0.0).then_some(v)
                            })
                        {
                            self.insts[i as usize].op = Op::Call(f, vec![opcode, v]);
                            *changed = true;
                        }
                        Ok(None)
                    }
                    Known::Abs(a) => {
                        if let Some(k) = number(self, a) {
                            return Ok(Some(self.f32(k.abs().to_bits())));
                        }
                        if self.unary_f32(a, FABS).is_some() || self.unary_f32(a, SATURATE).is_some() {
                            return Ok(Some(a));
                        }
                        if let Some(v) = self.negated_float(a) {
                            self.insts[i as usize].op = Op::Call(f, vec![opcode, v]);
                            *changed = true;
                        }
                        Ok(None)
                    }
                    Known::Widen(bits) => self.rounded_source(bits).map(Some).ok_or(()),
                }
            }
            _ => Err(()),
        }
    }

    /// The maximum (`code` [`FMAX`]) or minimum of `a` and `b` as numbers compute.
    fn simplify_fast_extremum(&mut self, i: u32, code: i64, a: V, b: V, changed: &mut bool) -> Result<Option<V>, ()> {
        let max = code == FMAX;
        let number = |m: &Self, v: V| m.float_k(v).filter(|k| k.is_finite());
        if let (Some(x), Some(y)) = (number(self, a), number(self, b)) {
            let r = if max { x.max(y) } else { x.min(y) };
            return Ok(Some(self.f32(r.to_bits())));
        }
        if a == b {
            return Ok(Some(a));
        }
        for (v, k) in [(a, b), (b, a)] {
            if number(self, k).is_some_and(|k| if max { k <= 0.0 } else { k >= 1.0 }) && self.in_unit_interval(v, 3) {
                return Ok(Some(v));
            }
        }
        let other = if max { FMIN } else { FMAX };
        let pair = |m: &Self, v: V, code: i64| match m.dx_args(v, "binary.f32", code) {
            Some(&[x, y]) => Some((x, y)),
            _ => None,
        };
        // A clamp between two constants.
        for (inner, outer) in [(a, b), (b, a)] {
            let (Some(k2), Some((x, y))) = (number(self, outer), pair(self, inner, other)) else {
                continue;
            };
            for (v, k) in [(x, y), (y, x)] {
                let Some(k1) = number(self, k) else { continue };
                if (!max && k1 == 0.0 && k2 == 1.0) || (max && k1 == 1.0 && k2 == 0.0) {
                    let (f32t, i32t) = (self.float(), self.int(32));
                    let ty = self.func_ty(f32t, vec![i32t, f32t]);
                    self.ptr(ty);
                    let V::Func(f) = self.function("dx.op.unary.f32", ty, Some(Attr::ReadNone), false) else {
                        unreachable!()
                    };
                    let saturate = self.i32(SATURATE as u32);
                    self.insts[i as usize].op = Op::Call(f, vec![saturate, v]);
                    *changed = true;
                    return Ok(None);
                }
                if (!max && k2 <= k1) || (max && k2 >= k1) {
                    return Ok(Some(self.f32(k2.to_bits())));
                }
            }
        }
        // The median of a value and two constants, made of four extrema: one clamp is enough.
        for (clamp, inner) in [(a, b), (b, a)] {
            let Some((p, q)) = pair(self, inner, other) else { continue };
            if let Some((x, y)) = pair(self, clamp, other) {
                for (m, k2) in [(x, y), (y, x)] {
                    let (Some(k2), Some((u, v))) = (number(self, k2), pair(self, m, code)) else {
                        continue;
                    };
                    for (v, k1) in [(u, v), (v, u)] {
                        let Some(k1) = number(self, k1) else { continue };
                        let ordered = if max { k1 <= k2 } else { k1 >= k2 };
                        let same = |v2: V, k: V| v2 == v && self.float_k(k) == Some(k1);
                        if ordered && (same(p, q) || same(q, p)) {
                            return Ok(Some(clamp));
                        }
                    }
                }
            }
            if let Some(v) = self.unary_f32(clamp, SATURATE) {
                let beyond = |k: V| number(self, k).is_some_and(|k| if max { k <= 0.0 } else { k >= 1.0 });
                if (p == v && beyond(q)) || (q == v && beyond(p)) {
                    return Ok(Some(clamp));
                }
            }
        }
        // (nested constants and equal operands: the exact rules)
        Err(())
    }

    /// `a * b + c` as numbers compute.
    fn simplify_fast_multiply_add(&mut self, i: u32, f: u32, [code, a, b, c]: [V; 4], changed: &mut bool) -> Option<V> {
        let number = |m: &Self, v: V| m.float_k(v).filter(|k| k.is_finite());
        let (ka, kb, kc) = (number(self, a), number(self, b), number(self, c));
        if let (Some(x), Some(y), Some(z)) = (ka, kb, kc) {
            let r = x * y + z;
            if r.is_finite() {
                return Some(self.f32(r.to_bits()));
            }
        }
        if ka == Some(0.0) || kb == Some(0.0) {
            return Some(c);
        }
        let op = if ka == Some(1.0) {
            Op::Bin(Bin::Add, b, c, 0)
        } else if kb == Some(1.0) {
            Op::Bin(Bin::Add, a, c, 0)
        } else if kc == Some(0.0) {
            Op::Bin(Bin::Mul, a, b, 0)
        } else {
            let (a, b) = match (self.negated_float(a), self.negated_float(b)) {
                (Some(x), Some(y)) => (x, y),
                (Some(x), None) => (x, self.f32((-kb?).to_bits())),
                (None, Some(y)) => (self.f32((-ka?).to_bits()), y),
                (None, None) => return None,
            };
            Op::Call(f, vec![code, a, b, c])
        };
        self.insts[i as usize].op = op;
        *changed = true;
        None
    }

    /// Whether the call's first two operands may be exchanged: a maximum, a minimum or a
    /// multiply-add of f32.
    pub(super) fn fast_call_commutes(&self, f: u32, args: &[V]) -> bool {
        let code = args.first().and_then(|&c| self.int_value(c));
        matches!(
            (self.funcs[f as usize].name.as_str(), args.len(), code),
            ("dx.op.binary.f32", 3, Some(FMAX | FMIN)) | ("dx.op.tertiary.f32", 4, Some(FMAD))
        )
    }

    /// The f32 that was rounded to the half in the low bits of `bits`, whose widening back is
    /// that f32 but for the rounding.
    fn rounded_source(&self, bits: V) -> Option<V> {
        let rounded = |v: V| self.dx_args(v, "legacyF32ToF16", 130)?.first().copied();
        let masked = match self.op_of_v(bits) {
            Some(&Op::Bin(Bin::And, a, b, _)) if self.int_k(b) == Some((32, 0xFFFF)) => a,
            Some(&Op::Bin(Bin::And, a, b, _)) if self.int_k(a) == Some((32, 0xFFFF)) => b,
            _ => bits,
        };
        let sixteen = |k: V| self.int_k(k) == Some((32, 16));
        match self.op_of_v(masked) {
            // The high half of a pair: what was shifted there, beside no more than a low half.
            Some(&Op::Bin(Bin::LShr, pair, k, _)) if sixteen(k) => {
                let high = |v: V| match self.op_of_v(v) {
                    Some(&Op::Bin(Bin::Shl, x, k, _)) if sixteen(k) => rounded(x),
                    _ => None,
                };
                match self.op_of_v(pair) {
                    Some(&Op::Bin(Bin::Or, a, b, _)) => {
                        let beside = |x: V, y: V| high(x).filter(|_| self.unsigned_max(y, 32, 6) <= 0xFFFF);
                        beside(a, b).or_else(|| beside(b, a))
                    }
                    _ => high(pair),
                }
            }
            Some(&Op::Bin(Bin::Or, a, b, _)) => {
                let beside = |x: V, y: V| rounded(x).filter(|_| self.low_bits_zero(y, 16, 6));
                beside(a, b).or_else(|| beside(b, a))
            }
            _ => rounded(masked),
        }
    }

    /// What the code holds of what the modes differ by (`crate::emit::float_counts`): the zero
    /// tests of legacy products (a choice of +0 where a factor is 0, else the product), the f32
    /// sums, differences and products, those marked for the host's compiler, and the multiply-adds.
    pub(crate) fn float_counts(&self) -> crate::emit::float_counts::FloatCounts {
        fn asks(m: &Module, v: V, depth: u32) -> bool {
            m.asked_zero(v).is_some()
                || matches!(m.op_of_v(v), Some(&Op::Bin(Bin::Or, a, b, _))
                    if depth > 0 && (asks(m, a, depth - 1) || asks(m, b, depth - 1)))
        }
        let guard = |i: u32| {
            matches!(self.insts[i as usize].op, Op::Select(c, zero, product)
                if self.float_bits(zero) == Some(0)
                    && matches!(self.op_of_v(product), Some(Op::Bin(Bin::Mul, ..)))
                    && asks(self, c, 4))
        };
        let mut n = crate::emit::float_counts::FloatCounts::default();
        for &i in self.blocks.iter().flat_map(|b| &b.body) {
            let inst = &self.insts[i as usize];
            match &inst.op {
                Op::Select(..) => n.zero_tests += u32::from(guard(i)),
                Op::Bin(Bin::Add | Bin::Sub | Bin::Mul, _, _, flags) if self.is_f32(inst.ty) => {
                    n.sums_and_products += 1;
                    n.fast += u32::from(*flags == fmf::FAST);
                }
                op => n.multiply_adds += u32::from(matches!(self.dx_call(op), Some(("tertiary.f32", FMAD, _)))),
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::run;
    use super::*;

    /// A program of one block that reads f32 inputs and stores f32 outputs by row.
    struct Program {
        m: Module,
        b: usize,
        f32t: Ty,
        input: V,
        output: V,
    }

    impl Program {
        fn new() -> Self {
            let mut m = Module { fast_math: true, ..Module::default() };
            let (void, i1, i32t, f32t) = (m.void(), m.int(1), m.int(32), m.float());
            m.func_ty(void, vec![i1]);
            let main = m.func_ty(void, vec![]);
            m.ptr(main);
            m.function("main", main, None, true);
            let input = m.func_ty(f32t, vec![i32t, i32t]);
            m.ptr(input);
            let input = m.function("dx.op.loadInput.f32", input, Some(Attr::ReadNone), false);
            // (the row the second operand, the value the fifth, as DXIL's)
            let output = m.func_ty(void, vec![i32t, i32t, i32t, i32t, f32t]);
            m.ptr(output);
            let output = m.function("dx.op.storeOutput.f32", output, Some(Attr::NoUnwind), false);
            let b = m.new_block();
            Program { m, b, f32t, input, output }
        }

        fn k(&mut self, x: f32) -> V {
            self.m.f32(x.to_bits())
        }

        fn read(&mut self, slot: u32) -> V {
            let (code, slot) = (self.m.i32(4), self.m.i32(slot));
            self.m.call(self.b, self.input, vec![code, slot])
        }

        fn dx(&mut self, suffix: &str, code: i64, args: &[V]) -> V {
            self.m.emit_dx_op(self.b, suffix, Attr::ReadNone, self.f32t, code as u32, args)
        }

        fn bin(&mut self, op: Bin, a: V, b: V) -> V {
            self.m.bin(self.b, op, a, b)
        }

        fn neg(&mut self, x: V) -> V {
            let zero = self.m.f32(0x8000_0000);
            self.bin(Bin::Sub, zero, x)
        }

        fn rcp(&mut self, x: V) -> V {
            let one = self.k(1.0);
            self.bin(Bin::SDiv, one, x)
        }

        fn is_zero(&mut self, x: V) -> V {
            let zero = self.k(0.0);
            self.m.cmp(self.b, pred::OEQ, x, zero)
        }

        /// `a == 0 || b == 0 ? 0 : a * b`.
        fn legacy(&mut self, a: V, b: V) -> V {
            let (za, zb) = (self.is_zero(a), self.is_zero(b));
            let either = self.bin(Bin::Or, za, zb);
            let product = self.bin(Bin::Mul, a, b);
            let zero = self.k(0.0);
            self.m.select(self.b, either, zero, product)
        }

        fn write(&mut self, row: u32, v: V) {
            let (code, row, zero) = (self.m.i32(5), self.m.i32(row), self.m.i32(0));
            self.m.call(self.b, self.output, vec![code, row, zero, zero, v]);
        }

        fn done(mut self) -> Module {
            self.m.terminate(self.b, Term::Ret);
            self.m
        }
    }

    fn at(v: V) -> usize {
        let V::Inst(i) = v else { panic!("no instruction") };
        i as usize
    }

    /// What the program stores, by row.
    fn stored(m: &Module, inputs: &[f32]) -> Vec<(u64, f32)> {
        let bits: Vec<u32> = inputs.iter().map(|x| x.to_bits()).collect();
        run(m, &bits)
            .into_iter()
            .filter(|(name, _)| name == "dx.op.storeOutput.f32")
            .map(|(_, a)| (a[1], f32::from_bits(a[4] as u32)))
            .collect()
    }

    fn placed(m: &Module) -> impl Iterator<Item = &Op> {
        m.blocks.iter().flat_map(|b| &b.body).map(|&i| &m.insts[i as usize].op)
    }

    fn compares(m: &Module) -> usize {
        placed(m).filter(|op| matches!(op, Op::Cmp(..))).count()
    }

    /// The flags the operation is written with, 0 where it is no longer one.
    fn flags(m: &Module, v: V) -> u8 {
        match m.insts[at(v)].op {
            Op::Bin(.., flags) => flags,
            _ => 0,
        }
    }

    #[test]
    fn an_infinity_is_made_by_a_quotient_a_logarithm_a_power_and_a_reciprocal_root() {
        let mut p = Program::new();
        let x = p.read(0);
        let made = [p.rcp(x), p.dx("unary.f32", LOG, &[x]), p.dx("unary.f32", EXP, &[x]), p.dx("unary.f32", RSQRT, &[x])];
        for v in made {
            assert!(p.m.may_be_non_finite(v, 0) && p.m.may_be_non_finite(v, 3), "{v:?}");
            // through a negation, an absolute value and a choice, as far as asked
            let negated = p.neg(v);
            let positive = p.dx("unary.f32", FABS, &[negated]);
            let zero = p.is_zero(x);
            let chosen = p.m.select(p.b, zero, x, positive);
            assert!(p.m.may_be_non_finite(chosen, 3));
            assert!(!p.m.may_be_non_finite(chosen, 2), "three steps away");
            // not through a sum: what it makes is supposed finite
            let sum = p.bin(Bin::Add, v, x);
            assert!(!p.m.may_be_non_finite(sum, 3));
        }
        assert!(!p.m.may_be_non_finite(x, 3), "what the program reads is supposed finite");
        let (infinity, one) = (p.k(f32::INFINITY), p.k(1.0));
        assert!(p.m.may_be_non_finite(infinity, 0) && !p.m.may_be_non_finite(one, 0));
    }

    #[test]
    fn a_bounded_operand_makes_no_infinity() {
        let mut p = Program::new();
        let x = p.read(0);
        let least = p.k(1e-6);
        let above = p.dx("binary.f32", FMAX, &[x, least]);
        let inside = p.dx("unary.f32", SATURATE, &[x]);
        let one = p.k(1.0);
        let shifted = p.bin(Bin::Add, inside, one);
        let square = p.bin(Bin::Mul, x, x);
        let raised = p.bin(Bin::Add, square, one);
        let below = p.neg(square);
        for v in [
            p.rcp(above),
            p.rcp(shifted),
            p.rcp(raised),
            p.dx("unary.f32", RSQRT, &[above]),
            p.dx("unary.f32", LOG, &[above]),
            p.dx("unary.f32", EXP, &[inside]),
            p.dx("unary.f32", EXP, &[below]),
        ] {
            assert!(!p.m.may_be_non_finite(v, 4), "{v:?}");
        }
        // A saturated value may be 0.
        let v = p.rcp(inside);
        assert!(p.m.may_be_non_finite(v, 4));
    }

    #[test]
    fn the_zero_test_goes_where_neither_factor_is_made_infinite_and_asks_the_other_where_one_is() {
        let mut p = Program::new();
        let (x, y) = (p.read(0), p.read(1));
        let (rx, ry) = (p.rcp(x), p.rcp(y));
        let numbers = p.legacy(x, y);
        let one_made = p.legacy(x, ry);
        let both_made = p.legacy(rx, ry);
        for (row, v) in [numbers, one_made, both_made].into_iter().enumerate() {
            p.write(row as u32, v);
        }
        let mut m = p.done();
        let before = stored(&m, &[0.0, 0.0]);
        assert!(m.simplify_fast_products());
        assert!(!m.simplify_fast_products(), "nothing is left to do");
        m.drop_dead();
        // One compare for `x * (1 / y)`, two for `(1 / x) * (1 / y)`.
        assert_eq!(compares(&m), 3);
        assert_eq!(m.float_counts().zero_tests, 2);
        // `0 * (1 / 0)` is still 0.
        assert_eq!(stored(&m, &[0.0, 0.0]), before);
        assert_eq!(before[1].1, 0.0);
        m.verify().unwrap();
    }

    #[test]
    fn what_the_position_and_a_test_for_a_nan_read_keeps_its_zero_test() {
        for (checked, strict) in [(false, false), (false, true), (true, false)] {
            let mut p = Program::new();
            let (x, y) = (p.read(0), p.read(1));
            let product = p.legacy(x, y);
            let sum = p.bin(Bin::Add, product, x);
            p.write(0, sum);
            if checked {
                let nan = p.m.cmp(p.b, pred::UNO, sum, sum);
                let (one, zero) = (p.k(1.0), p.k(0.0));
                let v = p.m.select(p.b, nan, one, zero);
                p.write(1, v);
            }
            let mut m = p.done();
            m.set_strict_outputs(if strict { vec![0] } else { vec![] });
            assert_eq!(m.simplify_fast_products(), !checked && !strict, "checked {checked}, strict {strict}");
        }
    }

    #[test]
    fn a_product_kept_for_a_class_test_elsewhere_is_the_plain_one() {
        let mut p = Program::new();
        let (x, y, z) = (p.read(0), p.read(1), p.read(2));
        let read_by_the_test = p.legacy(x, y);
        let beside_it = p.legacy(y, z);
        // The exponent field, all ones: an infinity or a NaN.
        let i32t = p.m.int(32);
        let bits = p.m.cast(p.b, Cast::Bitcast, read_by_the_test, i32t);
        let (k23, field) = (p.m.i32(23), p.m.i32(0xFF));
        let exponent = p.bin(Bin::LShr, bits, k23);
        let exponent = p.bin(Bin::And, exponent, field);
        let special = p.m.cmp(p.b, pred::EQ, exponent, field);
        let v = p.m.select(p.b, special, z, read_by_the_test);
        p.write(0, v);
        p.write(1, beside_it);
        for v in [read_by_the_test, beside_it] {
            p.m.note_class_product(v);
        }
        p.m.note_class_input(bits);
        let mut m = p.done();
        assert!(m.relax_class_products());
        assert_eq!(m.float_counts().zero_tests, 1);
        assert!(m.blocks[0].body.contains(&(at(read_by_the_test) as u32)));
        assert!(!m.blocks[0].body.contains(&(at(beside_it) as u32)));
        // Neither does the later pass take it.
        assert!(!m.simplify_fast_products());
        // The operations the test reads are not marked; the others are.
        let marked = m.mark_fast_ops();
        assert_eq!(marked, 1);
        m.verify().unwrap();
    }

    #[test]
    fn the_translations_own_test_for_a_nan_is_seen_in_a_floats_bits() {
        for (k, mask, seen) in [
            (0x7F80_0000u32, Some(0x7FFF_FFFF), true),
            (0x7F7F_FFFF, None, true),
            (0xFF80_0000, None, true),
            (0xFFFF_FFFF, None, false),
            (0x3F80_0000, Some(0x7FFF_FFFF), false),
        ] {
            let mut p = Program::new();
            let (x, y) = (p.read(0), p.read(1));
            let sum = p.bin(Bin::Add, x, y);
            let i32t = p.m.int(32);
            let mut bits = p.m.cast(p.b, Cast::Bitcast, sum, i32t);
            if let Some(mask) = mask {
                let mask = p.m.i32(mask);
                bits = p.bin(Bin::And, bits, mask);
            }
            let k_v = p.m.i32(k);
            let test = p.m.cmp(p.b, pred::IUGT, bits, k_v);
            let v = p.m.select(p.b, test, x, sum);
            p.write(0, v);
            let mut m = p.done();
            assert_eq!(m.mark_fast_ops(), u32::from(!seen), "{k:#010x}");
        }
    }

    #[test]
    fn the_position_stays_as_written_and_the_shading_is_fused_and_marked() {
        let mut p = Program::new();
        let (x, y, z) = (p.read(0), p.read(1), p.read(2));
        let product = p.bin(Bin::Mul, x, y);
        let position = p.bin(Bin::Add, product, z);
        let shade = p.bin(Bin::Mul, y, z);
        let shade = p.bin(Bin::Add, shade, x);
        let bright = p.bin(Bin::Mul, shade, x);
        p.write(0, position);
        p.write(1, bright);
        let mut m = p.done();
        m.set_strict_outputs(vec![0]);
        assert!(m.contract_multiply_adds());
        assert!(matches!(m.insts[at(position)].op, Op::Bin(Bin::Add, a, ..) if a == product));
        assert!(m.dx_args(shade, "tertiary.f32", FMAD).is_some());
        m.drop_dead();
        m.mark_fast_ops();
        assert_eq!((flags(&m, product), flags(&m, position)), (0, 0));
        assert_eq!(flags(&m, bright), fmf::FAST);
        m.verify().unwrap();
    }

    #[test]
    fn a_product_read_twice_or_in_another_block_is_not_fused() {
        let mut p = Program::new();
        let (x, y, z) = (p.read(0), p.read(1), p.read(2));
        let twice = p.bin(Bin::Mul, x, y);
        let (a, b) = (p.bin(Bin::Add, twice, z), p.bin(Bin::Add, twice, x));
        p.write(0, a);
        p.write(1, b);
        assert!(!p.done().contract_multiply_adds());
        // Of a difference: with a constant, on either side.
        let mut p = Program::new();
        let (x, y, z) = (p.read(0), p.read(1), p.read(2));
        let (two, half) = (p.k(2.0), p.k(0.5));
        let left = p.bin(Bin::Mul, x, y);
        let left = p.bin(Bin::Sub, left, two);
        let right = p.bin(Bin::Mul, y, half);
        let right = p.bin(Bin::Sub, z, right);
        let neither = p.bin(Bin::Mul, x, z);
        let neither = p.bin(Bin::Sub, neither, y);
        for (row, v) in [left, right, neither].into_iter().enumerate() {
            p.write(row as u32, v);
        }
        let mut m = p.done();
        let before = stored(&m, &[3.0, 5.0, 7.0]);
        assert!(m.contract_multiply_adds());
        assert!(m.dx_args(left, "tertiary.f32", FMAD).is_some() && m.dx_args(right, "tertiary.f32", FMAD).is_some());
        assert!(matches!(m.insts[at(neither)].op, Op::Bin(Bin::Sub, ..)));
        assert_eq!(stored(&m, &[3.0, 5.0, 7.0]), before);
        m.verify().unwrap();
    }

    #[test]
    fn quotients_negations_exact_code_and_what_follows_an_infinity_are_not_marked() {
        let mut p = Program::new();
        let (x, y) = (p.read(0), p.read(1));
        let inverse = p.rcp(x);
        let after = p.bin(Bin::Mul, inverse, y);
        let negation = p.neg(y);
        let plain = p.bin(Bin::Add, x, y);
        let first = p.m.instruction_count();
        let own = p.bin(Bin::Mul, x, y);
        p.m.keep_exact_from(first);
        for (row, v) in [inverse, after, negation, plain, own].into_iter().enumerate() {
            p.write(row as u32, v);
        }
        let mut m = p.done();
        assert_eq!(m.mark_fast_ops(), 1);
        assert_eq!(flags(&m, plain), fmf::FAST);
        for v in [inverse, after, negation, own] {
            assert_eq!(flags(&m, v), 0, "{v:?}");
        }
        // Nor is the translation's own code simplified.
        let mut p = Program::new();
        let (x, one) = (p.read(0), p.k(1.0));
        let first = p.m.instruction_count();
        let own = p.bin(Bin::Mul, x, one);
        p.m.keep_exact_from(first);
        let titles = p.bin(Bin::Mul, x, one);
        p.write(0, own);
        p.write(1, titles);
        let mut m = p.done();
        let mut changed = false;
        assert!(m.simplify_fast_float(at(own) as u32, &mut changed).is_err());
        assert_eq!(m.simplify_fast_float(at(titles) as u32, &mut changed), Ok(Some(x)));
    }

    #[test]
    fn a_null_vector_is_normalised_to_a_null_one_without_a_zero_test() {
        let mut p = Program::new();
        let v = [p.read(0), p.read(1), p.read(2)];
        let squares = v.map(|x| p.bin(Bin::Mul, x, x));
        let dot = p.bin(Bin::Add, squares[0], squares[1]);
        let dot = p.bin(Bin::Add, dot, squares[2]);
        let inverse = p.dx("unary.f32", RSQRT, &[dot]);
        for (row, x) in v.into_iter().enumerate() {
            let x = p.legacy(x, inverse);
            p.write(row as u32, x);
        }
        let mut m = p.done();
        let cases = [[0.0, 0.0, 0.0], [3.0, 0.0, -4.0]];
        let before = cases.map(|c| stored(&m, &c));
        assert!(m.simplify_fast_products());
        m.drop_dead();
        assert_eq!(compares(&m), 0);
        assert_eq!(cases.map(|c| stored(&m, &c)), before);
        assert_eq!(before[0], [(0, 0.0), (1, 0.0), (2, 0.0)]);
        m.verify().unwrap();
        // Read by a sum, the reciprocal length keeps its infinity.
        let mut p = Program::new();
        let x = p.read(0);
        let dot = p.bin(Bin::Mul, x, x);
        let inverse = p.dx("unary.f32", RSQRT, &[dot]);
        let scaled = p.legacy(x, inverse);
        let sum = p.bin(Bin::Add, inverse, scaled);
        p.write(0, sum);
        let mut m = p.done();
        m.simplify_fast_products();
        m.drop_dead();
        assert_eq!(compares(&m), 1);
    }

    #[test]
    fn numbers_fold_as_numbers() {
        let mut p = Program::new();
        let x = p.read(0);
        let (zero, one, four, two) = (p.k(0.0), p.k(1.0), p.k(4.0), p.k(2.0));
        let sum = p.bin(Bin::Add, x, zero);
        let same = p.bin(Bin::Mul, sum, one);
        let quarter = p.bin(Bin::SDiv, same, four);
        let eight = p.bin(Bin::Mul, two, four);
        let shifted = p.dx("tertiary.f32", FMAD, &[quarter, one, eight]);
        let negated = p.neg(x);
        let turned = p.bin(Bin::Mul, negated, two);
        let nothing = p.bin(Bin::Mul, x, zero);
        // (read twice, the quarter stays a product of its own)
        for (row, v) in [shifted, turned, nothing, quarter].into_iter().enumerate() {
            p.write(row as u32, v);
        }
        let mut m = p.done();
        crate::emit::passes::with_fast_math(crate::emit::passes::FastMath::Full, || m.optimise(DEAD | FOLD | REUSE));
        let quotient = &m.insts[at(quarter)].op;
        assert!(matches!(quotient, Op::Bin(Bin::Mul, a, k, _) if *a == x && m.float_k(*k) == Some(0.25)), "{quotient:?}");
        let sum = &m.insts[at(shifted)].op;
        assert!(matches!(sum, Op::Bin(Bin::Add, _, k, _) if m.float_k(*k) == Some(8.0)), "{sum:?}");
        let turned = &m.insts[at(turned)].op;
        assert!(matches!(turned, Op::Bin(Bin::Mul, a, k, _) if *a == x && m.float_k(*k) == Some(-2.0)), "{turned:?}");
        assert_eq!(stored(&m, &[12.0]), [(0, 11.0), (1, -24.0), (2, 0.0), (3, 3.0)]);
        m.verify().unwrap();
    }

    #[test]
    fn clamps_fold_to_a_saturation_and_no_other_clamp_does() {
        let mut p = Program::new();
        let x = p.read(0);
        let (zero, one, half, minus) = (p.k(0.0), p.k(1.0), p.k(0.5), p.k(-2.0));
        // The median of x, 0 and 1 as four extrema.
        let (lo, hi) = (p.dx("binary.f32", FMIN, &[x, zero]), p.dx("binary.f32", FMAX, &[x, zero]));
        let top = p.dx("binary.f32", FMIN, &[hi, one]);
        let median = p.dx("binary.f32", FMAX, &[lo, top]);
        let saturated = p.dx("unary.f32", SATURATE, &[x]);
        let bounded = p.dx("binary.f32", FMAX, &[minus, saturated]);
        let halved = p.dx("binary.f32", FMIN, &[saturated, half]);
        let negated = p.neg(x);
        let size = p.dx("unary.f32", FABS, &[negated]);
        for (row, v) in [median, bounded, halved, size].into_iter().enumerate() {
            p.write(row as u32, v);
        }
        let mut m = p.done();
        crate::emit::passes::with_fast_math(crate::emit::passes::FastMath::Full, || m.optimise(DEAD | FOLD | REUSE));
        let count = |name: &str| {
            placed(&m).filter(|op| matches!(op, Op::Call(f, _) if m.funcs[*f as usize].name == name)).count()
        };
        // One saturation for the median and the one written, one minimum, one absolute value.
        assert_eq!((count("dx.op.unary.f32"), count("dx.op.binary.f32")), (2, 1));
        assert_eq!(m.unary_f32(size, FABS), Some(x));
        for v in [-3.0f32, 0.25, 0.75, 9.0] {
            let c = v.clamp(0.0, 1.0);
            assert_eq!(stored(&m, &[v]), [(0, c), (1, c), (2, c.min(0.5)), (3, v.abs())], "{v}");
        }
        m.verify().unwrap();
    }

    #[test]
    fn a_half_widened_back_is_the_number_it_was_rounded_from() {
        let mut p = Program::new();
        let (x, y) = (p.read(0), p.read(1));
        let i32t = p.m.int(32);
        let narrow = |p: &mut Program, x: V| p.m.emit_dx_op(p.b, "legacyF32ToF16", Attr::ReadNone, i32t, 130, &[x]);
        let widen = |p: &mut Program, h: V| p.dx("legacyF16ToF32", 131, &[h]);
        let (low, high) = (narrow(&mut p, x), narrow(&mut p, y));
        let (sixteen, mask) = (p.m.i32(16), p.m.i32(0xFFFF));
        let shifted = p.bin(Bin::Shl, high, sixteen);
        let low_half = p.bin(Bin::And, low, mask);
        let pair = p.bin(Bin::Or, low_half, shifted);
        let upper = p.bin(Bin::LShr, pair, sixteen);
        let fifteen = p.m.i32(15);
        let wrong = p.bin(Bin::LShr, pair, fifteen);
        let halves = [low, upper, wrong].map(|h| widen(&mut p, h));
        for (row, v) in halves.into_iter().enumerate() {
            p.write(row as u32, v);
        }
        let mut m = p.done();
        let mut changed = false;
        let known = halves.map(|h| m.simplify_fast_float(at(h) as u32, &mut changed));
        assert_eq!(known, [Ok(Some(x)), Ok(Some(y)), Err(())]);
    }

    #[test]
    fn sums_and_products_the_other_way_round_are_one_with_fast_maths_only() {
        for fast in [false, true] {
            let mut p = Program::new();
            let (x, y) = (p.read(0), p.read(1));
            let (xy, yx) = (p.bin(Bin::Mul, x, y), p.bin(Bin::Mul, y, x));
            let (most, same) = (p.dx("binary.f32", FMAX, &[x, y]), p.dx("binary.f32", FMAX, &[y, x]));
            for (row, v) in [xy, yx, most, same].into_iter().enumerate() {
                p.write(row as u32, v);
            }
            let mut m = p.done();
            let mode = if fast { crate::emit::passes::FastMath::Full } else { crate::emit::passes::FastMath::Exact };
            crate::emit::passes::with_fast_math(mode, || m.optimise(REUSE));
            let n = placed(&m).filter(|op| matches!(op, Op::Bin(..) | Op::Call(..))).count();
            // (two reads and four stores beside them)
            assert_eq!(n, if fast { 8 } else { 10 });
        }
    }
}
