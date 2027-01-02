//! The clean-up stage over whole waves. Random programs whose lanes go their own ways, ask each other and read views run as all lanes of a wave at once,
//! of 32 lanes and of 64: behind the stage, behind each part of it (`emit::lean_part`) and behind the usual passes each lane stores what it did. The lanes
//! part at a branch and are together again where every way out of it meets.

use std::collections::HashMap;

use super::super::super::{Attr, Bin, Cast, Const, Module, Op, Term, V, pred, successors};
use super::super::{ALL, mask, signed};
use crate::emit::shader::Shader;
use crate::emit::{Radeon, TEST_RADEON, lean_part, lower::TEST_HOST_WAVE32};

/// A value of one lane: a number, or the parts of a structure.
type Val = [u64; 5];
/// What one lane stored: the place in the heap, the byte and the number.
type Stores = Vec<[u64; 3]>;

/// The lanes of a wave in the middle of a program.
struct Wave<'m> {
    m: &'m Module,
    seed: u32,
    /// The block every way out of a block meets in (`usize::MAX`: the end).
    meets: Vec<usize>,
    vals: Vec<Vec<Option<Val>>>,
    from: Vec<usize>,
    memory: Vec<HashMap<(u64, u64), u64>>,
    stores: Vec<Stores>,
    steps: usize,
}

/// What stands in a buffer at the start.
fn first(seed: u32, view: u64, byte: u64) -> u64 {
    let x = (seed ^ view as u32 ^ (byte as u32 >> 2).wrapping_mul(0x9E37_79B9)).wrapping_mul(0x85EB_CA6B);
    // (Small ones are met more often.)
    u64::from(if x >> 30 == 0 { x & 7 } else { x ^ x >> 15 })
}

/// For each block, the nearest one that every way from it to the end goes through.
fn meets(m: &Module) -> Vec<usize> {
    let (n, reached) = (m.blocks.len(), m.reached());
    let mut behind = vec![vec![true; n]; n];
    let mut changed = true;
    while changed {
        changed = false;
        for b in (0..n).rev().filter(|&b| reached[b]) {
            let to = successors(m.blocks[b].term);
            let mut all = vec![to.len != 0; n];
            for &t in &to.to[..to.len] {
                all.iter_mut().zip(&behind[t]).for_each(|(a, &b)| *a &= b);
            }
            all[b] = true;
            if all != behind[b] {
                (behind[b], changed) = (all, true);
            }
        }
    }
    let count = |b: usize| behind[b].iter().filter(|&&x| x).count();
    (0..n).map(|b| if reached[b] { (0..n).filter(|&p| p != b && behind[b][p]).max_by_key(|&p| count(p)).unwrap_or(usize::MAX) } else { usize::MAX }).collect()
}

/// Every lane's stores when `m` runs on a wave of `lanes`.
fn run(m: &Module, lanes: usize, seed: u32) -> Vec<Stores> {
    let mut w = Wave {
        m,
        seed,
        meets: meets(m),
        vals: vec![vec![None; m.insts.len()]; lanes],
        from: vec![usize::MAX; lanes],
        memory: vec![HashMap::new(); lanes],
        stores: vec![Vec::new(); lanes],
        steps: 0,
    };
    w.go(0, (0..lanes).collect(), usize::MAX);
    w.stores
}

