//! Programs that pick a row of a table by a number, run as whole waves (`waves_tests.rs`): each lane stores what it did. And which tables are left alone.

use super::super::waves_tests::holds_of;
use super::*;
use crate::emit::shader::Shader;

/// A program that reads `8` rows or a few fewer and picks three numbers of one, as `seed` says: how the number ends, how the places are bounded, what the
/// numbers go through before one is picked.
fn program(seed: u64) -> Module {
    table(seed, 8 - (seed / 64 % 5) as u32, false)
}

/// `kept`: the first row is stored as well.
fn table(seed: u64, rows: u32, kept: bool) -> Module {
    let mut s = Shader::new(false);
    let (b, i32t, f32t) = (s.entry, s.t.i32, s.t.f32);
    let [zero, one, four, seven, most] = [0, 1, 4, 7, 0x7fff_ffc0].map(|k| s.m.i32(k));
    let (here, out) = (s.m.i32(1), s.m.i32(2));
    let view = s.heap_handle(b, here, false, false, (11, 0));
    let stored = s.heap_handle(b, out, false, false, (11 | 0x1000, 0));
    let [own, base] = [zero, one].map(|n| s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[n]));
    // (Alike for all lanes, or not; its end: none, by a choice, by a mask.)
    let number = if seed & 1 != 0 { s.op(b, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[own]) } else { own };
    let last = s.m.i32(rows - 1);
    let number = match seed >> 1 & 3 {
        0 => {
            let past = s.m.cmp(b, pred::IULT, last, number);
            s.m.select(b, past, last, number)
        }
        1 => s.m.bin(b, Bin::And, number, seven),
        _ => number,
    };
    let early = s.m.i32(12);
    let early = s.m.bin(b, Bin::And, own, early);
    let base = s.m.bin(b, Bin::And, base, most);
    let (u, mask, step) = (s.m.undef(i32t), s.m.i8(7), if seed >> 3 & 1 == 0 { 16 } else { 12 });
    let (first, ret) = (if seed >> 4 & 1 == 0 { 0 } else { 784 }, s.t.res_ret);
    let parts: Vec<[V; 3]> = (0..rows)
        .map(|n| {
            let offset = s.m.i32(first + n * step);
            let at = if first + n == 0 { base } else { s.m.bin(b, Bin::Add, base, offset) };
            // (The place in the view, which begins some bytes early; where the sum goes over, the sum is not it. `emit::shader`.)
            let at = if seed % 3 == 0 {
                let sum = s.m.bin(b, Bin::Add, at, early);
                let over = s.m.cmp(b, pred::IULT, sum, early);
                s.m.select(b, over, at, sum)
            } else {
                at
            };
            let at = if seed >> 5 & 1 == 0 { at } else { s.op(b, "binary.i32", Attr::ReadNone, i32t, 40, &[at, most]) };
            let row = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, ret, 139, &[view, at, u, mask, four]);
            [0, 1, 2].map(|n| {
                let x = s.m.extract(b, row, n);
                s.m.cast(b, Cast::Bitcast, x, i32t)
            })
        })
        .collect();
    let mut made = Vec::new();
    for part in 0..3 {
        let mut picked = parts[0][part];
        for n in 1..rows {
            let k = s.m.i32(n);
            let is = s.m.cmp(b, pred::EQ, number, k);
            picked = s.m.select(b, is, parts[n as usize][part], picked);
        }
        made.push(picked);
    }
    if kept {
        made.push(parts[0][0]);
    }
    for (n, v) in made.into_iter().enumerate() {
        let (at, x) = (s.m.i32(64 + 4 * n as u32), s.m.cast(b, Cast::Bitcast, v, f32t));
        let (none, mask, void) = (s.m.undef(f32t), s.m.i8(1), s.t.void);
        s.op(b, "rawBufferStore.f32", Attr::NoUnwind, void, 140, &[stored, at, u, x, none, none, none, mask, four]);
    }
    s.m.terminate(b, Term::Ret);
    s.m
}

fn reads(m: &Module) -> usize {
    m.blocks.iter().flat_map(|b| &b.body).filter(|&&i| m.lean_code(i) == Some(139)).count()
}

fn clean(m: &mut Module) {
    m.lean_read_one_row();
    m.optimise_lean_parts(crate::emit::lean_part::USUAL);
}

#[test]
fn one_row_is_read_and_every_lane_has_what_it_had() {
    for lanes in [32, 64] {
        holds_of(program, "rows", lanes, 0..=319, &clean);
    }
    for seed in 0..320 {
        let mut m = program(seed);
        clean(&mut m);
        assert_eq!(reads(&m), 1, "seed {seed}");
        assert!(m.blocks.iter().flat_map(|b| &b.body).filter(|&&i| matches!(m.insts[i as usize].op, Op::Select(..))).count() <= 1 + usize::from(seed % 3 == 0), "seed {seed}");
    }
}

#[test]
fn a_short_table_and_one_whose_rows_are_wanted_besides_stay() {
    let mut short = table(0, 3, false);
    assert!(!short.lean_read_one_row());
    let mut kept = table(0, 8, true);
    assert!(!kept.lean_read_one_row());
}
