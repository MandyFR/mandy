//! Bits taken once: random shifts, masks, joins, sums and choices give what they gave; and, by hand, what the game's programs do with a triangle's corners.

use super::super::super::more::tests::run_as;
use super::*;
use crate::emit::shader::Shader;

/// The numbers a program takes in, and a place to hand something on.
fn program(make: impl Fn(&mut Shader, usize, [V; 3]) -> Vec<V>) -> Module {
    let mut s = Shader::new(false);
    let (b, i32t, void) = (s.entry, s.t.i32, s.t.void);
    let of = [0, 1, 2].map(|n| {
        let n = s.m.i32(n);
        s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[n])
    });
    for (n, v) in make(&mut s, b, of).into_iter().enumerate() {
        let (n, zero, col) = (s.m.i32(n as u32), s.m.i32(0), s.m.i8(0));
        s.op(b, "storeVertexOutput.i32", Attr::NoUnwind, void, 171, &[n, zero, col, v, zero]);
    }
    s.m.terminate(b, Term::Ret);
    s.m
}

/// Cleans `m` up with this alone, until nothing changes.
fn cleaned(mut m: Module) -> Module {
    for round in 0.. {
        assert!(round < 20, "it never ends");
        let changed = m.lean_take_fields_once();
        m.lean_drop_dead();
        m.well_formed().unwrap();
        if !changed {
            break;
        }
    }
    m
}

fn lines(m: &Module) -> usize {
    m.blocks.iter().map(|b| b.body.len()).sum()
}

#[test]
fn random_words_taken_apart_and_put_together_are_the_same() {
    let (mut before, mut after) = (0, 0);
    for seed in 1..=3000u64 {
        let make = |s: &mut Shader, b: usize, of: [V; 3]| {
            let mut rng = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u64| {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                (rng >> 11) % n
            };
            let bound = s.m.i32(9);
            let choice = s.m.cmp(b, pred::IUGT, of[2], bound);
            let mut all = of.to_vec();
            for _ in 0..4 + next(14) {
                let mut any = |all: &[V]| all[next(all.len() as u64) as usize];
                let (x, y) = (any(&all), any(&all));
                let (kind, by, mask) = (next(10), next(32) as u32, (next(1 << 32) >> next(32)) as u32);
                let (by, mask) = (s.m.i32(by), s.m.i32(mask << next(2) * next(20)));
                let made = match kind {
                    0 | 1 => s.m.bin(b, Bin::And, x, mask),
                    2 => s.m.bin(b, Bin::And, mask, x),
                    3 => s.m.bin(b, Bin::LShr, x, by),
                    4 => s.m.bin(b, Bin::Shl, x, by),
                    5 => s.m.bin(b, Bin::Or, x, y),
                    6 => s.m.bin(b, Bin::Add, x, y),
                    7 => s.m.bin(b, Bin::Xor, x, y),
                    8 => s.m.select(b, choice, mask, x),
                    _ => {
                        let c = s.m.cmp(b, pred::EQ + next(10) as u8, x, mask);
                        let c = if next(2) == 0 { c } else { choice };
                        s.m.select(b, c, y, x)
                    }
                };
                all.push(made);
            }
            all.split_off(all.len() - 2)
        };
        let (plain, short) = (program(make), cleaned(program(make)));
        let mut dead = program(make);
        dead.lean_drop_dead();
        before += lines(&dead);
        after += lines(&short);
        assert!(lines(&short) <= lines(&dead), "seed {seed}: {} of {}", lines(&short), lines(&dead));
        for n in 0..6u32 {
            let inputs: Vec<u32> = (0..3).map(|i: u32| (seed as u32 ^ n << 7).wrapping_mul(0x9e37_79b9).rotate_left(i * 11) >> (n * 5)).collect();
            assert_eq!(run_as(&short, &inputs, 0), run_as(&plain, &inputs, 0), "seed {seed}, {inputs:x?}");
        }
    }
    println!("{before} lines, {after} are left");
    assert!(after < before);
}

/// How many instructions a program has that make what it hands on.
fn works(m: &Module) -> usize {
    m.blocks[0].body.iter().filter(|&&i| !matches!(m.insts[i as usize].op, Op::Call(..))).count()
}