impl Wave<'_> {
    /// The lanes `on` from block `b` on, until they are at `stop`.
    fn go(&mut self, mut b: usize, on: Vec<usize>, stop: usize) {
        while b != stop {
            self.steps += 1;
            assert!(self.steps < 200_000, "still running");
            self.block(b, &on);
            on.iter().for_each(|&l| self.from[l] = b);
            match self.m.blocks[b].term.expect("a terminator") {
                Term::Ret => return,
                Term::Br(t) => b = t,
                Term::CondBr(c, t, f) => {
                    let (yes, no): (Vec<_>, Vec<_>) = on.iter().partition(|&&l| self.eval(l, c) != 0);
                    if yes.is_empty() || no.is_empty() {
                        b = if no.is_empty() { t } else { f };
                        continue;
                    }
                    let meet = self.meets[b];
                    self.go(t, yes, meet);
                    self.go(f, no, meet);
                    if meet == usize::MAX {
                        return;
                    }
                    b = meet;
                }
            }
        }
    }

    fn val(&self, l: usize, v: V) -> Val {
        match v {
            V::Inst(i) => self.vals[l][i as usize].expect("a value defined before its use"),
            V::Const(c) => {
                let x = match (&self.m.consts[c as usize].1, self.m.int_bits(self.m.consts[c as usize].0)) {
                    (Const::Int(x), Some(bits)) => *x as u64 & mask(bits),
                    (Const::Float(bits), _) => u64::from(*bits),
                    _ => 0,
                };
                [x, 0, 0, 0, 0]
            }
            _ => panic!("a global or function as a value"),
        }
    }

    fn eval(&self, l: usize, v: V) -> u64 {
        self.val(l, v)[0]
    }

    fn block(&mut self, b: usize, on: &[usize]) {
        let blk = &self.m.blocks[b];
        for &l in on {
            let joined: Vec<(u32, Val)> = blk
                .phis
                .iter()
                .map(|&p| {
                    let Op::Phi(incoming) = &self.m.insts[p as usize].op else { panic!("a join") };
                    let v = incoming.iter().find(|x| x.1 == self.from[l]).expect("a value for the edge taken");
                    (p, self.val(l, v.0))
                })
                .collect();
            joined.into_iter().for_each(|(p, x)| self.vals[l][p as usize] = Some(x));
        }
        for &i in &blk.body {
            let made: Vec<Val> = match &self.m.insts[i as usize].op {
                Op::Call(f, args) => self.call(self.m.funcs[*f as usize].name.as_str(), args, on),
                op => on.iter().map(|&l| self.plain(l, op, self.m.int_bits(self.m.insts[i as usize].ty))).collect(),
            };
            for (&l, x) in on.iter().zip(made) {
                self.vals[l][i as usize] = Some(x);
            }
        }
    }

    fn plain(&self, l: usize, op: &Op, bits: Option<u32>) -> Val {
        let e = |v: V| self.eval(l, v);
        let one = |x: u64| [x, 0, 0, 0, 0];
        match op {
            Op::Extract(v, n) => one(self.val(l, *v)[*n as usize]),
            Op::Select(c, t, f) => self.val(l, if e(*c) != 0 { *t } else { *f }),
            Op::Bin(op, x, y) => {
                let (x, y, bits) = (e(*x), e(*y), bits.expect("whole numbers"));
                assert!(!matches!(op, Bin::Shl | Bin::LShr | Bin::AShr) || y < u64::from(bits), "shifted by {y}");
                one(mask(bits)
                    & match op {
                        Bin::Add => x.wrapping_add(y),
                        Bin::Sub => x.wrapping_sub(y),
                        Bin::Mul => x.wrapping_mul(y),
                        Bin::And => x & y,
                        Bin::Or => x | y,
                        Bin::Xor => x ^ y,
                        Bin::Shl => x << y,
                        Bin::LShr => x >> y,
                        Bin::AShr => (signed(bits, x) >> y) as u64,
                        _ => panic!("no division here"),
                    })
            }
            Op::Cmp(p, x, y) => {
                let bits = self.m.int_bits(self.m.type_of(*x)).expect("whole numbers");
                let (x, y) = (e(*x), e(*y));
                let (sx, sy) = (signed(bits, x), signed(bits, y));
                one(u64::from(match *p {
                    pred::EQ => x == y,
                    pred::NE => x != y,
                    pred::IUGT => x > y,
                    pred::IUGE => x >= y,
                    pred::IULT => x < y,
                    pred::IULE => x <= y,
                    pred::SGT => sx > sy,
                    pred::SGE => sx >= sy,
                    pred::SLT => sx < sy,
                    _ => sx <= sy,
                }))
            }
            Op::Cast(op, x) => {
                let from = self.m.int_bits(self.m.type_of(*x));
                let x = e(*x);
                one(match (op, from, bits) {
                    (Cast::Bitcast | Cast::ZExt, _, _) => x,
                    (Cast::SExt, Some(f), Some(t)) => signed(f, x) as u64 & mask(t),
                    (Cast::Trunc, _, Some(t)) => x & mask(t),
                    _ => panic!("a cast the generator does not make"),
                })
            }
            _ => panic!("an instruction the generator does not make"),
        }
    }

    /// A call by the lanes `on`, together: what each gets.
    fn call(&mut self, name: &str, args: &[V], on: &[usize]) -> Vec<Val> {
        let a = |w: &Self, l: usize, n: usize| w.eval(l, args[n]);
        let code = a(self, on[0], 0);
        let one = |x: u64| [x, 0, 0, 0, 0];
        let all = |x: Val| vec![x; on.len()];
        let word = |w: &Self, bits: &dyn Fn(&Self, usize) -> bool| {
            let mut words = [0; 5];
            on.iter().filter(|&&l| bits(w, l)).for_each(|&l| words[l / 32] |= 1 << (l % 32));
            words
        };
        let each = |w: &Self, f: &dyn Fn(&Self, usize) -> u64| on.iter().map(|&l| one(f(w, l))).collect::<Vec<_>>();
        match code {
            // (loadInput: a lane's own numbers, some the same in all lanes)
            4 => each(self, &|w, l| match a(w, l, 1) {
                0 => l as u64,
                1 => u64::from(w.seed),
                n => first(w.seed, n, 4 * (l as u64 >> (n % 5))),
            }),
            30 => each(self, &|w, l| u64::from((a(w, l, 1) as u32).reverse_bits())),
            31 => each(self, &|w, l| u64::from((a(w, l, 1) as u32).count_ones())),
            32 => each(self, &|w, l| match a(w, l, 1) as u32 {
                0 => u64::from(u32::MAX),
                x => u64::from(x.trailing_zeros()),
            }),
            37 => each(self, &|w, l| signed(32, a(w, l, 1)).max(signed(32, a(w, l, 2))) as u64 & mask(32)),
            38 => each(self, &|w, l| signed(32, a(w, l, 1)).min(signed(32, a(w, l, 2))) as u64 & mask(32)),
            39 => each(self, &|w, l| a(w, l, 1).max(a(w, l, 2))),
            40 => each(self, &|w, l| a(w, l, 1).min(a(w, l, 2))),
            48 | 49 => each(self, &|w, l| a(w, l, 1).wrapping_mul(a(w, l, 2)).wrapping_add(a(w, l, 3)) & mask(32)),
            52 => each(self, &|w, l| a(w, l, 3) >> (a(w, l, 2) & 31) & mask(a(w, l, 1) as u32 & 31)),
            111 => each(self, &|_, l| l as u64),
            112 => all(one(self.from.len() as u64)),
            113 => all(one(u64::from(on.iter().any(|&l| a(self, l, 1) != 0)))),
            114 => all(one(u64::from(on.iter().all(|&l| a(self, l, 1) != 0)))),
            115 => all(one(u64::from(on.iter().all(|&l| a(self, l, 1) == a(self, on[0], 1))))),
            116 => all(word(self, &|w, l| a(w, l, 1) != 0)),
            117 => each(self, &|w, l| {
                let of = a(w, l, 2) as usize;
                assert!(on.contains(&of), "lane {of} is asked and is not there");
                a(w, of, 1)
            }),
            118 => all(one(a(self, on[0], 1))),
            119 => {
                assert_eq!(a(self, on[0], 2), 0, "a sum");
                all(one(on.iter().fold(0, |s, &l| s + a(self, l, 1)) & mask(32)))
            }
            120 => {
                let op = a(self, on[0], 2);
                let join = |x: u64, y: u64| [x & y, x | y, x ^ y][op as usize];
                all(one(on.iter().map(|&l| a(self, l, 1)).reduce(join).expect("a lane")))
            }
            122 => each(self, &|w, l| {
                let of = l & !3 | a(w, l, 2) as usize;
                assert!(on.contains(&of), "a quad's lane {of} is asked and is not there");
                a(w, of, 1)
            }),
            123 => each(self, &|w, l| {
                let of = l ^ [1, 2, 3][a(w, l, 2) as usize];
                assert!(on.contains(&of), "a quad's lane {of} is asked and is not there");
                a(w, of, 1)
            }),
            135 => all(one(on.iter().filter(|&&l| a(self, l, 1) != 0).count() as u64)),
            136 => each(self, &|w, l| on.iter().filter(|&&k| k < l && a(w, k, 1) != 0).count() as u64),
            139 => each_of(on, |l| {
                let ([view, written, ..], at, parts) = (self.val(l, args[1]), a(self, l, 2), a(self, l, 4));
                assert_eq!(at % a(self, l, 5), 0, "a read that is not aligned");
                // (What a view shows that is only read is not written while it is shown so: Direct3D's own rule.)
                let part = |n: u64| match self.memory[l].get(&(view, at + 4 * n)) {
                    _ if parts >> n & 1 == 0 => 0xDEAD_BEEF,
                    Some(&x) if written != 0 => x,
                    _ => first(self.seed, view, at + 4 * n),
                };
                [part(0), part(1), part(2), part(3), 0]
            }),
            140 => {
                for &l in on {
                    let (view, at, x) = (a(self, l, 1), a(self, l, 2), a(self, l, 4));
                    assert_eq!(a(self, l, 8), 1, "one part stored");
                    self.memory[l].insert((view, at), x);
                    self.stores[l].push([view, at, x]);
                }
                all([0; 5])
            }
            // (Its place, and whether it is written.)
            216 => {
                let V::Const(p) = args[2] else { panic!("the properties of a view") };
                let Const::Aggregate(p) = &self.m.consts[p as usize].1 else { panic!("the properties of a view") };
                let written = self.m.int_value(V::Const(p[0])).expect("a number") as u64 & 0x1000;
                each_of(on, |l| [a(self, l, 1), written, 0, 0, 0])
            }
            // A handle that does not say its place differs has one place in all lanes that open it: so AMD's compiler takes it.
            218 => {
                let differs = a(self, on[0], 3) != 0;
                assert!(differs || on.iter().all(|&l| a(self, l, 1) == a(self, on[0], 1)), "a view of several places that is said to be one");
                each(self, &|w, l| a(w, l, 1))
            }
            _ => panic!("{name}: a call the generator does not make"),
        }
    }
}

