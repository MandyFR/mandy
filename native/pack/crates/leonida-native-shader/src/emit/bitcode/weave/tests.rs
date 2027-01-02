//! Several lanes in one thread: random mesh programs make the same outputs in both forms, one lane after the other in an interpreter; and, by hand,
//! the forms of the game's own mesh programs for the card (`render/mesh_forms.rs` of `leonida-native-pc` runs them).

use std::cell::Cell;

use super::super::opt::run_as;
use super::super::{Attr, Bin, Cast, Module, Op, Term, V, pred};
use crate::emit::shader::{Mesh, Shader, flags};

/// A random mesh program of 128 threads that make a vertex and a triangle each: branches and loops its lanes part in, registers joined behind each.
struct Gen {
    s: Shader,
    rng: u64,
    regs: Vec<V>,
    cur: usize,
}

impl Gen {
    fn next(&mut self, n: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 11) % n
    }

    fn reg(&mut self) -> V {
        let n = self.next(self.regs.len() as u64) as usize;
        self.regs[n]
    }

    fn cond(&mut self) -> V {
        let (x, y) = (self.reg(), self.reg());
        let few = self.s.m.i32(3);
        let (x, y) = (self.s.m.bin(self.cur, Bin::And, x, few), self.s.m.bin(self.cur, Bin::And, y, few));
        let p = pred::EQ + self.next(10) as u8;
        self.s.m.cmp(self.cur, p, x, y)
    }

    fn statement(&mut self) {
        let (x, y, c, i32t) = (self.reg(), self.reg(), self.cur, self.s.t.i32);
        let made = match self.next(8) {
            0 => self.s.op(c, "loadInput.i32", Attr::ReadNone, i32t, 4, &[x]),
            1 => self.s.op(c, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[x]),
            2 => {
                let when = self.cond();
                self.s.m.select(c, when, x, y)
            }
            3 => {
                let by = self.s.m.i32(5);
                self.s.m.bin(c, Bin::LShr, x, by)
            }
            n => self.s.m.bin(c, [Bin::Add, Bin::Sub, Bin::Mul, Bin::Xor][n as usize - 4], x, y),
        };
        let to = self.next(self.regs.len() as u64) as usize;
        self.regs[to] = made;
    }

    fn output(&mut self, thread: V) {
        let (v, c, void) = (self.reg(), self.cur, self.s.t.void);
        let (sig, row, col) = (self.next(4) as u32, self.s.m.i32(0), self.next(4) as u8);
        let (sig, col) = (self.s.m.i32(sig), self.s.m.i8(col));
        self.s.op(c, "storeVertexOutput.i32", Attr::NoUnwind, void, 171, &[sig, row, col, v, thread]);
    }

    fn joins(&mut self, at: usize, ways: [(&[V], usize); 2]) {
        let i32t = self.s.t.i32;
        self.regs = (0..self.regs.len())
            .map(|r| {
                let p = self.s.m.phi(at, i32t);
                self.s.m.set_phi(p, ways.iter().map(|(regs, from)| (regs[r], *from)).collect());
                p
            })
            .collect();
    }

    fn code(&mut self, thread: V, depth: u32) {
        for _ in 0..2 + self.next(5) {
            match self.next(9) {
                0 | 1 if depth > 0 => self.branch(thread, depth - 1),
                2 if depth > 0 => self.repeat(thread, depth - 1),
                3 => self.output(thread),
                _ => self.statement(),
            }
        }
    }

    fn branch(&mut self, thread: V, depth: u32) {
        let c = self.cond();
        let [yes, no, join] = [(); 3].map(|()| self.s.m.new_block());
        self.s.m.terminate(self.cur, Term::CondBr(c, yes, no));
        let before = self.regs.clone();
        self.cur = yes;
        self.code(thread, depth);
        let (then, then_end) = (std::mem::replace(&mut self.regs, before), self.cur);
        self.cur = no;
        if self.next(2) == 0 {
            self.code(thread, depth);
        }
        let (other, other_end) = (self.regs.clone(), self.cur);
        for end in [then_end, other_end] {
            self.s.m.terminate(end, Term::Br(join));
        }
        self.cur = join;
        self.joins(join, [(&then, then_end), (&other, other_end)]);
    }

    /// Up to three rounds; a lane may leave in the middle of one.
    fn repeat(&mut self, thread: V, depth: u32) {
        let i32t = self.s.t.i32;
        let [head, on, out] = [(); 3].map(|()| self.s.m.new_block());
        let (pre, before) = (self.cur, self.regs.clone());
        self.s.m.terminate(pre, Term::Br(head));
        let heads: Vec<V> = before.iter().map(|_| self.s.m.phi(head, i32t)).collect();
        let round = self.s.m.phi(head, i32t);
        (self.cur, self.regs) = (head, heads.clone());
        self.code(thread, depth);
        let leaves = self.cond();
        let (middle, in_middle) = (self.cur, self.regs.clone());
        self.s.m.terminate(middle, Term::CondBr(leaves, out, on));
        self.cur = on;
        self.code(thread, depth);
        let (one, few) = (self.s.m.i32(1), self.s.m.i32(3));
        let next = self.s.m.bin(self.cur, Bin::Add, round, one);
        let again = self.s.m.cmp(self.cur, pred::IULT, next, few);
        let (latch, last) = (self.cur, self.regs.clone());
        self.s.m.terminate(latch, Term::CondBr(again, head, out));
        for ((&p, &from), &to) in heads.iter().zip(&before).zip(&last) {
            self.s.m.set_phi(p, vec![(from, pre), (to, latch)]);
        }
        let zero = self.s.m.i32(0);
        self.s.m.set_phi(round, vec![(zero, pre), (next, latch)]);
        self.cur = out;
        self.joins(out, [(&in_middle, middle), (&last, latch)]);
    }
}

