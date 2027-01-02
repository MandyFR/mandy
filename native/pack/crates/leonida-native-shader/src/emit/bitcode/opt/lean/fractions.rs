//! The fraction of a number that is not below nought is below one, whoever takes it.
//!
//! The console's never gives one. A card's can, of a number so little below nought that nothing of it is left beside the whole number under it: so each is
//! compared with one, and the greatest number under one put in its place (`lower.rs`, `fract`). Of a number from nought up the fraction is what stands behind
//! the point, exactly, and there both go. A pixel's place on the screen is such a number, and so are the sums and products the game's noise makes of it.

use super::*;

impl Module {
    /// Whether anything changed.
    pub(super) fn lean_plain_fractions(&mut self) -> bool {
        let mut repl = vec![None; self.insts.len()];
        for &i in self.blocks.iter().flat_map(|b| &b.body) {
            if let Op::Select(c, _, fraction) = self.insts[i as usize].op
                && let Some(&Op::Cmp(pred::OGE, compared, one)) = self.lean_op_of(c)
                && compared == fraction
                && self.lean_f32_value(one) == Some(1.0)
                && let Some(of) = self.lean_unary_arg(fraction, "dx.op.unary.f32", 22)
                && self.lean_never_below(of, 8)
            {
                repl[i as usize] = Some(fraction);
            }
        }
        let any = repl.iter().any(Option::is_some);
        if any {
            self.lean_rewrite_values(&repl);
        }
        any
    }

    /// Whether the float `v` is nought or more, without an end too, or is none.
    fn lean_never_below(&self, v: V, depth: u32) -> bool {
        if let Some(x) = self.lean_f32_value(v) {
            return x >= 0.0;
        }
        let (V::Inst(i), Some(depth)) = (v, depth.checked_sub(1)) else { return false };
        let of = |v: V| self.lean_never_below(v, depth);
        match &self.insts[i as usize].op {
            Op::Cast(Cast::UiToFp, _) => true,
            Op::Bin(Bin::Mul, a, b) => a == b || of(*a) && of(*b),
            Op::Bin(Bin::Add, a, b) | Op::Select(_, a, b) => of(*a) && of(*b),
            Op::Call(f, args) => match (self.funcs[*f as usize].name.as_str(), &args[..]) {
                ("dx.op.unary.f32", &[code, x]) => match self.int_value(code) {
                    // (Without its sign, kept in 0 to 1, a power of two, a fraction, a root and one over it; then what is rounded.)
                    Some(6 | 7 | 21 | 22 | 24 | 25) => true,
                    Some(26..=29) => of(x),
                    _ => false,
                },
                // (The greater or the less of two, of which one may be none.)
                ("dx.op.binary.f32", &[code, a, b]) if matches!(self.int_value(code), Some(35 | 36)) => of(a) && of(b),
                ("dx.op.tertiary.f32", &[code, a, b, c]) if self.int_value(code) == Some(46) => (a == b || of(a) && of(b)) && of(c),
                // (Across and down, in pixels.)
                ("dx.op.loadInput.f32", &[_, element, _, column, _]) => {
                    self.place.is_some() && self.int_value(element) == self.place && matches!(self.int_value(column), Some(0 | 1))
                }
                _ => false,
            },
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