fn each_of(on: &[usize], f: impl Fn(usize) -> Val) -> Vec<Val> {
    on.iter().map(|&l| f(l)).collect()
}

/// Makes a program of registers, as the lowering does: every register joined at every join.
struct Gen {
    s: Shader,
    rng: u64,
    regs: Vec<V>,
    conds: Vec<V>,
    /// Reads that are made again, and at a neighbour's place.
    last: Option<(V, V)>,
    cur: usize,
    /// How many branches the lanes stand behind that they took one by one.
    apart: u32,
    /// Whether the two sides of a branch are often the same code, with a line more in one.
    twins: bool,
}

impl Gen {
    fn next(&mut self, n: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 11) % n
    }

    fn k(&mut self, x: u32) -> V {
        self.s.m.i32(x)
    }

    fn bin(&mut self, op: Bin, x: V, y: V) -> V {
        self.s.m.bin(self.cur, op, x, y)
    }

    fn cmp(&mut self, p: u8, x: V, y: V) -> V {
        self.s.m.cmp(self.cur, p, x, y)
    }

    fn call(&mut self, name: &str, attr: Attr, code: u32, args: &[V]) -> V {
        let t = &self.s.t;
        let ty = match code {
            113..=115 => t.i1,
            139 => t.res_ret,
            140 => t.void,
            116 => {
                let i = t.i32;
                self.s.m.named_struct("dx.types.fouri32", vec![i; 4])
            }
            _ => t.i32,
        };
        self.s.op(self.cur, name, attr, ty, code, args)
    }

    fn reg(&mut self) -> V {
        let n = self.next(self.regs.len() as u64) as usize;
        self.regs[n]
    }

    fn value(&mut self) -> V {
        if self.next(4) == 0 {
            let k = [0, 1, 2, 3, 31, 32, 63, u32::MAX, 0x8000_0000][self.next(9) as usize];
            self.k(k)
        } else {
            self.reg()
        }
    }

    fn cond(&mut self) -> V {
        let n = self.conds.len() as u64;
        let made = match self.next(6) {
            0 if n > 0 => {
                let n = self.next(n) as usize;
                return self.conds[n];
            }
            1 if n > 1 => {
                let (a, b) = (self.next(n) as usize, self.next(n) as usize);
                let op = [Bin::And, Bin::Or, Bin::Xor][self.next(3) as usize];
                let (a, b) = (self.conds[a], self.conds[b]);
                self.bin(op, a, b)
            }
            2 if n > 0 => {
                let c = self.conds[self.rng as usize % n as usize];
                let t = self.s.m.bool(true);
                self.bin(Bin::Xor, c, t)
            }
            _ => {
                let p = pred::EQ + self.next(10) as u8;
                let (x, y) = (self.reg(), self.value());
                self.cmp(p, x, y)
            }
        };
        self.conds.push(made);
        made
    }

    /// The view at place `index`: of all lanes, or of each its own.
    fn view(&mut self, written: bool) -> V {
        let seven = self.k(7);
        let (index, differs) = match self.next(4) {
            0 => {
                let n = self.next(3) as u32;
                (self.k(n), false)
            }
            1 => {
                let x = self.reg();
                let x = self.bin(Bin::And, x, seven);
                (self.call("waveReadLaneFirst.i32", Attr::NoUnwind, 118, &[x]), false)
            }
            _ => {
                let x = self.reg();
                (self.bin(Bin::And, x, seven), true)
            }
        };
        self.s.heap_handle(self.cur, index, false, differs, (if written { 11 | 0x1000 } else { 11 }, 0))
    }

    fn read(&mut self) -> V {
        let again = self.next(2) == 0;
        let (view, at) = match self.last {
            Some(last) if again => last,
            _ => {
                let written = self.next(3) == 0;
                let (view, x, m) = (self.view(written), self.reg(), self.k(0xF0));
                (view, self.bin(Bin::And, x, m))
            }
        };
        self.last = Some((view, at));
        let n = self.next(4) as u32;
        let by = self.k(4 * n);
        let at = if self.next(2) == 0 { self.bin(Bin::Or, at, by) } else { self.bin(Bin::Add, at, by) };
        let (u, parts, align) = (self.s.m.undef(self.s.t.i32), [1u8, 3, 7, 15][self.next(4) as usize], self.k(4));
        let mask = self.s.m.i8(parts);
        let r = self.call("rawBufferLoad.f32", Attr::ReadOnly, 139, &[view, at, u, mask, align]);
        let part = self.next(u64::from(parts.count_ones())) as u32;
        let f = self.s.m.extract(self.cur, r, part);
        let i32t = self.s.t.i32;
        self.s.m.cast(self.cur, Cast::Bitcast, f, i32t)
    }

    fn store(&mut self, x: V) {
        let (view, at, m) = (self.view(true), self.reg(), self.k(0xFC));
        let at = self.bin(Bin::And, at, m);
        let (u, one, align) = (self.s.m.undef(self.s.t.i32), self.s.m.i8(1), self.k(4));
        self.call("rawBufferStore.i32", Attr::NoUnwind, 140, &[view, at, u, x, u, u, u, one, align]);
    }

    /// Something of the whole wave, in the shapes the lowering gives it.
    fn of_the_wave(&mut self) -> V {
        let (i32t, zero) = (self.s.t.i32, self.k(0));
        let lane = |g: &mut Self| g.call("waveGetLaneIndex", Attr::ReadOnly, 111, &[]);
        let wide = |g: &mut Self, c: V| g.s.m.cast(g.cur, Cast::ZExt, c, i32t);
        match self.next(11) {
            0 => {
                let x = self.reg();
                self.call("waveReadLaneFirst.i32", Attr::NoUnwind, 118, &[x])
            }
            1 | 2 => {
                let any = self.next(2) == 0;
                let c = self.cond();
                let vote = if any { self.call("waveAnyTrue", Attr::NoUnwind, 113, &[c]) } else { self.call("waveAllTrue", Attr::NoUnwind, 114, &[c]) };
                self.conds.push(vote);
                wide(self, vote)
            }
            3 => {
                // How many lanes there are of which it holds.
                let words = self.ballot();
                let n = words.map(|w| self.bits(31, w));
                self.bin(Bin::Add, n[0], n[1])
            }
            4 => {
                // The first lane of which it holds, and its value; the first lane there where it holds of none.
                let [lo, hi] = self.ballot();
                let x = self.reg();
                let first = self.first_of(lo, hi);
                let either = self.bin(Bin::Or, lo, hi);
                let some = self.cmp(pred::NE, either, zero);
                let me = lane(self);
                let other = self.call("waveReadLaneFirst.i32", Attr::NoUnwind, 118, &[me]);
                let of = self.s.m.select(self.cur, some, first, other);
                self.call("waveReadLaneAt.i32", Attr::NoUnwind, 117, &[x, of])
            }
            5 => {
                // Whether it holds of any, by the words.
                let [lo, hi] = self.ballot();
                let word = if self.next(3) == 0 { lo } else { self.bin(Bin::Or, lo, hi) };
                let p = [pred::NE, pred::EQ][self.next(2) as usize];
                let c = self.cmp(p, word, zero);
                self.conds.push(c);
                wide(self, c)
            }
            6 => {
                // A lane's rank among those of which it holds (or among all: its number).
                let [lo, hi] = if self.next(2) == 0 { self.ballot() } else { [self.k(u32::MAX); 2] };
                let me = lane(self);
                let (one, k31, k32, ones) = (self.k(1), self.k(31), self.k(32), self.k(u32::MAX));
                let over = self.bin(Bin::Sub, me, k32);
                let low = self.cmp(pred::IULT, me, k32);
                let over = self.s.m.select(self.cur, low, zero, over);
                let mut sum = zero;
                for (word, below) in [(lo, me), (hi, over)] {
                    let by = self.bin(Bin::And, below, k31);
                    let m = self.bin(Bin::Shl, one, by);
                    let m = self.bin(Bin::Sub, m, one);
                    let full = self.cmp(pred::IUGE, below, k32);
                    let m = self.s.m.select(self.cur, full, ones, m);
                    let x = self.bin(Bin::And, word, m);
                    let n = self.bits(31, x);
                    sum = self.bin(Bin::Add, n, sum);
                }
                sum
            }
            7 => {
                // Whether this lane is the first of those there.
                let me = lane(self);
                let first = self.call("waveReadLaneFirst.i32", Attr::NoUnwind, 118, &[me]);
                let c = self.cmp(pred::EQ, me, first);
                self.conds.push(c);
                wide(self, c)
            }
            8 => {
                let me = lane(self);
                let k = [31, 32, 63, 64, 3][self.next(5) as usize];
                let k = self.k(k);
                if self.next(2) == 0 {
                    return self.bin(Bin::And, me, k);
                }
                let c = self.cmp(pred::IULT, me, k);
                self.conds.push(c);
                wide(self, c)
            }
            9 => {
                let (x, op) = (self.reg(), self.s.m.i8(1));
                self.call("waveActiveBit.i32", Attr::NoUnwind, 120, &[x, op])
            }
            _ if self.apart == 0 => {
                // A lane of the quad, by its number in the wave or in the quad.
                let x = self.reg();
                let n = self.next(4) as u32;
                if self.next(2) == 0 {
                    let n = self.k(n);
                    return self.call("quadReadLaneAt.i32", Attr::NoUnwind, 122, &[x, n]);
                }
                let me = lane(self);
                let not = [u32::MAX - 3, 60, 28][self.next(3) as usize];
                let not = self.k(not);
                let base = self.bin(Bin::And, me, not);
                let n = self.k(n);
                let of = self.bin(Bin::Or, base, n);
                self.call("waveReadLaneAt.i32", Attr::NoUnwind, 117, &[x, of])
            }
            _ => lane(self),
        }
    }

    fn ballot(&mut self) -> [V; 2] {
        let c = if self.next(4) == 0 { self.s.m.bool(true) } else { self.cond() };
        let r = self.call("waveActiveBallot", Attr::NoUnwind, 116, &[c]);
        [0, 1].map(|n| self.s.m.extract(self.cur, r, n))
    }

    fn bits(&mut self, code: u32, x: V) -> V {
        self.call("unaryBits.i32", Attr::ReadNone, code, &[x])
    }

    fn first_of(&mut self, lo: V, hi: V) -> V {
        let (zero, k32) = (self.k(0), self.k(32));
        let (a, b) = (self.bits(32, lo), self.bits(32, hi));
        let b = self.bin(Bin::Add, b, k32);
        let none = self.cmp(pred::EQ, lo, zero);
        self.s.m.select(self.cur, none, b, a)
    }

    fn statement(&mut self) {
        let d = self.next(self.regs.len() as u64) as usize;
        self.regs[d] = match self.next(12) {
            0..=2 => {
                let op = [Bin::Add, Bin::Sub, Bin::Mul, Bin::And, Bin::Or, Bin::Xor][self.next(6) as usize];
                let (x, y) = (self.value(), self.value());
                self.bin(op, x, y)
            }
            3 => {
                let op = [Bin::Shl, Bin::LShr, Bin::AShr][self.next(3) as usize];
                let (x, by) = (self.reg(), self.next(32) as u32);
                let by = self.k(by);
                self.bin(op, x, by)
            }
            4 | 5 => {
                let (c, x) = (self.cond(), self.value());
                self.s.m.select(self.cur, c, x, self.regs[d])
            }
            6 | 7 => self.read(),
            8 => {
                let x = self.value();
                return self.store(x);
            }
            _ => self.of_the_wave(),
        };
    }

    fn code(&mut self, depth: u32) {
        for _ in 0..1 + self.next(5) {
            match self.next(7) {
                0 | 1 if depth > 0 => self.branch(depth - 1),
                2 if depth > 0 => self.repeat(depth - 1),
                _ => self.statement(),
            }
        }
    }

    fn branch(&mut self, depth: u32) {
        let c = self.cond();
        let i32t = self.s.t.i32;
        let [then, other, join] = [(); 3].map(|()| self.s.m.new_block());
        self.s.m.terminate(self.cur, Term::CondBr(c, then, other));
        let (before, known) = (self.regs.clone(), self.conds.len());
        self.apart += 1;
        (self.cur, self.last) = (then, None);
        let same = (self.twins && self.next(4) != 0).then_some(self.rng);
        self.code(depth);
        let (then_regs, then_end) = (std::mem::replace(&mut self.regs, before), self.cur);
        self.s.m.terminate(then_end, Term::Br(join));
        self.conds.truncate(known);
        (self.cur, self.last) = (other, None);
        if let Some(same) = same {
            // A line before, a line behind, neither or both.
            let more = [self.next(3) == 0, self.next(3) == 0];
            if more[0] {
                self.statement();
                self.last = None;
            }
            // (What goes on from there is another number than the first side's.)
            let on = std::mem::replace(&mut self.rng, same);
            self.conds.truncate(known);
            self.code(depth);
            self.rng = on;
            if more[1] {
                self.statement();
            }
        } else if self.next(3) != 0 {
            self.code(depth);
        }
        let other_end = self.cur;
        self.s.m.terminate(other_end, Term::Br(join));
        self.conds.truncate(known);
        self.apart -= 1;
        for (r, &t) in then_regs.iter().enumerate() {
            let p = self.s.m.phi(join, i32t);
            self.s.m.set_phi(p, vec![(t, then_end), (self.regs[r], other_end)]);
            self.regs[r] = p;
        }
        (self.cur, self.last) = (join, None);
    }

    /// A loop of a few rounds at most, which each lane leaves for itself.
    fn repeat(&mut self, depth: u32) {
        let i32t = self.s.t.i32;
        let [head, exit] = [(); 2].map(|()| self.s.m.new_block());
        let before = self.cur;
        self.s.m.terminate(before, Term::Br(head));
        let entering = self.regs.clone();
        let joins: Vec<V> = (0..self.regs.len()).map(|_| self.s.m.phi(head, i32t)).collect();
        let count = self.s.m.phi(head, i32t);
        self.regs = joins.clone();
        let known = self.conds.len();
        self.apart += 1;
        (self.cur, self.last) = (head, None);
        self.code(depth);
        let (one, limit) = (self.k(1), 1 + self.next(3) as u32);
        let (next, limit) = (self.bin(Bin::Add, count, one), self.k(limit));
        let mut more = self.cmp(pred::IULT, next, limit);
        if self.next(2) == 0 {
            let c = self.cond();
            more = self.bin(Bin::And, more, c);
        }
        let latch = self.cur;
        self.s.m.terminate(latch, Term::CondBr(more, head, exit));
        for (r, &p) in joins.iter().enumerate() {
            self.s.m.set_phi(p, vec![(entering[r], before), (self.regs[r], latch)]);
        }
        let zero = self.k(0);
        self.s.m.set_phi(count, vec![(zero, before), (next, latch)]);
        self.conds.truncate(known);
        self.apart -= 1;
        (self.cur, self.last) = (exit, None);
    }
}

