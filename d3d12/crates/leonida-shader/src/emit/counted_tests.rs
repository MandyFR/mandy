//! `LEONIDA_COUNTED_LOOPS=1` (`counted.rs`): a loop that counts to a literal gets no iteration
//! counter and no loop limit. The programs are written by hand, as words (nothing of the game):
//!
//! ```text
//!     s_mov_b32 s0, 0
//! L:  s_add_u32 s0, s0, 1
//!     s_cmp_lt_u32 s0, <bound>        ; 200 (a literal), or s1 (data: not counted)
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
const CMP_LITERAL: [u32; 2] = [0xBF0A_FF00, 200]; // s_cmp_lt_u32 s0, 200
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
    assert_eq!(passes(&loop_program(&CMP_LITERAL)), Some(200));
}

#[test]
fn a_loop_counting_to_a_register_is_not_counted() {
    assert_eq!(passes(&loop_program(&CMP_S1)), None);
}

/// Off (unset, or asked off) is the program before the switch; on, only a counted loop changes
/// (its counter and limit are gone).
#[test]
fn only_with_the_switch_on_does_a_counted_loop_lose_its_counter() {
    let counted = loop_program(&CMP_LITERAL);
    let data = loop_program(&CMP_S1);
    let (unset, off, on) = {
        let a = { let _g = Counted::on(None); lowered(&counted) };
        let b = { let _g = Counted::on(Some(false)); lowered(&counted) };
        let c = { let _g = Counted::on(Some(true)); lowered(&counted) };
        (a, b, c)
    };
    assert_eq!(unset, off, "off is unset");
    assert_ne!(off, on, "on: the counter and the limit are gone");
    let data_on = { let _g = Counted::on(Some(true)); lowered(&data) };
    let data_off = { let _g = Counted::on(Some(false)); lowered(&data) };
    assert_eq!(data_on, data_off, "a loop that is not counted keeps its counter");
}

#[test]
fn the_shader_cache_key_holds_the_counted_loops_switch() {
    assert!(env!("LEONIDA_SHADER_SWITCHES").split(',').any(|n| n == "LEONIDA_COUNTED_LOOPS"));
}
