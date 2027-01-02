//! Random programs whose branches often do on one side what they do on the other, run as whole waves (`lean/waves_tests.rs`): each lane stores what it did. And
//! what may not move, one by one.

use super::super::lean::waves_tests::{holds_of, twinned};
use super::*;
use crate::emit::shader::Shader;

type Pass = fn(&mut Module) -> usize;
const PASSES: [(&str, Pass); 2] = [("once ahead", Module::once_ahead), ("once behind", Module::once_behind)];

#[test]
fn what_two_sides_do_alike_is_done_once_and_every_lane_stores_what_it_did() {
    for (what, pass) in PASSES {
        for lanes in [64, 32] {
            let found = std::cell::Cell::new(0);
            holds_of(twinned, what, lanes, 1..=700, &|m| found.set(found.get() + pass(m)));
            assert!(found.get() > 100, "{what}: {} found", found.get());
            // And behind the usual passes, which make one value of many.
            let found = std::cell::Cell::new(0);
            let clean = |m: &mut Module| {
                m.optimise_for(ALL, lanes == 32, lanes == 64);
                found.set(found.get() + pass(m));
                m.optimise_for(ALL, lanes == 32, lanes == 64);
            };
            holds_of(twinned, what, lanes, 2000..=2500, &clean);
            assert!(found.get() > 20, "{what} behind the usual passes: {} found", found.get());
        }
    }
}

/// A branch on lane input 0 with the same lines on both sides, and how many of `name` are left when `pass` has run.
struct Both {
    s: Shader,
    entry: usize,
    sides: [usize; 2],
    join: usize,
    own: V,
}

impl Both {
    /// With a branch each lane takes by itself (`apart`), or all alike.
    fn new(apart: bool) -> Self {
        let mut s = Shader::new(false);
        let entry = s.entry;
        let (i32t, zero) = (s.t.i32, s.m.i32(0));
        let own = s.op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[zero]);
        let on = if apart { own } else { s.op(entry, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[own]) };
        let five = s.m.i32(5);
        let c = s.m.cmp(entry, pred::IULT, on, five);
        let [yes, no, join] = [(); 3].map(|()| s.m.new_block());
        s.m.terminate(entry, Term::CondBr(c, yes, no));
        s.m.terminate(yes, Term::Br(join));
        s.m.terminate(no, Term::Br(join));
        s.m.terminate(join, Term::Ret);
        Self { s, entry, sides: [yes, no], join, own }
    }

    fn view(&mut self, place: u32) -> V {
        let place = self.s.m.i32(place);
        self.s.heap_handle(self.entry, place, false, false, (11 | 0x1000, 0))
    }

    fn read(&mut self, b: usize, view: V, at: V) -> V {
        let (u, one, align, ret) = (self.s.m.undef(self.s.t.i32), self.s.m.i8(1), self.s.m.i32(4), self.s.t.res_ret);
        let r = self.s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, ret, 139, &[view, at, u, one, align]);
        self.s.m.extract(b, r, 0)
    }

    fn store(&mut self, b: usize, view: V, at: V, x: V) {
        let (u, one, align, void) = (self.s.m.undef(self.s.t.f32), self.s.m.i8(1), self.s.m.i32(4), self.s.t.void);
        let none = self.s.m.undef(self.s.t.i32);
        self.s.op(b, "rawBufferStore.f32", Attr::NoUnwind, void, 140, &[view, at, none, x, u, u, u, one, align]);
    }

    /// What each side makes, joined where they meet and stored.
    fn keep(&mut self, view: V, made: [V; 2]) {
        let f32t = self.s.t.f32;
        let p = self.s.m.phi(self.join, f32t);
        let [yes, no] = self.sides;
        self.s.m.set_phi(p, vec![(made[0], yes), (made[1], no)]);
        let at = self.s.m.i32(64);
        self.store(self.join, view, at, p);
    }

    /// Calls of `name` per block: in front, on both sides, where they meet.
    fn stand(&self, name: &str) -> [usize; 4] {
        let m = &self.s.m;
        assert!(m.well_formed().is_ok());
        let of = |b: usize| m.blocks[b].body.iter().filter(|&&i| matches!(&m.insts[i as usize].op, Op::Call(f, _) if m.funcs[*f as usize].name.starts_with(name))).count();
        [self.entry, self.sides[0], self.sides[1], self.join].map(of)
    }
}

const READ: &str = "dx.op.rawBufferLoad";