fn program(seed: u64) -> Module {
    made(seed, false)
}

/// A program whose branches often do on one side what they do on the other.
pub(in crate::emit::bitcode::opt) fn twinned(seed: u64) -> Module {
    made(seed, true)
}

fn made(seed: u64, twins: bool) -> Module {
    let s = Shader::new(false);
    let cur = s.entry;
    let mut g = Gen { s, rng: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1, regs: Vec::new(), conds: Vec::new(), last: None, cur, apart: 0, twins };
    for r in 0..6 {
        let r = g.k(r);
        let v = g.call("loadInput.i32", Attr::ReadNone, 4, &[r]);
        g.regs.push(v);
    }
    g.code(3);
    g.code(2);
    for r in g.regs.clone() {
        g.store(r);
    }
    g.s.m.terminate(g.cur, Term::Ret);
    g.s.m
}

/// Runs `f` as on a Radeon, or on another maker's card, whose waves have `lanes`.
fn on<R>(lanes: usize, radeon: bool, f: impl FnOnce() -> R) -> R {
    let was = (TEST_RADEON.replace(radeon.then_some(Radeon::Later)), TEST_HOST_WAVE32.replace(Some(lanes == 32)));
    let r = f();
    TEST_RADEON.set(was.0);
    TEST_HOST_WAVE32.set(was.1);
    r
}