fn random_mesh(seed: u64) -> Module {
    let mut s = Shader::new(false);
    s.threads = Some([128, 1, 1]);
    s.mesh = Some(Mesh { max_vertices: 128, max_primitives: 128, topology: 2 });
    let (b, void, i32t) = (s.entry, s.t.void, s.t.i32);
    let n = s.m.i32(128);
    s.op(b, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[n, n]);
    // (Half of them ask the other way.)
    let zero = s.m.i32(0);
    let thread = match seed % 2 {
        0 => s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]),
        _ => s.op(b, "threadIdInGroup.i32", Attr::ReadNone, i32t, 95, &[zero]),
    };
    let alike = s.m.i32(7);
    let read = s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[alike]);
    let mut g = Gen { s, rng: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1, regs: vec![thread, read, alike, thread], cur: b };
    g.code(thread, 3);
    let (last, x) = (g.cur, g.reg());
    g.output(thread);
    g.s.op(last, "emitIndices", Attr::NoUnwind, void, 169, &[thread, x, zero, thread]);
    g.s.m.terminate(last, Term::Ret);
    g.s.m
}

/// A random mesh program as the game's are: what the group draws is read first, one read by another; a thread with a vertex goes on, and makes one. In half of
/// them the group may have no vertex at all, and in half of those it often has none.
fn counted_mesh(seed: u64) -> Module {
    let mut s = Shader::new(false);
    s.threads = Some([128, 1, 1]);
    s.mesh = Some(Mesh { max_vertices: 128, max_primitives: 128, topology: 2 });
    let (b, void, i32t) = (s.entry, s.t.void, s.t.i32);
    let n = s.m.i32(128);
    s.op(b, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[n, n]);
    let thread = s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]);
    let [zero, one, few, all] = [0, 1, 3, 127].map(|k| s.m.i32(k));
    s.op(b, "emitIndices", Attr::NoUnwind, void, 169, &[thread, zero, zero, zero]);
    let first = s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[few]);
    // (By what the group draws it finds its numbers in one place or in another.)
    let [yes, no, join] = [(); 3].map(|()| s.m.new_block());
    let odd = s.m.bin(b, Bin::And, first, one);
    let c = s.m.cmp(b, pred::EQ, odd, zero);
    s.m.terminate(b, Term::CondBr(c, yes, no));
    let there = s.op(yes, "loadInput.i32", Attr::ReadNone, i32t, 4, &[first]);
    let there = s.op(yes, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[there]);
    let other = s.m.bin(no, Bin::Add, first, few);
    s.m.terminate(yes, Term::Br(join));
    s.m.terminate(no, Term::Br(join));
    let found = s.m.phi(join, i32t);
    s.m.set_phi(found, vec![(there, yes), (other, no)]);
    let second = s.op(join, "loadInput.i32", Attr::ReadNone, i32t, 4, &[found]);
    let (few_or_many, more) = (if seed & 2 == 0 { all } else { one }, s.m.i32(seed as u32 & 1));
    let count = s.m.bin(join, Bin::And, second, few_or_many);
    let count = s.m.bin(join, Bin::Add, count, more);
    // (Its vertex, by the console's wave and lane.)
    let (six, sixty_three, fifteen) = (s.m.i32(6), s.m.i32(63), s.m.i32(15));
    let wave = s.m.bin(join, Bin::LShr, thread, six);
    let wave = s.m.bin(join, Bin::And, wave, fifteen);
    let wave = s.m.bin(join, Bin::Shl, wave, six);
    let lane = s.m.bin(join, Bin::And, thread, sixty_three);
    let vertex = s.m.bin(join, Bin::Add, wave, lane);
    let [on, out] = [(); 2].map(|()| s.m.new_block());
    let there = s.m.cmp(join, pred::IUGT, count, vertex);
    s.m.terminate(join, Term::CondBr(there, on, out));
    let third = s.op(on, "loadInput.i32", Attr::ReadNone, i32t, 4, &[second]);
    // (Some groups read one number more for all their vertices, and one of it for each.)
    let [more, behind] = [(); 2].map(|()| s.m.new_block());
    let odd = s.m.bin(on, Bin::And, third, one);
    let c = s.m.cmp(on, pred::EQ, odd, zero);
    s.m.terminate(on, Term::CondBr(c, more, behind));
    let row = s.m.bin(more, Bin::Add, third, few);
    let fourth = s.op(more, "cbufferLoadLegacy.i32", Attr::ReadOnly, i32t, 59, &[row]);
    let own = s.m.bin(more, Bin::Xor, fourth, vertex);
    s.m.terminate(more, Term::Br(behind));
    let fifth = s.m.phi(behind, i32t);
    s.m.set_phi(fifth, vec![(own, more), (third, on)]);
    let mut g = Gen { s, rng: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1, regs: vec![vertex, fifth, found, count], cur: behind };
    g.code(thread, 3);
    g.output(thread);
    let (last, x) = (g.cur, g.reg());
    g.s.op(last, "emitIndices", Attr::NoUnwind, void, 169, &[thread, x, zero, thread]);
    g.s.m.terminate(last, Term::Br(out));
    g.s.m.terminate(out, Term::Ret);
    g.s.m
}

