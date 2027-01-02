//! By hand: what goes in front of the rounds of a mesh program, and what may not. (Random programs: `weave/tests.rs`.)

use super::*;
use crate::emit::shader::{Mesh, Shader};

/// A mesh program of 128 threads that reads through one view, as `f` says: with the block it goes on in and the thread's number.
fn folded(ahead: bool, f: impl Fn(&mut Shader, usize, V, V) -> usize) -> Module {
    let mut s = Shader::new(false);
    s.threads = Some([128, 1, 1]);
    s.mesh = Some(Mesh { max_vertices: 128, max_primitives: 128, topology: 2 });
    let (b, void, i32t) = (s.entry, s.t.void, s.t.i32);
    let n = s.m.i32(128);
    s.op(b, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[n, n]);
    let thread = s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]);
    let place = s.m.i32(1);
    let view = s.heap_handle(b, place, false, false, (11, 0));
    let last = f(&mut s, b, view, thread);
    s.m.terminate(last, Term::Ret);
    assert!(s.m.lean_fold_mesh_as(4, i32t, ahead));
    s.m.well_formed().unwrap();
    s.m
}

fn read(s: &mut Shader, b: usize, view: V, at: V) -> V {
    let (u, one, align, ret) = (s.m.undef(s.t.i32), s.m.i8(1), s.m.i32(4), s.t.res_ret);
    let r = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, ret, 139, &[view, at, u, one, align]);
    let x = s.m.extract(b, r, 0);
    s.m.cast(b, Cast::Bitcast, x, s.t.i32)
}

fn write(s: &mut Shader, b: usize, thread: V, x: V) {
    let (sig, col, void) = (s.m.i32(0), s.m.i8(0), s.t.void);
    s.op(b, "storeVertexOutput.i32", Attr::NoUnwind, void, 171, &[sig, sig, col, x, thread]);
}

/// How many reads stand in front of the rounds, and how many in them.
fn reads(m: &Module) -> [usize; 2] {
    let tree = m.dominator_tree();
    let in_rounds = |b: usize| {
        let (mut open, mut been) = (vec![b], HashSet::new());
        while let Some(x) = open.pop() {
            for &to in successors(m.blocks[x].term).iter() {
                if to == b {
                    return true;
                }
                if been.insert(to) {
                    open.push(to);
                }
            }
        }
        false
    };
    let mut all = [0; 2];
    for &b in &tree.order {
        all[usize::from(in_rounds(b))] += m.blocks[b].body.iter().filter(|&&i| m.lean_code(i) == Some(139)).count();
    }
    all
}

/// The thread is one the group has: `count + more` is more than its number.
fn goes_on(s: &mut Shader, b: usize, count: V, more: u32, thread: V) -> [usize; 2] {
    let (most, more) = (s.m.i32(127), s.m.i32(more));
    let count = s.m.bin(b, Bin::And, count, most);
    let count = s.m.bin(b, Bin::Add, count, more);
    let c = s.m.cmp(b, pred::IUGT, count, thread);
    let [on, out] = [(); 2].map(|()| s.m.new_block());
    s.m.terminate(b, Term::CondBr(c, on, out));
    s.m.terminate(on, Term::Br(out));
    [on, out]
}

#[test]
fn what_the_group_reads_for_all_its_vertices_is_read_once_in_front_of_the_rounds() {
    let program = |more: u32| {
        move |s: &mut Shader, b: usize, view: V, thread: V| {
            let zero = s.m.i32(0);
            let first = read(s, b, view, zero);
            let count = read(s, b, view, first);
            let [on, out] = goes_on(s, b, count, more, thread);
            // (One for the group, one for each vertex.)
            let place = read(s, on, view, count);
            let at = s.m.bin(on, Bin::Add, place, thread);
            let x = read(s, on, view, at);
            write(s, on, thread, x);
            out
        }
    };
    assert_eq!(reads(&folded(false, program(1))), [0, 4]);
    assert_eq!(reads(&folded(true, program(1))), [3, 1]);
    // A group that may have no vertex at all does not read what only one that has some did: it is asked first.
    let may_be_none = folded(true, program(0));
    assert_eq!(reads(&may_be_none), [3, 1]);
    assert_eq!(may_be_none.blocks[0].body.iter().filter(|&&i| may_be_none.lean_code(i) == Some(139)).count(), 2);
}

