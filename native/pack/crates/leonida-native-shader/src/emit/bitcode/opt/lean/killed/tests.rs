//! Pixels that are killed here and there: one that lives hands on what it did, and one that does not writes to memory and reads what it did.

use super::super::super::more::tests::run_as;
use super::*;
use crate::emit::shader::Shader;

/// Numbers below this many, so that two are often the same.
struct Dice(u64);

impl Dice {
    fn next(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
}

fn kill(s: &mut Shader, b: usize, c: V) {
    let void = s.t.void;
    s.op(b, "discard", Attr::NoUnwind, void, 82, &[c]);
}

fn hand_on(s: &mut Shader, b: usize, place: u32, v: V) {
    let (sig, zero, col, void) = (s.m.i32(place), s.m.i32(0), s.m.i8(0), s.t.void);
    s.op(b, "storeOutput.i32", Attr::NoUnwind, void, 5, &[sig, zero, col, v]);
}

fn input(s: &mut Shader, b: usize, n: u32) -> V {
    let (n, i32t) = (s.m.i32(n), s.t.i32);
    s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[n])
}

/// A random pixel program: numbers worked out and chosen between by what kills pixels and by what does not, in line, behind branches and in a loop.
fn program(seed: u64) -> Module {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut s = Shader::new(false);
    let (mut b, i32t, void) = (s.entry, s.t.i32, s.t.void);
    let mut all: Vec<V> = (0..4).map(|n| input(&mut s, b, n)).collect();
    let yes = s.m.bool(true);
    let few = s.m.i32(3);
    let low = s.m.bin(b, Bin::And, all[0], few);
    let first = s.m.cmp(b, pred::EQ, low, few);
    let mut asks = vec![first];
    for _ in 0..3 + dice.next(4) {
        // A few lines in this block.
        for _ in 0..3 + dice.next(8) {
            let mut any = |of: &[V]| of[dice.next(of.len() as u64) as usize];
            let (x, y, c, d) = (any(&all), any(&all), any(&asks), any(&asks));
            match dice.next(12) {
                0 => all.push(s.m.bin(b, Bin::Add, x, y)),
                1 => all.push(s.m.bin(b, Bin::Xor, x, y)),
                2 => {
                    let most = s.m.i32(dice.next(5) as u32);
                    let x = s.m.bin(b, Bin::And, x, few);
                    asks.push(s.m.cmp(b, pred::IULE, x, most));
                }
                3 => asks.push(s.m.bin(b, Bin::Or, c, d)),
                4 => asks.push(s.m.bin(b, Bin::And, c, d)),
                5 => asks.push(s.m.bin(b, Bin::Xor, c, yes)),
                6 => kill(&mut s, b, c),
                7 => {
                    let (none, one, four) = (s.m.undef(i32t), s.m.i8(1), s.m.i32(4));
                    s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[few, x, none, y, none, none, none, one, four]);
                }
                _ => all.push(s.m.select(b, c, x, y)),
            }
        }
        let (x, y, c) = (all[all.len() - 1], all[all.len() - 2], asks[dice.next(asks.len() as u64) as usize]);
        match dice.next(4) {
            // One side kills, or hands on; what it made is joined.
            0 | 1 => {
                let [on, join] = [(); 2].map(|()| s.m.new_block());
                s.m.terminate(b, Term::CondBr(c, on, join));
                let made = s.m.bin(on, Bin::Add, x, few);
                let d = asks[dice.next(asks.len() as u64) as usize];
                let chosen = s.m.select(on, d, y, made);
                if dice.next(2) == 0 {
                    kill(&mut s, on, d);
                } else {
                    hand_on(&mut s, on, 7, chosen);
                }
                s.m.terminate(on, Term::Br(join));
                let p = s.m.phi(join, i32t);
                s.m.set_phi(p, vec![(chosen, on), (x, b)]);
                all.push(p);
                b = join;
            }
            // Three rounds, each with a question of its own; the last one's kills.
            2 => {
                let [head, out] = [(); 2].map(|()| s.m.new_block());
                s.m.terminate(b, Term::Br(head));
                let (round, sum) = (s.m.phi(head, i32t), s.m.phi(head, i32t));
                let (zero, one) = (s.m.i32(0), s.m.i32(1));
                let mixed = s.m.bin(head, Bin::Xor, x, round);
                let mixed = s.m.bin(head, Bin::And, mixed, few);
                let own = s.m.cmp(head, pred::EQ, mixed, one);
                let chosen = s.m.select(head, own, y, round);
                let more = s.m.bin(head, Bin::Add, sum, chosen);
                let next = s.m.bin(head, Bin::Add, round, one);
                let again = s.m.cmp(head, pred::IULT, next, few);
                s.m.set_phi(round, vec![(zero, b), (next, head)]);
                s.m.set_phi(sum, vec![(x, b), (more, head)]);
                s.m.terminate(head, Term::CondBr(again, head, out));
                kill(&mut s, out, own);
                let last = s.m.select(out, own, x, more);
                asks.push(own);
                all.extend([more, last]);
                b = out;
            }
            _ => {}
        }
    }
    for (n, &v) in all.iter().rev().take(4).enumerate() {
        if dice.next(4) == 0 {
            let c = asks[dice.next(asks.len() as u64) as usize];
            kill(&mut s, b, c);
        }
        hand_on(&mut s, b, n as u32, v);
    }
    s.m.terminate(b, Term::Ret);
    s.m
}