/// Holds `clean` against programs run on waves of `lanes`; how many it changed.
fn holds(what: &str, lanes: usize, seeds: std::ops::RangeInclusive<u64>, clean: &dyn Fn(&mut Module)) -> usize {
    holds_of(program, what, lanes, seeds, clean)
}

/// [`holds`] of other programs.
pub(in crate::emit::bitcode::opt) fn holds_of(program: fn(u64) -> Module, what: &str, lanes: usize, seeds: std::ops::RangeInclusive<u64>, clean: &dyn Fn(&mut Module)) -> usize {
    on(lanes, true, || {
        let mut changed = 0;
        for seed in seeds {
            let plain = program(seed);
            let mut m = program(seed);
            clean(&mut m);
            assert!(m.well_formed().is_ok(), "{what}, seed {seed}: {:?}", m.well_formed());
            for input in [0, 1, seed as u32 ^ 0x5bd1_e995] {
                let (is, was) = (run(&m, lanes, input), run(&plain, lanes, input));
                assert!(is == was, "{what}, seed {seed}, input {input:#x}, {lanes} lanes: lane {:?} stores something else", (0..lanes).find(|&l| is[l] != was[l]));
            }
            m.single_latches();
            let mut plain = plain;
            plain.single_latches();
            changed += usize::from(m.write() != plain.write());
        }
        changed
    })
}