/// A random mesh program that asks twice whether its thread has a vertex, as the game's do: it makes it, makes its triangle, and then hands the vertex on.
/// `more`: how many vertices there are for a count of none, 1 as in the game's.
fn asked_twice(seed: u64, more: u32) -> Module {
    let mut s = Shader::new(false);
    s.threads = Some([128, 1, 1]);
    s.mesh = Some(Mesh { max_vertices: 128, max_primitives: 128, topology: 2 });
    let (b, void, i32t) = (s.entry, s.t.void, s.t.i32);
    let n = s.m.i32(128);
    s.op(b, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[n, n]);
    let thread = s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]);
    let [zero, few, seven, all, most] = [0, 3, 7, 127, 128].map(|k| s.m.i32(k));
    s.op(b, "emitIndices", Attr::NoUnwind, void, 169, &[thread, zero, zero, zero]);
    let counts = s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[few]);
    let (more, one) = (s.m.i32(more), s.m.i32(1));
    let vertices = s.m.bin(b, Bin::And, counts, all);
    let vertices = s.m.bin(b, Bin::Add, vertices, more);
    let higher = s.m.bin(b, Bin::LShr, counts, seven);
    let triangles = s.m.bin(b, Bin::And, higher, all);
    let triangles = s.m.bin(b, Bin::Add, triangles, one);
    let has = s.m.cmp(b, pred::IUGT, vertices, thread);
    let [on, off, meet] = [(); 3].map(|()| s.m.new_block());
    s.m.terminate(b, Term::CondBr(has, on, off));
    s.m.terminate(off, Term::Br(meet));
    let mut g = Gen { s, rng: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1, regs: vec![thread, counts, vertices, few], cur: on };
    g.code(thread, 2);
    let (end, made) = (g.cur, g.regs.clone());
    g.s.m.terminate(end, Term::Br(meet));
    g.cur = meet;
    g.joins(meet, [(&made, end), (&[zero; 4], off)]);
    let held = g.regs.clone();
    // The triangle, where there is one; no group has more vertices than it may have.
    let s = &mut g.s;
    let none = s.m.cmp(meet, pred::EQ, vertices, zero);
    let many = s.m.cmp(meet, pred::IULT, most, vertices);
    let wrong = s.m.bin(meet, Bin::Or, none, many);
    let has_one = s.m.cmp(meet, pred::IUGT, triangles, thread);
    let yes = s.m.bool(true);
    let without = s.m.select(meet, has_one, wrong, yes);
    let [draws, behind, out, end] = [(); 4].map(|()| s.m.new_block());
    s.m.terminate(meet, Term::CondBr(without, behind, draws));
    s.op(draws, "emitIndices", Attr::NoUnwind, void, 169, &[thread, higher, counts, thread]);
    s.m.terminate(draws, Term::Br(behind));
    let without = s.m.select(behind, has, wrong, yes);
    s.m.terminate(behind, Term::CondBr(without, end, out));
    for (n, &v) in held.iter().enumerate() {
        let (sig, col) = (s.m.i32(n as u32), s.m.i8(0));
        let packed = s.m.bin(out, Bin::LShr, v, seven);
        for (col, v) in [(col, v), (s.m.i8(1), packed)] {
            s.op(out, "storeVertexOutput.i32", Attr::NoUnwind, void, 171, &[sig, zero, col, v, thread]);
        }
    }
    s.m.terminate(out, Term::Br(end));
    s.m.terminate(end, Term::Ret);
    g.s.m
}