/// Three corners of seven bits, laid out in ten each, each looked at whether the group has it, and read out again.
#[test]
fn a_triangles_corners_are_taken_out_of_the_word_that_was_read() {
    let mut m = program(|s, b, [word, count, _]| {
        let mut k = |x: u32| s.m.i32(x);
        let (seven, ten, all, none, most) = (k(127), k(1023), k(1 << 31), k(0), k(128));
        let places = [(0, 0), (3, 10), (6, 20)].map(|(up, at)| (k(up), k(127 << (up + 7 * (at / 10))), k(at)));
        let laid = places.map(|(up, mask, _)| {
            let x = s.m.bin(b, Bin::Shl, word, up);
            s.m.bin(b, Bin::And, mask, x)
        });
        let two = s.m.bin(b, Bin::Or, laid[0], laid[1]);
        let word = s.m.bin(b, Bin::Or, two, laid[2]);
        let count = s.m.bin(b, Bin::And, count, seven);
        let take = |s: &mut Shader, word: V| {
            places.map(|(.., at)| {
                let x = s.m.bin(b, Bin::LShr, word, at);
                s.m.bin(b, Bin::And, x, ten)
            })
        };
        let mut wrong = s.m.bool(false);
        for corner in take(s, word) {
            let past = s.m.cmp(b, pred::IULE, count, corner);
            wrong = s.m.bin(b, Bin::Or, wrong, past);
        }
        let word = s.m.select(b, wrong, all, word);
        let mut gone = s.m.cmp(b, pred::SLT, word, none);
        let corners = take(s, word);
        for corner in corners {
            let past = s.m.cmp(b, pred::IUGE, corner, most);
            gone = s.m.bin(b, Bin::Or, gone, past);
        }
        corners.map(|corner| s.m.select(b, gone, none, corner)).to_vec()
    });
    let _once = crate::emit::DoneOnce::here();
    m.optimise_lean_parts(crate::emit::lean_part::USUAL);
    m.well_formed().unwrap();
    // (Two shifts, three masks and one for the count; three questions and two joins; three choices.)
    assert!(works(&m) <= 2 + 4 + 3 + 2 + 3, "{} instructions", works(&m));
}

#[test]
fn a_number_in_two_parts_is_the_number() {
    let m = cleaned(program(|s, b, [x, ..]| {
        let [six, low, high] = [6, 63, 15].map(|k| s.m.i32(k));
        let top = s.m.bin(b, Bin::LShr, x, six);
        let top = s.m.bin(b, Bin::And, top, high);
        let top = s.m.bin(b, Bin::Shl, top, six);
        let rest = s.m.bin(b, Bin::And, x, low);
        vec![s.m.bin(b, Bin::Add, top, rest)]
    }));
    assert_eq!(works(&m), 1);
    // A sum with a carry is none.
    let m = cleaned(program(|s, b, [x, y, _]| {
        let low = s.m.i32(63);
        let (x, y) = (s.m.bin(b, Bin::And, x, low), s.m.bin(b, Bin::And, y, low));
        let sum = s.m.bin(b, Bin::Add, x, y);
        vec![s.m.bin(b, Bin::And, sum, low)]
    }));
    assert_eq!(works(&m), 4);
}

/// A twelfth, as the console works it out (the upper half of a product, moved down by three), times twelve of two shifts: the host's division stands for all of
/// it, and nobody asks for the product.
#[test]
fn a_division_by_a_constant_stays_one() {
    let mut m = cleaned(program(|s, b, [x, ..]| {
        let (wide, i32t) = (s.m.int(64), s.t.i32);
        let (long, factor, half) = (s.m.cast(b, Cast::ZExt, x, wide), s.m.int_const(wide, 0xAAAA_AAAB), s.m.int_const(wide, 32));
        let product = s.m.bin(b, Bin::Mul, long, factor);
        let high = s.m.bin(b, Bin::LShr, product, half);
        let high = s.m.cast(b, Cast::Trunc, high, i32t);
        let [two, three] = [2, 3].map(|k| s.m.i32(k));
        let twelfth = s.m.bin(b, Bin::LShr, high, three);
        let (four, eight) = (s.m.bin(b, Bin::Shl, twelfth, two), s.m.bin(b, Bin::Shl, twelfth, three));
        let all = s.m.bin(b, Bin::Add, four, eight);
        vec![s.m.bin(b, Bin::Sub, x, all)]
    }));
    m.lean_divide();
    let count = |op: Bin| m.blocks.iter().flat_map(|b| &b.body).filter(|&&i| matches!(m.insts[i as usize].op, Op::Bin(o, ..) if o == op)).count();
    assert_eq!([Bin::UDiv, Bin::Mul, Bin::And].map(count), [1, 0, 0]);
}