const PARTS: [(&str, u32); 5] = [
    ("values", lean_part::VALUES),
    ("guards", lean_part::GUARDS),
    ("reads", lean_part::READS),
    ("waves", lean_part::WAVES),
    ("repeated tests", lean_part::REPEATED_TESTS),
];

#[test]
fn each_part_leaves_what_the_lanes_of_a_wave_store() {
    for (what, part) in PARTS {
        for lanes in [64, 32] {
            let changed = holds(what, lanes, 1..=400, &|m| m.optimise_lean_parts(part));
            assert!(changed > 0, "{what} found nothing to do");
        }
    }
}

#[test]
fn all_parts_behind_the_usual_passes_leave_what_the_lanes_of_a_wave_store() {
    for lanes in [64, 32] {
        for (what, parts) in [("the usual ones", lean_part::USUAL), ("all", u32::MAX)] {
            let clean = |m: &mut Module| {
                m.optimise_for(ALL, lanes == 32, lanes == 64);
                m.optimise_lean_parts(parts);
            };
            assert!(holds(what, lanes, 1000..=1600, &clean) > 0);
        }
    }
}

/// AMD's driver can take the wrong side of a branch on a negated condition: none is left.
#[test]
fn no_branch_is_on_a_negated_condition() {
    let negated = |m: &Module| {
        let reached = m.reached();
        let on = |b: usize| match m.blocks[b].term {
            Some(Term::CondBr(V::Inst(c), ..)) => matches!(m.insts[c as usize].op, Op::Bin(Bin::Xor, _, k) if m.int_k(k) == Some((1, 1))),
            _ => false,
        };
        (0..m.blocks.len()).filter(|&b| reached[b] && on(b)).count()
    };
    let mut before = 0;
    on(64, true, || {
        for seed in 1..=300 {
            let mut m = program(seed);
            before += negated(&m);
            m.optimise_lean_parts(lean_part::USUAL);
            assert_eq!(negated(&m), 0, "seed {seed}");
        }
    });
    assert!(before > 0);
}