/// What is handed on is the same, and a vertex waits for no triangle.
#[test]
fn random_mesh_programs_that_ask_twice_hand_on_the_same() {
    let _once = crate::emit::DoneOnce::here();
    // (Where there may be no vertex at all, the two questions are two.)
    let mut joins = [[0; 2]; 2];
    for seed in 1..=150u64 {
        for more in [0, 1] {
            let plain = asked_twice(seed, more);
            let mut m = asked_twice(seed, more);
            m.optimise_for(super::super::opt::DEFAULT, false, false);
            let mut parts = asked_twice(seed, more);
            m.optimise_lean(u32::MAX, false);
            parts.optimise_lean_parts(crate::emit::lean_part::USUAL);
            for (n, m) in [&m, &parts].into_iter().enumerate() {
                m.well_formed().unwrap();
                joins[more as usize][n] += m.blocks.iter().map(|b| b.phis.len()).sum::<usize>();
            }
            for n in 0..3u32 {
                let inputs: Vec<u32> = (0..13).map(|i: u32| (seed as u32 ^ n).wrapping_mul(0x9e37_79b9).rotate_left(i * 5) >> (n * 9)).collect();
                let want = handed_on(&plain, 128, &inputs);
                assert_eq!(handed_on(&m, 128, &inputs), want, "seed {seed}, {more}");
                assert_eq!(handed_on(&parts, 128, &inputs), want, "seed {seed}, {more}, in parts");
            }
        }
    }
    println!("joins: {joins:?}");
    // (Each program joins at least one number for the vertex where the two are two.)
    assert!((0..2).all(|n| joins[1][n] + 150 <= joins[0][n]), "{joins:?}");
}