#[test]
fn a_branch_the_whole_group_takes_alike_goes_with_both_sides_or_is_asked_twice() {
    for (own, expected) in [(false, [4, 0]), (true, [2, 2])] {
        let m = folded(true, |s, b, view, thread| {
            let (zero, four, i32t) = (s.m.i32(0), s.m.i32(4), s.t.i32);
            let first = read(s, b, view, zero);
            let c = s.m.cmp(b, pred::EQ, first, zero);
            let [yes, no, join] = [(); 3].map(|()| s.m.new_block());
            s.m.terminate(b, Term::CondBr(c, yes, no));
            // (Where one side reads for its own vertex, that read stays, and the branch with it; what the other reads goes behind the same question.)
            let x = read(s, yes, view, if own { thread } else { four });
            let y = read(s, no, view, first);
            s.m.terminate(yes, Term::Br(join));
            s.m.terminate(no, Term::Br(join));
            let p = s.m.phi(join, i32t);
            s.m.set_phi(p, vec![(x, yes), (y, no)]);
            let z = read(s, join, view, p);
            let z = s.m.bin(join, Bin::Add, z, thread);
            write(s, join, thread, z);
            join
        });
        assert_eq!(reads(&m), expected, "a read of its own: {own}");
    }
}

/// A side reads where its vertices lie and then those: the first goes in front, behind the same question, and the view it was read through is opened there too.
#[test]
fn what_one_side_reads_for_the_group_is_read_once_and_only_if_it_comes_there() {
    let m = folded(true, |s, b, view, thread| {
        let [zero, eight] = [0, 8].map(|k| s.m.i32(k));
        let first = read(s, b, view, zero);
        let c = s.m.cmp(b, pred::EQ, first, zero);
        let [on, out] = [(); 2].map(|()| s.m.new_block());
        s.m.terminate(b, Term::CondBr(c, on, out));
        let place = read(s, on, view, eight);
        let inner = s.heap_handle(on, place, false, false, (11, 0));
        let start = read(s, on, inner, zero);
        let at = s.m.bin(on, Bin::Add, start, thread);
        let x = read(s, on, inner, at);
        write(s, on, thread, x);
        s.m.terminate(on, Term::Br(out));
        out
    });
    assert_eq!(reads(&m), [3, 1]);
    // Two of the three stand behind a question of their own in front of the rounds.
    let asks = m.blocks.iter().filter(|b| matches!(b.term, Some(Term::CondBr(..)))).count();
    assert_eq!(asks, 3, "the one ahead, the one in the rounds, and whether there is another round");
    assert_eq!(m.blocks[0].body.iter().filter(|&&i| m.lean_code(i) == Some(139)).count(), 1);
}

#[test]
fn the_threads_number_is_whole_and_not_where_a_bit_is_missing() {
    for (mask, whole) in [(1023, true), (127, true), (63, false)] {
        let m = folded(true, |s, b, _, thread| {
            let mask = s.m.i32(mask);
            let masked = s.m.bin(b, Bin::And, mask, thread);
            write(s, b, thread, masked);
            b
        });
        let wrote = m.blocks.iter().flat_map(|b| &b.body).find_map(|&i| match &m.insts[i as usize].op {
            Op::Call(_, args) if m.lean_code(i) == Some(171) => Some((args[4], args[5])),
            _ => None,
        });
        let (value, vertex) = wrote.unwrap();
        assert_eq!(value == vertex, whole, "mask {mask}");
    }
}