/// What a pixel does that anybody sees: nothing of its outputs where it is killed, and not how often it is.
fn seen(m: &Module, inputs: &[u32]) -> (bool, Vec<(String, Vec<u64>)>) {
    let mut all = run_as(m, inputs, 0);
    let killed = all.iter().any(|(name, a)| name == "dx.op.discard" && a[1] != 0);
    all.retain(|(name, _)| name != "dx.op.discard" && (!killed || name != "dx.op.storeOutput.i32"));
    (killed, all)
}

fn lines(m: &Module) -> usize {
    m.blocks.iter().map(|b| b.body.len()).sum()
}

#[test]
fn random_pixels_that_live_hand_on_the_same_and_killed_ones_do_the_same_elsewhere() {
    let _once = crate::emit::DoneOnce::here();
    let (mut fewer, mut lived, mut died) = (0, 0, 0);
    for seed in 1..=3000u64 {
        let plain = program(seed);
        let [mut alone, mut without, mut cleaned] = [(); 3].map(|()| program(seed));
        while alone.lean_forget_killed() {
            alone.well_formed().unwrap();
        }
        alone.lean_drop_dead();
        alone.well_formed().unwrap();
        without.lean_drop_dead();
        assert!(lines(&alone) <= lines(&without), "seed {seed}");
        fewer += usize::from(lines(&alone) < lines(&without));
        cleaned.optimise_lean_parts(crate::emit::lean_part::USUAL);
        cleaned.well_formed().unwrap();
        for n in 0..8u32 {
            let inputs: Vec<u32> = (0..4).map(|i: u32| (seed as u32 ^ n << 9).wrapping_mul(0x9e37_79b9).rotate_left(i * 7) >> (n * 2)).collect();
            let want = seen(&plain, &inputs);
            (if want.0 { &mut died } else { &mut lived }).add_assign(1);
            assert_eq!(seen(&alone, &inputs), want, "seed {seed}, {inputs:x?}");
            let is = seen(&cleaned, &inputs);
            assert_eq!(is.0, want.0, "seed {seed}, {inputs:x?}, cleaned");
            let outputs = |of: &[(String, Vec<u64>)]| of.iter().filter(|(name, _)| name == "dx.op.storeOutput.i32").cloned().collect::<Vec<_>>();
            assert_eq!(outputs(&is.1), outputs(&want.1), "seed {seed}, {inputs:x?}, cleaned");
        }
    }
    println!("{fewer} of 3000 are shorter, {lived} pixels lived, {died} did not");
    assert!(fewer > 500 && lived > 2000 && died > 2000);
}

use std::ops::AddAssign as _;