/// Folded into rounds of 32 threads, with what those do alike in front of them and without: the same outputs, and of what the group draws nothing is asked twice.
#[test]
fn random_mesh_programs_in_rounds_hand_on_the_same() {
    let asked = |m: &Module, inputs: &[u32]| (0..32).map(|thread| run_as(m, inputs, thread).len()).sum::<usize>();
    let mut less = 0;
    for seed in 1..=150u64 {
        for program in [random_mesh, counted_mesh] {
            let plain = program(seed);
            let [mut m, mut without] = [(); 2].map(|()| program(seed));
            let i32t = m.int(32);
            assert!(m.lean_fold_mesh_as(4, i32t, true) && without.lean_fold_mesh_as(4, i32t, false));
            m.well_formed().unwrap();
            let mut cleaned = program(seed);
            cleaned.optimise_for(super::super::opt::DEFAULT, false, false);
            cleaned.optimise_lean(u32::MAX, false);
            assert!(cleaned.lean_fold_mesh_as(4, i32t, true));
            cleaned.well_formed().unwrap();
            for n in 0..3u32 {
                let inputs: Vec<u32> = (0..13).map(|i: u32| (seed as u32 ^ n).wrapping_mul(0x9e37_79b9).rotate_left(i * 5) >> (n * 9)).collect();
                let want = handed_on(&plain, 128, &inputs);
                for (what, form) in [("ahead", &m), ("as before", &without), ("cleaned", &cleaned)] {
                    assert_eq!(handed_on(form, 32, &inputs), want, "seed {seed}, {what}");
                }
                less += usize::from(asked(&m, &inputs) < asked(&without, &inputs));
            }
        }
    }
    println!("{less} of 900 write less down in all");
}

/// What `threads` threads hand on, each output with all it says, in one order.
fn handed_on(m: &Module, threads: u32, inputs: &[u32]) -> Vec<(String, Vec<u64>)> {
    let mut all = Vec::new();
    for thread in 0..threads {
        let made = run_as(m, inputs, thread);
        assert_eq!(made.last().unwrap().0, "ret");
        all.push(made.into_iter().filter(|(name, _)| name.contains("Output.") || name.contains("emitIndices")));
    }
    // (Of one place written twice the last counts: each by its turn.)
    let mut last = std::collections::BTreeMap::new();
    for (name, args) in all.into_iter().flatten() {
        let (place, value) = if args[0] == 171 { ([&args[..4], &args[5..]].concat(), vec![args[4]]) } else { (args[..2].to_vec(), args[2..].to_vec()) };
        last.insert((name, place), value);
    }
    last.into_iter().map(|((name, place), value)| (name, [place, value].concat())).collect()
}

#[test]
fn random_mesh_programs_hand_on_the_same() {
    let (mut woven, mut refused) = (0, std::collections::BTreeMap::new());
    for seed in 1..=60u64 {
        let plain = random_mesh(seed);
        for lanes in [2u32, 4] {
            let mut m = random_mesh(seed);
            if let Err(why) = m.weave(lanes as usize, 128) {
                *refused.entry(why).or_insert(0) += 1;
                continue;
            }
            woven += 1;
            m.well_formed().unwrap();
            let mut cleaned = random_mesh(seed);
            cleaned.weave(lanes as usize, 128).unwrap();
            cleaned.optimise_for(super::super::opt::DEFAULT, false, false);
            cleaned.optimise_lean(u32::MAX, false);
            cleaned.join_nought_for_nothing();
            cleaned.well_formed().unwrap();
            for n in 0..3u32 {
                let inputs: Vec<u32> = (0..13).map(|i: u32| (seed as u32 ^ n).wrapping_mul(0x9e37_79b9).rotate_left(i * 5) >> (n * 9)).collect();
                let want = handed_on(&plain, 128, &inputs);
                assert!(want.len() >= 256, "seed {seed}");
                assert_eq!(handed_on(&m, 128 / lanes, &inputs), want, "seed {seed}, {lanes} lanes");
                assert_eq!(handed_on(&cleaned, 128 / lanes, &inputs), want, "seed {seed}, {lanes} lanes, cleaned");
            }
        }
    }
    assert!(woven > 100, "{woven} woven, {refused:?}");
}

