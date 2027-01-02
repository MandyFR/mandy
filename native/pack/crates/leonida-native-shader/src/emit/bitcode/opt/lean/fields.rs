//! Bits of a word are taken of it once, whatever shifts, masks and joins lie in between.
//!
//! The console's programs put numbers of a few bits together in one register, in the form that its export or its next instruction wants, and take them
//! apart again further on: a triangle's three corners come out of memory in seven bits each, are laid out in ten, and are read out of that. Each of them
//! is then one shift and one mask of the word that was read.
//!
//! All of it is of whole numbers and exact.

use super::super::super::map_operands;
use super::*;

/// So many instructions are looked through at the most, one behind the other.
const DEEP: u32 = 8;

/// A number whose bit `p` is that of `of` at `p + by` where `mask` has it, and else 0.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Field {
    of: V,
    by: i32,
    mask: u32,
}

/// `x` moved down by so many bits, or up where that is below 0.
fn moved(x: u32, by: i32) -> u32 {
    match by {
        0..=31 => x >> by,
        -31..0 => x << -by,
        _ => 0,
    }
}

impl Module {
    fn lean_word(&self, v: V) -> Option<u32> {
        self.lean_int_k(v).filter(|k| k.0 == 32).map(|k| k.1 as u32)
    }

    /// The bits that `v`, a word, can have.
    fn lean_possible_bits(&self, v: V, depth: u32) -> u32 {
        if let Some(k) = self.lean_word(v) {
            return k;
        }
        let (Some(op), Some(depth)) = (self.lean_op_of(v), depth.checked_sub(1)) else { return u32::MAX };
        let of = |v: V| self.lean_possible_bits(v, depth);
        let by = |v: V| self.lean_word(v).filter(|&k| k < 32).map(|k| k as i32);
        match *op {
            Op::Bin(Bin::And, a, b) => match of(a) {
                0 => 0,
                bits => bits & of(b),
            },
            Op::Bin(Bin::Or | Bin::Xor, a, b) | Op::Select(_, a, b) => match of(a) {
                u32::MAX => u32::MAX,
                bits => bits | of(b),
            },
            Op::Bin(Bin::LShr, a, b) => by(b).map_or(u32::MAX, |k| moved(of(a), k)),
            Op::Bin(Bin::Shl, a, b) => by(b).map_or(u32::MAX, |k| moved(of(a), -k)),
            _ => u32::MAX.checked_shr((self.lean_unsigned_max(v, 32, 3) as u32).leading_zeros()).unwrap_or(0),
        }
    }

    /// Whether `v` is the upper half of a product of two words.
    fn lean_is_upper_half(&self, v: V) -> bool {
        if let Some(&Op::Cast(Cast::Trunc, half)) = self.lean_op_of(v)
            && let Some(&Op::Bin(Bin::LShr, product, by)) = self.lean_op_of(half)
        {
            self.lean_int_k(by) == Some((64, 32)) && matches!(self.lean_op_of(product), Some(Op::Bin(Bin::Mul, ..)))
        } else {
            false
        }
    }

