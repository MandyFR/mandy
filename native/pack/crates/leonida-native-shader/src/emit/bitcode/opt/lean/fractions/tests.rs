//! Which fractions are compared with one no more; and that those never come to it.

use super::*;
use crate::emit::shader::Shader;

struct Floats {
    s: Shader,
}

impl Floats {
    fn k(&mut self, x: f32) -> V {
        self.s.m.f32(x.to_bits())
    }

    fn call(&mut self, name: &str, code: u32, args: &[V]) -> V {
        let (b, f32t) = (self.s.entry, self.s.t.f32);
        self.s.op(b, name, Attr::ReadNone, f32t, code, args)
    }

    fn unary(&mut self, code: u32, x: V) -> V {
        self.call("unary.f32", code, &[x])
    }

    fn input(&mut self, element: u32, column: u8) -> V {
        let args = [self.s.m.i32(element), self.s.m.i32(0), self.s.m.i8(column), self.s.m.undef(self.s.t.i32)];
        self.call("loadInput.f32", 4, &args)
    }

    /// As `lower.rs` has it.
    fn fraction(&mut self, x: V) -> V {
        let b = self.s.entry;
        let r = self.unary(22, x);
        let (one, below) = (self.k(1.0), self.k(1.0 - f32::EPSILON / 2.0));
        let over = self.s.m.cmp(b, pred::OGE, r, one);
        self.s.m.select(b, over, below, r)
    }
}

/// How many fractions of what `make` hands on are still compared with one. Element 1 is the pixel's place.
fn compared(make: impl Fn(&mut Floats) -> V) -> usize {
    let mut f = Floats { s: Shader::new(true) };
    let (b, void) = (f.s.entry, f.s.t.void);
    let v = make(&mut f);
    let (zero, column) = (f.s.m.i32(0), f.s.m.i8(0));
    f.s.op(b, "storeOutput.f32", Attr::NoUnwind, void, 5, &[zero, zero, column, v]);
    f.s.m.terminate(b, Term::Ret);
    f.s.m.place = Some(1);
    f.s.m.lean_plain_fractions();
    f.s.m.lean_drop_dead();
    f.s.m.well_formed().unwrap();
    f.s.m.blocks[b].body.iter().filter(|&&i| matches!(f.s.m.insts[i as usize].op, Op::Cmp(pred::OGE, ..))).count()
}

#[test]
fn the_games_noise_at_a_pixels_place_is_not_compared_with_one() {
    // (A factor of each of its two coordinates, the picture's number in front; its fraction; a great factor of that; the fraction.)
    let noise = |element: u32, column: u8, factor: f32| {
        move |f: &mut Floats| {
            let (b, f32t) = (f.s.entry, f.s.t.f32);
            let picture = f.input(3, 0);
            let picture = f.s.m.cast(b, Cast::FpToUi, picture, f.s.t.i32);
            let picture = f.s.m.cast(b, Cast::UiToFp, picture, f32t);
            let (x, y) = (f.input(1, 0), f.input(element, column));
            let (step, kx, ky, great) = (f.k(5.588_238), f.k(0.067_110_56), f.k(factor), f.k(52.982_918));
            let y = f.call("tertiary.f32", 46, &[step, picture, y]);
            let y = f.s.m.bin(b, Bin::Mul, ky, y);
            let sum = f.call("tertiary.f32", 46, &[kx, x, y]);
            let first = f.fraction(sum);
            let more = f.s.m.bin(b, Bin::Mul, great, first);
            f.fraction(more)
        }
    };
    assert_eq!(compared(noise(1, 1, 0.005_837_15)), 0);
    // Its depth, another number that is handed in, and a factor below nought can all be below nought: the first is compared, and the second then is not.
    for (element, column, factor) in [(1, 2, 0.005_837_15), (2, 1, 0.005_837_15), (1, 1, -0.005_837_15)] {
        assert_eq!(compared(noise(element, column, factor)), 1, "{element} {column} {factor}");
    }
}

#[test]
fn what_can_be_below_nought_is_compared() {
    let less = |f: &mut Floats| {
        let (b, x, one) = (f.s.entry, f.input(1, 0), f.k(1.0));
        let x = f.s.m.bin(b, Bin::Sub, x, one);
        f.fraction(x)
    };
    assert_eq!(compared(less), 1);
    for (code, left) in [(6, 0), (7, 0), (21, 0), (24, 0), (12, 1), (13, 1), (27, 1), (23, 1)] {
        let of = |f: &mut Floats| {
            let x = f.input(2, 0);
            let x = f.unary(code, x);
            f.fraction(x)
        };
        assert_eq!(compared(of), left, "{code}");
    }
    let square = |f: &mut Floats| {
        let (b, x) = (f.s.entry, f.input(2, 0));
        let x = f.s.m.bin(b, Bin::Mul, x, x);
        f.fraction(x)
    };
    assert_eq!(compared(square), 0);
}

/// The reason: from nought up nothing is lost beside the whole number under it.
#[test]
fn a_fraction_from_nought_up_never_comes_to_one_and_one_below_can() {
    let mut x = 1u32;
    while f32::from_bits(x) < 1e12 {
        let v = f32::from_bits(x);
        assert!(v - v.floor() < 1.0, "{v}");
        x += 997;
    }
    assert!((-1e-20f32) - (-1e-20f32).floor() == 1.0);
}