#[test]
fn what_threads_do_together_is_refused_and_nothing_changes() {
    type More = fn(&mut Shader, usize);
    let cases: [(&str, More); 4] = [
        ("a store", |s, b| {
            let (uav, z, u, mask, align) = (s.root_uav_handle(0), s.m.i32(0), s.m.undef(s.t.i32), s.m.i8(1), s.m.i32(4));
            let void = s.t.void;
            s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, z, u, z, u, u, u, mask, align]);
        }),
        ("a sum over the wave", |s, b| {
            let (i32t, z, n) = (s.t.i32, s.m.i8(0), s.m.i32(5));
            s.op(b, "waveActiveOp.i32", Attr::NoUnwind, i32t, 119, &[n, z, z]);
        }),
        ("a barrier", |s, b| {
            let (void, mode) = (s.t.void, s.m.i32(9));
            s.op(b, "barrier", Attr::NoDuplicate, void, 80, &[mode]);
        }),
        ("the thread's place in the world", |s, b| {
            let (i32t, z) = (s.t.i32, s.m.i32(0));
            s.op(b, "threadId.i32", Attr::ReadNone, i32t, 93, &[z]);
        }),
    ];
    for (what, more) in cases {
        let mut s = Shader::new(false);
        let (b, i32t, z) = (s.entry, s.t.i32, s.m.i32(0));
        s.op(b, "threadIdInGroup.i32", Attr::ReadNone, i32t, 95, &[z]);
        more(&mut s, b);
        s.m.terminate(b, Term::Ret);
        s.m.single_latches();
        let is = |m: &Module| format!("{:?} {:?}", m.blocks, m.insts);
        let was = is(&s.m);
        assert!(s.m.weave(4, 128).is_err(), "{what}");
        assert_eq!(is(&s.m), was, "{what}: nothing changed");
    }
}

thread_local! {
    /// The mesh programs of this thread write what they hand on into a buffer too ([`tell`]).
    static TELLS: Cell<bool> = const { Cell::new(false) };
}

/// The view that buffer has in the heap. (`render/mesh_forms.rs` has the same number, and the places below.)
const TOLD: u32 = 900_000;