    /// The bits `want` of `v` moved down by `by`, as bits of what is furthest back, and how many instructions lie in between.
    fn lean_field(&self, v: V, by: i32, want: u32, depth: u32) -> (Field, u32) {
        let mask = want & moved(self.lean_possible_bits(v, 3), by);
        let here = (Field { of: v, by, mask }, 0);
        let (Some(&Op::Bin(op, a, b)), Some(depth)) = (self.lean_op_of(v), depth.checked_sub(1)) else { return here };
        if mask == 0 || self.lean_int_bits(self.type_of(v)) != Some(32) {
            return here;
        }
        let (ka, kb) = (self.lean_word(a), self.lean_word(b));
        let (found, more) = match (op, ka, kb) {
            (Bin::And, _, Some(k)) => self.lean_field(a, by, mask & moved(k, by), depth),
            (Bin::And, Some(k), _) => self.lean_field(b, by, mask & moved(k, by), depth),
            // (The upper half of a product moved down is a division by a constant, which `forms.rs` makes of it: then nobody is to ask for that half.)
            (Bin::LShr, _, Some(k @ 0..=31)) if !self.lean_is_upper_half(a) => self.lean_field(a, by + k as i32, mask, depth),
            (Bin::Shl, _, Some(k @ 0..=31)) => self.lean_field(a, by - k as i32, mask, depth),
            // (A sum without a carry is a join.)
            (Bin::Or | Bin::Xor | Bin::Add, ..) if op != Bin::Add || self.lean_possible_bits(a, 4) & self.lean_possible_bits(b, 4) == 0 => {
                let (x, first) = self.lean_field(a, by, mask, depth);
                let (y, second) = self.lean_field(b, by, mask, depth);
                if y.mask == 0 {
                    (x, first)
                } else if x.mask == 0 {
                    (y, second)
                } else if (x.of, x.by) == (y.of, y.by) && ka.is_none() && (op == Bin::Or || x.mask & y.mask == 0) {
                    (Field { mask: x.mask | y.mask, ..x }, first + second)
                } else {
                    // (Of two places: what it can have is known all the same.)
                    return (Field { mask: x.mask | y.mask, ..here.0 }, 0);
                }
            }
            _ => return here,
        };
        (found, more + 1)
    }

    /// How many instructions nobody reads any more once `v` has one reader less.
    fn lean_goes_with(&self, v: V, uses: &[u32], depth: u32) -> u32 {
        let (V::Inst(i), Some(depth)) = (v, depth.checked_sub(1)) else { return 0 };
        let op = &self.insts[i as usize].op;
        // (One made in this walk is not counted yet.)
        if uses.get(i as usize) != Some(&1) || !matches!(op, Op::Bin(..)) {
            return 0;
        }
        let mut all = 1;
        for_each_operand(op, |v| all += self.lean_goes_with(v, uses, depth));
        all
    }

    /// Whether anything changed.
    pub(super) fn lean_take_fields_once(&mut self) -> bool {
        let uses = self.lean_instruction_uses();
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut changed = false;
        for b in 0..self.blocks.len() {
            let body = std::mem::take(&mut self.blocks[b].body);
            for i in body {
                if let Some(v) = self.lean_take_field(b, i, &uses, &mut changed) {
                    repl[i as usize] = Some(v);
                }
                self.blocks[b].body.push(i);
            }
        }
        if repl.iter().any(Option::is_some) {
            repl.resize(self.insts.len(), None);
            self.lean_rewrite_values(&repl);
            changed = true;
        }
        changed
    }

    /// Whether bits of a choice compare one way for each side of it: for a number that is there, and for one of too few bits. What is asked is then the choice.
    fn lean_compare_field(&self, p: u8, x: V, with: V) -> Option<(V, bool, bool)> {
        let k = self.lean_word(with)?;
        let (f, _) = self.lean_field(x, 0, u32::MAX, DEEP);
        let &Op::Select(c, yes, no) = self.lean_op_of(f.of)? else { return None };
        let side = |v: V| match self.lean_word(v) {
            Some(x) => Some(integer_compare(p, (moved(x, f.by) & f.mask).into(), k.into(), 32)),
            None => {
                // (It is no more than all of its bits.)
                let most = self.lean_field(v, f.by, f.mask, DEEP).0.mask;
                let ends = [0, most].map(|x| integer_compare(p, x.into(), k.into(), 32));
                let between = matches!(p, pred::EQ | pred::NE) && k <= most || most > i32::MAX as u32 && p > pred::IULE;
                (ends[0] == ends[1] && !between).then_some(ends[0])
            }
        };
        Some((c, side(yes)?, side(no)?))
    }