/// As the game's: a pixel is killed, and each number behind that is a choice between the register's old one and the new.
#[test]
fn a_number_that_only_goes_to_an_output_is_not_chosen() {
    for (asked_around, left) in [(false, 0), (true, 1)] {
        let mut s = Shader::new(false);
        let (b, i32t) = (s.entry, s.t.i32);
        let [x, y, z] = [0, 1, 2].map(|n| input(&mut s, b, n));
        let few = s.m.i32(3);
        let gone = s.m.cmp(b, pred::IULT, x, few);
        kill(&mut s, b, gone);
        let sum = s.m.bin(b, Bin::Add, y, z);
        let held = s.m.select(b, gone, z, sum);
        if asked_around {
            // (The pixel beside it asks for it: then it is what it was, there and for whoever else asks for it there.)
            let axis = s.m.i8(0);
            let beside = s.op(b, "quadOp.i32", Attr::NoUnwind, i32t, 123, &[held, axis]);
            hand_on(&mut s, b, 1, beside);
        }
        hand_on(&mut s, b, 0, held);
        s.m.terminate(b, Term::Ret);
        assert!(s.m.lean_forget_killed());
        s.m.lean_drop_dead();
        let body = &s.m.blocks[b].body;
        assert_eq!(body.iter().filter(|&&i| matches!(s.m.insts[i as usize].op, Op::Select(..))).count(), left);
        // The output itself gets the sum either way.
        let handed = body.iter().rev().find_map(|&i| match &s.m.insts[i as usize].op {
            Op::Call(_, args) if s.m.lean_code(i) == Some(5) => Some(args[4]),
            _ => None,
        });
        assert_eq!(handed, Some(sum));
    }
}

/// The same said again in front of each target is said once, and of two questions in one the one that was answered goes.
#[test]
fn no_pixel_is_killed_twice() {
    let mut s = Shader::new(false);
    let b = s.entry;
    let [x, y] = [0, 1].map(|n| input(&mut s, b, n));
    let few = s.m.i32(3);
    let [gone, other] = [x, y].map(|v| s.m.cmp(b, pred::IULT, v, few));
    let both = s.m.bin(b, Bin::Or, gone, other);
    for (n, c) in [gone, gone, both, gone, other].into_iter().enumerate() {
        kill(&mut s, b, c);
        hand_on(&mut s, b, n as u32, y);
    }
    s.m.terminate(b, Term::Ret);
    while s.m.lean_forget_killed() {}
    let kills: Vec<V> = s.m.blocks[b]
        .body
        .iter()
        .filter_map(|&i| match &s.m.insts[i as usize].op {
            Op::Call(_, args) if s.m.lean_code(i) == Some(82) => Some(args[1]),
            _ => None,
        })
        .collect();
    assert_eq!(kills, [gone, other]);
}

/// A question that is asked anew in each round kills by its last answer alone.
#[test]
fn what_one_round_asks_says_nothing_of_another() {
    let mut s = Shader::new(false);
    let (b, i32t) = (s.entry, s.t.i32);
    let x = input(&mut s, b, 0);
    let [head, out] = [(); 2].map(|()| s.m.new_block());
    s.m.terminate(b, Term::Br(head));
    let (round, sum) = (s.m.phi(head, i32t), s.m.phi(head, i32t));
    let [zero, one, few] = [0, 1, 3].map(|k| s.m.i32(k));
    let own = s.m.cmp(head, pred::EQ, x, round);
    let chosen = s.m.select(head, own, x, one);
    let more = s.m.bin(head, Bin::Add, sum, chosen);
    let next = s.m.bin(head, Bin::Add, round, one);
    let again = s.m.cmp(head, pred::IULT, next, few);
    s.m.set_phi(round, vec![(zero, b), (next, head)]);
    s.m.set_phi(sum, vec![(zero, b), (more, head)]);
    s.m.terminate(head, Term::CondBr(again, head, out));
    kill(&mut s, out, own);
    hand_on(&mut s, out, 0, more);
    s.m.terminate(out, Term::Ret);
    assert!(!s.m.lean_forget_killed());
}