#[test]
fn a_read_both_sides_make_goes_ahead_but_not_out_of_a_branch_the_wave_takes_together() {
    for (apart, expected) in [(true, [1, 0, 0, 0]), (false, [0, 1, 1, 0])] {
        let mut b = Both::new(apart);
        let (view, own) = (b.view(1), b.own);
        let made = b.sides.map(|side| {
            // (Its place is made on both sides, too.)
            let k = b.s.m.i32(4);
            let at = b.s.m.bin(side, Bin::Shl, own, k);
            let x = b.read(side, view, at);
            // And something of its own.
            let y = b.s.m.f32((side as f32).to_bits());
            b.s.m.bin(side, Bin::Add, x, y)
        });
        b.keep(view, made);
        b.s.m.once_ahead();
        assert_eq!(b.stand(READ), expected, "apart {apart}");
    }
}

#[test]
fn a_read_stays_behind_a_write_of_its_side() {
    for written in [[false, true], [true, false], [true, true]] {
        let mut b = Both::new(true);
        let (view, own) = (b.view(1), b.own);
        let mut n = 0;
        let made = b.sides.map(|side| {
            if written[n] {
                let (at, x) = (b.s.m.i32(0), b.s.m.f32(0x3f80_0000));
                b.store(side, view, at, x);
            }
            n += 1;
            b.read(side, view, own)
        });
        b.keep(view, made);
        b.s.m.once_ahead();
        assert_eq!(b.stand(READ), [0, 1, 1, 0], "{written:?}");
    }
}

#[test]
fn a_read_goes_behind_with_a_join_of_its_places_but_not_past_a_write() {
    for (writes, expected) in [(false, [0, 0, 0, 1]), (true, [0, 1, 1, 0])] {
        let mut b = Both::new(true);
        let (view, own) = (b.view(1), b.own);
        let made = b.sides.map(|side| {
            let k = b.s.m.i32(4 * side as u32);
            let at = b.s.m.bin(side, Bin::Xor, own, k);
            let x = b.read(side, view, at);
            if writes {
                let (at, one) = (b.s.m.i32(0), b.s.m.f32(0x3f80_0000));
                b.store(side, view, at, one);
            }
            x
        });
        b.keep(view, made);
        b.s.m.once_behind();
        assert_eq!(b.stand(READ), expected, "writes {writes}");
        if !writes {
            // One join: of the numbers the places differ by.
            assert_eq!(b.s.m.blocks[b.join].phis.len(), 1);
        }
    }
}

#[test]
fn reads_of_two_views_stay_and_so_does_a_value_that_is_asked_for_on_its_side() {
    // Two views: a handle is no value that can be joined.
    let mut b = Both::new(true);
    let (views, own) = ([b.view(1), b.view(2)], b.own);
    let mut n = 0;
    let made = b.sides.map(|side| {
        n += 1;
        b.read(side, views[n - 1], own)
    });
    b.keep(views[0], made);
    assert_eq!(b.s.m.once_ahead() + b.s.m.once_behind(), 0);
    assert_eq!(b.stand(READ), [0, 1, 1, 0]);
    // One side stores what it read.
    let mut b = Both::new(true);
    let (view, own) = (b.view(1), b.own);
    let made = b.sides.map(|side| {
        let k = b.s.m.i32(4 * side as u32);
        let at = b.s.m.bin(side, Bin::Xor, own, k);
        b.read(side, view, at)
    });
    let at = b.s.m.i32(0);
    let yes = b.sides[0];
    b.store(yes, view, at, made[0]);
    b.keep(view, made);
    assert_eq!(b.s.m.once_behind(), 0);
}

/// What asks the other lanes, or the quad, is asked of other lanes in front of a branch or behind it.
#[test]
fn what_asks_the_lanes_around_stays_on_its_side() {
    for behind in [false, true] {
        let mut b = Both::new(true);
        let (view, own) = (b.view(1), b.own);
        let (i32t, f32t) = (b.s.t.i32, b.s.t.f32);
        let made = b.sides.map(|side| {
            let k = if behind { b.s.m.i32(side as u32) } else { own };
            let x = b.s.op(side, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[k]);
            let x = b.s.m.cast(side, Cast::UiToFp, x, f32t);
            // How it changes across the quad.
            b.s.op(side, "unary.f32", Attr::ReadNone, f32t, 83, &[x])
        });
        b.keep(view, made);
        assert_eq!(if behind { b.s.m.once_behind() } else { b.s.m.once_ahead() }, 0);
        assert_eq!((b.stand("dx.op.waveReadLaneFirst"), b.stand("dx.op.unary")), ([0, 1, 1, 0], [0, 1, 1, 0]));
    }
}
