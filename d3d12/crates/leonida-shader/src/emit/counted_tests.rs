//! `LEONIDA_COUNTED_LOOPS=1` (`counted.rs`): a loop that counts to a literal gets the limit its
//! passes ask for (up to 8 times the stage's), not the stage's alone. The programs are written by hand, as words (nothing of the game):
//!
//! ```text
//!     s_mov_b32 s0, 0
//! L:  s_add_u32 s0, s0, 1
//!     s_cmp_lt_u32 s0, <bound>        ; 10000 (a literal), or s1 (data: not counted)
//!     s_cbranch_scc1 L
//!     s_endpgm
//! ```
//!
//! Counted-loop rule of CNF-Larp (GPL-3.0-or-later), `crates/larp-shader/src/emit/counted.rs`.

use super::intersect_tests::native;
use super::{lower, TEST_COUNTED_LOOPS};
use crate::{io, ir, resource, structure};

const MOV: u32 = 0xBE80_0380; // s_mov_b32 s0, 0
const ADD: u32 = 0x8000_8100; // s_add_u32 s0, s0, 1
const CMP_LITERAL: [u32; 2] = [0xBF0A_FF00, 10_000]; // s_cmp_lt_u32 s0, 10000
const CMP_SMALL: [u32; 2] = [0xBF0A_FF00, 100]; // s_cmp_lt_u32 s0, 100
const CMP_HUGE: [u32; 2] = [0xBF0A_FF00, 1_000_000]; // s_cmp_lt_u32 s0, 1000000
const CMP_S1: [u32; 1] = [0xBF0A_0100]; // s_cmp_lt_u32 s0, s1
const END: u32 = 0xBF81_0000;

fn loop_program(cmp: &[u32]) -> Vec<u32> {
    let mut w = vec![MOV, ADD];
    w.extend_from_slice(cmp);
    // s_cbranch_scc1 back to the add: the offset counts from the next word.
    let back = -(cmp.len() as i32 + 2);
    w.push(0xBF85_0000 | (back as u32 & 0xFFFF));
    w.push(END);
    w
}

struct Counted(Option<bool>);

impl Counted {
    fn on(on: Option<bool>) -> Self {
        Self(TEST_COUNTED_LOOPS.replace(on))
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        TEST_COUNTED_LOOPS.set(self.0);
    }
}

fn lowered(words: &[u32]) -> Vec<u8> {
    let native = native(words);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
    let io = io::raise(&p, &native).expect("io::raise");
    lower::lower(&lower::Parts {
        native: &native,
        p: &p,
        st: &st,
        io: &io,
        res: &res,
        inputs: Vec::new(),
        outputs: Vec::new(),
        prims: Vec::new(),
        mesh_stride: 0,
        mesh_compute: false,
    })
    .expect("lowered")
    .dxil
}

fn passes(words: &[u32]) -> Option<u32> {
    let native = native(words);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
    let counted = super::counted::Counted::new(&p);
    let header = (0..p.blocks.len())
        .find(|&b| p.blocks[b].preds.iter().any(|&q| q >= b))
        .expect("a loop header");
    counted.passes(header, |q| q >= header)
}

#[test]
fn a_loop_counting_to_a_literal_is_told_with_its_passes() {
    assert_eq!(passes(&loop_program(&CMP_LITERAL)), Some(10_000));
}

#[test]
fn a_loop_counting_to_a_register_is_not_counted() {
    assert_eq!(passes(&loop_program(&CMP_S1)), None);
}

/// Off (unset, or asked off) is the program before the switch. On, a counted loop past the stage's
/// limit (compute: 4,096) gets the limit its passes ask for, a huge count is held at 8 times the stage's
/// (never removed), and a loop within the limit or not counted is what it was.
#[test]
fn only_with_the_switch_on_does_a_counted_loop_past_the_limit_change() {
    let run = |on: Option<bool>, cmp: &[u32]| {
        let _g = Counted::on(on);
        lowered(&loop_program(cmp))
    };
    let unset = run(None, &CMP_LITERAL);
    assert_eq!(unset, run(Some(false), &CMP_LITERAL), "off is unset");
    let ten_thousand = run(Some(true), &CMP_LITERAL);
    assert_ne!(unset, ten_thousand, "on: the limit is the 10,000 passes");
    let huge = run(Some(true), &CMP_HUGE);
    assert_ne!(huge, run(Some(false), &CMP_HUGE), "a huge count changes too: held at 32,768");
    assert_ne!(huge, ten_thousand, "and the limit follows the passes");
    assert_eq!(run(Some(true), &CMP_SMALL), run(Some(false), &CMP_SMALL), "within the stage's limit: unchanged");
    assert_eq!(run(Some(true), &CMP_S1), run(Some(false), &CMP_S1), "not counted: unchanged");
}

#[test]
fn the_shader_cache_key_holds_the_counted_loops_switch() {
    assert!(env!("LEONIDA_SHADER_SWITCHES").split(',').any(|n| n == "LEONIDA_COUNTED_LOOPS"));
}
