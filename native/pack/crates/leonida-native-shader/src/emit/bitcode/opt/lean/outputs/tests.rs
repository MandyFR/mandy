//! By hand: which outputs go to where their vertex is made, and which stay; and what compares one way whatever it is. (Random programs: `weave/tests.rs`.)

use super::*;
use crate::emit::shader::{Mesh, Shader};

/// A thread with a vertex makes a number, all meet, and one with a vertex hands on what `between` gives in the block where they meet, of what is joined there.
/// How many blocks of outputs went, whether the vertex's is where the number is made, and the program.
fn asked_twice(between: impl Fn(&mut Shader, usize, V, V) -> V) -> (usize, bool, Module) {
    let mut s = Shader::new(false);
    s.threads = Some([128, 1, 1]);
    s.mesh = Some(Mesh { max_vertices: 128, max_primitives: 128, topology: 2 });
    let (b, void, i32t) = (s.entry, s.t.void, s.t.i32);
    let n = s.m.i32(128);
    s.op(b, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[n, n]);
    let thread = s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]);
    let zero = s.m.i32(0);
    let count = s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[zero]);
    let c = s.m.cmp(b, pred::IUGT, count, thread);
    let [on, meet, out, end] = [(); 4].map(|()| s.m.new_block());
    s.m.terminate(b, Term::CondBr(c, on, meet));
    let made = s.m.bin(on, Bin::Mul, count, thread);
    s.m.terminate(on, Term::Br(meet));
    let joined = s.m.phi(meet, i32t);
    s.m.set_phi(joined, vec![(made, on), (zero, b)]);
    let v = between(&mut s, meet, joined, thread);
    s.m.terminate(meet, Term::CondBr(c, out, end));
    hand_on(&mut s, out, 0, v, thread);
    s.m.terminate(out, Term::Br(end));
    s.m.terminate(end, Term::Ret);
    let went = s.m.lean_outputs_home();
    s.m.well_formed().unwrap();
    let there = s.m.blocks[on].body.iter().any(|&i| s.m.lean_code(i) == Some(171));
    (went, there, s.m)
}

fn hand_on(s: &mut Shader, b: usize, col: u8, v: V, thread: V) {
    let (zero, col, void) = (s.m.i32(0), s.m.i8(col), s.t.void);
    s.op(b, "storeVertexOutput.i32", Attr::NoUnwind, void, 171, &[zero, zero, col, v, thread]);
}

#[test]
fn a_vertex_is_handed_on_where_it_is_made() {
    let (went, there, mut m) = asked_twice(|_, _, joined, _| joined);
    assert!(went == 1 && there);
    // Nothing is joined for it any more.
    m.lean_drop_dead();
    assert!(m.blocks.iter().all(|b| b.phis.is_empty()));
    // What is worked out of it in between is worked out there as well.
    let (went, there, mut m) = asked_twice(|s, meet, joined, _| {
        let k = s.m.i32(5);
        s.m.bin(meet, Bin::Add, joined, k)
    });
    assert!(went == 1 && there);
    m.lean_drop_dead();
    assert!(m.blocks.iter().all(|b| b.phis.is_empty()));
}

#[test]
fn an_output_stays_behind_what_it_waits_for() {
    // What the lanes ask each other in between.
    let asks = |s: &mut Shader, meet: usize, joined: V, _: V| {
        let i32t = s.t.i32;
        s.op(meet, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[joined])
    };
    let (went, there, _) = asked_twice(asks);
    assert!(went == 0 && !there);
    // The same place written in between; another one is not in the way.
    for (col, goes) in [(0, false), (1, true)] {
        let (went, there, _) = asked_twice(|s, meet, joined, thread| {
            hand_on(s, meet, col, thread, thread);
            joined
        });
        assert_eq!((went, there), (usize::from(goes), goes), "column {col}");
    }
}

/// Numbers of few bits compare one way where their ranges lie apart, and only there.
#[test]
fn ranges_that_lie_apart_compare_one_way() {
    let mut s = Shader::new(false);
    let (b, i32t, zero) = (s.entry, s.t.i32, s.m.i32(0));
    let any = s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[zero]);
    let field = |s: &mut Shader, bits: u32, more: u32| {
        let (bits, more) = (s.m.i32(bits), s.m.i32(more));
        let x = s.m.bin(b, Bin::And, bits, any);
        s.m.push(b, i32t, Op::Bin(Bin::Add, x, more))
    };
    // 1 to 128; 0 to 127; 1 to 2^32 and round to 0.
    let (some, few) = (field(&mut s, 127, 1), field(&mut s, 127, 0));
    let one = s.m.i32(1);
    let wraps = s.m.bin(b, Bin::Add, any, one);
    let [most, less] = [128, 127].map(|k| s.m.i32(k));
    let all = [
        (pred::EQ, some, zero, Some(false)),
        (pred::NE, zero, some, Some(true)),
        (pred::IULT, most, some, Some(false)),
        (pred::IULE, some, most, Some(true)),
        (pred::SGT, some, most, Some(false)),
        (pred::IUGT, some, zero, Some(true)),
        (pred::EQ, few, zero, None),
        (pred::IULT, less, some, None),
        (pred::IUGE, some, most, None),
        (pred::EQ, wraps, zero, None),
        (pred::SLT, wraps, zero, None),
        (pred::SLT, any, some, None),
    ];
    for (n, (p, x, y, holds)) in all.into_iter().enumerate() {
        assert_eq!(s.m.lean_compare_ranges(p, x, y), holds, "{n}");
    }
}