/// What `emit::set_radeon` has a handle say stays said, though all lanes have one place; on another maker's card it goes.
#[test]
fn a_handle_that_says_its_place_differs_goes_on_saying_so_on_an_amd_card() {
    let differs = |lanes: usize| {
        on(lanes, lanes == 64, || {
            let mut s = Shader::new(false);
            let b = s.entry;
            let (i32t, zero) = (s.t.i32, s.m.i32(0));
            let x = s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &[zero]);
            let x = s.op(b, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[x]);
            let view = s.heap_handle(b, x, false, true, (11 | 0x1000, 0));
            let (u, one, align, void) = (s.m.undef(i32t), s.m.i8(1), s.m.i32(4), s.t.void);
            s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[view, zero, u, x, u, u, u, one, align]);
            s.m.terminate(b, Term::Ret);
            if lanes == 64 { s.m.optimise_lean_parts(u32::MAX) } else { s.m.optimise_lean(u32::MAX, true) }
            let of = |i: &u32| match &s.m.insts[*i as usize].op {
                Op::Call(f, args) if s.m.funcs[*f as usize].name == "dx.op.createHandleFromHeap" => s.m.int_value(args[3]),
                _ => None,
            };
            s.m.blocks[b].body.iter().find_map(of).expect("a handle")
        })
    };
    assert_ne!(differs(64), 0);
    assert_eq!(differs(32), 0);
}

