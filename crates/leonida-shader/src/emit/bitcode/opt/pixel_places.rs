//! The place of a pixel's words as the title counts it in floats (`emit::raw_reflections`,
//! `count_places_whole`), told from any other product.

use super::{Bin, Cast, Module, Op, V};

impl Module {
    /// Of a float `v` that is `words * (width * float(row) + float(column))`: the whole number of
    /// words, and the sum. `None` where it is anything else. In the lanes `guard` holds for alone: what the
    /// others keep of a register is looked past.
    pub(crate) fn float_place(&self, v: V, guard: Option<V>) -> Option<(u32, V)> {
        let op = |v: V| match v {
            V::Inst(i) => Some(&self.insts[i as usize].op),
            _ => None,
        };
        // (Registers hold bits: a float goes through an integer and back.)
        let bare = |mut v: V| {
            loop {
                v = match op(v) {
                    Some(&Op::Cast(Cast::Bitcast, of)) => of,
                    Some(&Op::Select(lanes, of, _)) if Some(lanes) == guard => of,
                    _ => return v,
                };
            }
        };
        let whole = |v: V| matches!(op(bare(v)), Some(Op::Cast(Cast::UiToFp, _)));
        let product = |v: V| {
            let mut v = bare(v);
            // The console's product is 0 where a factor is.
            if let Some(&Op::Select(_, zero, of)) = op(v)
                && self.float_k(zero) == Some(0.0)
            {
                v = bare(of);
            }
            match op(v) {
                Some(&Op::Bin(Bin::Mul, a, b, _)) => Some((a, b)),
                _ => None,
            }
        };
        let (a, b) = product(v)?;
        let (words, sum) = self.float_k(a).map(|k| (k, b)).or_else(|| self.float_k(b).map(|k| (k, a)))?;
        if words.fract() != 0.0 || !(2.0..=64.0).contains(&words) {
            return None;
        }
        let place = match op(bare(sum))? {
            &Op::Bin(Bin::Add, a, b, _) => {
                let row = |v: V| product(v).is_some_and(|(width, y)| whole(width) || whole(y));
                (whole(b) && row(a)) || (whole(a) && row(b))
            }
            Op::Call(f, args) => match (self.funcs[*f as usize].name.as_str(), &args[..]) {
                ("dx.op.tertiary.f32", &[opcode, width, y, x]) => {
                    const FMAD: u64 = 46;
                    self.int_k(opcode)?.1 == FMAD && whole(x) && (whole(width) || whole(y))
                }
                _ => false,
            },
            _ => false,
        };
        place.then_some((words as u32, sum))
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Attr, Ty, pred};
    use super::*;
    use crate::emit::shader::Shader;

    /// A program with a picture's width, a row and a column, whole numbers all three, and a float
    /// that never was one.
    struct Kit {
        s: Shader,
        whole: [V; 3],
        loose: V,
    }

    fn kit() -> Kit {
        let mut s = Shader::new(true);
        let (entry, i32t, f32t) = (s.entry, s.t.i32, s.t.f32);
        let (zero, undef) = (s.m.i32(0), s.m.undef(i32t));
        let mut input = |c: u8, name: &str, ty: Ty| {
            let (col, id) = (s.m.i8(c), s.m.i32(0));
            s.op(entry, name, Attr::ReadNone, ty, 4, &[id, zero, col, undef])
        };
        let whole = [0, 1, 2].map(|c| input(c, "loadInput.i32", i32t));
        let loose = input(3, "loadInput.f32", f32t);
        Kit { s, whole, loose }
    }

    impl Kit {
        fn k(&mut self, x: f32) -> V {
            self.s.m.f32(x.to_bits())
        }

        fn floats(&mut self) -> [V; 3] {
            let (b, to) = (self.s.entry, self.s.t.f32);
            self.whole.map(|v| self.s.m.cast(b, Cast::UiToFp, v, to))
        }

        fn bin(&mut self, op: Bin, a: V, b: V) -> V {
            self.s.m.bin(self.s.entry, op, a, b)
        }