/// Behind each output of the finished program a store of the same value: a MiB for each group, 2 KiB there for each vertex, from 256 KiB on for each
/// triangle, from 512 KiB on the corners of the triangles, at 576 KiB the two counts.
pub(crate) fn tell(s: &mut Shader) {
    if !TELLS.get() || s.mesh.is_none() {
        return;
    }
    let (i32t, handle, void) = (s.t.i32, s.t.handle, s.t.void);
    s.flags |= flags::RESOURCE_HEAP | flags::RAW_BUFFERS | 1 << 16;
    for b in s.m.lean_reached_blocks() {
        for i in std::mem::take(&mut s.m.blocks[b].body) {
            s.m.blocks[b].body.push(i);
            let Op::Call(_, args) = s.m.insts[i as usize].op.clone() else { continue };
            let k = |s: &mut Shader, v: u32| s.m.i32(v);
            let times = |s: &mut Shader, v: V, by: u32| {
                let by = s.m.i32(by);
                s.m.bin(b, Bin::Mul, v, by)
            };
            let (at, values) = match s.m.dx_code(i) {
                Some(code @ (171 | 172)) => {
                    let col = s.m.int_value(args[3]).unwrap() as u32;
                    let (whose, sig, row) = (times(s, args[5], 2048), times(s, args[1], 64), times(s, args[2], 16));
                    let more = k(s, col * 4 + if code == 172 { 256 << 10 } else { 0 });
                    let at = s.m.bin(b, Bin::Add, whose, sig);
                    let at = s.m.bin(b, Bin::Add, at, row);
                    let v = if s.m.type_of(args[4]) == i32t { args[4] } else { s.m.cast(b, Cast::Bitcast, args[4], i32t) };
                    (s.m.bin(b, Bin::Add, at, more), vec![v])
                }
                Some(169) => {
                    let (at, more) = (times(s, args[1], 16), k(s, 512 << 10));
                    (s.m.bin(b, Bin::Add, at, more), args[2..5].to_vec())
                }
                Some(168) => (k(s, 576 << 10), args[1..3].to_vec()),
                _ => continue,
            };
            let zero = k(s, 0);
            let group = s.op(b, "groupId.i32", Attr::ReadNone, i32t, 94, &[zero]);
            let group = times(s, group, 1 << 20);
            let at = s.m.bin(b, Bin::Add, at, group);
            let (slot, no) = (k(s, TOLD), s.m.bool(false));
            let h = s.op(b, "createHandleFromHeap", Attr::ReadNone, handle, 218, &[slot, no, no]);
            let h = s.annotate(b, h, 11 | 0x1000, 0);
            let (u, mask, align) = (s.m.undef(i32t), s.m.i8((1 << values.len()) - 1), k(s, 4));
            let v = |n: usize| values.get(n).copied().unwrap_or(u);
            s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[h, at, u, v(0), v(1), v(2), v(3), mask, align]);
        }
    }
}

impl Module {
    fn lean_reached_blocks(&self) -> Vec<usize> {
        self.analyze().0
    }
}

/// `LEONIDA_NATIVE_TEST_CONTAINERS`: a folder of the game's mesh programs, `<hash>.bin`. Into `LEONIDA_NATIVE_TEST_FORMS` goes each with one, two and
/// four lanes in a thread, `<hash>.<lanes>.dxil`, and as `<hash>.<lanes>.told.dxil` one that also writes down what it hands on.
#[test]
#[ignore = "wants the game's programs"]
fn the_forms_of_the_games_mesh_programs() {
    use crate::emit;
    let folder = |name: &str| std::path::PathBuf::from(std::env::var_os(name).expect(name));
    let (from, to) = (folder("LEONIDA_NATIVE_TEST_CONTAINERS"), folder("LEONIDA_NATIVE_TEST_FORMS"));
    std::fs::create_dir_all(&to).unwrap();
    // (As `leonida-native-pack` says it for NVIDIA's cards.)
    emit::set_view_heap_limit(999_999);
    emit::set_view_title_limit(606_782);
    emit::set_no_root_lists();
    emit::set_no_rr();
    emit::set_host_nvidia(true);
    emit::set_host_max_wave(32);
    emit::set_lean(true);
    let mut files: Vec<_> = std::fs::read_dir(from).unwrap().map(|f| f.unwrap().path()).collect();
    files.sort();
    let work = || {
        for file in &files {
            let (name, container) = (file.file_stem().unwrap().to_str().unwrap(), std::fs::read(file).unwrap());
            let mut sizes = Vec::new();
            for lanes in [1, 2, 4] {
                for tells in [false, true] {
                    TELLS.set(tells);
                    let bound = || emit::with_own_turns(|| emit::with_rooted(true, || emit::with_tables(true, || emit::translate(&container))));
                    let made = emit::with_mesh_lanes(lanes, bound);
                    let code = made.unwrap_or_else(|e| panic!("{name}: {e}")).dxil;
                    sizes.push(code.len());
                    std::fs::write(to.join(format!("{name}.{lanes}{}.dxil", if tells { ".told" } else { "" })), code).unwrap();
                }
            }
            println!("{name}: {} bytes, {} with two lanes, {} with four", sizes[0], sizes[2], sizes[4]);
        }
    };
    std::thread::scope(|s| std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).unwrap().join().unwrap());
}