/// A place a program reads from memory keeps the bound of the heap behind every part of the clean-up, in a pixel and in a compute program: a card was
/// lost at a view past the heap's end. A mask that keeps the place below the bound does for it; behind a wider one the bound stays.
#[test]
fn a_view_keeps_its_bound_behind_every_part() {
    use crate::emit::{TEST_LEAN_PARTS, TEST_TIDY, shader::TEST_VIEW_LIMITS};
    const LAST: u32 = 999_999;
    type Place = fn(&mut Module, usize, V) -> V;
    let with: [(&str, Place, bool, &[(&str, u64)]); 6] = [
        ("the word", |_, _, x| x, false, &[("<=", LAST as u64)]),
        ("the next", |m, b, x| { let k = m.i32(1); m.bin(b, Bin::Add, x, k) }, false, &[("<=", LAST as u64)]),
        ("its upper bits", |m, b, x| { let k = m.i32(4); m.bin(b, Bin::LShr, x, k) }, false, &[("<=", LAST as u64)]),
        ("a sampler", |_, _, x| x, true, &[("<=", 2047)]),
        ("20 bits", |m, b, x| { let k = m.i32(0xf_ffff); m.bin(b, Bin::And, x, k) }, false, &[("&", 0xf_ffff), ("<=", LAST as u64)]),
        ("10 bits", |m, b, x| { let k = m.i32(0x3ff); m.bin(b, Bin::And, x, k) }, false, &[("&", 0x3ff)]),
    ];
    let way = |lanes: usize, radeon: bool, pixel: bool, parts: u32, place: Place, sampler: bool| {
        TEST_VIEW_LIMITS.set(Some((LAST, 0)));
        TEST_LEAN_PARTS.set(Some(parts));
        let way = on(lanes, radeon, || {
            let mut s = Shader::new(pixel);
            s.threads = (!pixel).then_some([64, 1, 1]);
            let b = s.entry;
            let (i32t, zero, void, ret) = (s.t.i32, s.m.i32(0), s.t.void, s.t.res_ret);
            let (u, one, align) = (s.m.undef(i32t), s.m.i8(1), s.m.i32(4));
            let list = s.root_uav_handle(0);
            let word = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, ret, 139, &[list, zero, u, one, align]);
            let word = s.m.extract(b, word, 0);
            let word = s.m.cast(b, Cast::Bitcast, word, i32t);
            for at in [0, 4] {
                let index = place(&mut s.m, b, word);
                let view = s.heap_handle(b, index, sampler, false, if sampler { (14, 0) } else { (11 | 0x1000, 0) });
                let at = s.m.i32(at);
                // (Whatever reads the view: here it stands for a use of it.)
                s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[view, at, u, word, u, u, u, one, align]);
            }
            s.m.terminate(b, Term::Ret);
            s.m.optimise_for(ALL, false, radeon);
            s.tidy_up(ALL);
            s.m.way_to_a_view(sampler)
        });
        TEST_VIEW_LIMITS.set(None);
        TEST_LEAN_PARTS.set(None);
        way
    };
    for (what, place, sampler, expected) in with {
        for pixel in [true, false] {
            // (On a card that is no Radeon too: `set_lean_parts` is for any that keeps the bounds.)
            for radeon in [true, false] {
                for parts in (0..7).map(|n| 1 << n).chain([0, lean_part::USUAL, u32::MAX]) {
                    assert_eq!(way(64, radeon, pixel, parts, place, sampler), expected, "{what}, pixel {pixel}, Radeon {radeon}, parts {parts:#x}");
                }
            }
            // (All of it, as a Mac's programs have it: such a card may stand still behind a read past the heap, and macOS with it.)
            TEST_TIDY.set(Some(true));
            let a_macs = way(32, false, pixel, 0, place, sampler);
            TEST_TIDY.set(None);
            assert_eq!(a_macs, expected, "{what}, pixel {pixel}, a Mac's");
        }
    }
}