    /// Below a choice by `c`, bits of another choice by the same `c` are bits of what that gives on this side (`holds`). Only where nobody else reads them.
    fn lean_same_choice_below(&mut self, c: V, holds: bool, side: V, uses: &[u32]) -> bool {
        let mut at = side;
        for _ in 0..DEEP {
            let V::Inst(i) = at else { return false };
            let Op::Bin(Bin::And | Bin::LShr | Bin::Shl, a, k) = self.insts[i as usize].op else { return false };
            if uses.get(i as usize) != Some(&1) {
                return false;
            }
            let of = if self.lean_word(k).is_some() { a } else { k };
            if let Some(&Op::Select(d, yes, no)) = self.lean_op_of(of)
                && d == c
            {
                let is = if holds { yes } else { no };
                map_operands(&mut self.insts[i as usize].op, |v| if *v == of { *v = is });
                return true;
            }
            at = of;
        }
        false
    }

    /// Makes `i`, which comes next in block `b`, of fewer instructions, or says what it is.
    fn lean_take_field(&mut self, b: usize, i: u32, uses: &[u32], changed: &mut bool) -> Option<V> {
        let (v, ty) = (V::Inst(i), self.insts[i as usize].ty);
        match self.insts[i as usize].op {
            Op::Cmp(p, x, with) if p >= pred::EQ => {
                return match self.lean_compare_field(p, x, with)? {
                    (_, yes, no) if yes == no => Some(self.bool(yes)),
                    (c, true, _) => Some(c),
                    (c, ..) => {
                        let one = self.bool(true);
                        self.insts[i as usize].op = Op::Bin(Bin::Xor, c, one);
                        *changed = true;
                        None
                    }
                };
            }
            Op::Select(c, yes, no) => {
                *changed |= self.lean_same_choice_below(c, true, yes, uses) | self.lean_same_choice_below(c, false, no, uses);
                return None;
            }
            _ => {}
        }
        // (Of what becomes a float again only the lower half is read.)
        if let Some(x) = self.lean_unary_arg(v, "dx.op.legacyF16ToF32", 131) {
            let (f, n) = self.lean_field(x, 0, 0xFFFF, DEEP);
            if n > 0 && f.by == 0 && f.mask != 0 && self.lean_possible_bits(f.of, 4) & 0xFFFF & !f.mask == 0 {
                let Op::Call(_, args) = &mut self.insts[i as usize].op else { unreachable!("a call") };
                args[1] = f.of;
                *changed = true;
            }
            return None;
        }
        let Op::Bin(Bin::And | Bin::Or | Bin::Xor | Bin::Add | Bin::Shl | Bin::LShr, a, c) = self.insts[i as usize].op else { return None };
        if self.lean_int_bits(ty) != Some(32) {
            return None;
        }
        let (f, n) = self.lean_field(v, 0, u32::MAX, DEEP);
        if f.mask == 0 {
            return Some(self.i32(0));
        }
        if n == 0 {
            return None;
        }
        if let Some(k) = self.lean_word(f.of) {
            return Some(self.i32(moved(k, f.by) & f.mask));
        }
        let masks = moved(self.lean_possible_bits(f.of, 4), f.by) & !f.mask != 0;
        let shift = (f.by != 0).then(|| (if f.by > 0 { Bin::LShr } else { Bin::Shl }, self.i32(f.by.unsigned_abs())));
        let op = match (shift, masks) {
            (None, false) => return Some(f.of),
            (None, true) if n > 1 => Op::Bin(Bin::And, f.of, self.i32(f.mask)),
            (Some((op, k)), false) if n > 1 => Op::Bin(op, f.of, k),
            // (One that is made for it, for at least one that goes: of three fields of one word, none sees that word go before the other two have let it.)
            (Some((op, k)), true) if n > 2 && self.lean_goes_with(a, uses, DEEP) + self.lean_goes_with(c, uses, DEEP) > 0 => {
                let shifted = self.push(b, ty, Op::Bin(op, f.of, k));
                Op::Bin(Bin::And, shifted, self.i32(f.mask))
            }
            _ => return None,
        };
        self.insts[i as usize].op = op;
        *changed = true;
        None
    }
}

#[cfg(test)]
mod tests;