        /// The console's product: 0 where a factor is.
        fn legacy(&mut self, a: V, b: V) -> V {
            let zero = self.k(0.0);
            let none = self.s.m.cmp(self.s.entry, pred::OEQ, a, zero);
            let m = self.bin(Bin::Mul, a, b);
            self.s.m.select(self.s.entry, none, zero, m)
        }

        fn through_bits(&mut self, v: V) -> V {
            let (b, i, f) = (self.s.entry, self.s.t.i32, self.s.t.f32);
            let bits = self.s.m.cast(b, Cast::Bitcast, v, i);
            self.s.m.cast(b, Cast::Bitcast, bits, f)
        }
    }

    #[test]
    fn a_pixel_s_place_is_known_however_the_title_writes_it() {
        for (legacy, bits, swapped, mad) in (0..16).map(|n| (n & 1 != 0, n & 2 != 0, n & 4 != 0, n & 8 != 0)) {
            let mut t = kit();
            let [w, y, x] = t.floats();
            let sum = if mad {
                let (entry, f32t) = (t.s.entry, t.s.t.f32);
                t.s.op(entry, "tertiary.f32", Attr::ReadNone, f32t, 46, &[w, y, x])
            } else {
                let row = if legacy { t.legacy(w, y) } else { t.bin(Bin::Mul, w, y) };
                let row = if bits { t.through_bits(row) } else { row };
                if swapped { t.bin(Bin::Add, x, row) } else { t.bin(Bin::Add, row, x) }
            };
            let three = t.k(3.0);
            let place = match (swapped, legacy) {
                (true, _) => t.bin(Bin::Mul, sum, three),
                (_, true) => t.legacy(sum, three),
                _ => t.bin(Bin::Mul, three, sum),
            };
            let place = if bits { t.through_bits(place) } else { place };
            assert_eq!(t.s.m.float_place(place, None), Some((3, sum)), "legacy {legacy} bits {bits} swapped {swapped} mad {mad}");
        }
    }

    /// A register written in some lanes alone keeps its old value in the others.
    #[test]
    fn a_place_counted_in_some_lanes_is_known_in_those() {
        let mut t = kit();
        let ([w, y, x], loose) = (t.floats(), t.loose);
        let zero = t.k(0.0);
        let [ours, others] = [pred::OEQ, pred::OGE].map(|p| t.s.m.cmp(t.s.entry, p, loose, zero));
        let row = t.bin(Bin::Mul, w, y);
        let sum = t.bin(Bin::Add, row, x);
        let kept = t.s.m.select(t.s.entry, ours, sum, x);
        let kept = t.through_bits(kept);
        let three = t.k(3.0);
        let place = t.bin(Bin::Mul, three, kept);
        let place = t.s.m.select(t.s.entry, ours, place, kept);
        assert_eq!(t.s.m.float_place(place, Some(ours)), Some((3, kept)));
        assert_eq!(t.s.m.float_place(place, Some(others)), None);
        assert_eq!(t.s.m.float_place(place, None), None);
    }

    #[test]
    fn a_product_that_is_no_pixel_s_place_stays_a_float() {
        let mut t = kit();
        let ([w, y, x], loose) = (t.floats(), t.loose);
        let row = t.bin(Bin::Mul, w, y);
        let sum = t.bin(Bin::Add, row, x);
        // A factor that is not whole, or none.
        for k in [0.5, 1.0, 3.5, 65.0, -3.0, f32::NAN] {
            let factor = t.k(k);
            let place = t.bin(Bin::Mul, factor, sum);
            assert_eq!(t.s.m.float_place(place, None), None, "{k}");
        }
        let three = t.k(3.0);
        // Two numbers added, a column that never was whole, a product of two that never were.
        let flat = t.bin(Bin::Add, y, x);
        let open = t.bin(Bin::Add, row, loose);
        let area = t.bin(Bin::Mul, loose, loose);
        let area = t.bin(Bin::Add, area, x);
        for (what, sum) in [("flat", flat), ("open", open), ("area", area), ("row", row), ("x", x)] {
            let place = t.bin(Bin::Mul, three, sum);
            assert_eq!(t.s.m.float_place(place, None), None, "{what}");
        }
        assert_eq!(t.s.m.float_place(sum, None), None, "without its factor");
    }
}
